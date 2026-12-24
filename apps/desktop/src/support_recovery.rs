//! Offline support recovery. The view never supplies an actor, key or approval target at apply time.
#[path = "support_flow.rs"]
mod flow;

use super::{MainWindow, SupportUi};
use dzybills_domain::{Permission, permits_any};
use dzybills_storage::{
    Database,
    support::{
        ApprovalSummary, MAX_FILE_BYTES, SupportKey, SupportOperation, SupportTarget,
        trusted_support_keys,
    },
};
use flow::Review;
use slint::ComponentHandle;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};
use tokio::runtime::Runtime;

struct Controller {
    db: Arc<Database>,
    runtime: Arc<Runtime>,
    user: Rc<RefCell<Option<String>>>,
    roles: Rc<RefCell<Vec<String>>>,
    admin: RefCell<Option<String>>,
    review: RefCell<Review<ApprovalSummary>>,
    busy: Cell<bool>,
    completed: Box<dyn Fn(&MainWindow)>,
}

pub(super) fn install(
    window: &MainWindow,
    db: &Arc<Database>,
    runtime: &Arc<Runtime>,
    user: &Rc<RefCell<Option<String>>>,
    roles: &Rc<RefCell<Vec<String>>>,
    completed: impl Fn(&MainWindow) + 'static,
) {
    let controller = Rc::new(Controller {
        db: Arc::clone(db),
        runtime: Arc::clone(runtime),
        user: Rc::clone(user),
        roles: Rc::clone(roles),
        admin: RefCell::default(),
        review: RefCell::default(),
        busy: Cell::new(false),
        completed: Box::new(completed),
    });
    let handler = |action: fn(&Controller, &MainWindow) -> Result<(), ()>| {
        let controller = Rc::clone(&controller);
        let weak = window.as_weak();
        move || {
            let Some(window) = weak.upgrade() else { return };
            if controller.busy.replace(true) {
                return;
            }
            let ui = window.global::<SupportUi>();
            ui.set_message("".into());
            if action(&controller, &window).is_err() && ui.get_open() {
                ui.set_message(tr(&window, "Unable to complete this action. Check the account, enrollment, password or file. Expired or used approvals are invalid. Save requests to a new file.", "செயலை முடிக்க முடியவில்லை. கணக்கு, பதிவு, கடவுச்சொல் அல்லது கோப்பைச் சரிபார்க்கவும். காலாவதியான அல்லது பயன்படுத்திய ஒப்புதல் செல்லாது. புதிய கோப்பில் சேமிக்கவும்.").into());
            }
            ui.set_password("".into());
            ui.set_confirmation("".into());
            controller.busy.set(false);
        }
    };
    let ui = window.global::<SupportUi>();
    ui.on_manage(handler(Controller::manage));
    ui.on_import_approval(handler(Controller::import));
    ui.on_enroll(handler(|c, w| c.submit(w, false)));
    ui.on_export_request(handler(|c, w| c.submit(w, true)));
    ui.on_reviewed(handler(Controller::confirm));
    ui.on_apply(handler(Controller::apply));
    let weak = window.as_weak();
    ui.on_cancel(move || {
        if let Some(window) = weak.upgrade() {
            controller.clear(&window);
        }
    });
}

fn tr<'a>(window: &MainWindow, en: &'a str, ta: &'a str) -> &'a str {
    if window.get_tamil() { ta } else { en }
}

// Release ordering selects the preferred enrollment key. Storage verifies every approval
// against its own pinned key, including older keys that remain trusted during rotation.
fn active_key() -> Option<&'static SupportKey> {
    trusted_support_keys().iter().find(|key| {
        !key.revoked
            && trusted_support_keys()
                .iter()
                .filter(|k| k.key_id == key.key_id)
                .count()
                == 1
    })
}

impl Controller {
    fn clear(&self, w: &MainWindow) {
        self.admin.take();
        self.review.borrow_mut().cancel();
        w.global::<SupportUi>().invoke_clear();
    }

