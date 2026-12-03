use dzybills_domain::Permission;
use tokio::runtime::Handle;

use crate::{Database, RemoteApplyOutcome, RemoteSyncSettings, RemoteTransport, SyncTransport};

/// Work requested by the desktop sync screen.
#[derive(Debug, Clone, Copy)]
pub enum RemoteSyncAction {
    /// Authenticate and read scoped server health.
    TestConnection,
    /// Push at most 100 pending events from the configured terminal.
    Push,
    /// Pull and durably handle one page of up to 100 accepted events.
    Pull,
}

/// The result displayed after remote work completes.
#[derive(Debug)]
pub struct RemoteSyncReport {
    /// Number of accepted pushes or handled pull events.
    pub processed: usize,
    /// Last persisted pull cursor.
    pub cursor: i64,
    /// Operator-facing status without credentials or response payloads.
    pub message: String,
}

impl Database {
    /// Runs blocking remote work on the caller's worker thread. Only database
    /// operations enter `runtime`; reqwest is never called inside `block_on`.
    /// Explicit actor identity is required for all desktop actions.
    ///
    /// # Errors
    /// Returns a permission, authentication, network, or local apply error. The
    /// failure is retained in terminal settings and pushes retain per-event retries.
    pub fn run_remote_sync(
        &self,
        runtime: &Handle,
        actor: &str,
        action: RemoteSyncAction,
    ) -> Result<RemoteSyncReport, String> {
        if Handle::try_current().is_ok() {
            return Err("Remote sync requires a blocking worker thread.".into());
        }
        runtime
            .block_on(self.require_permission(Some(actor), Permission::Sync))
            .map_err(|error| error.to_string())?;
        let mut settings = runtime
            .block_on(self.remote_sync_settings(Some(actor)))
            .map_err(|error| error.to_string())?
            .ok_or("Save endpoint and device settings before connecting.")?;
        let result = self.remote_action(runtime, actor, action, &mut settings);
        let error = result.as_ref().err().map(String::as_str);
        runtime
            .block_on(self.record_remote_sync_result(
                &settings,
                settings.cursor,
                error,
                Some(actor),
            ))
            .map_err(|error| error.to_string())?;
        result
    }

    fn remote_action(
        &self,
        runtime: &Handle,
        actor: &str,
        action: RemoteSyncAction,
        settings: &mut RemoteSyncSettings,
    ) -> Result<RemoteSyncReport, String> {
        let transport = RemoteTransport::new(&settings.config, &settings.scope)?;
        let (processed, message) = match action {
            RemoteSyncAction::TestConnection => {
                transport.test_connection()?;
                (0, "Authenticated cloud connection succeeded.".to_owned())
            }
            RemoteSyncAction::Push => {
                let events = runtime
                    .block_on(self.remote_pending(&settings.scope, actor))
                    .map_err(|error| error.to_string())?;
                let mut processed = 0;
                let mut last_error = None;
                for event in events {
                    match transport.send(&event) {
                        Ok(()) => {
                            runtime
                                .block_on(self.mark_sync_event_sent(&event.event_id, Some(actor)))
                                .map_err(|error| error.to_string())?;
                            processed += 1;
                        }
                        Err(error) => {
                            runtime
                                .block_on(self.mark_sync_event_failed(
                                    &event.event_id,
                                    &error,
                                    Some(actor),
                                ))
                                .map_err(|error| error.to_string())?;
                            last_error = Some(error);
                        }
                    }
                }
                if let Some(error) = last_error {
                    return Err(format!("Pushed {processed} events. {error}"));
                }
                (
                    processed,
                    format!("Pushed {processed} pending events from this terminal."),
                )
            }
            RemoteSyncAction::Pull => {
                let page = transport.pull(settings.cursor, 100)?;
                let mut conflicts = 0;
                for item in &page.events {
                    let outcome = runtime
                        .block_on(self.apply_remote_event(&item.event, Some(actor)))
                        .map_err(|error| error.to_string())?;
                    if outcome == RemoteApplyOutcome::Conflict {
                        conflicts += 1;
                    }
                    // Advance only after the local ledger or conflict is durable.
                    runtime
                        .block_on(self.record_remote_sync_result(
                            settings,
                            item.cursor,
                            None,
                            Some(actor),
                        ))
                        .map_err(|error| error.to_string())?;
                    settings.cursor = item.cursor;
                }
                (
                    page.events.len(),
                    format!(
                        "Pulled {} events; {conflicts} conflicts need local review.",
                        page.events.len()
                    ),
                )
            }
        };
        Ok(RemoteSyncReport {
            processed,
            cursor: settings.cursor,
            message,
        })
    }
}
