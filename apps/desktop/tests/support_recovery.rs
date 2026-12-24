//! Standalone view smoke test. Never opens the shop or a file picker.
use slint::ComponentHandle;

slint::slint! {
    #[style = "fluent"]
    import { SupportRecovery, SupportUi } from "ui/support-recovery.slint";
    export { SupportUi }
    export component MainWindow inherits Window {
        in-out property <bool> authenticated;
        in-out property <bool> installation-exists: true;
        in-out property <bool> can-administer;
        in-out property <bool> tamil;
        if SupportUi.open: SupportRecovery {}
    }
}

#[test]
fn approval_requires_review_and_password_match_and_cannot_replay() {
    use support_flow::Review;
    let mut review = Review::Inspected(7);
    assert_eq!(review.take_confirmed("password", "password"), None);
    review.confirm();
    assert_eq!(review.take_confirmed("short", "short"), None);
    assert_eq!(review.take_confirmed("password", "different"), None);
    assert_eq!(review.take_confirmed("password", "password"), Some(7));
    assert_eq!(review.take_confirmed("password", "password"), None);
    review = Review::Inspected(8);
    review.cancel();
    review.confirm();
    assert_eq!(review.take_confirmed("password", "password"), None);
}

#[allow(dead_code)]
#[path = "../src/support_flow.rs"]
mod support_flow;

#[test]
fn request_export_is_create_only_and_import_is_bounded() {
    use support_flow::{export, import};
    let path = std::env::temp_dir().join(format!("support-transfer-{}.json", std::process::id()));
    export(&path, || Ok(b"example".to_vec())).unwrap();
    assert!(export(&path, || panic!("existing path must not create a request")).is_err());
    assert_eq!(import(&path, 7).unwrap(), b"example");
    assert!(import(&path, 6).is_err());
    std::fs::remove_file(&path).unwrap();
    assert!(export(&path, || Err(())).is_err());
    assert!(!path.exists());
}

#[test]
fn support_defaults_closed_and_clear_drops_sensitive_inputs() {
    let window = MainWindow::new().unwrap();
    let ui = window.global::<SupportUi>();
    assert!(!ui.get_open());
    assert!(!ui.get_available());
    ui.set_open(true);
    ui.set_admin(true);
    ui.set_available(true);
    ui.set_creating(true);
    ui.set_username("account".into());
    ui.set_branch("branch".into());
    ui.set_roles("CASHIER".into());
    ui.set_details("review".into());
    ui.set_password("entered".into());
    ui.set_confirmation("entered".into());
    ui.invoke_clear();
    assert!(!ui.get_open());
    assert!(!ui.get_admin());
    assert!(!ui.get_available());
    assert!(!ui.get_creating());
    assert!(ui.get_username().is_empty());
    assert!(ui.get_branch().is_empty());
    assert!(ui.get_roles().is_empty());
    assert!(ui.get_details().is_empty());
    assert!(ui.get_password().is_empty());
    assert!(ui.get_confirmation().is_empty());
}
