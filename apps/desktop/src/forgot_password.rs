use std::{cell::RefCell, rc::Rc, sync::Arc};

use dzybills_storage::Database;
use slint::ComponentHandle;
use tokio::runtime::Runtime;

use super::{ForgotPasswordUi, MainWindow, RecoveryUi, apply_permissions};

pub(super) fn install(
    window: &MainWindow,
    database: &Arc<Database>,
    runtime: &Arc<Runtime>,
    session_user: &Rc<RefCell<Option<String>>>,
    session_roles: &Rc<RefCell<Vec<String>>>,
) {
    let weak = window.as_weak();
    let database = Arc::clone(database);
    let runtime = Arc::clone(runtime);
    let user = Rc::clone(session_user);
    let roles = Rc::clone(session_roles);
    window.global::<ForgotPasswordUi>().on_recover_password(
        move |username, credential, password, confirmation| {
            let Some(window) = weak.upgrade() else {
                return false;
            };
            let ui = window.global::<ForgotPasswordUi>();
            let credential = credential.trim();
            if !window.get_installation_exists()
                || window.get_authenticated()
                || !ui.get_open()
                || username.trim().is_empty()
                || password != confirmation
                || !matches_method(ui.get_backup(), credential)
            {
                return false;
            }
            if runtime
                .block_on(database.recover_password(&username, credential, &password))
                .is_err()
            {
                return false;
            }
            clear_session(&window, &user, &roles);
            true
        },
    );
}

/// Also used after applying a support approval. Mobile reset snapshots the actor
/// and permissions, so both must be cleared before requesting bridge shutdown.
pub(super) fn clear_session(
    window: &MainWindow,
    user: &RefCell<Option<String>>,
    roles: &RefCell<Vec<String>>,
) {
    user.take();
    roles.borrow_mut().clear();
    window.set_authenticated(false);
    apply_permissions(window, &[]);
    window.set_account_name("".into());
    window.set_screen(13);
    window.set_status_message("".into());
    window.set_error_message("".into());
    window.invoke_reset_mobile();
    window.global::<RecoveryUi>().invoke_leave();
    window.global::<ForgotPasswordUi>().invoke_cancel();
}

// Storage dispatches six-byte credentials to TOTP and longer codes to backup verification.
fn matches_method(backup: bool, credential: &str) -> bool {
    if backup {
        credential.len() > 6
    } else {
        credential.len() == 6 && credential.bytes().all(|byte| byte.is_ascii_digit())
    }
}

#[cfg(test)]
mod tests {
    use super::matches_method;

    #[test]
    fn only_the_selected_factor_can_reach_storage() {
        let backup = "1-ABCDEF0123456789ABCDEF0123456789";
        assert!(matches_method(true, backup));
        assert!(matches_method(false, "012345"));
        assert!(!matches_method(false, backup));
        assert!(!matches_method(true, "012345"));
        assert!(!matches_method(false, "ABCDEF"));
        assert!(!matches_method(true, ""));
    }
}