    fn start(&self, w: &MainWindow) -> Option<&'static SupportKey> {
        self.clear(w);
        let ui = w.global::<SupportUi>();
        ui.set_open(true);
        let key = active_key()?;
        ui.set_available(true);
        Some(key)
    }

    fn actor(&self, w: &MainWindow) -> Result<String, ()> {
        if w.get_installation_exists()
            && w.get_authenticated()
            && w.get_can_administer()
            && permits_any(&self.roles.borrow(), Permission::Administer)
        {
            return self
                .user
                .borrow()
                .clone()
                .filter(|id| !id.is_empty())
                .ok_or(());
        }
        Err(())
    }

    fn signed_out(&self, w: &MainWindow) -> bool {
        w.get_installation_exists()
            && !w.get_authenticated()
            && self.user.borrow().is_none()
            && self.roles.borrow().is_empty()
    }

    fn manage(&self, w: &MainWindow) -> Result<(), ()> {
        let actor = self.actor(w)?;
        let Some(key) = self.start(w) else {
            return Ok(());
        };
        let installation = self
            .runtime
            .block_on(self.db.support_installation_id())
            .map_err(|_| ())?;
        let shop = self
            .runtime
            .block_on(self.db.installation())
            .map_err(|_| ())?
            .ok_or(())?;
        let fingerprint = key
            .public_key
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":");
        let ui = w.global::<SupportUi>();
        ui.set_details(
            format!(
                "{}: {} ({})\n{}: {installation}\n{}: {}\n{}: {fingerprint}",
                tr(w, "Shop", "கடை"),
                shop.pharmacy_name,
                shop.tenant_id,
                tr(w, "Installation", "நிறுவல்"),
                tr(w, "Key ID", "விசை அடையாளம்"),
                key.key_id,
                tr(
                    w,
                    "Fingerprint (full public key, hex)",
                    "விசை அடையாளக் குறி (முழுப் பொது விசை, hex)"
                )
            )
            .into(),
        );
        self.admin.replace(Some(actor));
        ui.set_admin(true);
        Ok(())
    }

    fn target(&self, ui: &SupportUi<'_>) -> Result<SupportTarget, ()> {
        let username = ui.get_username().to_string();
        if ui.get_creating() {
            let branch = ui.get_branch();
            let branches = self.runtime.block_on(self.db.branches()).map_err(|_| ())?;
            let mut matches = branches.into_iter().filter(|b| b.code == branch.as_str());
            let branch_id = matches.next().ok_or(())?.id;
            if matches.next().is_some() {
                return Err(());
            }
            Ok(SupportTarget::Create {
                username,
                display_name: ui.get_display_name().to_string(),
                branch_id,
                role_codes: ui
                    .get_roles()
                    .split(',')
                    .map(|s| s.trim().to_owned())
                    .collect(),
            })
        } else {
            let users = self.runtime.block_on(self.db.users()).map_err(|_| ())?;
            let mut matches = users
                .into_iter()
                .filter(|u| u.is_active && u.username == username);
            let user_id = matches.next().ok_or(())?.id;
            if matches.next().is_some() {
                return Err(());
            }
            Ok(SupportTarget::Reset { user_id })
        }
    }

    fn submit(&self, w: &MainWindow, export: bool) -> Result<(), ()> {
        let ui = w.global::<SupportUi>();
        let key = active_key().ok_or(())?;
        let actor = self.actor(w)?;
        if !ui.get_open() || !ui.get_admin() || self.admin.borrow().as_ref() != Some(&actor) {
            return Err(());
        }
        let password = ui.get_password();
        ui.set_password("".into());
        if password.is_empty() {
            return Err(());
        }
        if export {
            let target = self.target(&ui)?;
            let Some(path) = flow::choose(
                true,
                tr(
                    w,
                    "Save a new support request",
                    "புதிய உதவிக் கோரிக்கையைச் சேமி",
                ),
            )?
            else {
                return Ok(());
            };
            // The native dialog pumps messages; cancellation or a session change invalidates the action.
            if self.actor(w)? != actor
                || self.admin.borrow().as_ref() != Some(&actor)
                || !ui.get_open()
            {
                return Err(());
            }
            flow::export(&path, || {
                self.runtime
                    .block_on(
                        self.db
                            .create_support_request(&actor, &password, key.key_id, target),
                    )
                    .and_then(|request| request.canonical_bytes())
                    .map_err(|_| ())
            })?;
            ui.set_message(
                tr(
                    w,
                    "Request saved. Share it privately with DzyBills.",
                    "கோரிக்கை சேமிக்கப்பட்டது. DzyBills உடன் தனிப்பட்ட முறையில் பகிரவும்.",
                )
                .into(),
            );
        } else {
            self.runtime
                .block_on(self.db.enroll_support(&actor, &password, key.key_id))
                .map_err(|_| ())?;
            ui.set_message(
                tr(
                    w,
                    "Enrolled locally. Register these details with DzyBills.",
                    "உள்ளூரில் பதிவு செய்யப்பட்டது. விவரங்களை DzyBills உடன் பதிவு செய்யவும்.",
                )
                .into(),
            );
        }
        Ok(())
    }

    fn import(&self, w: &MainWindow) -> Result<(), ()> {
        if !self.signed_out(w) {
            return Err(());
        }
        if self.start(w).is_none() {
            return Ok(());
        }
        let Some(path) = flow::choose(
            false,
            tr(w, "Open signed approval", "கையொப்பமிட்ட ஒப்புதலைத் திற"),
        )?
        else {
            self.clear(w);
            return Ok(());
        };
        let ui = w.global::<SupportUi>();
        if !ui.get_open() || !self.signed_out(w) {
            return Err(());
        }
        let bytes = flow::import(&path, MAX_FILE_BYTES)?;
        let summary = self
            .runtime
            .block_on(self.db.inspect_support_approval(&bytes))
            .map_err(|_| ())?;
        let shop = self
            .runtime
            .block_on(self.db.installation())
            .map_err(|_| ())?
            .ok_or(())?;
        let payload = summary.payload();
        let request = &payload.request;
        if shop.tenant_id != request.tenant_id {
            return Err(());
        }
        let operation = match &request.operation {
            SupportOperation::Reset {
                username,
                user_id,
                credential_revision,
            } => format!(
                "{}: {username}\n{}: {user_id}\n{}: {credential_revision}",
                tr(w, "Reset password for", "கடவுச்சொல் மாற்றம்"),
                tr(w, "Account ID", "கணக்கு அடையாளம்"),
                tr(w, "Credential revision", "சான்று பதிப்பு")
            ),
            SupportOperation::Create {
                username,
                display_name,
                branch_id,
                role_codes,
            } => format!(
                "{}: {username}\n{}: {display_name}\n{}: {branch_id}\n{}: {}",
                tr(w, "Create user", "பயனரை உருவாக்கு"),
                tr(w, "Display name", "காட்சிப் பெயர்"),
                tr(w, "Branch ID", "கிளை அடையாளம்"),
                tr(w, "Roles", "பங்குகள்"),
                role_codes.join(", ")
            ),
        };
        let expiry = chrono::DateTime::from_timestamp(payload.expires_at, 0).ok_or(())?;
        ui.set_details(
            format!(
                "{}: {} ({})\n{}: {}\n{operation}\n{}: {expiry}\n{}: {}\n{}: {}",
                tr(w, "Shop", "கடை"),
                shop.pharmacy_name,
                request.tenant_id,
                tr(w, "Installation", "நிறுவல்"),
                request.installation_id,
                tr(w, "Expires", "காலாவதி"),
                tr(w, "Key ID", "விசை அடையாளம்"),
                request.key_id,
                tr(w, "Request ID", "கோரிக்கை அடையாளம்"),
                request.request_id
            )
            .into(),
        );
        self.review.replace(Review::Inspected(summary));
        Ok(())
    }

    fn confirm(&self, w: &MainWindow) -> Result<(), ()> {
        let ui = w.global::<SupportUi>();
        if !self.signed_out(w) || !ui.get_open() || !self.review.borrow_mut().confirm() {
            return Err(());
        }
        ui.set_confirmed(true);
        Ok(())
    }

    fn apply(&self, w: &MainWindow) -> Result<(), ()> {
        let ui = w.global::<SupportUi>();
        if !self.signed_out(w) || !ui.get_open() || !ui.get_confirmed() || active_key().is_none() {
            return Err(());
        }
        let password = ui.get_password();
        let Some(summary) = self
            .review
            .borrow_mut()
            .take_confirmed(&password, &ui.get_confirmation())
        else {
            ui.set_message(
                tr(
                    w,
                    "Enter the same password twice, at least 8 characters.",
                    "குறைந்தது 8 எழுத்துகள் கொண்ட ஒரே கடவுச்சொல்லை இருமுறை உள்ளிடவும்.",
                )
                .into(),
            );
            return Ok(());
        };
        ui.set_confirmed(false);
        ui.set_details("".into());
        self.runtime
            .block_on(self.db.apply_support_approval(&summary, &password))
            .map_err(|_| ())?;
        self.clear(w);
        (self.completed)(w);
        Ok(())
    }
}
