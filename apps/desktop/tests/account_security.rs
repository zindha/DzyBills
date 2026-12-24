//! Compile the recovery view independently of the full workspace window.
use slint::ComponentHandle;

slint::slint! {
    #[style = "fluent"]
    import { AccountSecurity, RecoveryUi } from "ui/account_security.slint";
    export { RecoveryUi }
    export component MainWindow inherits Window {
        in-out property <bool> security-open;
        if security-open: AccountSecurity {}
    }
}

#[cfg(windows)]
#[path = "../src/account_security.rs"]
mod account_security;

#[test]
fn leaving_security_discards_all_disclosures_and_inputs() {
    #[cfg(windows)]
    let dir = tempfile::tempdir().unwrap();
    let window = MainWindow::new().unwrap();
    let ui = window.global::<RecoveryUi>();
    ui.set_manual_key("fixture".into());
    ui.set_codes("fixture".into());
    ui.set_input("fixture".into());
    ui.set_qr(slint::Image::from_rgb8(slint::SharedPixelBuffer::new(8, 8)));
    ui.invoke_clear();
    assert!(ui.get_manual_key().is_empty());
    assert!(ui.get_codes().is_empty());
    assert!(ui.get_input().is_empty());
    assert_eq!(ui.get_qr().size().width, 0);

    // Keep window creation on one thread for the native Slint backend.
    #[cfg(windows)]
    check_signed_in_callbacks(&window, dir.path());
}

#[cfg(windows)]
fn check_signed_in_callbacks(window: &MainWindow, dir: &std::path::Path) {
    use dzybills_domain::{OnboardingDraft, UserDraft};
    use dzybills_storage::Database;
    use std::{cell::RefCell, rc::Rc, sync::Arc};

    let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
    let database = Arc::new(
        runtime
            .block_on(Database::connect(dir.join("security.sqlite")))
            .unwrap(),
    );
    let owner = OnboardingDraft {
        pharmacy_name: "Test Pharmacy".into(),
        proprietor_name: "Test Owner".into(),
        address: "Chennai".into(),
        state: "Tamil Nadu".into(),
        gstin: None,
        drug_license_number: Some("TN-12345".into()),
        pharmacist_name: "Test Pharmacist".into(),
        pharmacist_registration_number: "TN-PH-001".into(),
        invoice_prefix: "B1P1".into(),
        username: "owner".into(),
        password: "owner-fixture".into(),
    };
    let owner_id = runtime
        .block_on(database.onboard(&owner))
        .unwrap()
        .primary_user_id;
    let staff = UserDraft {
        username: "cashier".into(),
        display_name: "Test Cashier".into(),
        password: "staff-fixture".into(),
        role_codes: vec!["CASHIER".into()],
    };
    let staff_id = runtime
        .block_on(database.create_user(&staff, Some(&owner_id)))
        .unwrap()
        .id;
    let session = Rc::new(RefCell::new(None));
    account_security::install(window, &database, &runtime, &session);
    let ui = window.global::<RecoveryUi>();
    window.set_security_open(true);
    ui.invoke_begin_recovery_enrollment(owner.password.as_str().into());
    assert!(ui.get_manual_key().is_empty());

    for (id, password) in [(owner_id, owner.password), (staff_id, staff.password)] {
        session.replace(Some(id));
        ui.invoke_begin_recovery_enrollment("incorrect".into());
        assert!(ui.get_rejected() && ui.get_manual_key().is_empty());
        ui.invoke_begin_recovery_enrollment(password.as_str().into());
        assert!(!ui.get_manual_key().is_empty() && ui.get_qr().size().width > 0);
        ui.invoke_confirm_recovery_enrollment("invalid".into());
        assert!(ui.get_rejected() && ui.get_codes().is_empty());
        session.take();
        ui.invoke_leave();
        assert!(ui.get_manual_key().is_empty() && ui.get_qr().size().width == 0);
        assert!(!ui.get_unavailable());
    }
}
