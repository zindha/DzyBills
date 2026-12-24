use std::{cell::RefCell, rc::Rc, sync::Arc};

use dzybills_storage::{Database, StorageError};
use slint::{ComponentHandle, Image, Rgb8Pixel, SharedPixelBuffer, SharedString};
use tokio::runtime::Runtime;

use super::{MainWindow, RecoveryUi};

enum Action {
    Begin,
    Confirm,
    Replace,
    Disable,
}

struct Controller {
    database: Arc<Database>,
    runtime: Arc<Runtime>,
    session: Rc<RefCell<Option<String>>>,
    pending_user: RefCell<Option<String>>,
}

pub(super) fn install(
    window: &MainWindow,
    database: &Arc<Database>,
    runtime: &Arc<Runtime>,
    session: &Rc<RefCell<Option<String>>>,
) {
    let controller = Rc::new(Controller {
        database: Arc::clone(database),
        runtime: Arc::clone(runtime),
        session: Rc::clone(session),
        pending_user: RefCell::new(None),
    });
    let handler = |action| {
        let controller = Rc::clone(&controller);
        let weak = window.as_weak();
        move |input: SharedString| {
            if let Some(window) = weak.upgrade() {
                controller.submit(&window, &action, &input);
            }
        }
    };
    let ui = window.global::<RecoveryUi>();
    ui.on_begin_recovery_enrollment(handler(Action::Begin));
    ui.on_confirm_recovery_enrollment(handler(Action::Confirm));
    ui.on_replace_backup_codes(handler(Action::Replace));
    ui.on_disable_account_recovery(handler(Action::Disable));
    let weak = window.as_weak();
    ui.on_leave(move || {
        if let Some(window) = weak.upgrade() {
            controller.leave(&window.global::<RecoveryUi>());
        }
    });
}

impl Controller {
    fn leave(&self, ui: &RecoveryUi<'_>) {
        ui.invoke_clear();
        // Session state may already have been cleared during navigation.
        if let Some(id) = self.pending_user.take() {
            ui.set_unavailable(
                self.runtime
                    .block_on(self.database.cancel_recovery_enrollment(&id))
                    .is_err(),
            );
        }
    }

    fn submit(&self, window: &MainWindow, action: &Action, input: &str) {
        let ui = window.global::<RecoveryUi>();
        ui.set_input(SharedString::default());
        let user = self.session.borrow().clone();
        let Some(id) = user.filter(|_| window.get_security_open()) else {
            self.leave(&ui);
            return;
        };
        let confirming = matches!(action, Action::Confirm);
        if confirming != self.pending_user.borrow().is_some()
            || (confirming && self.pending_user.borrow().as_ref() != Some(&id))
            || !ui.get_codes().is_empty()
        {
            return;
        }
        ui.set_disabled(false);
        ui.set_rejected(false);
        ui.set_unavailable(false);
        let db = &self.database;
        let result = match action {
            Action::Begin => self
                .runtime
                .block_on(db.begin_recovery_enrollment(&id, input))
                .map(|setup| {
                    self.pending_user.replace(Some(id));
                    ui.set_qr(setup_qr(&setup.otpauth_uri));
                    ui.set_manual_key(setup.manual_key.into());
                }),
            Action::Confirm | Action::Replace => {
                let result = if confirming {
                    self.runtime
                        .block_on(db.confirm_recovery_enrollment(&id, input))
                } else {
                    self.runtime.block_on(db.replace_backup_codes(&id, input))
                };
                result.map(|codes| {
                    self.pending_user.take();
                    ui.invoke_clear();
                    ui.set_codes(codes.join("\n").into());
                })
            }
            Action::Disable => self
                .runtime
                .block_on(db.disable_recovery(&id, input))
                .map(|()| ui.set_disabled(true)),
        };
        match result {
            Err(StorageError::RecoveryRejected) => ui.set_rejected(true),
            Err(_) => ui.set_unavailable(true),
            Ok(()) => {}
        }
    }
}

// Never send an otpauth URI to a service or write it to the image cache on disk.
fn setup_qr(uri: &str) -> Image {
    let Ok(code) = qrcode::QrCode::new(uri.as_bytes()) else {
        return Image::default(); // Manual entry remains available.
    };
    let width = code.width();
    let side = u32::try_from(width + 8).expect("QR dimensions fit in u32");
    let mut buffer = SharedPixelBuffer::<Rgb8Pixel>::new(side, side);
    let pixels = buffer.make_mut_bytes();
    pixels.fill(255);
    for y in 0..width {
        for x in 0..width {
            if code[(x, y)] == qrcode::Color::Dark {
                let start = ((y + 4) * (width + 8) + x + 4) * 3;
                pixels[start..start + 3].fill(0);
            }
        }
    }
    Image::from_rgb8(buffer)
}
