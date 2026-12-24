//! Exercise the recovery form without opening a pharmacy database.
use slint::ComponentHandle;

slint::slint! {
    #[style = "fluent"]
    import { ForgotPassword, ForgotPasswordUi } from "ui/forgot-password.slint";
    import { I18n } from "ui/theme.slint";
    export { ForgotPasswordUi }
    export component MainWindow inherits Window {
        in-out property <bool> tamil <=> I18n.tamil;
        if ForgotPasswordUi.open: ForgotPassword {}
    }
}

#[test]
fn recovery_selection_confirmation_rejection_and_exit() {
    let window = MainWindow::new().unwrap();
    let ui = window.global::<ForgotPasswordUi>();
    ui.set_open(true);
    ui.set_username("owner".into());
    ui.set_credential("123456".into());
    ui.invoke_choose(true);
    assert!(ui.get_backup() && ui.get_credential().is_empty());
    let fill = || {
        ui.set_credential("1-fixture".into());
        ui.set_password("fixture-password".into());
        ui.set_confirmation("fixture-password".into());
    };
    let cleared = || {
        assert!(ui.get_credential().is_empty());
        assert!(ui.get_password().is_empty());
        assert!(ui.get_confirmation().is_empty());
    };
    fill();
    ui.set_confirmation("different".into());
    ui.on_recover_password(|_, _, _, _| panic!("mismatch reached storage"));
    ui.invoke_submit();
    assert!(ui.get_mismatch() && ui.get_open());
    cleared();

    ui.on_recover_password(|_, _, _, _| false);
    for name in ["missing", "owner"] {
        ui.set_username(name.into());
        fill();
        ui.invoke_submit();
        cleared();
        assert!(ui.get_open() && !ui.get_completed());
        assert_eq!(
            ui.get_message(),
            "Could not reset the password. Check your details or try again later."
        );
    }
    window.set_tamil(true);
    assert!(ui.get_message().contains("கடவுச்சொல்"));
    fill();
    ui.invoke_cancel();
    cleared();
    assert!(!ui.get_open() && !ui.get_completed() && !ui.get_backup());
    assert!(ui.get_username().is_empty() && ui.get_message().is_empty());

    ui.set_open(true);
    ui.set_username("owner".into());
    ui.invoke_choose(true);
    fill();
    ui.on_recover_password(|user, code, password, confirmation| {
        user == "owner" && code == "1-fixture" && password == confirmation && !password.is_empty()
    });
    ui.invoke_submit();
    cleared();
    assert!(ui.get_completed() && !ui.get_open() && ui.get_username().is_empty());
}
