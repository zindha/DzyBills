use std::{cell::RefCell, rc::Rc, sync::Arc, thread::JoinHandle};

use dzybills_storage::{Database, RemoteSyncAction, RemoteSyncConfig};
use slint::ComponentHandle;
use tokio::runtime::Runtime;

use crate::MainWindow;

/// Owns the last thread so application shutdown waits for its database work.
pub(super) struct RemoteUiWorker {
    thread: Rc<RefCell<Option<JoinHandle<()>>>>,
    timer: Rc<slint::Timer>,
}

impl Drop for RemoteUiWorker {
    fn drop(&mut self) {
        self.timer.stop();
        if let Some(thread) = self.thread.borrow_mut().take() {
            if thread.join().is_err() {
                eprintln!("remote sync worker failed during shutdown");
            }
        }
    }
}

pub(super) fn install(
    window: &MainWindow,
    database: &Arc<Database>,
    runtime: &Arc<Runtime>,
    session_user: &Rc<RefCell<Option<String>>>,
) -> RemoteUiWorker {
    let worker = Rc::new(RefCell::new(None::<JoinHandle<()>>));
    let callback_worker = Rc::clone(&worker);
    let database = Arc::clone(database);
    let runtime = Arc::clone(runtime);
    let session_user = Rc::clone(session_user);
    let timer_user = Rc::clone(&session_user);
    let weak = window.as_weak();
    window.on_remote_sync(move |action, endpoint, device_id, secret| {
        let Some(window) = weak.upgrade() else {
            return;
        };
        if !window.get_can_sync() {
            window.set_error_message("Your role does not allow remote sync.".into());
            return;
        }
        if window.get_sync_busy() {
            return;
        }
        let Some(actor) = session_user.borrow().clone() else {
            return;
        };
        if let Some(thread) = callback_worker.borrow_mut().take() {
            if thread.join().is_err() {
                eprintln!("previous remote sync worker failed");
            }
        }
        window.set_sync_busy(true);
        window.set_error_message("".into());
        window.set_status_message("Remote sync is running…".into());
        let database = Arc::clone(&database);
        let runtime = Arc::clone(&runtime);
        let completion = window.as_weak();
        let config = RemoteSyncConfig {
            endpoint: endpoint.to_string(),
            device_id: device_id.to_string(),
            secret: secret.to_string(),
        };
        let thread = std::thread::Builder::new()
            .name("dzybills-remote-sync".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run(&database, &runtime, &actor, action, config)
                }))
                .unwrap_or_else(|_| {
                    Err("Remote sync worker failed. Refresh and retry.".to_owned())
                });
                if completion
                    .upgrade_in_event_loop(move |window| {
                        window.set_sync_busy(false);
                        window.invoke_refresh_sync();
                        match result {
                            Ok(message) => {
                                window.set_error_message("".into());
                                window.set_status_message(message.into());
                            }
                            Err(message) => {
                                window.set_status_message("".into());
                                window.set_error_message(message.into());
                            }
                        }
                    })
                    .is_err()
                {
                    eprintln!("remote sync finished after the desktop closed");
                }
            });
        match thread {
            Ok(thread) => *callback_worker.borrow_mut() = Some(thread),
            Err(_) => {
                window.set_sync_busy(false);
                window.set_status_message("".into());
                window.set_error_message("Could not start the remote sync worker.".into());
            }
        }
    });
    // Scheduled auto-sync: push then pull every 15 minutes while signed in.
    // Manual actions on the Sync screen keep working and share the busy guard.
    let timer = Rc::new(slint::Timer::default());
    {
        let weak_timer = window.as_weak();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(900),
            move || {
                let Some(window) = weak_timer.upgrade() else {
                    return;
                };
                if !window.get_authenticated()
                    || !window.get_can_sync()
                    || window.get_sync_busy()
                    || timer_user.borrow().is_none()
                {
                    return;
                }
                window.invoke_remote_sync(4, "".into(), "".into(), "".into());
            },
        );
    }
    RemoteUiWorker {
        thread: worker,
        timer,
    }
}

fn run(
    database: &Database,
    runtime: &Runtime,
    actor: &str,
    action: i32,
    mut config: RemoteSyncConfig,
) -> Result<String, String> {
    if action == 0 {
        if config.secret.is_empty() {
            config.secret = runtime
                .block_on(database.remote_sync_settings(Some(actor)))
                .map_err(|error| error.to_string())?
                .ok_or("Enter the provisioned device secret for the first save.")?
                .config
                .secret;
        }
        runtime
            .block_on(database.save_remote_sync_config(&config, Some(actor)))
            .map_err(|error| error.to_string())?;
        return Ok("Remote sync settings saved for this terminal.".to_owned());
    }
    if action == 4 {
        let configured = runtime
            .block_on(database.remote_sync_settings(Some(actor)))
            .map_err(|error| error.to_string())?
            .is_some();
        if !configured {
            return Ok("Remote sync is not configured yet.".to_owned());
        }
        let push = database.run_remote_sync(runtime.handle(), actor, RemoteSyncAction::Push)?;
        let pull = database.run_remote_sync(runtime.handle(), actor, RemoteSyncAction::Pull)?;
        return Ok(format!(
            "Auto-sync complete · pushed {} · pulled {}",
            push.processed, pull.processed
        ));
    }
    let action = match action {
        1 => RemoteSyncAction::TestConnection,
        2 => RemoteSyncAction::Push,
        3 => RemoteSyncAction::Pull,
        _ => return Err("Unknown remote sync action.".to_owned()),
    };
    database
        .run_remote_sync(runtime.handle(), actor, action)
        .map(|report| report.message)
}
