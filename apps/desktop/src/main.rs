use std::cell::RefCell;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::net::{Ipv4Addr, UdpSocket};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use dzybills_bridge::{BridgeConfig, BridgeHandle, MobileDevice, start_bridge};
use dzybills_domain::{
    BranchDraft, BusinessDate, CashReconciliation, CrossBranchReport, CustomerDraft, CustomerKind,
    DayBookEntry, DoctorDraft, DoctorPayoutDraft, DoctorPayoutMode, DoctorRecord, DrugSchedule,
    ExpenseCategory, ExpenseDraft, ExpenseMode, HeldBillDraft, HeldBillLineDraft, HeldBillTender,
    InvoiceDraft, ItcReversalDraft, ItcReversalReason, Label, LabelFormat, MEDICINE_CSV_HEADER,
    MedicineDraft, Money, OfferDraft, OfferKind, OfferRecord, OnboardingDraft, PackConfiguration,
    PaymentMode, Permission, PrescriptionSheet, PrintMedia, PrintOutput, PrintSettings,
    PromiseOrderDraft, PurchaseBillDraft, PurchaseOrderDraft, PurchaseOrderLineDraft,
    PurchaseOrderStatus, Receipt, ReceiptLine, RegisterEntry, ReportFilter, Role, SaleLineDraft,
    SignatureMethod, StockAuditDraft, StockAuditLineDraft, StockReceipt, StockTransferDraft,
    StockTransferLineDraft, StockTransferStatus, SupplierDraft, SupplierPaymentDraft,
    SupplierPaymentMode, SupplyDetails, SupplyType, SyncConflict, SyncConflictResolution,
    TenderDraft, TerminalDraft, UserDraft, generate_eway_bill, gst_period, gstr2_fingerprint,
    parse_gstr2, parse_medicine_csv, payment_reminder_text, permits_any, render_invoice_html,
    render_label_svg, render_label_tspl, render_label_zpl, render_prescription_sheet,
    render_receipt_escpos, render_receipt_with_options, whatsapp_share_url,
};
use dzybills_storage::{
    ActiveBranch, AuditEntry, AuditFilter, BranchRecord, CompletedInvoice, CustomerOutstanding,
    Database, EwayPortalConfig, GstReport, Gstr2ReconcileRow, Gstr2Reconciliation, Gstr9cInput,
    HeldBillRecord, InvoiceDetail, InvoiceDetailLine, IrpPortalConfig, ItcReversalRecord,
    LedgerDay, MedicineRecord, MobileBillUpload, MobileCartAddition, MrpHistoryRecord,
    PharmacistRecord, PortalRetryRecord, PrescriptionRecord, PurchaseOrderRecord, Quote,
    StockAuditRecord, StockTransferItem, StockTransferRecord, StorageError, SupplierRecord,
    UserRecord, audit_entries_csv, gst_report_csv, gstr2_csv, reports_csv, trading_report_csv,
};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use tokio::runtime::Runtime;

mod account_security;
mod backup;
mod backup_crypto;
mod forgot_password;
mod printer;
mod remote_ui;
mod support_recovery;
mod ui_support;

slint::include_modules!();

#[derive(Clone, PartialEq, Eq)]
struct TransferCartLine {
    medicine_id: String,
    name: String,
    units: i64,
}

#[derive(Clone, PartialEq, Eq)]
struct CartLine {
    medicine_id: String,
    units: i64,
    schedule: String,
    discount_bp: u16,
}

#[derive(Clone)]
struct PoLineState {
    medicine_id: String,
    name: String,
    units: i64,
    unit_cost: Money,
}

struct RegisterState {
    records: Vec<PrescriptionRecord>,
    from: BusinessDate,
    to: BusinessDate,
}

enum ImportOutcome {
    Template(PathBuf),
    Imported(usize),
}

fn main() -> Result<()> {
    let runtime =
        Arc::new(Runtime::new().context("failed to create the application async runtime")?);
    let database_path = database_path()?;
    if let Err(message) = backup::apply_staged_restore(&database_path, &runtime) {
        eprintln!("staged restore could not be applied: {message}");
    }
    let database = Arc::new(
        runtime
            .block_on(Database::connect(&database_path))
            .with_context(|| {
                format!(
                    "failed to open local database at {}",
                    database_path.display()
                )
            })?,
    );
    let window = MainWindow::new().context("failed to create the main window")?;
    let clock_timer = ui_support::install(&window, &database, &runtime);
    let medicines: Rc<RefCell<Vec<MedicineRecord>>> = Rc::new(RefCell::new(Vec::new()));
    let bill_lines: Rc<RefCell<Vec<CartLine>>> = Rc::new(RefCell::new(Vec::new()));
    let session_user: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let session_roles: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let users: Rc<RefCell<Vec<UserRecord>>> = Rc::new(RefCell::new(Vec::new()));
    let pharmacists: Rc<RefCell<Vec<PharmacistRecord>>> = Rc::new(RefCell::new(Vec::new()));
    let last_invoice: Rc<RefCell<Option<CompletedInvoice>>> = Rc::new(RefCell::new(None));
    install_home_metrics(&window, &database, &runtime, &session_user);
    install_print_settings(&window, &database, &runtime, &session_user);
    install_backup(&window, &database, &runtime, &database_path, &session_user);
    let portal_retry_timer = install_portal_retries(&window, &database, &runtime, &session_user);
    let loaded_invoice: Rc<RefCell<Option<InvoiceDetail>>> = Rc::new(RefCell::new(None));
    let register_state: Rc<RefCell<Option<RegisterState>>> = Rc::new(RefCell::new(None));
    let po_lines: Rc<RefCell<Vec<PoLineState>>> = Rc::new(RefCell::new(Vec::new()));
    let suppliers: Rc<RefCell<Vec<SupplierRecord>>> = Rc::new(RefCell::new(Vec::new()));
    let purchase_orders: Rc<RefCell<Vec<PurchaseOrderRecord>>> = Rc::new(RefCell::new(Vec::new()));
    let stock_audits: Rc<RefCell<Vec<StockAuditRecord>>> = Rc::new(RefCell::new(Vec::new()));
    let branches: Rc<RefCell<Vec<BranchRecord>>> = Rc::new(RefCell::new(Vec::new()));
    let customers: Rc<RefCell<Vec<CustomerOutstanding>>> = Rc::new(RefCell::new(Vec::new()));
    let offers: Rc<RefCell<Vec<OfferRecord>>> = Rc::new(RefCell::new(Vec::new()));
    let doctors: Rc<RefCell<Vec<DoctorRecord>>> = Rc::new(RefCell::new(Vec::new()));
    let billing_doctors: Rc<RefCell<Vec<DoctorRecord>>> = Rc::new(RefCell::new(Vec::new()));
    let stock_transfers: Rc<RefCell<Vec<StockTransferRecord>>> = Rc::new(RefCell::new(Vec::new()));
    let transfer_branches: Rc<RefCell<Vec<BranchRecord>>> = Rc::new(RefCell::new(Vec::new()));
    let transfer_cart: Rc<RefCell<Vec<TransferCartLine>>> = Rc::new(RefCell::new(Vec::new()));
    let transfer_items: Rc<RefCell<Vec<StockTransferItem>>> = Rc::new(RefCell::new(Vec::new()));
    let billing_customers: Rc<RefCell<Vec<CustomerOutstanding>>> =
        Rc::new(RefCell::new(Vec::new()));
    let sync_conflicts: Rc<RefCell<Vec<SyncConflict>>> = Rc::new(RefCell::new(Vec::new()));
    account_security::install(&window, &database, &runtime, &session_user);
    let remote_worker = remote_ui::install(&window, &database, &runtime, &session_user);
    let purchasing_worker = ui_support::install_purchasing(
        &window,
        &database,
        &runtime,
        &session_user,
        &medicines,
        &suppliers,
    );
    let mobile_worker = install_mobile(
        &window,
        &database,
        &runtime,
        &database_path,
        &session_user,
        &bill_lines,
        &medicines,
        &suppliers,
    )?;

    forgot_password::install(&window, &database, &runtime, &session_user, &session_roles);
    let support_user = Rc::clone(&session_user);
    let support_roles = Rc::clone(&session_roles);
    support_recovery::install(
        &window,
        &database,
        &runtime,
        &session_user,
        &session_roles,
        move |window| {
            forgot_password::clear_session(window, &support_user, &support_roles);
            window.set_approval_completed(true);
        },
    );

    if let Some(installation) = runtime
        .block_on(database.installation())
        .context("failed to load local pharmacy installation")?
    {
        window.set_installation_exists(true);
        window.set_pharmacy_display_name(installation.pharmacy_name.into());
        if let Err(message) = refresh_inventory(&window, &database, &runtime, &medicines) {
            window.set_error_message(message.into());
        }
        if let Err(message) = refresh_pharmacists(&window, &database, &runtime, &pharmacists) {
            window.set_error_message(message.into());
        }
        if let Err(message) = refresh_suppliers(&window, &database, &runtime, &suppliers) {
            window.set_error_message(message.into());
        }
        if let Err(message) =
            refresh_purchase_orders(&window, &database, &runtime, &purchase_orders)
        {
            window.set_error_message(message.into());
        }
        if let Err(message) = refresh_stock_audits(&window, &database, &runtime, &stock_audits) {
            window.set_error_message(message.into());
        }
        if let Err(message) = refresh_branches(&window, &database, &runtime, &branches) {
            window.set_error_message(message.into());
        }
        if let Err(message) = refresh_customers(&window, &database, &runtime, &customers) {
            window.set_error_message(message.into());
        }
    }

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_medicines = Rc::clone(&medicines);
    let callback_user = Rc::clone(&session_user);
    let callback_pharmacists = Rc::clone(&pharmacists);
    let callback_suppliers = Rc::clone(&suppliers);
    let callback_orders = Rc::clone(&purchase_orders);
    let callback_audits = Rc::clone(&stock_audits);
    let callback_branches = Rc::clone(&branches);
    let callback_roles = Rc::clone(&session_roles);
    let callback_users = Rc::clone(&users);
    window.on_submit_onboarding(
        move |pharmacy_name,
              proprietor_name,
              address,
              state,
              gstin,
              drug_license_number,
              pharmacist_name,
              pharmacist_registration_number,
              invoice_prefix,
              username,
              password| {
            let draft = OnboardingDraft {
                pharmacy_name: pharmacy_name.to_string(),
                proprietor_name: proprietor_name.to_string(),
                address: address.to_string(),
                state: state.to_string(),
                gstin: optional_text(&gstin),
                drug_license_number: optional_text(&drug_license_number),
                pharmacist_name: pharmacist_name.to_string(),
                pharmacist_registration_number: pharmacist_registration_number.to_string(),
                invoice_prefix: invoice_prefix.to_string(),
                username: username.to_string(),
                password: password.to_string(),
            };

            let result = callback_runtime.block_on(callback_database.onboard(&draft));
            let Some(window) = weak_window.upgrade() else {
                return;
            };

            match result {
                Ok(onboarding) => {
                    window.set_error_message("".into());
                    window.set_status_message(
                        "Pharmacy created. Your local workspace is ready.".into(),
                    );
                    window.set_pharmacy_display_name(onboarding.installation.pharmacy_name.into());
                    window.set_installation_exists(true);
                    window.set_authenticated(true);
                    window.set_account_name(username.clone());
                    *callback_user.borrow_mut() = Some(onboarding.primary_user_id);
                    *callback_roles.borrow_mut() = vec![Role::Owner.code().to_owned()];
                    if let Err(message) = refresh_inventory(
                        &window,
                        &callback_database,
                        &callback_runtime,
                        &callback_medicines,
                    ) {
                        window.set_error_message(message.into());
                    }
                    if let Err(message) = refresh_pharmacists(
                        &window,
                        &callback_database,
                        &callback_runtime,
                        &callback_pharmacists,
                    ) {
                        window.set_error_message(message.into());
                    }
                    if let Err(message) =
                        load_ledger_view(&window, &callback_database, &callback_runtime, "")
                    {
                        window.set_error_message(message.into());
                    }
                    if let Err(message) = refresh_suppliers(
                        &window,
                        &callback_database,
                        &callback_runtime,
                        &callback_suppliers,
                    ) {
                        window.set_error_message(message.into());
                    }
                    if let Err(message) = refresh_purchase_orders(
                        &window,
                        &callback_database,
                        &callback_runtime,
                        &callback_orders,
                    ) {
                        window.set_error_message(message.into());
                    }
                    if let Err(message) = refresh_stock_audits(
                        &window,
                        &callback_database,
                        &callback_runtime,
                        &callback_audits,
                    ) {
                        window.set_error_message(message.into());
                    }
                    if let Err(message) = refresh_branches(
                        &window,
                        &callback_database,
                        &callback_runtime,
                        &callback_branches,
                    ) {
                        window.set_error_message(message.into());
                    }
                    apply_permissions(&window, &callback_roles.borrow());
                    window.invoke_prepare_catalog();
                    window.invoke_reset_mobile();
                    if let Err(message) = refresh_users(
                        &window,
                        &callback_database,
                        &callback_runtime,
                        &callback_users,
                    ) {
                        window.set_error_message(message.into());
                    }
                    window.invoke_refresh_home();
                }
                Err(error) => {
                    window.set_error_message(onboarding_error_message(&error).into());
                    window.set_status_message("".into());
                }
            }
        },
    );

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_medicines = Rc::clone(&medicines);
    let callback_pharmacists = Rc::clone(&pharmacists);
    let callback_suppliers = Rc::clone(&suppliers);
    let callback_orders = Rc::clone(&purchase_orders);
    let callback_audits = Rc::clone(&stock_audits);
    let callback_branches = Rc::clone(&branches);
    let callback_users = Rc::clone(&users);
    let callback_user = Rc::clone(&session_user);
    let callback_roles = Rc::clone(&session_roles);
    window.on_login(move |username, password| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        window.global::<ForgotPasswordUi>().set_completed(false);
        window.set_approval_completed(false);
        let result =
            callback_runtime.block_on(callback_database.authenticate(&username, &password));

        match result {
            Ok(user) => {
                window.set_error_message("".into());
                window.set_status_message(format!("Welcome back, {}.", user.display_name).into());
                window.set_account_name(user.display_name.clone().into());
                window.set_authenticated(true);
                *callback_user.borrow_mut() = Some(user.user_id);
                *callback_roles.borrow_mut() = user.role_codes;
                if let Err(message) = refresh_inventory(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_medicines,
                ) {
                    window.set_error_message(message.into());
                }
                if let Err(message) = refresh_pharmacists(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_pharmacists,
                ) {
                    window.set_error_message(message.into());
                }
                if let Err(message) =
                    load_ledger_view(&window, &callback_database, &callback_runtime, "")
                {
                    window.set_error_message(message.into());
                }
                if let Err(message) = refresh_suppliers(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_suppliers,
                ) {
                    window.set_error_message(message.into());
                }
                if let Err(message) = refresh_purchase_orders(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_orders,
                ) {
                    window.set_error_message(message.into());
                }
                if let Err(message) = refresh_stock_audits(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_audits,
                ) {
                    window.set_error_message(message.into());
                }
                if let Err(message) = refresh_branches(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_branches,
                ) {
                    window.set_error_message(message.into());
                }
                apply_permissions(&window, &callback_roles.borrow());
                // Auto-sync at sign-in when a terminal is configured; the
                // worker reports "not configured" quietly otherwise.
                window.invoke_remote_sync(4, "".into(), "".into(), "".into());
                window.invoke_prepare_catalog();
                window.invoke_reset_mobile();
                if let Err(message) = refresh_users(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_users,
                ) {
                    window.set_error_message(message.into());
                }
                window.invoke_refresh_home();
            }
            Err(error) => {
                window.set_error_message(login_error_message(&error).into());
                window.set_status_message("".into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_medicines = Rc::clone(&medicines);
    window.on_add_medicine(
        move |name,
              generic_name,
              manufacturer,
              strength,
              dosage_form,
              schedule_index,
              hsn_code,
              gst,
              barcode,
              units_per_strip,
              strips_per_box,
              reorder_level,
              rack,
              bin,
              ptr| {
            let attempt = (|| -> Result<MedicineDraft, String> {
                Ok(MedicineDraft {
                    name: name.to_string(),
                    generic_name: optional_text(&generic_name),
                    manufacturer: optional_text(&manufacturer),
                    strength: optional_text(&strength),
                    dosage_form: dosage_form.to_string(),
                    schedule: schedule_from_index(schedule_index),
                    hsn_code: hsn_code.to_string(),
                    gst_rate_percent: parse_gst_percent(&gst)?,
                    pack: PackConfiguration {
                        units_per_strip: parse_count(&units_per_strip, "Units per strip")?,
                        strips_per_box: parse_count(&strips_per_box, "Strips per box")?,
                    },
                    reorder_level_units: parse_count(&reorder_level, "Reorder level")?,
                    barcode: optional_text(&barcode),
                })
            })();
            let Some(window) = weak_window.upgrade() else {
                return;
            };
            let draft = match attempt {
                Ok(draft) => draft,
                Err(message) => {
                    window.set_status_message("".into());
                    window.set_error_message(message.into());
                    return;
                }
            };

            let ptr = if ptr.trim().is_empty() {
                None
            } else {
                match Money::parse_rupees(ptr.trim()) {
                    Ok(value) => Some(value),
                    Err(_) => {
                        window.set_error_message("PTR must be a rupee amount.".into());
                        return;
                    }
                }
            };
            match callback_runtime.block_on(callback_database.create_medicine_with_terms(
                &draft,
                optional_text(&rack).as_deref(),
                optional_text(&bin).as_deref(),
                ptr,
            )) {
                Ok(_) => {
                    window.set_error_message("".into());
                    window.set_status_message(
                        format!("{} added to the medicine master.", draft.name.trim()).into(),
                    );
                    window.set_show_add_form(false);
                    if let Err(message) = refresh_inventory(
                        &window,
                        &callback_database,
                        &callback_runtime,
                        &callback_medicines,
                    ) {
                        window.set_error_message(message.into());
                    }
                }
                Err(error) => {
                    window.set_status_message("".into());
                    window.set_error_message(inventory_error_message(&error).into());
                }
            }
        },
    );

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_medicines = Rc::clone(&medicines);
    window.on_receive_stock(
        move |medicine_index, batch_number, expiry, units, cost, mrp| {
            let attempt = (|| -> Result<StockReceipt, String> {
                Ok(StockReceipt {
                    batch_number: batch_number.to_string(),
                    expiry: ui_support::parse_expiry_input(&expiry)?,
                    units: parse_count(&units, "Units received")?,
                    cost_per_unit: Money::parse_rupees(&cost).map_err(|error| error.to_string())?,
                    mrp_per_unit: Money::parse_rupees(&mrp).map_err(|error| error.to_string())?,
                })
            })();
            let Some(window) = weak_window.upgrade() else {
                return;
            };
            let receipt = match attempt {
                Ok(receipt) => receipt,
                Err(message) => {
                    window.set_status_message("".into());
                    window.set_error_message(message.into());
                    return;
                }
            };
            let medicine = usize::try_from(medicine_index)
                .ok()
                .and_then(|index| callback_medicines.borrow().get(index).cloned());
            let Some(medicine) = medicine else {
                window.set_status_message("".into());
                window.set_error_message("Choose a medicine before receiving stock.".into());
                return;
            };

            match callback_runtime.block_on(callback_database.receive_stock(
                &medicine.id,
                &receipt,
                None,
            )) {
                Ok(received) => {
                    window.set_error_message("".into());
                    window.set_status_message(
                        format!(
                            "Received {} units of {} (batch {}). Now {} units on hand.",
                            receipt.units,
                            medicine.name,
                            received.batch_number,
                            received.units_on_hand
                        )
                        .into(),
                    );
                    if let Err(message) = refresh_inventory(
                        &window,
                        &callback_database,
                        &callback_runtime,
                        &callback_medicines,
                    ) {
                        window.set_error_message(message.into());
                    }
                }
                Err(error) => {
                    window.set_status_message("".into());
                    window.set_error_message(inventory_error_message(&error).into());
                }
            }
        },
    );

    window.on_matches_filter(|text, query| {
        text.to_lowercase().contains(&query.trim().to_lowercase())
    });
    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_medicines = Rc::clone(&medicines);
    window.on_refresh_inventory(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_authenticated() || !window.get_can_inventory() {
            return;
        }
        if let Err(message) = refresh_inventory(
            &window,
            &callback_database,
            &callback_runtime,
            &callback_medicines,
        ) {
            window.set_error_message(message.into());
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_medicines = Rc::clone(&medicines);
    let callback_user = Rc::clone(&session_user);
    window.on_save_location(move |rack, bin, ptr| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_inventory_detail_loaded() {
            window.set_error_message("Select a medicine before saving its location.".into());
            return;
        }
        let Some(medicine) = usize::try_from(window.get_inventory_medicine_index())
            .ok()
            .and_then(|index| callback_medicines.borrow().get(index).cloned())
        else {
            window.set_error_message("Select a medicine before saving its location.".into());
            return;
        };
        let actor = callback_user.borrow().clone();
        let rack = optional_text(&rack);
        let bin = optional_text(&bin);
        let ptr = if ptr.trim().is_empty() {
            None
        } else {
            match Money::parse_rupees(ptr.trim()) {
                Ok(value) => Some(value),
                Err(_) => {
                    window.set_error_message("PTR must be a rupee amount.".into());
                    return;
                }
            }
        };
        match callback_runtime.block_on(callback_database.update_medicine_terms(
            &medicine.id,
            rack.as_deref(),
            bin.as_deref(),
            ptr,
            actor.as_deref(),
        )) {
            Ok(()) => {
                window.set_error_message("".into());
                window.set_status_message(format!("Location saved for {}.", medicine.name).into());
                if let Err(message) = refresh_inventory(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_medicines,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => window.set_error_message(inventory_error_message(&error).into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_medicines = Rc::clone(&medicines);
    window.on_load_medicine_detail(move |index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(medicine) = usize::try_from(index)
            .ok()
            .and_then(|index| callback_medicines.borrow().get(index).cloned())
        else {
            clear_medicine_detail(&window);
            return;
        };
        apply_medicine_detail(&window, &callback_database, &callback_runtime, &medicine);
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_medicines = Rc::clone(&medicines);
    window.on_load_medicine_detail_by_name(move |name| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let medicine = callback_medicines
            .borrow()
            .iter()
            .find(|medicine| medicine_choice(medicine) == name.as_str())
            .cloned();
        match medicine {
            Some(medicine) => {
                apply_medicine_detail(&window, &callback_database, &callback_runtime, &medicine)
            }
            None => clear_medicine_detail(&window),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_transfers = Rc::clone(&stock_transfers);
    let callback_transfer_branches = Rc::clone(&transfer_branches);
    window.on_load_transfers(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_authenticated() || !window.get_can_inventory() {
            return;
        }
        if let Err(message) = refresh_stock_transfers(
            &window,
            &callback_database,
            &callback_runtime,
            &callback_transfers,
            &callback_transfer_branches,
        ) {
            window.set_error_message(message.into());
        } else {
            window.set_error_message("".into());
            window.set_transfer_selection(-1);
            window.set_transfer_items(ModelRc::new(VecModel::from(
                Vec::<StockTransferItemView>::new(),
            )));
            window.set_transfer_items_label("Select a transfer.".into());
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_transfers = Rc::clone(&stock_transfers);
    let callback_transfer_items = Rc::clone(&transfer_items);
    window.on_select_transfer(move |index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(record) = usize::try_from(index)
            .ok()
            .and_then(|index| callback_transfers.borrow().get(index).cloned())
        else {
            window.set_transfer_selection(-1);
            return;
        };
        window.set_transfer_selection(i32::try_from(index).unwrap_or(-1));
        let status = StockTransferStatus::from_code(&record.status_code)
            .map_or(record.status_code.as_str(), |status| status.label());
        window.set_transfer_items_label(
            format!(
                "{} · {} → {} · {} · cost {} · GST {} · {}",
                record.transfer_number,
                record.from_branch_name,
                record.to_branch_name,
                status,
                Money::from_paise(record.cost_value_paise),
                Money::from_paise(record.gst_value_paise),
                if record.eway_required {
                    "e-way required"
                } else {
                    "below e-way threshold"
                }
            )
            .into(),
        );
        match callback_runtime.block_on(callback_database.stock_transfer_items(&record.id)) {
            Ok(items) => {
                let views = items
                    .iter()
                    .map(|item| StockTransferItemView {
                        medicine: item.medicine_name.clone().into(),
                        batch: item.batch_number.clone().into(),
                        expiry: item.expiry.clone().into(),
                        units: format!("{}/{}", item.received_units, item.units).into(),
                    })
                    .collect::<Vec<_>>();
                *callback_transfer_items.borrow_mut() = items;
                window.set_transfer_items(ModelRc::new(VecModel::from(views)));
                window.set_transfer_receive_quantities("".into());
                window.set_error_message("".into());
            }
            Err(error) => window.set_error_message(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_medicines = Rc::clone(&medicines);
    let callback_transfer_cart = Rc::clone(&transfer_cart);
    window.on_add_transfer_line(move |index, units| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(medicine) = usize::try_from(index)
            .ok()
            .and_then(|index| callback_medicines.borrow().get(index).cloned())
        else {
            window.set_transfer_notice("Choose a medicine.".into());
            window.set_transfer_error("1".into());
            return;
        };
        let units = match parse_count(&units, "Transfer units") {
            Ok(units) if units > 0 => units,
            Ok(_) => {
                window.set_transfer_notice("Transfer units must be greater than zero.".into());
                window.set_transfer_error("1".into());
                return;
            }
            Err(message) => {
                window.set_transfer_notice(message.into());
                window.set_transfer_error("1".into());
                return;
            }
        };
        {
            let mut cart = callback_transfer_cart.borrow_mut();
            if let Some(line) = cart.iter_mut().find(|line| line.medicine_id == medicine.id) {
                line.units = match line.units.checked_add(units) {
                    Some(total) => total,
                    None => {
                        window.set_transfer_notice("Transfer units overflowed.".into());
                        window.set_transfer_error("1".into());
                        return;
                    }
                };
            } else {
                cart.push(TransferCartLine {
                    medicine_id: medicine.id,
                    name: medicine.name,
                    units,
                });
            }
        }
        apply_transfer_cart(&window, &callback_transfer_cart.borrow());
        window.set_transfer_units("".into());
        window.set_transfer_notice("".into());
        window.set_transfer_error("".into());
    });

    let weak_window = window.as_weak();
    let callback_transfer_cart = Rc::clone(&transfer_cart);
    window.on_remove_transfer_line(move |index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if let Ok(index) = usize::try_from(index) {
            let mut cart = callback_transfer_cart.borrow_mut();
            if index < cart.len() {
                cart.remove(index);
            }
        }
        apply_transfer_cart(&window, &callback_transfer_cart.borrow());
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    let callback_transfers = Rc::clone(&stock_transfers);
    let callback_transfer_branches = Rc::clone(&transfer_branches);
    let callback_transfer_cart = Rc::clone(&transfer_cart);
    let callback_medicines = Rc::clone(&medicines);
    window.on_send_transfer(move |destination, notes| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(branch) = usize::try_from(destination)
            .ok()
            .and_then(|index| callback_transfer_branches.borrow().get(index).cloned())
        else {
            window.set_transfer_notice("Choose a destination branch.".into());
            window.set_transfer_error("1".into());
            return;
        };
        let cart = callback_transfer_cart.borrow().clone();
        if cart.is_empty() {
            window.set_transfer_notice("Add at least one medicine.".into());
            window.set_transfer_error("1".into());
            return;
        }
        let draft = StockTransferDraft {
            to_branch_id: branch.id,
            notes: optional_text(&notes),
            lines: cart
                .iter()
                .map(|line| StockTransferLineDraft {
                    medicine_id: line.medicine_id.clone(),
                    units: line.units,
                })
                .collect(),
        };
        let actor = callback_user.borrow().clone();
        match callback_runtime
            .block_on(callback_database.send_stock_transfer(&draft, actor.as_deref()))
        {
            Ok(_) => {
                callback_transfer_cart.borrow_mut().clear();
                apply_transfer_cart(&window, &callback_transfer_cart.borrow());
                window.set_transfer_notes("".into());
                window.set_transfer_notice("Transfer sent and stock deducted.".into());
                window.set_transfer_error("".into());
                if let Err(message) = refresh_inventory(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_medicines,
                ) {
                    window.set_error_message(message.into());
                }
                if let Err(message) = refresh_stock_transfers(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_transfers,
                    &callback_transfer_branches,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => {
                window.set_transfer_notice(error.to_string().into());
                window.set_transfer_error("1".into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    let callback_transfers = Rc::clone(&stock_transfers);
    let callback_transfer_items = Rc::clone(&transfer_items);
    let callback_transfer_branches = Rc::clone(&transfer_branches);
    let callback_medicines = Rc::clone(&medicines);
    window.on_receive_transfer_partial(move |text| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(record) = usize::try_from(window.get_transfer_selection())
            .ok()
            .and_then(|index| callback_transfers.borrow().get(index).cloned())
        else {
            window.set_transfer_notice("Select an incoming transfer first.".into());
            window.set_transfer_error("1".into());
            return;
        };
        let items = callback_transfer_items.borrow().clone();
        if items.is_empty() {
            window.set_transfer_notice("Select the transfer again before receiving.".into());
            window.set_transfer_error("1".into());
            return;
        }
        let quantities = if text.trim().is_empty() {
            Vec::new()
        } else {
            let values = text
                .split(',')
                .map(|value| value.trim().parse::<i64>())
                .collect::<Result<Vec<_>, _>>();
            match values {
                Ok(values) if values.len() == items.len() => items
                    .iter()
                    .zip(values)
                    .filter(|(_, units)| *units > 0)
                    .map(|(item, units)| (item.id.clone(), units))
                    .collect(),
                _ => {
                    window.set_transfer_notice(
                        "Enter one whole received quantity per line, separated by commas.".into(),
                    );
                    window.set_transfer_error("1".into());
                    return;
                }
            }
        };
        if quantities.is_empty() {
            window.set_transfer_notice("Enter at least one received quantity.".into());
            window.set_transfer_error("1".into());
            return;
        }
        let actor = callback_user.borrow().clone();
        match callback_runtime.block_on(callback_database.receive_stock_transfer_quantities(
            &record.id,
            &quantities,
            actor.as_deref(),
        )) {
            Ok(()) => {
                window.set_transfer_notice(
                    format!(
                        "{} partially received into this branch.",
                        record.transfer_number
                    )
                    .into(),
                );
                window.set_transfer_error("".into());
                if let Err(message) = refresh_inventory(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_medicines,
                ) {
                    window.set_error_message(message.into());
                }
                if let Err(message) = refresh_stock_transfers(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_transfers,
                    &callback_transfer_branches,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => {
                window.set_transfer_notice(error.to_string().into());
                window.set_transfer_error("1".into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    let callback_transfers = Rc::clone(&stock_transfers);
    let callback_transfer_branches = Rc::clone(&transfer_branches);
    let callback_medicines = Rc::clone(&medicines);
    window.on_receive_transfer(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(record) = usize::try_from(window.get_transfer_selection())
            .ok()
            .and_then(|index| callback_transfers.borrow().get(index).cloned())
        else {
            window.set_transfer_notice("Select an incoming transfer first.".into());
            window.set_transfer_error("1".into());
            return;
        };
        let actor = callback_user.borrow().clone();
        match callback_runtime
            .block_on(callback_database.receive_stock_transfer(&record.id, actor.as_deref()))
        {
            Ok(()) => {
                window.set_transfer_notice(
                    format!("{} received into this branch.", record.transfer_number).into(),
                );
                window.set_transfer_error("".into());
                if let Err(message) = refresh_inventory(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_medicines,
                ) {
                    window.set_error_message(message.into());
                }
                if let Err(message) = refresh_stock_transfers(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_transfers,
                    &callback_transfer_branches,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => {
                window.set_transfer_notice(error.to_string().into());
                window.set_transfer_error("1".into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    let callback_transfers = Rc::clone(&stock_transfers);
    let callback_transfer_branches = Rc::clone(&transfer_branches);
    let callback_medicines = Rc::clone(&medicines);
    window.on_cancel_transfer(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(record) = usize::try_from(window.get_transfer_selection())
            .ok()
            .and_then(|index| callback_transfers.borrow().get(index).cloned())
        else {
            window.set_transfer_notice("Select an outgoing transfer first.".into());
            window.set_transfer_error("1".into());
            return;
        };
        let actor = callback_user.borrow().clone();
        match callback_runtime
            .block_on(callback_database.cancel_stock_transfer(&record.id, actor.as_deref()))
        {
            Ok(()) => {
                window.set_transfer_notice(
                    format!(
                        "{} cancelled; source lots restored.",
                        record.transfer_number
                    )
                    .into(),
                );
                window.set_transfer_error("".into());
                if let Err(message) = refresh_inventory(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_medicines,
                ) {
                    window.set_error_message(message.into());
                }
                if let Err(message) = refresh_stock_transfers(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_transfers,
                    &callback_transfer_branches,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => {
                window.set_transfer_notice(error.to_string().into());
                window.set_transfer_error("1".into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_export_transit_valuation(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        match callback_runtime.block_on(
            callback_database.in_transit_transfer_valuation(callback_user.borrow().as_deref()),
        ) {
            Ok(rows) => {
                let mut csv = String::from("Transfer,From,To,Sent,Units,Cost,GST,MRP\n");
                for row in rows {
                    let amount = |paise: i64| format!("{}.{:02}", paise / 100, paise % 100);
                    csv.push_str(&format!(
                        "{},{},{},{},{},{},{},{}\n",
                        row.transfer_number,
                        row.from_branch_name.replace(',', " "),
                        row.to_branch_name.replace(',', " "),
                        row.created_at,
                        row.units,
                        amount(row.cost_value_paise),
                        amount(row.gst_value_paise),
                        amount(row.mrp_value_paise)
                    ));
                }
                match write_file("exports", "in-transit-valuation.csv", &csv)
                    .and_then(|path| open_path(&path).map(|()| path))
                {
                    Ok(path) => {
                        window.set_transfer_notice(
                            format!("In-transit valuation saved to {}.", path.display()).into(),
                        );
                        window.set_transfer_error("".into());
                    }
                    Err(message) => {
                        window.set_transfer_notice(message.into());
                        window.set_transfer_error("1".into());
                    }
                }
            }
            Err(error) => {
                window.set_transfer_notice(error.to_string().into());
                window.set_transfer_error("1".into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_transfers = Rc::clone(&stock_transfers);
    window.on_export_transfer_document(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(record) = usize::try_from(window.get_transfer_selection())
            .ok()
            .and_then(|index| callback_transfers.borrow().get(index).cloned())
        else {
            window.set_transfer_notice("Select a transfer first.".into());
            window.set_transfer_error("1".into());
            return;
        };
        match callback_runtime.block_on(callback_database.stock_transfer_document(&record.id)) {
            Ok(json) => {
                let name = format!("transfer-{}.json", safe_file_name(&record.transfer_number));
                match write_file("exports", &name, &json) {
                    Ok(path) => {
                        window.set_transfer_notice(
                            format!("Transfer document saved to {}.", path.display()).into(),
                        );
                        window.set_transfer_error("".into());
                    }
                    Err(message) => {
                        window.set_transfer_notice(message.into());
                        window.set_transfer_error("1".into());
                    }
                }
            }
            Err(error) => {
                window.set_transfer_notice(error.to_string().into());
                window.set_transfer_error("1".into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    window.on_find_barcode(move |barcode| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if barcode.trim().is_empty() {
            window.set_status_message("".into());
            window.set_error_message("Scan or type a barcode first.".into());
            return;
        }

        match callback_runtime.block_on(callback_database.medicine_by_barcode(&barcode)) {
            Ok(Some(medicine)) => {
                window.set_error_message("".into());
                window.set_status_message(
                    format!(
                        "{}: {} units on hand, nearest expiry {}.",
                        medicine.name,
                        medicine.units_on_hand,
                        ui_support::expiry_label(
                            medicine.nearest_expiry.as_deref().unwrap_or("none")
                        )
                    )
                    .into(),
                );
            }
            Ok(None) => {
                window.set_status_message("".into());
                window.set_error_message("No medicine matches that barcode.".into());
            }
            Err(error) => {
                window.set_status_message("".into());
                window.set_error_message(inventory_error_message(&error).into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_search_bill_medicines(move |query| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_authenticated() || !window.get_can_bill() {
            return;
        }
        let actor = callback_user.borrow().clone();
        match callback_runtime.block_on(callback_database.search_medicines(
            &query,
            6,
            actor.as_deref(),
        )) {
            Ok(results) => show_bill_suggestions(&window, &query, &results),
            Err(error) => {
                window.set_bill_suggestions(ModelRc::new(VecModel::from(
                    Vec::<BillSuggestion>::new(),
                )));
                window.set_bill_search_message(inventory_error_message(&error).into());
                window.set_bill_search_open(true);
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_bill = Rc::clone(&bill_lines);
    let callback_billing_customers = Rc::clone(&billing_customers);
    window.on_add_bill_medicine(move |medicine_id, units, qty_mode| {
        let Some(window) = weak_window.upgrade() else {
            return false;
        };
        if !window.get_authenticated() || !window.get_can_bill() {
            window.set_error_message("Billing permission is required.".into());
            return false;
        }
        let units = match parse_count(&units, "Units") {
            Ok(units) => units,
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
                return false;
            }
        };

        let current = callback_bill.borrow().clone();
        let customer_id = usize::try_from(window.get_billing_customer_index())
            .ok()
            .and_then(|index| {
                callback_billing_customers
                    .borrow()
                    .get(index)
                    .map(|customer| customer.customer_id.clone())
            });
        match callback_runtime.block_on(prepare_bill_addition_by_id(
            &callback_database,
            &current,
            &medicine_id,
            units,
            customer_id.as_deref(),
            qty_mode,
        )) {
            Ok((candidate, quote, name)) => {
                window.set_bill_selected_line(
                    candidate
                        .iter()
                        .position(|line| line.medicine_id == medicine_id.as_str())
                        .and_then(|index| i32::try_from(index).ok())
                        .unwrap_or(-1),
                );
                *callback_bill.borrow_mut() = candidate;
                apply_bill(&window, &callback_bill.borrow(), &quote);
                window.set_bill_held(false);
                window.set_error_message("".into());
                window.set_status_message(format!("{name} added to the bill.").into());
                true
            }
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
                false
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_add_bill_line(move |query, units, qty_mode| {
        let Some(window) = weak_window.upgrade() else {
            return false;
        };
        if !window.get_authenticated() || !window.get_can_bill() {
            return false;
        }
        if query.trim().is_empty() {
            window.set_error_message("Type a medicine name or scan a barcode first.".into());
            return false;
        }
        let actor = callback_user.borrow().clone();
        match callback_runtime.block_on(callback_database.search_medicines(
            &query,
            6,
            actor.as_deref(),
        )) {
            Ok(results) => {
                let selected_id = (window.get_bill_search_open()
                    && window.get_bill_results_query().as_str() == query.trim())
                .then(|| usize::try_from(window.get_bill_search_index()).ok())
                .flatten()
                .and_then(|index| window.get_bill_suggestions().row_data(index))
                .map(|suggestion| suggestion.id);
                let selected = selected_id.and_then(|id| {
                    results
                        .iter()
                        .position(|medicine| medicine.id == id.as_str())
                });
                let choice = ui_support::billing_search_choice(&query, &results, selected);
                if let Some(index) = choice {
                    window.invoke_add_bill_medicine(
                        results[index].id.clone().into(),
                        units,
                        qty_mode,
                    )
                } else {
                    window.set_error_message("".into());
                    window.set_status_message("".into());
                    show_bill_suggestions(&window, &query, &results);
                    false
                }
            }
            Err(error) => {
                window.set_error_message(inventory_error_message(&error).into());
                false
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_bill = Rc::clone(&bill_lines);
    window.on_select_bill_line(move |index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if let Some(line) = usize::try_from(index)
            .ok()
            .and_then(|index| callback_bill.borrow().get(index).cloned())
        {
            window.set_bill_selected_line(index);
            window.set_bill_discount_input(
                ui_support::billing_discount_label(line.discount_bp).into(),
            );
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_bill = Rc::clone(&bill_lines);
    let callback_billing_customers = Rc::clone(&billing_customers);
    window.on_apply_bill_discount(move |index, percent| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_authenticated() || !window.get_can_bill() {
            return;
        }
        let result = (|| {
            let discount_bp = ui_support::billing_discount_bp(&percent)?;
            let mut candidate = callback_bill.borrow().clone();
            let line = usize::try_from(index)
                .ok()
                .and_then(|index| candidate.get_mut(index))
                .ok_or_else(|| "Select a bill line before editing its discount.".to_owned())?;
            line.discount_bp = discount_bp;
            let customer_id = usize::try_from(window.get_billing_customer_index())
                .ok()
                .and_then(|index| {
                    callback_billing_customers
                        .borrow()
                        .get(index)
                        .map(|customer| customer.customer_id.clone())
                });
            let quote = callback_runtime
                .block_on(
                    callback_database
                        .quote_invoice(&cart_draft(&candidate, customer_id.as_deref())),
                )
                .map_err(|error| invoice_error_message(&error).to_owned())?;
            Ok::<_, String>((candidate, quote))
        })();
        match result {
            Ok((candidate, quote)) => {
                *callback_bill.borrow_mut() = candidate;
                apply_bill(&window, &callback_bill.borrow(), &quote);
                window.set_error_message("".into());
                window.set_status_message("Line discount applied; totals updated.".into());
            }
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_bill = Rc::clone(&bill_lines);
    window.on_clear_bill(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        callback_bill.borrow_mut().clear();
        clear_bill_display(&window);
        window.set_error_message("".into());
        window.set_status_message("Bill cleared.".into());
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_medicines = Rc::clone(&medicines);
    let callback_bill = Rc::clone(&bill_lines);
    let callback_user = Rc::clone(&session_user);
    let callback_last_invoice = Rc::clone(&last_invoice);
    let callback_billing_customers = Rc::clone(&billing_customers);
    let callback_billing_doctors = Rc::clone(&billing_doctors);
    let callback_customers = Rc::clone(&customers);
    window.on_complete_bill(
        move |customer_name,
              customer_phone,
              patient_address,
              doctor_name,
              prescriber_registration,
              prescription_number,
              payment_index,
              loyalty_redeem| {
            let Some(window) = weak_window.upgrade() else {
                return;
            };
            let cart = callback_bill.borrow().clone();
            if cart.is_empty() {
                window.set_status_message("".into());
                window.set_error_message("Add at least one medicine to the bill.".into());
                return;
            }

            let payment_mode = payment_mode_from_index(payment_index);
            let customer_id = usize::try_from(window.get_billing_customer_index())
                .ok()
                .and_then(|index| {
                    callback_billing_customers
                        .borrow()
                        .get(index)
                        .map(|customer| customer.customer_id.clone())
                });
            // A credit sale must name the account it lands on; otherwise the
            // bill would post with no balance and silently lose the udhaar.
            if payment_mode == PaymentMode::Credit && customer_id.is_none() {
                window.set_status_message("".into());
                window.set_error_message(
                    "Search and select a credit customer before saving this bill.".into(),
                );
                return;
            }
            let loyalty_points = if loyalty_redeem.trim().is_empty() {
                0
            } else {
                match loyalty_redeem.trim().parse::<i64>() {
                    Ok(points) if points >= 0 => points,
                    _ => {
                        window.set_status_message("".into());
                        window.set_error_message("Loyalty points must be a whole number.".into());
                        return;
                    }
                }
            };
            if loyalty_points > 0 && customer_id.is_none() {
                window.set_status_message("".into());
                window
                    .set_error_message("Select a customer before redeeming loyalty points.".into());
                return;
            }
            let balance = window
                .get_loyalty_balance()
                .trim()
                .parse::<i64>()
                .unwrap_or(0)
                .max(0);
            let loyalty_points = loyalty_points
                .min(balance)
                .min(i64::from(window.get_bill_subtotal_paise().max(0)) / 100);
            let doctor_id = usize::try_from(window.get_billing_doctor_index())
                .ok()
                .filter(|index| *index > 0)
                .and_then(|index| {
                    callback_billing_doctors
                        .borrow()
                        .get(index - 1)
                        .map(|doctor| doctor.id.clone())
                });
            let supply = supply_details_from_window(&window);
            let split_tenders = match tender_fields(&window) {
                Ok(tenders) => tenders,
                Err(message) => {
                    window.set_status_message("".into());
                    window.set_error_message(message.into());
                    return;
                }
            };
            if split_tenders
                .iter()
                .any(|tender| tender.mode == PaymentMode::Credit)
                && customer_id.is_none()
            {
                window.set_status_message("".into());
                window.set_error_message(
                    "Select a credit customer before taking a credit payment.".into(),
                );
                return;
            }
            let mut draft = InvoiceDraft {
                tenders: split_tenders.clone(),
                customer_id,
                customer_name: optional_text(&customer_name),
                customer_phone: optional_text(&customer_phone),
                patient_address: optional_text(&patient_address),
                doctor_name: optional_text(&doctor_name),
                prescriber_registration_number: optional_text(&prescriber_registration),
                prescription_number: optional_text(&prescription_number),
                payment_mode,
                lines: cart
                    .iter()
                    .map(|line| SaleLineDraft {
                        medicine_id: line.medicine_id.clone(),
                        units: line.units,
                        discount_bp: line.discount_bp,
                    })
                    .collect(),
            };
            if let Some(first) = split_tenders.first() {
                draft.payment_mode = first.mode;
            }
            let actor = callback_user.borrow().clone();

            let result = if let Some(doctor_id) = doctor_id.as_deref() {
                callback_runtime.block_on(callback_database.create_invoice_with_doctor_and_supply(
                    &draft,
                    doctor_id,
                    loyalty_points,
                    &supply,
                    actor.as_deref(),
                ))
            } else {
                callback_runtime.block_on(callback_database.create_invoice_with_loyalty_and_supply(
                    &draft,
                    loyalty_points,
                    &supply,
                    actor.as_deref(),
                ))
            };
            match result {
                Ok(completed) => {
                    window.set_error_message("".into());
                    window.set_has_last_bill(true);
                    *callback_last_invoice.borrow_mut() = Some(completed.clone());
                    window.set_status_message(
                        format!(
                            "Invoice {} · {} · {} line{}.",
                            completed.invoice.invoice_number,
                            money_text(completed.invoice.total),
                            completed.invoice.line_count,
                            if completed.invoice.line_count == 1 {
                                ""
                            } else {
                                "s"
                            }
                        )
                        .into(),
                    );
                    callback_bill.borrow_mut().clear();
                    clear_bill_display(&window);
                    window.set_billing_customer_query("".into());
                    window.set_billing_customer_index(-1);
                    window.set_billing_doctor_index(0);
                    window.set_billing_customer_choices(ModelRc::new(VecModel::from(Vec::<
                        slint::SharedString,
                    >::new(
                    ))));
                    if payment_mode == PaymentMode::Credit || draft.customer_id.is_some() {
                        // The account balance or loyalty points just changed;
                        // keep the Masters list truthful immediately.
                        if let Err(message) = refresh_customers(
                            &window,
                            &callback_database,
                            &callback_runtime,
                            &callback_customers,
                        ) {
                            window.set_error_message(message.into());
                        }
                    }
                    if let Err(message) = refresh_inventory(
                        &window,
                        &callback_database,
                        &callback_runtime,
                        &callback_medicines,
                    ) {
                        window.set_error_message(message.into());
                    }
                    if window.get_can_reports() {
                        if let Some(actor) = actor.as_deref() {
                            match print_receipt(
                                &callback_database,
                                &callback_runtime,
                                &completed,
                                actor,
                                ReceiptTrigger::AfterSave,
                            ) {
                                Ok(Some(output)) => window.set_status_message(
                                    format!(
                                        "{} {}",
                                        window.get_status_message(),
                                        output.message(true)
                                    )
                                    .into(),
                                ),
                                Ok(None) => {}
                                Err(message) => window.set_error_message(
                                    format!("Bill saved. Receipt output failed: {message}").into(),
                                ),
                            }
                        }
                    }
                }
                Err(error) => {
                    window.set_status_message("".into());
                    window.set_error_message(invoice_error_message(&error).into());
                }
            }
        },
    );

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_bill = Rc::clone(&bill_lines);
    let callback_billing_customers = Rc::clone(&billing_customers);
    let callback_billing_doctors = Rc::clone(&billing_doctors);
    let callback_user = Rc::clone(&session_user);
    let tenders_window = weak_window.clone();
    window.on_bill_tenders_changed(move || {
        let Some(window) = tenders_window.upgrade() else {
            return;
        };
        update_tender_remaining(&window);
    });

    window.on_hold_bill(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_authenticated() || !window.get_can_bill() {
            window.set_error_message("Billing permission is required.".into());
            return;
        }
        let cart = callback_bill.borrow().clone();
        if cart.is_empty() {
            window.set_error_message("Add at least one medicine before holding the bill.".into());
            return;
        }
        let snapshot = match held_draft_snapshot(
            &window,
            &cart,
            &callback_billing_customers.borrow(),
            &callback_billing_doctors.borrow(),
        ) {
            Ok(snapshot) => snapshot,
            Err(message) => {
                window.set_error_message(message.into());
                return;
            }
        };
        if let Err(error) = snapshot.validate() {
            window.set_error_message(error.to_string().into());
            return;
        }
        let label = format!(
            "{} · {} item(s)",
            snapshot.customer_name.as_deref().unwrap_or("Walk-in"),
            snapshot.lines.len()
        );
        let actor = callback_user.borrow().clone();
        match callback_runtime.block_on(callback_database.save_held_bill(
            &snapshot,
            &label,
            actor.as_deref(),
        )) {
            Ok(_) => {
                callback_bill.borrow_mut().clear();
                clear_bill_display(&window);
                window.set_billing_doctor_index(0);
                *callback_billing_customers.borrow_mut() = Vec::new();
                match refresh_held_bills(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    actor.as_deref(),
                ) {
                    Ok(()) => {
                        window.set_error_message("".into());
                        window.set_status_message(
                            "Bill held. Resume it from Held bills below any time.".into(),
                        );
                    }
                    Err(message) => window.set_error_message(message.into()),
                }
            }
            Err(error) => window.set_error_message(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_load_held_bills(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_authenticated() || !window.get_can_bill() {
            return;
        }
        let actor = callback_user.borrow().clone();
        if let Err(message) = refresh_held_bills(
            &window,
            &callback_database,
            &callback_runtime,
            actor.as_deref(),
        ) {
            window.set_error_message(message.into());
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_bill = Rc::clone(&bill_lines);
    let callback_billing_customers = Rc::clone(&billing_customers);
    let callback_billing_doctors = Rc::clone(&billing_doctors);
    let callback_user = Rc::clone(&session_user);
    window.on_resume_held_bill(move |id| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_authenticated() || !window.get_can_bill() {
            window.set_error_message("Billing permission is required.".into());
            return;
        }
        if !callback_bill.borrow().is_empty() {
            window.set_error_message(
                "Hold or clear the current bill before resuming a held bill.".into(),
            );
            return;
        }
        let actor = callback_user.borrow().clone();
        let bills = match callback_runtime.block_on(callback_database.held_bills(actor.as_deref()))
        {
            Ok(bills) => bills,
            Err(error) => {
                window.set_error_message(error.to_string().into());
                return;
            }
        };
        let Some(record) = bills.into_iter().find(|bill| bill.id == id.as_str()) else {
            window.set_error_message("That held bill is no longer there.".into());
            let _ = refresh_held_bills(
                &window,
                &callback_database,
                &callback_runtime,
                actor.as_deref(),
            );
            return;
        };
        let held_id = record.id.clone();
        let draft = record.draft;
        let medicines = match callback_runtime.block_on(callback_database.medicines()) {
            Ok(medicines) => medicines,
            Err(error) => {
                window.set_error_message(invoice_error_message(&error).into());
                return;
            }
        };
        let mut cart_lines: Vec<CartLine> = Vec::with_capacity(draft.lines.len());
        for line in &draft.lines {
            let Some(medicine) = medicines.iter().find(|item| item.id == line.medicine_id) else {
                window.set_error_message(
                    format!(
                        "{} is no longer active in this branch. The held bill was kept.",
                        line.medicine_id
                    )
                    .into(),
                );
                return;
            };
            cart_lines.push(CartLine {
                medicine_id: line.medicine_id.clone(),
                units: line.units,
                discount_bp: line.discount_bp,
                schedule: medicine.schedule_code.clone(),
            });
        }
        let mut customer_id = draft.customer_id.clone();
        let mut loyalty_balance: i64 = 0;
        let mut note = String::new();
        if let Some(cid) = draft.customer_id.clone() {
            let found = callback_runtime
                .block_on(callback_database.customer_outstandings(true))
                .ok()
                .and_then(|records| {
                    records
                        .into_iter()
                        .find(|customer| customer.customer_id == cid)
                });
            if let Some(customer) = found {
                *callback_billing_customers.borrow_mut() = vec![customer.clone()];
                window.set_billing_customer_choices(ModelRc::new(VecModel::from(vec![
                    billing_customer_choice(&customer).into(),
                ])));
                window.set_billing_customer_index(0);
                window.set_billing_account_type(
                    if customer.kind == CustomerKind::Wholesale {
                        format!("Wholesale · {}% trade", customer.trade_discount_bp / 100)
                    } else {
                        "Retail account".to_owned()
                    }
                    .into(),
                );
                loyalty_balance = callback_runtime
                    .block_on(
                        callback_database.customer_loyalty_points(&cid, actor.as_deref()),
                    )
                    .unwrap_or(0);
                window.set_loyalty_balance(loyalty_balance.to_string().into());
            } else {
                customer_id = None;
                note = " The customer on this held bill was not found, so re-select a customer before saving.".to_owned();
                window.set_billing_customer_index(-1);
                *callback_billing_customers.borrow_mut() = Vec::new();
            }
        } else {
            window.set_billing_customer_index(-1);
            *callback_billing_customers.borrow_mut() = Vec::new();
        }
        let doctor_index = draft
            .doctor_id
            .as_deref()
            .and_then(|doctor_id| {
                callback_billing_doctors
                    .borrow()
                    .iter()
                    .position(|doctor| doctor.id == doctor_id)
            })
            .map_or(0, |index| i32::try_from(index + 1).unwrap_or(0));
        window.set_billing_doctor_index(doctor_index);
        let payment_mode = draft.payment_mode().unwrap_or_default();
        let invoice = InvoiceDraft {
            tenders: draft
                .tenders
                .iter()
                .map(|tender| TenderDraft {
                    mode: PaymentMode::from_code(&tender.mode_code).unwrap_or_default(),
                    amount: Money::from_paise(tender.amount_paise),
                })
                .collect(),
            customer_id,
            customer_name: draft.customer_name.clone(),
            customer_phone: draft.customer_phone.clone(),
            patient_address: draft.patient_address.clone(),
            doctor_name: draft.doctor_name.clone(),
            prescriber_registration_number: draft.prescriber_registration_number.clone(),
            prescription_number: draft.prescription_number.clone(),
            payment_mode,
            lines: cart_lines
                .iter()
                .map(|line| SaleLineDraft {
                    medicine_id: line.medicine_id.clone(),
                    units: line.units,
                    discount_bp: line.discount_bp,
                })
                .collect(),
        };
        let loyalty = draft.loyalty_points.min(loyalty_balance).max(0);
        match callback_runtime.block_on(callback_database.quote_invoice_with_supply(
            &invoice,
            loyalty,
            &SupplyDetails {
                place_of_supply: draft.place_of_supply_state.clone(),
                ..SupplyDetails::default()
            },
        )) {
            Ok(quote) => {
                window.set_bill_customer(
                    draft.customer_name.clone().unwrap_or_default().into(),
                );
                window.set_bill_mobile(
                    draft.customer_phone.clone().unwrap_or_default().into(),
                );
                window.set_bill_address(
                    draft.patient_address.clone().unwrap_or_default().into(),
                );
                window.set_bill_doctor(draft.doctor_name.clone().unwrap_or_default().into());
                window.set_bill_registration(
                    draft
                        .prescriber_registration_number
                        .clone()
                        .unwrap_or_default()
                        .into(),
                );
                window.set_bill_prescription(
                    draft.prescription_number.clone().unwrap_or_default().into(),
                );
                window.set_bill_payment(payment_mode_to_index(payment_mode));
                window.set_bill_place_of_supply(
                    draft.place_of_supply_state.clone().unwrap_or_default().into(),
                );
                window.set_loyalty_redeem(
                    if draft.loyalty_points > 0 {
                        draft.loyalty_points.to_string().into()
                    } else {
                        "".into()
                    },
                );
                apply_tender_fields(&window, &invoice.tenders);
                *callback_bill.borrow_mut() = cart_lines;
                apply_bill(&window, &callback_bill.borrow(), &quote);
                window.set_bill_held(false);
                let _ = callback_runtime
                    .block_on(callback_database.delete_held_bill(&held_id, actor.as_deref()));
                let _ = refresh_held_bills(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    actor.as_deref(),
                );
                window.set_error_message("".into());
                window.set_status_message(
                    format!("Held bill resumed. Check quantities and prices before saving.{note}")
                        .into(),
                );
            }
            Err(error) => window.set_error_message(
                format!(
                    "Could not resume this held bill (it was kept): {}",
                    invoice_error_message(&error)
                )
                .into(),
            ),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_delete_held_bill(move |id| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_authenticated() || !window.get_can_bill() {
            return;
        }
        let actor = callback_user.borrow().clone();
        match callback_runtime
            .block_on(callback_database.delete_held_bill(id.as_str(), actor.as_deref()))
        {
            Ok(_) => {
                if let Err(message) = refresh_held_bills(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    actor.as_deref(),
                ) {
                    window.set_error_message(message.into());
                } else {
                    window.set_status_message("Held bill deleted.".into());
                }
            }
            Err(error) => window.set_error_message(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_load_promises(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_authenticated() || !window.get_can_bill() {
            return;
        }
        let actor = callback_user.borrow().clone();
        if let Err(message) = refresh_promises(
            &window,
            &callback_database,
            &callback_runtime,
            actor.as_deref(),
        ) {
            window.set_error_message(message.into());
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_billing_customers = Rc::clone(&billing_customers);
    let callback_user = Rc::clone(&session_user);
    window.on_record_promise(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_authenticated() || !window.get_can_bill() {
            window.set_promise_report("Billing permission is required.".into());
            return;
        }
        let typed_name = window.get_promise_name().trim().to_owned();
        let quantity = match parse_count(&window.get_promise_qty(), "Quantity") {
            Ok(value) => value,
            Err(message) => {
                window.set_promise_report(message.into());
                return;
            }
        };
        let customer_name = {
            let text = window.get_promise_customer().trim().to_owned();
            if text.is_empty() {
                optional_text(&window.get_bill_customer())
            } else {
                Some(text)
            }
        };
        let customer_phone = {
            let text = window.get_promise_phone().trim().to_owned();
            if text.is_empty() {
                optional_text(&window.get_bill_mobile())
            } else {
                Some(text)
            }
        };
        let customer_id = usize::try_from(window.get_billing_customer_index())
            .ok()
            .and_then(|index| {
                callback_billing_customers
                    .borrow()
                    .get(index)
                    .map(|customer| customer.customer_id.clone())
            });
        let resolved = callback_runtime.block_on(callback_database.medicine_by_barcode(&typed_name));
        let (medicine_id, medicine_name) = match resolved {
            Ok(Some(medicine)) => (Some(medicine.id), medicine.name),
            _ => (None, typed_name),
        };
        let draft = PromiseOrderDraft {
            medicine_id,
            medicine_name,
            quantity,
            customer_id,
            customer_name,
            customer_phone,
            notes: None,
        };
        let actor = callback_user.borrow().clone();
        match callback_runtime
            .block_on(callback_database.create_promise_order(&draft, actor.as_deref()))
        {
            Ok(id) => {
                let substitute = callback_runtime
                    .block_on(callback_database.promise_orders(false, actor.as_deref()))
                    .ok()
                    .and_then(|records| {
                        records
                            .into_iter()
                            .find(|record| record.id == id)
                            .and_then(|record| record.substitute_name)
                    });
                window.set_promise_report(
                    match substitute {
                        Some(name) => format!(
                            "Promise recorded. In-stock substitute: {name} — verify it with the pharmacist before offering it."
                        ),
                        None => {
                            "Promise recorded. No substitute is in stock right now.".to_owned()
                        }
                    }
                    .into(),
                );
                window.set_promise_name("".into());
                window.set_promise_qty("1".into());
                if let Err(message) = refresh_promises(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    actor.as_deref(),
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => window.set_promise_report(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_fulfil_promise(move |id| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_authenticated() || !window.get_can_bill() {
            return;
        }
        let actor = callback_user.borrow().clone();
        match callback_runtime.block_on(callback_database.fulfil_promise_order(
            id.as_str(),
            None,
            actor.as_deref(),
        )) {
            Ok(_) => {
                window.set_promise_report("Promise fulfilled.".into());
                if let Err(message) = refresh_promises(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    actor.as_deref(),
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => window.set_promise_report(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_cancel_promise(move |id| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_authenticated() || !window.get_can_bill() {
            return;
        }
        let actor = callback_user.borrow().clone();
        match callback_runtime
            .block_on(callback_database.cancel_promise_order(id.as_str(), actor.as_deref()))
        {
            Ok(_) => {
                window.set_promise_report("Promise cancelled.".into());
                if let Err(message) = refresh_promises(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    actor.as_deref(),
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => window.set_promise_report(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_bill = Rc::clone(&bill_lines);
    let callback_last_invoice = Rc::clone(&last_invoice);
    window.on_repeat_last_bill(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_authenticated() || !window.get_can_bill() {
            window.set_error_message("Billing permission is required.".into());
            return;
        }
        if !callback_bill.borrow().is_empty() {
            window.set_error_message(
                "Hold or clear the current bill before repeating the last bill.".into(),
            );
            return;
        }
        let Some(completed) = callback_last_invoice.borrow().clone() else {
            window.set_error_message("Complete a bill before repeating it.".into());
            return;
        };
        let mut aggregated: Vec<CartLine> = Vec::new();
        for line in &completed.lines {
            let paid = line.units - line.free_units;
            if paid <= 0 {
                continue;
            }
            if let Some(existing) = aggregated
                .iter_mut()
                .find(|entry| entry.medicine_id == line.medicine_id)
            {
                let Some(total) = existing.units.checked_add(paid) else {
                    window.set_error_message("Repeated quantity is too large.".into());
                    return;
                };
                existing.units = total;
            } else {
                aggregated.push(CartLine {
                    medicine_id: line.medicine_id.clone(),
                    units: paid,
                    discount_bp: line.discount_bp,
                    schedule: String::new(),
                });
            }
        }
        if aggregated.is_empty() {
            window.set_error_message("The last bill had only free items to repeat.".into());
            return;
        }
        let medicines = match callback_runtime.block_on(callback_database.medicines()) {
            Ok(medicines) => medicines,
            Err(error) => {
                window.set_error_message(invoice_error_message(&error).into());
                return;
            }
        };
        for line in &mut aggregated {
            let Some(medicine) = medicines.iter().find(|item| item.id == line.medicine_id) else {
                window.set_error_message(
                    format!(
                        "{} from the last bill is no longer active in this branch.",
                        line.medicine_id
                    )
                    .into(),
                );
                return;
            };
            line.schedule.clone_from(&medicine.schedule_code);
        }
        let payment_mode =
            PaymentMode::from_code(&completed.invoice.payment_mode_code).unwrap_or_default();
        let invoice = InvoiceDraft {
            tenders: completed
                .invoice
                .tenders
                .iter()
                .map(|tender| TenderDraft {
                    mode: PaymentMode::from_code(&tender.mode_code).unwrap_or_default(),
                    amount: tender.amount,
                })
                .collect(),
            customer_id: None,
            customer_name: completed.invoice.customer_name.clone(),
            customer_phone: None,
            patient_address: None,
            doctor_name: completed.invoice.doctor_name.clone(),
            prescriber_registration_number: None,
            prescription_number: None,
            payment_mode,
            lines: aggregated
                .iter()
                .map(|line| SaleLineDraft {
                    medicine_id: line.medicine_id.clone(),
                    units: line.units,
                    discount_bp: line.discount_bp,
                })
                .collect(),
        };
        match callback_runtime.block_on(
            callback_database.quote_invoice_with_loyalty_and_place(&invoice, 0, None),
        ) {
            Ok(quote) => {
                window.set_bill_customer(
                    completed
                        .invoice
                        .customer_name
                        .clone()
                        .unwrap_or_default()
                        .into(),
                );
                window.set_bill_doctor(
                    completed
                        .invoice
                        .doctor_name
                        .clone()
                        .unwrap_or_default()
                        .into(),
                );
                window.set_bill_payment(payment_mode_to_index(payment_mode));
                apply_tender_fields(&window, &invoice.tenders);
                *callback_bill.borrow_mut() = aggregated;
                apply_bill(&window, &callback_bill.borrow(), &quote);
                window.set_error_message("".into());
                window.set_status_message(
                    format!(
                        "Repeated bill {} as a new bill. Check quantities and prices before saving.",
                        completed.invoice.invoice_number
                    )
                    .into(),
                );
            }
            Err(error) => window.set_error_message(
                format!(
                    "Could not repeat the last bill: {}",
                    invoice_error_message(&error)
                )
                .into(),
            ),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_medicines = Rc::clone(&medicines);
    let callback_user = Rc::clone(&session_user);
    window.on_return_stock(move |medicine_index, batch_number, units, reason| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let medicine = usize::try_from(medicine_index)
            .ok()
            .and_then(|index| callback_medicines.borrow().get(index).cloned());
        let Some(medicine) = medicine else {
            window.set_status_message("".into());
            window.set_error_message("Choose a medicine before returning stock.".into());
            return;
        };
        let units = match parse_count(&units, "Units returned") {
            Ok(units) => units,
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
                return;
            }
        };
        let reason = optional_text(&reason);
        let actor = callback_user.borrow().clone();

        match callback_runtime.block_on(callback_database.return_to_supplier(
            &medicine.id,
            &batch_number,
            units,
            reason.as_deref(),
            actor.as_deref(),
        )) {
            Ok(returned) => {
                window.set_error_message("".into());
                window.set_status_message(
                    format!(
                        "Returned {units} units of {} (batch {}). Now {} units on hand.",
                        medicine.name, returned.batch_number, returned.units_on_hand
                    )
                    .into(),
                );
                if let Err(message) = refresh_inventory(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_medicines,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => {
                window.set_status_message("".into());
                window.set_error_message(inventory_error_message(&error).into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_register = Rc::clone(&register_state);
    window.on_load_register(move |from, to| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };

        match load_register_view(
            &window,
            &callback_database,
            &callback_runtime,
            &from,
            &to,
            &callback_register,
        ) {
            Ok(0) => {
                window.set_error_message("".into());
                window.set_status_message("No scheduled medicines recorded for that range.".into());
            }
            Ok(count) => {
                window.set_error_message("".into());
                window.set_status_message(format!("{count} register entries loaded.").into());
            }
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    window.on_load_ledger(move |date| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };

        match load_ledger_view(&window, &callback_database, &callback_runtime, &date) {
            Ok(()) => window.set_error_message("".into()),
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_add_expense(move |date, category_index, amount, mode_index, note| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(actor) = callback_user.borrow().clone() else {
            window.set_error_message("Sign in again before recording an expense.".into());
            return;
        };
        let date = match resolve_date(&callback_database, &callback_runtime, &date) {
            Ok(date) => date,
            Err(message) => {
                window.set_error_message(message.into());
                return;
            }
        };
        let Some(category) = usize::try_from(category_index)
            .ok()
            .and_then(|index| ExpenseCategory::ALL.get(index).copied())
        else {
            window.set_error_message("Choose an expense category.".into());
            return;
        };
        let mode = match mode_index {
            1 => ExpenseMode::Bank,
            2 => ExpenseMode::Upi,
            _ => ExpenseMode::Cash,
        };
        let Ok(amount) = Money::parse_rupees(amount.trim()) else {
            window.set_error_message(
                "Enter the expense as rupees, for example 250 or 250.50.".into(),
            );
            return;
        };
        let draft = ExpenseDraft {
            date,
            category,
            amount,
            mode,
            note: optional_text(&note),
        };
        match callback_runtime.block_on(callback_database.create_expense(&draft, Some(&actor))) {
            Ok(_) => {
                window.set_error_message("".into());
                window.set_expense_amount("".into());
                window.set_expense_note("".into());
                match load_ledger_view(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &date.to_iso(),
                ) {
                    Ok(()) => window.set_status_message(
                        format!("Expense {} recorded for {}.", money_text(amount), date).into(),
                    ),
                    Err(message) => window.set_error_message(message.into()),
                }
            }
            Err(error) => window.set_error_message(ledger_error_message(&error).into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_delete_expense(move |id| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(actor) = callback_user.borrow().clone() else {
            window.set_error_message("Sign in again before deleting an expense.".into());
            return;
        };
        let date = match resolve_date(
            &callback_database,
            &callback_runtime,
            &window.get_ledger_date_text(),
        ) {
            Ok(date) => date,
            Err(message) => {
                window.set_error_message(message.into());
                return;
            }
        };
        match callback_runtime.block_on(callback_database.delete_expense(&id, Some(&actor))) {
            Ok(()) => {
                window.set_error_message("".into());
                match load_ledger_view(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &date.to_iso(),
                ) {
                    Ok(()) => {
                        window.set_status_message("Expense deleted; day book refreshed.".into())
                    }
                    Err(message) => window.set_error_message(message.into()),
                }
            }
            Err(error) => window.set_error_message(ledger_error_message(&error).into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_save_reconciliation(move |date, opening, counted, note| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(actor) = callback_user.borrow().clone() else {
            window.set_error_message("Sign in again before reconciling the drawer.".into());
            return;
        };
        let date = match resolve_date(&callback_database, &callback_runtime, &date) {
            Ok(date) => date,
            Err(message) => {
                window.set_error_message(message.into());
                return;
            }
        };
        let Ok(opening) = Money::parse_rupees(opening.trim()) else {
            window.set_error_message("Enter the opening cash as rupees.".into());
            return;
        };
        let Ok(counted) = Money::parse_rupees(counted.trim()) else {
            window.set_error_message("Enter the counted cash as rupees.".into());
            return;
        };
        match callback_runtime.block_on(callback_database.save_cash_reconciliation(
            date,
            opening,
            counted,
            optional_text(&note).as_deref(),
            Some(&actor),
        )) {
            Ok(reconciliation) => {
                window.set_error_message("".into());
                apply_reconciliation(&window, &reconciliation, window.get_ledger_signed());
                window.set_status_message(
                    format!(
                        "Drawer reconciled for {}: expected {}, variance {}.",
                        date,
                        money_text(reconciliation.expected_cash),
                        reconciliation
                            .variance
                            .map_or_else(|| "—".to_owned(), money_text)
                    )
                    .into(),
                );
                if let Err(message) = load_ledger_view(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &date.to_iso(),
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => window.set_error_message(ledger_error_message(&error).into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_pharmacists = Rc::clone(&pharmacists);
    let callback_user = Rc::clone(&session_user);
    window.on_sign_ledger(move |date, pharmacist_index, method_index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let pharmacist = usize::try_from(pharmacist_index)
            .ok()
            .and_then(|index| callback_pharmacists.borrow().get(index).cloned());
        let Some(pharmacist) = pharmacist else {
            window.set_status_message("".into());
            window.set_error_message("Choose an active pharmacist first.".into());
            return;
        };
        let Some(actor) = callback_user.borrow().clone() else {
            window.set_status_message("".into());
            window.set_error_message("Sign in again before signing off the ledger.".into());
            return;
        };
        let date = match resolve_date(&callback_database, &callback_runtime, &date) {
            Ok(date) => date,
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
                return;
            }
        };

        let result = callback_runtime.block_on(callback_database.sign_daily_ledger(
            date,
            &pharmacist.id,
            signature_from_index(method_index),
            &actor,
        ));
        match result {
            Ok(day) => {
                window.set_error_message("".into());
                if let Err(message) = load_ledger_view(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &day.summary.date.to_iso(),
                ) {
                    window.set_error_message(message.into());
                }
                window.set_status_message(
                    format!("Ledger for {} signed off.", day.summary.date).into(),
                );
            }
            Err(error) => {
                window.set_status_message("".into());
                window.set_error_message(ledger_error_message(&error).into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_detail = Rc::clone(&loaded_invoice);
    window.on_load_return_bill(move |invoice_number| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };

        match load_return_bill_view(
            &window,
            &callback_database,
            &callback_runtime,
            &callback_detail,
            &invoice_number,
        ) {
            Ok(()) => {
                window.set_error_message("".into());
                window.set_status_message("Bill loaded for return.".into());
            }
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_detail = Rc::clone(&loaded_invoice);
    let callback_user = Rc::clone(&session_user);
    window.on_record_return(move |line_index, units, reason| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let detail = callback_detail.borrow().clone();
        let Some(detail) = detail else {
            window.set_status_message("".into());
            window.set_error_message("Load a bill before recording a return.".into());
            return;
        };
        let line = usize::try_from(line_index)
            .ok()
            .and_then(|index| detail.lines.get(index).cloned());
        let Some(line) = line else {
            window.set_status_message("".into());
            window.set_error_message("Choose a bill line to return.".into());
            return;
        };
        let units = match parse_count(&units, "Units to return") {
            Ok(units) => units,
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
                return;
            }
        };
        let reason = optional_text(&reason);
        let actor = callback_user.borrow().clone();
        let invoice_number = detail.invoice.invoice_number.clone();

        match callback_runtime.block_on(callback_database.create_sales_return(
            &invoice_number,
            &line.id,
            units,
            reason.as_deref(),
            actor.as_deref(),
        )) {
            Ok(recorded) => {
                window.set_error_message("".into());
                window.set_status_message(
                    format!(
                        "Credit note {} issued · refund {}.",
                        recorded.credit_note_number,
                        money_text(recorded.total)
                    )
                    .into(),
                );
                if let Err(message) = load_return_bill_view(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_detail,
                    &invoice_number,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => {
                window.set_status_message("".into());
                window.set_error_message(return_error_message(&error).into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    window.on_load_gst(move |from, to| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };

        match load_gst_view(&window, &callback_database, &callback_runtime, &from, &to) {
            Ok(report) => {
                window.set_error_message("".into());
                window.set_status_message(
                    format!(
                        "GST report loaded: {} completed bills.",
                        report.invoice_count
                    )
                    .into(),
                );
            }
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_last_invoice = Rc::clone(&last_invoice);
    let callback_user = Rc::clone(&session_user);
    window.on_print_last_bill(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let completed = callback_last_invoice.borrow().clone();
        let Some(completed) = completed else {
            window.set_status_message("".into());
            window.set_error_message("Complete a bill before printing a receipt.".into());
            return;
        };

        let Some(actor) = callback_user.borrow().clone() else {
            window.set_error_message("Sign in again before opening a receipt.".into());
            return;
        };
        match print_receipt(
            &callback_database,
            &callback_runtime,
            &completed,
            &actor,
            ReceiptTrigger::Manual,
        ) {
            Ok(Some(output)) => {
                window.set_error_message("".into());
                window.set_status_message(output.message(false).into());
            }
            Ok(None) => {}
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_last_invoice = Rc::clone(&last_invoice);
    let callback_user = Rc::clone(&session_user);
    window.on_share_last_bill(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(completed) = callback_last_invoice.borrow().clone() else {
            window.set_status_message("".into());
            window.set_error_message("Complete a bill before sharing it.".into());
            return;
        };
        let Some(actor) = callback_user.borrow().clone() else {
            window.set_error_message("Sign in again before sharing a bill.".into());
            return;
        };
        match share_last_bill(&callback_database, &callback_runtime, &completed, &actor) {
            Ok(()) => {
                window.set_error_message("".into());
                window.set_status_message(
                    "Opening WhatsApp with the bill text. Pick the customer there and press send."
                        .into(),
                );
            }
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_customers = Rc::clone(&customers);
    window.on_remind_customer(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(customer) = usize::try_from(window.get_customer_selection())
            .ok()
            .and_then(|index| callback_customers.borrow().get(index).cloned())
        else {
            window.set_customer_notice("Select a customer first.".into());
            return;
        };
        match remind_customer_whatsapp(&callback_database, &callback_runtime, &customer) {
            Ok(()) => window.set_customer_notice(
                "Opening WhatsApp with the payment reminder. Review it there and press send."
                    .into(),
            ),
            Err(message) => window.set_customer_notice(message.into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_register = Rc::clone(&register_state);
    window.on_print_register(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let state = callback_register.borrow();
        let Some(state) = state.as_ref() else {
            window.set_status_message("".into());
            window.set_error_message("Load the register before printing it.".into());
            return;
        };

        match print_register_sheet(&callback_database, &callback_runtime, state) {
            Ok(path) => {
                window.set_error_message("".into());
                window.set_status_message(
                    format!(
                        "Register sheet saved to {} and opened for printing.",
                        path.display()
                    )
                    .into(),
                );
            }
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_suppliers = Rc::clone(&suppliers);
    window.on_add_supplier(move |name, phone, gstin| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let draft = SupplierDraft {
            name: name.to_string(),
            phone: optional_text(&phone),
            gstin: optional_text(&gstin),
        };

        match callback_runtime.block_on(callback_database.create_supplier(&draft)) {
            Ok(_) => {
                window.set_error_message("".into());
                window.set_status_message("Supplier added.".into());
                if let Err(message) = refresh_suppliers(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_suppliers,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => {
                window.set_status_message("".into());
                window.set_error_message(purchasing_error_message(&error).into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_medicines = Rc::clone(&medicines);
    let callback_po_lines = Rc::clone(&po_lines);
    window.on_add_po_line(move |medicine_index, units, cost| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let medicine = usize::try_from(medicine_index)
            .ok()
            .and_then(|index| callback_medicines.borrow().get(index).cloned());
        let Some(medicine) = medicine else {
            window.set_status_message("".into());
            window.set_error_message("Choose a medicine to order.".into());
            return;
        };
        let units = match parse_count(&units, "Units") {
            Ok(units) => units,
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
                return;
            }
        };
        let unit_cost = match Money::parse_rupees(&cost) {
            Ok(unit_cost) => unit_cost,
            Err(error) => {
                window.set_status_message("".into());
                window.set_error_message(error.to_string().into());
                return;
            }
        };

        let mut lines = callback_po_lines.borrow().clone();
        if let Some(line) = lines
            .iter_mut()
            .find(|line| line.medicine_id == medicine.id)
        {
            line.units = units;
            line.unit_cost = unit_cost;
        } else {
            lines.push(PoLineState {
                medicine_id: medicine.id.clone(),
                name: medicine.name.clone(),
                units,
                unit_cost,
            });
        }
        *callback_po_lines.borrow_mut() = lines.clone();
        apply_po_lines(&window, &lines);
        window.set_error_message("".into());
    });

    let weak_window = window.as_weak();
    let callback_po_lines = Rc::clone(&po_lines);
    window.on_clear_po(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        callback_po_lines.borrow_mut().clear();
        apply_po_lines(&window, &[]);
        window.set_error_message("".into());
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_suppliers = Rc::clone(&suppliers);
    let callback_po_lines = Rc::clone(&po_lines);
    let callback_orders = Rc::clone(&purchase_orders);
    let callback_user = Rc::clone(&session_user);
    window.on_create_po(move |supplier_index, expected, notes| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let supplier = usize::try_from(supplier_index)
            .ok()
            .and_then(|index| callback_suppliers.borrow().get(index).cloned());
        let Some(supplier) = supplier else {
            window.set_status_message("".into());
            window.set_error_message("Add and choose a supplier first.".into());
            return;
        };
        let lines = callback_po_lines.borrow().clone();
        if lines.is_empty() {
            window.set_status_message("".into());
            window.set_error_message("Add at least one medicine to the order.".into());
            return;
        }
        let expected_on = if expected.trim().is_empty() {
            None
        } else {
            match BusinessDate::parse(&expected) {
                Ok(date) => Some(date),
                Err(error) => {
                    window.set_status_message("".into());
                    window.set_error_message(error.to_string().into());
                    return;
                }
            }
        };
        let draft = PurchaseOrderDraft {
            supplier_id: supplier.id,
            expected_on,
            notes: optional_text(&notes),
            lines: lines
                .iter()
                .map(|line| PurchaseOrderLineDraft {
                    medicine_id: line.medicine_id.clone(),
                    units: line.units,
                    unit_cost: line.unit_cost,
                })
                .collect(),
        };
        let actor = callback_user.borrow().clone();

        match callback_runtime
            .block_on(callback_database.create_purchase_order(&draft, actor.as_deref()))
        {
            Ok(order) => {
                window.set_error_message("".into());
                window.set_status_message(
                    format!(
                        "Purchase order {} created for {}.",
                        order.po_number,
                        money_text(order.total)
                    )
                    .into(),
                );
                callback_po_lines.borrow_mut().clear();
                apply_po_lines(&window, &[]);
                if let Err(message) = refresh_purchase_orders(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_orders,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => {
                window.set_status_message("".into());
                window.set_error_message(purchasing_error_message(&error).into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_orders = Rc::clone(&purchase_orders);
    let callback_user = Rc::clone(&session_user);
    window.on_close_po(move |order_index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(order) = open_order(&callback_orders, order_index) else {
            window.set_status_message("".into());
            window.set_error_message("Choose an open purchase order.".into());
            return;
        };
        let actor = callback_user.borrow().clone();

        match callback_runtime
            .block_on(callback_database.close_purchase_order(&order.id, actor.as_deref()))
        {
            Ok(()) => {
                window.set_error_message("".into());
                window.set_status_message(
                    format!("Purchase order {} marked received.", order.po_number).into(),
                );
                if let Err(message) = refresh_purchase_orders(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_orders,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => {
                window.set_status_message("".into());
                window.set_error_message(purchasing_error_message(&error).into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_orders = Rc::clone(&purchase_orders);
    let callback_user = Rc::clone(&session_user);
    window.on_cancel_po(move |order_index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(order) = open_order(&callback_orders, order_index) else {
            window.set_status_message("".into());
            window.set_error_message("Choose an open purchase order.".into());
            return;
        };
        let actor = callback_user.borrow().clone();

        match callback_runtime
            .block_on(callback_database.cancel_purchase_order(&order.id, actor.as_deref()))
        {
            Ok(()) => {
                window.set_error_message("".into());
                window.set_status_message(
                    format!("Purchase order {} cancelled.", order.po_number).into(),
                );
                if let Err(message) = refresh_purchase_orders(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_orders,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => {
                window.set_status_message("".into());
                window.set_error_message(purchasing_error_message(&error).into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_load_shortbook(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_authenticated() || !window.get_can_purchase() {
            return;
        }
        let actor = callback_user.borrow().clone();
        if let Err(message) = refresh_shortbook(
            &window,
            &callback_database,
            &callback_runtime,
            actor.as_deref(),
        ) {
            window.set_error_message(message.into());
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_orders = Rc::clone(&purchase_orders);
    let callback_user = Rc::clone(&session_user);
    window.on_create_shortbook_orders(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if !window.get_authenticated() || !window.get_can_purchase() {
            window.set_error_message("Purchasing permission is required.".into());
            return;
        }
        let actor = callback_user.borrow().clone();
        match callback_runtime.block_on(callback_database.create_shortbook_orders(actor.as_deref()))
        {
            Ok(outcome) => {
                let mut report = format!(
                    "Created {} purchase order(s): {}.",
                    outcome.created.len(),
                    outcome
                        .created
                        .iter()
                        .map(|order| format!("{} ({})", order.order_number, order.supplier_name))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                if !outcome.skipped_no_supplier.is_empty() {
                    report.push_str(&format!(
                        " Needs a supplier first: {}.",
                        outcome.skipped_no_supplier.join(", ")
                    ));
                }
                if !outcome.failures.is_empty() {
                    report.push_str(&format!(" Failed: {}.", outcome.failures.join("; ")));
                }
                window.set_shortbook_report(report.into());
                window.set_error_message("".into());
                if let Err(message) = refresh_purchase_orders(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_orders,
                ) {
                    window.set_error_message(message.into());
                }
                if let Err(message) = refresh_shortbook(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    actor.as_deref(),
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => {
                window.set_shortbook_report("".into());
                window.set_error_message(purchasing_error_message(&error).into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_medicines = Rc::clone(&medicines);
    window.on_print_label(move |medicine_index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let medicine = usize::try_from(medicine_index)
            .ok()
            .and_then(|index| callback_medicines.borrow().get(index).cloned());
        let Some(medicine) = medicine else {
            window.set_status_message("".into());
            window.set_error_message("Choose a medicine before printing a label.".into());
            return;
        };

        match print_label(&callback_database, &callback_runtime, &medicine) {
            Ok(message) => {
                window.set_error_message("".into());
                window.set_status_message(message.into());
            }
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    window.on_export_gst(move |from, to| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };

        match load_gst_view(&window, &callback_database, &callback_runtime, &from, &to) {
            Ok(report) => {
                let csv = gst_report_csv(&report);
                let file_name = format!(
                    "gst-{}-to-{}.csv",
                    safe_file_name(&report.from),
                    safe_file_name(&report.to)
                );
                match write_and_open("exports", &file_name, &csv) {
                    Ok(path) => {
                        window.set_error_message("".into());
                        window.set_status_message(
                            format!("GST export saved to {} and opened.", path.display()).into(),
                        );
                    }
                    Err(message) => {
                        window.set_status_message("".into());
                        window.set_error_message(message.into());
                    }
                }
            }
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    window.on_export_gstr1(move |from, to| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let from = match resolve_date(&callback_database, &callback_runtime, &from) {
            Ok(date) => date,
            Err(message) => {
                window.set_error_message(message.into());
                return;
            }
        };
        let to = match resolve_date(&callback_database, &callback_runtime, &to) {
            Ok(date) => date,
            Err(message) => {
                window.set_error_message(message.into());
                return;
            }
        };
        match callback_runtime.block_on(callback_database.gstr1_report(from, to)) {
            Ok(report) => {
                let stem = format!(
                    "gstr1-{}-to-{}",
                    safe_file_name(&report.from),
                    safe_file_name(&report.to)
                );
                let json = write_file("exports", &format!("{stem}.json"), &report.json());
                let csv = write_file("exports", &format!("{stem}.csv"), &report.csv());
                match (json, csv) {
                    (Ok(json), Ok(csv)) => {
                        window.set_error_message("".into());
                        window.set_status_message(
                            format!("GSTR-1 saved: {} and {}.", json.display(), csv.display())
                                .into(),
                        );
                    }
                    (Err(message), _) | (_, Err(message)) => {
                        window.set_error_message(message.into());
                    }
                }
            }
            Err(error) => window.set_error_message(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    window.on_export_gstr3b(move |from, to| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let from = match resolve_date(&callback_database, &callback_runtime, &from) {
            Ok(date) => date,
            Err(message) => {
                window.set_error_message(message.into());
                return;
            }
        };
        let to = match resolve_date(&callback_database, &callback_runtime, &to) {
            Ok(date) => date,
            Err(message) => {
                window.set_error_message(message.into());
                return;
            }
        };
        match callback_runtime.block_on(callback_database.gstr3b_report(from, to)) {
            Ok(report) => {
                let stem = format!("gstr3b-{}", safe_file_name(&report.period));
                let json = write_file("exports", &format!("{stem}.json"), &report.json());
                let csv = write_file("exports", &format!("{stem}.csv"), &report.csv());
                match (json, csv) {
                    (Ok(json), Ok(csv)) => {
                        window.set_error_message("".into());
                        window.set_status_message(
                            format!(
                                "GSTR-3B outward summary saved: {} and {}.",
                                json.display(),
                                csv.display()
                            )
                            .into(),
                        );
                    }
                    (Err(message), _) | (_, Err(message)) => {
                        window.set_error_message(message.into());
                    }
                }
            }
            Err(error) => window.set_error_message(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_save_gstr9c(
        move |from, to, turnover, cgst, sgst, igst, itc_cgst, itc_sgst, itc_igst| {
            let Some(window) = weak_window.upgrade() else {
                return;
            };
            let from = match resolve_date(&callback_database, &callback_runtime, &from) {
                Ok(date) => date,
                Err(message) => {
                    window.set_error_message(message.into());
                    return;
                }
            };
            let _ = to;
            let parse = |text: &str| Money::parse_rupees(text).map_err(|error| error.to_string());
            let input = match (
                parse(&turnover),
                parse(&cgst),
                parse(&sgst),
                parse(&igst),
                parse(&itc_cgst),
                parse(&itc_sgst),
                parse(&itc_igst),
            ) {
                (
                    Ok(turnover),
                    Ok(cgst),
                    Ok(sgst),
                    Ok(igst),
                    Ok(itc_cgst),
                    Ok(itc_sgst),
                    Ok(itc_igst),
                ) => Gstr9cInput {
                    turnover,
                    cgst,
                    sgst,
                    igst,
                    itc_cgst,
                    itc_sgst,
                    itc_igst,
                },
                _ => {
                    window.set_error_message(
                        "GSTR-9C audited values must be non-negative rupees.".into(),
                    );
                    return;
                }
            };
            let financial_year =
                dzybills_domain::fiscal_year_label(dzybills_domain::fiscal_year_start(from));
            match callback_runtime.block_on(callback_database.save_gstr9c_inputs(
                &financial_year,
                input,
                callback_user.borrow().as_deref(),
            )) {
                Ok(()) => {
                    window.set_error_message("".into());
                    window.set_status_message(
                        format!("GSTR-9C audited inputs saved for FY {financial_year}.").into(),
                    );
                }
                Err(error) => window.set_error_message(error.to_string().into()),
            }
        },
    );

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_export_gstr9c(move |from, to| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let from = match resolve_date(&callback_database, &callback_runtime, &from) {
            Ok(date) => date,
            Err(message) => {
                window.set_error_message(message.into());
                return;
            }
        };
        let to = match resolve_date(&callback_database, &callback_runtime, &to) {
            Ok(date) => date,
            Err(message) => {
                window.set_error_message(message.into());
                return;
            }
        };
        match callback_runtime.block_on(callback_database.gstr9c_report(
            from,
            to,
            callback_user.borrow().as_deref(),
        )) {
            Ok(report) => {
                let stem = format!("gstr9c-{}", safe_file_name(&report.financial_year));
                let json = write_file("exports", &format!("{stem}.json"), &report.json());
                let csv = write_file("exports", &format!("{stem}.csv"), &report.csv());
                match (json, csv) {
                    (Ok(json), Ok(csv)) => {
                        window.set_error_message("".into());
                        window.set_status_message(
                            format!(
                                "GSTR-9C FY {} working reconciliation saved: {} and {}.",
                                report.financial_year,
                                json.display(),
                                csv.display()
                            )
                            .into(),
                        );
                    }
                    (Err(message), _) | (_, Err(message)) => {
                        window.set_error_message(message.into())
                    }
                }
            }
            Err(error) => window.set_error_message(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    window.on_export_gstr9(move |from, to| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let from = match resolve_date(&callback_database, &callback_runtime, &from) {
            Ok(date) => date,
            Err(message) => {
                window.set_error_message(message.into());
                return;
            }
        };
        let to = match resolve_date(&callback_database, &callback_runtime, &to) {
            Ok(date) => date,
            Err(message) => {
                window.set_error_message(message.into());
                return;
            }
        };
        match callback_runtime.block_on(callback_database.gstr9_report(from, to)) {
            Ok(report) => {
                let stem = format!("gstr9-{}", safe_file_name(&report.financial_year));
                let json = write_file("exports", &format!("{stem}.json"), &report.json());
                let csv = write_file("exports", &format!("{stem}.csv"), &report.csv());
                match (json, csv) {
                    (Ok(json), Ok(csv)) => {
                        window.set_error_message("".into());
                        window.set_status_message(
                            format!(
                                "GSTR-9 FY {} working summary saved: {} and {}.",
                                report.financial_year,
                                json.display(),
                                csv.display()
                            )
                            .into(),
                        );
                    }
                    (Err(message), _) | (_, Err(message)) => {
                        window.set_error_message(message.into());
                    }
                }
            }
            Err(error) => window.set_error_message(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_save_irp_portal(move |endpoint, token| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let config = IrpPortalConfig {
            endpoint: endpoint.trim().to_owned(),
            token: token.trim().to_owned(),
        };
        match callback_runtime.block_on(
            callback_database.save_irp_portal_config(&config, callback_user.borrow().as_deref()),
        ) {
            Ok(()) => {
                window.set_irp_status("IRP configuration saved.".into());
                window.set_error_message("".into());
            }
            Err(error) => window.set_irp_status(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_cancel_einvoice(move |invoice_number, reason_code, remark| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let invoice_number = invoice_number.trim().to_owned();
        let Ok(reason_code) = reason_code.trim().parse::<i64>() else {
            window.set_irp_status("Cancel reason must be 1-4.".into());
            return;
        };
        match callback_runtime.block_on(callback_database.cancel_einvoice(
            &invoice_number,
            reason_code,
            Some(remark.trim()),
            callback_user.borrow().as_deref(),
        )) {
            Ok(message) => {
                window.set_error_message("".into());
                window.set_irp_status(message.into());
            }
            Err(error) => window.set_irp_status(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_submit_einvoice(move |invoice_number| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let invoice_number = invoice_number.trim().to_owned();
        if invoice_number.is_empty() {
            window.set_irp_status("Enter a completed B2B invoice number.".into());
            return;
        }
        match callback_runtime.block_on(
            callback_database.submit_einvoice(&invoice_number, callback_user.borrow().as_deref()),
        ) {
            Ok(submission) => {
                let message = if submission.status == "submitted" {
                    format!(
                        "Submitted · IRN {}{}{}",
                        submission.irn.unwrap_or_default(),
                        submission
                            .ack_no
                            .map(|ack| format!(" · ack {ack}"))
                            .unwrap_or_default(),
                        submission
                            .ack_date
                            .map(|date| format!(" · {date}"))
                            .unwrap_or_default()
                    )
                } else {
                    format!(
                        "IRP submission failed: {}",
                        submission.message.unwrap_or_default()
                    )
                };
                window.set_irp_status(message.into());
            }
            Err(error) => window.set_irp_status(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    window.on_export_irp_qr(move |invoice_number| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        match callback_runtime.block_on(callback_database.irp_submission(invoice_number.trim())) {
            Ok(Some(submission)) => match submission.signed_qr {
                Some(qr) => match signed_qr_svg(&qr) {
                    Ok(svg) => {
                        let file_name =
                            format!("irp-qr-{}.svg", safe_file_name(invoice_number.trim()));
                        match write_file("exports", &file_name, &svg) {
                            Ok(path) => window.set_irp_status(
                                format!("Signed QR saved to {}.", path.display()).into(),
                            ),
                            Err(message) => window.set_irp_status(message.into()),
                        }
                    }
                    Err(message) => window.set_irp_status(message.into()),
                },
                None => window.set_irp_status("No signed QR is stored for that invoice.".into()),
            },
            Ok(None) => window.set_irp_status("No IRP submission for that invoice.".into()),
            Err(error) => window.set_irp_status(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_save_eway_portal(move |endpoint, token| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let config = EwayPortalConfig {
            endpoint: endpoint.trim().to_owned(),
            token: token.trim().to_owned(),
        };
        match callback_runtime.block_on(
            callback_database.save_eway_portal_config(&config, callback_user.borrow().as_deref()),
        ) {
            Ok(()) => {
                window.set_eway_submit_status("E-way portal configuration saved.".into());
                window.set_error_message("".into());
            }
            Err(error) => window.set_eway_submit_status(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_submit_eway(move |invoice_number| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let invoice_number = invoice_number.trim().to_owned();
        if invoice_number.is_empty() {
            window.set_eway_submit_status("Enter a completed invoice number.".into());
            return;
        }
        match callback_runtime.block_on(
            callback_database.submit_eway_bill(&invoice_number, callback_user.borrow().as_deref()),
        ) {
            Ok(submission) => {
                let message = if submission.status == "submitted" {
                    format!(
                        "Submitted · e-way bill {}{}",
                        submission.eway_bill_no.unwrap_or_default(),
                        submission
                            .valid_upto
                            .map(|valid| format!(" · valid to {valid}"))
                            .unwrap_or_default()
                    )
                } else {
                    format!(
                        "Submission failed: {}",
                        submission.message.unwrap_or_default()
                    )
                };
                window.set_eway_submit_status(message.into());
            }
            Err(error) => window.set_eway_submit_status(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_cancel_eway(move |invoice_number, reason_code, remark| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let invoice_number = invoice_number.trim().to_owned();
        let Ok(reason_code) = reason_code.trim().parse::<i64>() else {
            window.set_eway_submit_status("Cancel reason must be 1-4.".into());
            return;
        };
        if invoice_number.is_empty() {
            window.set_eway_submit_status("Enter a completed invoice number.".into());
            return;
        }
        match callback_runtime.block_on(callback_database.cancel_eway_bill(
            &invoice_number,
            reason_code,
            Some(remark.trim()),
            callback_user.borrow().as_deref(),
        )) {
            Ok(action) => window.set_eway_submit_status(
                if action.status == "submitted" {
                    "E-way bill cancelled.".to_owned()
                } else {
                    format!("Cancel failed: {}", action.message.unwrap_or_default())
                }
                .into(),
            ),
            Err(error) => window.set_eway_submit_status(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_update_eway_vehicle(move |invoice_number| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let invoice_number = invoice_number.trim().to_owned();
        if invoice_number.is_empty() {
            window.set_eway_submit_status("Enter a completed invoice number.".into());
            return;
        }
        match callback_runtime.block_on(
            callback_database
                .update_eway_vehicle(&invoice_number, callback_user.borrow().as_deref()),
        ) {
            Ok(action) => window.set_eway_submit_status(
                if action.status == "submitted" {
                    "Part B vehicle updated.".to_owned()
                } else {
                    format!("Update failed: {}", action.message.unwrap_or_default())
                }
                .into(),
            ),
            Err(error) => window.set_eway_submit_status(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    window.on_load_eway(move |invoice_number| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let invoice_number = invoice_number.trim().to_owned();
        if invoice_number.is_empty() {
            window.set_eway_status("Enter a completed invoice number.".into());
            return;
        }
        match callback_runtime.block_on(callback_database.eway_transport(&invoice_number)) {
            Ok(Some(transport)) => {
                window.set_eway_transporter_id(transport.transporter_id.unwrap_or_default().into());
                window.set_eway_vehicle(transport.vehicle_number.into());
                window.set_eway_distance(transport.distance_km.to_string().into());
                window.set_eway_doc_number(
                    transport
                        .transport_document_number
                        .unwrap_or_default()
                        .into(),
                );
                window.set_eway_doc_date(
                    transport
                        .transport_document_date
                        .map(|date| date.to_iso())
                        .unwrap_or_default()
                        .into(),
                );
                window.set_eway_status("Saved Part B transport loaded.".into());
            }
            Ok(None) => {
                window.set_eway_status("No saved Part B transport for that invoice.".into())
            }
            Err(error) => window.set_eway_status(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_generate_eway(move |invoice_number| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let invoice_number = invoice_number.trim().to_owned();
        if invoice_number.is_empty() {
            window.set_eway_status("Enter a completed invoice number.".into());
            return;
        }
        let vehicle = window.get_eway_vehicle().trim().to_owned();
        let distance_text = window.get_eway_distance().trim().to_owned();
        let document_number = optional_text(&window.get_eway_doc_number());
        let document_date_text = window.get_eway_doc_date().trim().to_owned();
        let document_date = if document_date_text.is_empty() {
            None
        } else {
            match BusinessDate::parse(&document_date_text) {
                Ok(date) => Some(date),
                Err(_) => {
                    window.set_eway_status("Transport document date must be YYYY-MM-DD.".into());
                    return;
                }
            }
        };
        if document_number.is_some() != document_date.is_some() {
            window.set_eway_status(
                "Enter both the transport document number and date, or neither.".into(),
            );
            return;
        }
        if document_number.is_some() && vehicle.is_empty() && distance_text.is_empty() {
            window.set_eway_status(
                "Enter vehicle number and distance before a transport document.".into(),
            );
            return;
        }
        let transport = if vehicle.is_empty() && distance_text.is_empty() {
            None
        } else if vehicle.is_empty() || distance_text.is_empty() {
            window.set_eway_status(
                "Enter both the vehicle number and distance for Part B.".into(),
            );
            return;
        } else {
            let distance_km = match distance_text.parse::<i64>() {
                Ok(distance) => distance,
                Err(_) => {
                    window.set_eway_status("Distance must be a whole number of km.".into());
                    return;
                }
            };
            let transport = dzybills_domain::EwayTransport {
                transporter_id: optional_text(&window.get_eway_transporter_id()),
                vehicle_number: vehicle,
                distance_km,
                transport_document_number: document_number,
                transport_document_date: document_date,
            };
            if let Err(error) = transport.validate() {
                window.set_eway_status(error.to_string().into());
                return;
            }
            match callback_runtime.block_on(callback_database.save_eway_transport(
                &invoice_number,
                &transport,
                callback_user.borrow().as_deref(),
            )) {
                Ok(true) => Some(transport),
                Ok(false) => {
                    window.set_eway_status("No completed invoice with that number.".into());
                    return;
                }
                Err(error) => {
                    window.set_eway_status(error.to_string().into());
                    return;
                }
            }
        };
        match callback_runtime.block_on(callback_database.einvoice_data(&invoice_number)) {
            Ok(Some(data)) => match generate_eway_bill(&data, transport.as_ref()) {
                Ok(generated) => {
                    let file_name = format!("eway-{}.json", safe_file_name(&invoice_number));
                    match write_file("exports", &file_name, &generated.json) {
                        Ok(path) => {
                            window.set_error_message("".into());
                            window.set_eway_status(
                                format!(
                                    "E-way bill part-A draft saved {}. Add transporter and vehicle details before filing.",
                                    path.display()
                                )
                                .into(),
                            );
                        }
                        Err(message) => window.set_eway_status(message.into()),
                    }
                }
                Err(error) => window.set_eway_status(error.to_string().into()),
            },
            Ok(None) => window.set_eway_status("No completed invoice with that number.".into()),
            Err(error) => window.set_eway_status(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_import_gstr2(move |from, to, path| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let from = match resolve_date(&callback_database, &callback_runtime, &from) {
            Ok(date) => date,
            Err(message) => {
                window.set_gstr2_status(message.into());
                return;
            }
        };
        let to = match resolve_date(&callback_database, &callback_runtime, &to) {
            Ok(date) => date,
            Err(message) => {
                window.set_gstr2_status(message.into());
                return;
            }
        };
        match reconcile_gstr2_file(
            &callback_database,
            &callback_runtime,
            from,
            to,
            &path,
            callback_user.borrow().as_deref(),
        ) {
            Ok((report, path, archived_new)) => {
                window.set_gstr2_rows(ModelRc::new(VecModel::from(gstr2_rows(&report))));
                window.set_gstr2_summary(gstr2_summary(&report).into());
                window.set_gstr2_status(
                    format!(
                        "{} · {} rows · {}.",
                        report.source,
                        report.rows.len(),
                        path.display()
                    )
                    .into(),
                );
                let archive_state = if archived_new {
                    "archived as a new 2B snapshot"
                } else {
                    "already archived"
                };
                window.set_gstr2_status(
                    format!(
                        "{} | {} rows | {} | {}.",
                        report.source,
                        report.rows.len(),
                        path.display(),
                        archive_state
                    )
                    .into(),
                );
                window.set_error_message("".into());
            }
            Err(message) => {
                window.set_gstr2_summary("".into());
                window.set_gstr2_rows(ModelRc::new(VecModel::from(Vec::new())));
                window.set_gstr2_status(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_export_gstr2(move |from, to, path| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let from = match resolve_date(&callback_database, &callback_runtime, &from) {
            Ok(date) => date,
            Err(message) => {
                window.set_gstr2_status(message.into());
                return;
            }
        };
        let to = match resolve_date(&callback_database, &callback_runtime, &to) {
            Ok(date) => date,
            Err(message) => {
                window.set_gstr2_status(message.into());
                return;
            }
        };
        match reconcile_gstr2_file(
            &callback_database,
            &callback_runtime,
            from,
            to,
            &path,
            callback_user.borrow().as_deref(),
        ) {
            Ok((report, _source_path, _archived_new)) => {
                let file_name = format!(
                    "gstr2-reconciliation-{}.csv",
                    safe_file_name(&report.period)
                );
                match write_and_open("exports", &file_name, &gstr2_csv(&report)) {
                    Ok(path) => {
                        window.set_gstr2_status(
                            format!("Reconciliation CSV saved to {}.", path.display()).into(),
                        );
                        window.set_error_message("".into());
                    }
                    Err(message) => window.set_gstr2_status(message.into()),
                }
            }
            Err(message) => window.set_gstr2_status(message.into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    window.on_load_gstr2_archived(move |from, to| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let (from, to, period) =
            match resolve_gst_range(&callback_database, &callback_runtime, &from, &to) {
                Ok(range) => range,
                Err(message) => {
                    window.set_gstr2_status(message.into());
                    return;
                }
            };
        match callback_runtime.block_on(callback_database.gstr2_archived_statement(&period)) {
            Ok(Some(archived)) => match callback_runtime.block_on(
                callback_database.gstr2_reconciliation(from, to, &archived.statement),
            ) {
                Ok(report) => {
                    window.set_gstr2_rows(ModelRc::new(VecModel::from(gstr2_rows(&report))));
                    window.set_gstr2_summary(gstr2_summary(&report).into());
                    window.set_gstr2_status(
                        format!(
                            "{} | archived {} | {} rows reloaded from {} archived documents.",
                            report.source,
                            archived.meta.file_name,
                            report.rows.len(),
                            archived.meta.document_count
                        )
                        .into(),
                    );
                    window.set_error_message("".into());
                }
                Err(error) => window.set_gstr2_status(error.to_string().into()),
            },
            Ok(None) => {
                window.set_gstr2_summary("".into());
                window.set_gstr2_rows(ModelRc::new(VecModel::from(Vec::new())));
                window.set_gstr2_status(
                    format!(
                        "No archived GSTR-2B statement for {period}. Import and reconcile a file first."
                    )
                    .into(),
                );
            }
            Err(error) => window.set_gstr2_status(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    window.on_load_itc_reversals(move |from, to| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let (_, _, period) =
            match resolve_gst_range(&callback_database, &callback_runtime, &from, &to) {
                Ok(range) => range,
                Err(message) => {
                    window.set_itc_status(message.into());
                    return;
                }
            };
        match refresh_itc_reversals(&window, &callback_database, &callback_runtime, &period) {
            Ok(count) => window
                .set_itc_status(format!("Loaded {count} ITC reversal(s) for {period}.").into()),
            Err(message) => window.set_itc_status(message.into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_add_itc_reversal(
        move |from, to, supplier_gstin, invoice, reason_index, note, cgst, sgst, igst| {
            let Some(window) = weak_window.upgrade() else {
                return;
            };
            let (_, _, period) =
                match resolve_gst_range(&callback_database, &callback_runtime, &from, &to) {
                    Ok(range) => range,
                    Err(message) => {
                        window.set_itc_status(message.into());
                        return;
                    }
                };
            let Some(reason) = usize::try_from(reason_index)
                .ok()
                .and_then(|index| ItcReversalReason::ALL.get(index).copied())
            else {
                window.set_itc_status("Choose a reversal reason.".into());
                return;
            };
            let parse = |text: &str| {
                if text.trim().is_empty() {
                    Ok(Money::ZERO)
                } else {
                    Money::parse_rupees(text).map_err(|error| error.to_string())
                }
            };
            let (cgst, sgst, igst) = match (parse(&cgst), parse(&sgst), parse(&igst)) {
                (Ok(cgst), Ok(sgst), Ok(igst)) => (cgst, sgst, igst),
                _ => {
                    window.set_itc_status("Enter tax amounts as rupees, such as 120.50.".into());
                    return;
                }
            };
            let draft = ItcReversalDraft {
                period: period.clone(),
                supplier_gstin: optional_text(&supplier_gstin),
                invoice_number: optional_text(&invoice),
                document_label: invoice.trim().to_owned(),
                reason,
                note: optional_text(&note),
                cgst,
                sgst,
                igst,
            };
            match callback_runtime.block_on(
                callback_database.save_itc_reversal(&draft, callback_user.borrow().as_deref()),
            ) {
                Ok(_) => {
                    match refresh_itc_reversals(
                        &window,
                        &callback_database,
                        &callback_runtime,
                        &period,
                    ) {
                        Ok(count) => window.set_itc_status(
                            format!("ITC reversal added for {period} ({count} entries).").into(),
                        ),
                        Err(message) => window.set_itc_status(message.into()),
                    }
                }
                Err(error) => window.set_itc_status(error.to_string().into()),
            }
        },
    );

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_delete_itc_reversal(move |from, to, id| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let (_, _, period) =
            match resolve_gst_range(&callback_database, &callback_runtime, &from, &to) {
                Ok(range) => range,
                Err(message) => {
                    window.set_itc_status(message.into());
                    return;
                }
            };
        match callback_runtime
            .block_on(callback_database.delete_itc_reversal(&id, callback_user.borrow().as_deref()))
        {
            Ok(deleted) => {
                match refresh_itc_reversals(&window, &callback_database, &callback_runtime, &period)
                {
                    Ok(count) => {
                        let state = if deleted { "removed" } else { "already gone" };
                        window.set_itc_status(
                            format!("ITC reversal {state} for {period} ({count} entries).").into(),
                        );
                    }
                    Err(message) => window.set_itc_status(message.into()),
                }
            }
            Err(error) => window.set_itc_status(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    window.on_generate_einvoice(move |invoice_number| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let invoice_number = invoice_number.trim().to_owned();
        if invoice_number.is_empty() {
            window.set_einvoice_status("Enter a completed invoice number.".into());
            return;
        }
        match callback_runtime.block_on(callback_database.einvoice_data(&invoice_number)) {
            Ok(Some(data)) => match dzybills_domain::generate_einvoice(&data) {
                Ok(generated) => {
                    let file_name = format!("einvoice-{}.json", safe_file_name(&invoice_number));
                    match write_file("exports", &file_name, &generated.json) {
                        Ok(path) => {
                            window.set_error_message("".into());
                            window.set_einvoice_status(
                                format!(
                                    "IRN {} · saved {}. Offline preview only; not filed with the IRP.",
                                    generated.irn,
                                    path.display()
                                )
                                .into(),
                            );
                        }
                        Err(message) => window.set_einvoice_status(message.into()),
                    }
                }
                Err(error) => window.set_einvoice_status(error.to_string().into()),
            },
            Ok(None) => window.set_einvoice_status("No completed invoice with that number.".into()),
            Err(error) => window.set_einvoice_status(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_offers = Rc::clone(&offers);
    let callback_medicines = Rc::clone(&medicines);
    let callback_user = Rc::clone(&session_user);
    window.on_load_offers(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let actor = callback_user.borrow().clone();
        match refresh_offers(
            &window,
            &callback_database,
            &callback_runtime,
            &callback_offers,
            &callback_medicines,
            actor.as_deref(),
        ) {
            Ok(()) => {
                window.set_error_message("".into());
                if window.get_offer_from_input().trim().is_empty() {
                    if let Ok(date) = callback_runtime.block_on(callback_database.business_date()) {
                        window.set_offer_from_input(date.to_iso().into());
                        window.set_offer_to_input(date.to_iso().into());
                    }
                }
            }
            Err(message) => window.set_error_message(message.into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_offers = Rc::clone(&offers);
    let callback_medicines = Rc::clone(&medicines);
    window.on_select_offer(move |index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(record) = usize::try_from(index)
            .ok()
            .and_then(|index| callback_offers.borrow().get(index).cloned())
        else {
            window.set_offer_selection(-1);
            return;
        };
        window.set_offer_selection(i32::try_from(index).unwrap_or(-1));
        window.set_offer_name_input(record.name.clone().into());
        window.set_offer_from_input(record.starts_on.to_iso().into());
        window.set_offer_to_input(record.ends_on.to_iso().into());
        window.set_offer_active_input(record.is_active);
        let medicine_index = record
            .medicine_id
            .as_deref()
            .and_then(|id| {
                callback_medicines
                    .borrow()
                    .iter()
                    .position(|medicine| medicine.id == id)
            })
            .map_or(0, |index| i32::try_from(index + 1).unwrap_or(0));
        window.set_offer_medicine_index(medicine_index);
        match record.kind {
            OfferKind::Percent { discount_bp } => {
                window.set_offer_kind(0);
                window.set_offer_percent_input(
                    ui_support::billing_discount_label(discount_bp).into(),
                );
            }
            OfferKind::BuyGet {
                buy_units,
                free_units,
            } => {
                window.set_offer_kind(1);
                window.set_offer_buy_input(buy_units.to_string().into());
                window.set_offer_free_input(free_units.to_string().into());
            }
        }
        window.set_offer_notice("".into());
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_offers = Rc::clone(&offers);
    let callback_medicines = Rc::clone(&medicines);
    let callback_user = Rc::clone(&session_user);
    window.on_save_offer(
        move |name, selection, medicine_index, percent, buy, free, from, to, active| {
            let Some(window) = weak_window.upgrade() else {
                return;
            };
            let kind = if window.get_offer_kind() == 0 {
                match ui_support::billing_discount_bp(&percent) {
                    Ok(discount_bp) => OfferKind::Percent { discount_bp },
                    Err(message) => {
                        window.set_offer_notice(message.into());
                        return;
                    }
                }
            } else {
                let parse = |value: &str| value.trim().parse::<i64>().ok();
                match (parse(&buy), parse(&free)) {
                    (Some(buy_units), Some(free_units)) => OfferKind::BuyGet {
                        buy_units,
                        free_units,
                    },
                    _ => {
                        window.set_offer_notice("Buy and free units must be whole numbers.".into());
                        return;
                    }
                }
            };
            let (Ok(starts_on), Ok(ends_on)) =
                (BusinessDate::parse(&from), BusinessDate::parse(&to))
            else {
                window.set_offer_notice("Dates must use YYYY-MM-DD.".into());
                return;
            };
            let medicine_id = usize::try_from(medicine_index)
                .ok()
                .filter(|index| *index > 0)
                .and_then(|index| {
                    callback_medicines
                        .borrow()
                        .get(index - 1)
                        .map(|medicine| medicine.id.clone())
                });
            let draft = OfferDraft {
                name: name.to_string(),
                medicine_id,
                kind,
                starts_on,
                ends_on,
                is_active: active,
            };
            let actor = callback_user.borrow().clone();
            let result = if selection >= 0 {
                usize::try_from(selection)
                    .ok()
                    .and_then(|index| {
                        callback_offers
                            .borrow()
                            .get(index)
                            .map(|offer| offer.id.clone())
                    })
                    .ok_or_else(|| "Reload the offer list before saving.".to_owned())
                    .and_then(|id| {
                        callback_runtime
                            .block_on(callback_database.update_offer(&id, &draft, actor.as_deref()))
                            .map_err(|error| error.to_string())
                    })
            } else {
                callback_runtime
                    .block_on(callback_database.create_offer(&draft, actor.as_deref()))
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            };
            match result {
                Ok(()) => {
                    window.set_error_message("".into());
                    window.set_offer_notice("Offer saved.".into());
                    window.set_offer_selection(-1);
                    if let Err(message) = refresh_offers(
                        &window,
                        &callback_database,
                        &callback_runtime,
                        &callback_offers,
                        &callback_medicines,
                        actor.as_deref(),
                    ) {
                        window.set_error_message(message.into());
                    }
                }
                Err(message) => window.set_offer_notice(message.into()),
            }
        },
    );

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    window.on_reset_offer(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        window.set_offer_selection(-1);
        window.set_offer_name_input("".into());
        window.set_offer_kind(0);
        window.set_offer_medicine_index(0);
        window.set_offer_percent_input("".into());
        window.set_offer_buy_input("".into());
        window.set_offer_free_input("".into());
        window.set_offer_active_input(true);
        window.set_offer_notice("".into());
        if let Ok(date) = callback_runtime.block_on(callback_database.business_date()) {
            window.set_offer_from_input(date.to_iso().into());
            window.set_offer_to_input(date.to_iso().into());
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_doctors = Rc::clone(&doctors);
    let callback_billing_doctors = Rc::clone(&billing_doctors);
    window.on_load_doctors(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        match refresh_doctors(
            &window,
            &callback_database,
            &callback_runtime,
            &callback_doctors,
            &callback_billing_doctors,
        ) {
            Ok(()) => {
                window.set_error_message("".into());
                window.invoke_reset_doctor();
            }
            Err(message) => window.set_error_message(message.into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_doctors = Rc::clone(&doctors);
    window.on_select_doctor(move |index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(record) = usize::try_from(index)
            .ok()
            .and_then(|index| callback_doctors.borrow().get(index).cloned())
        else {
            window.set_doctor_selection(-1);
            return;
        };
        window.set_doctor_selection(i32::try_from(index).unwrap_or(-1));
        window.set_doctor_name_input(record.name.into());
        window.set_doctor_registration_input(record.registration_number.into());
        window.set_doctor_specialty_input(record.specialty.into());
        window.set_doctor_phone_input(record.phone.into());
        window.set_doctor_commission_input(doctor_commission_label(record.commission_bp).into());
        window.set_doctor_active_input(record.is_active);
        window.set_doctor_notice("".into());
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_doctors = Rc::clone(&doctors);
    let callback_billing_doctors = Rc::clone(&billing_doctors);
    let callback_user = Rc::clone(&session_user);
    window.on_save_doctor(
        move |name, registration, specialty, phone, commission, active| {
            let Some(window) = weak_window.upgrade() else {
                return;
            };
            let commission_bp = match ui_support::billing_discount_bp(&commission) {
                Ok(basis_points) => basis_points,
                Err(_) => {
                    window.set_doctor_notice("Enter commission as 0–50%, e.g. 5 or 7.5.".into());
                    return;
                }
            };
            let draft = DoctorDraft {
                name: name.to_string(),
                registration_number: registration.to_string(),
                specialty: specialty.to_string(),
                phone: phone.to_string(),
                commission_bp,
                is_active: active,
            };
            let actor = callback_user.borrow().clone();
            let selection = window.get_doctor_selection();
            let result = if selection >= 0 {
                usize::try_from(selection)
                    .ok()
                    .and_then(|index| {
                        callback_doctors
                            .borrow()
                            .get(index)
                            .map(|doctor| doctor.id.clone())
                    })
                    .ok_or_else(|| "Reload the doctor list before saving.".to_owned())
                    .and_then(|id| {
                        callback_runtime
                            .block_on(callback_database.update_doctor(
                                &id,
                                &draft,
                                actor.as_deref(),
                            ))
                            .map_err(|error| doctor_error_message(&error))
                    })
            } else {
                callback_runtime
                    .block_on(callback_database.create_doctor(&draft, actor.as_deref()))
                    .map(|_| ())
                    .map_err(|error| doctor_error_message(&error))
            };
            match result {
                Ok(()) => {
                    window.set_error_message("".into());
                    window.set_doctor_notice("Doctor saved.".into());
                    window.set_doctor_selection(-1);
                    if let Err(message) = refresh_doctors(
                        &window,
                        &callback_database,
                        &callback_runtime,
                        &callback_doctors,
                        &callback_billing_doctors,
                    ) {
                        window.set_error_message(message.into());
                    }
                }
                Err(message) => window.set_doctor_notice(message.into()),
            }
        },
    );

    let weak_window = window.as_weak();
    window.on_reset_doctor(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        window.set_doctor_selection(-1);
        window.set_doctor_name_input("".into());
        window.set_doctor_registration_input("".into());
        window.set_doctor_specialty_input("".into());
        window.set_doctor_phone_input("".into());
        window.set_doctor_commission_input("".into());
        window.set_doctor_active_input(true);
        window.set_doctor_notice("".into());
        window.set_doctor_payout_amount("".into());
        window.set_doctor_payout_mode(0);
        window.set_doctor_payout_reference("".into());
        window.set_doctor_payout_note("".into());
        window.set_doctor_payout_notice("".into());
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_doctors = Rc::clone(&doctors);
    let callback_billing_doctors = Rc::clone(&billing_doctors);
    let callback_user = Rc::clone(&session_user);
    window.on_pay_doctor(move |amount, mode_index, reference, note| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(doctor_id) = usize::try_from(window.get_doctor_selection())
            .ok()
            .and_then(|index| {
                callback_doctors
                    .borrow()
                    .get(index)
                    .map(|doctor| doctor.id.clone())
            })
        else {
            window.set_doctor_payout_notice("Select a doctor in the table first.".into());
            return;
        };
        let Ok(amount) = Money::parse_rupees(amount.trim()) else {
            window.set_doctor_payout_notice("Enter the payout in rupees, e.g. 250.".into());
            return;
        };
        let Ok(paid_on) = callback_runtime.block_on(callback_database.business_date()) else {
            window.set_doctor_payout_notice("Unable to read the business date.".into());
            return;
        };
        let amount_paid = amount;
        let draft = DoctorPayoutDraft {
            doctor_id,
            amount,
            mode: doctor_payout_mode_from_index(mode_index),
            reference: optional_text(&reference),
            note: optional_text(&note),
            paid_on,
        };
        let actor = callback_user.borrow().clone();
        match callback_runtime
            .block_on(callback_database.record_doctor_payout(&draft, actor.as_deref()))
        {
            Ok(_payment) => {
                window.set_error_message("".into());
                window.set_doctor_payout_notice(
                    format!("Payout of {} recorded.", money_text(amount_paid)).into(),
                );
                window.set_doctor_payout_amount("".into());
                window.set_doctor_payout_reference("".into());
                window.set_doctor_payout_note("".into());
                if let Err(message) = refresh_doctors(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_doctors,
                    &callback_billing_doctors,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => window.set_doctor_payout_notice(doctor_error_message(&error).into()),
        }
    });

    let weak_window = window.as_weak();
    window.on_clear_customer_statement(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        clear_customer_statement(&window);
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_branches = Rc::clone(&branches);
    let callback_user = Rc::clone(&session_user);
    window.on_load_cross_report(move |from, to, branch_index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        window.set_report_busy(true);
        window.set_report_error("".into());
        let branch_id = usize::try_from(branch_index)
            .ok()
            .filter(|index| *index > 0)
            .and_then(|index| {
                callback_branches
                    .borrow()
                    .get(index - 1)
                    .map(|branch| branch.id.clone())
            });
        let filter =
            match report_filter(&callback_database, &callback_runtime, &from, &to, branch_id) {
                Ok(filter) => filter,
                Err(message) => {
                    window.set_report_busy(false);
                    window.set_report_error(message.clone().into());
                    window.set_status_message("".into());
                    window.set_error_message(message.into());
                    return;
                }
            };
        let actor = callback_user.borrow().clone();
        match load_cross_report_view(
            &window,
            &callback_database,
            &callback_runtime,
            &filter,
            actor.as_deref(),
        ) {
            Ok(report) => {
                window.set_report_busy(false);
                window.set_report_error("".into());
                window.set_report_loaded(true);
                window.set_error_message("".into());
                window.set_status_message(
                    format!(
                        "Report loaded: {} completed bills across {} branch(es).",
                        report.consolidated_sales.invoice_count,
                        report.sales_by_branch.len()
                    )
                    .into(),
                );
            }
            Err(message) => {
                window.set_report_busy(false);
                window.set_report_error(message.clone().into());
                window.set_status_message("".into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_branches = Rc::clone(&branches);
    let callback_user = Rc::clone(&session_user);
    window.on_export_cross_report(move |from, to, branch_index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        window.set_report_busy(true);
        window.set_report_error("".into());
        let branch_id = usize::try_from(branch_index)
            .ok()
            .filter(|index| *index > 0)
            .and_then(|index| {
                callback_branches
                    .borrow()
                    .get(index - 1)
                    .map(|branch| branch.id.clone())
            });
        let filter =
            match report_filter(&callback_database, &callback_runtime, &from, &to, branch_id) {
                Ok(filter) => filter,
                Err(message) => {
                    window.set_report_busy(false);
                    window.set_report_error(message.clone().into());
                    window.set_status_message("".into());
                    window.set_error_message(message.into());
                    return;
                }
            };
        let actor = callback_user.borrow().clone();
        match callback_runtime
            .block_on(callback_database.cross_branch_report(&filter, actor.as_deref()))
        {
            Ok(report) => match write_and_open(
                "exports",
                &format!(
                    "branch-report-{}-to-{}.csv",
                    safe_file_name(&report.filter.from.to_iso()),
                    safe_file_name(&report.filter.to.to_iso())
                ),
                &reports_csv(&report),
            ) {
                Ok(path) => {
                    window.set_report_busy(false);
                    window.set_error_message("".into());
                    window.set_status_message(
                        format!("Report export saved to {} and opened.", path.display()).into(),
                    );
                }
                Err(message) => {
                    window.set_report_busy(false);
                    window.set_report_error(message.clone().into());
                    window.set_error_message(message.into());
                }
            },
            Err(error) => {
                let message = report_error_message(&error);
                window.set_report_busy(false);
                window.set_report_error(message.clone().into());
                window.set_status_message("".into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_branches = Rc::clone(&branches);
    let callback_user = Rc::clone(&session_user);
    window.on_export_trading(move |from, to, branch_index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        window.set_report_busy(true);
        window.set_report_error("".into());
        let branch_id = usize::try_from(branch_index)
            .ok()
            .filter(|index| *index > 0)
            .and_then(|index| {
                callback_branches
                    .borrow()
                    .get(index - 1)
                    .map(|branch| branch.id.clone())
            });
        let filter =
            match report_filter(&callback_database, &callback_runtime, &from, &to, branch_id) {
                Ok(filter) => filter,
                Err(message) => {
                    window.set_report_busy(false);
                    window.set_report_error(message.clone().into());
                    window.set_status_message("".into());
                    window.set_error_message(message.into());
                    return;
                }
            };
        let actor = callback_user.borrow().clone();
        match callback_runtime.block_on(callback_database.trading_report(&filter, actor.as_deref()))
        {
            Ok(report) => match write_and_open(
                "exports",
                &format!(
                    "trading-report-{}-to-{}.csv",
                    safe_file_name(&report.filter.from.to_iso()),
                    safe_file_name(&report.filter.to.to_iso())
                ),
                &trading_report_csv(&report),
            ) {
                Ok(path) => {
                    window.set_report_busy(false);
                    window.set_error_message("".into());
                    window.set_status_message(
                        format!(
                            "Trading report export saved to {} and opened.",
                            path.display()
                        )
                        .into(),
                    );
                }
                Err(message) => {
                    window.set_report_busy(false);
                    window.set_report_error(message.clone().into());
                    window.set_error_message(message.into());
                }
            },
            Err(error) => {
                let message = report_error_message(&error);
                window.set_report_busy(false);
                window.set_report_error(message.clone().into());
                window.set_status_message("".into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_load_audit(move |actor, action, entity_type, entity_id, from, to| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        window.set_audit_busy(true);
        window.set_audit_loaded(false);
        window.set_audit_error("".into());
        window.set_audit_selection(-1);
        let filter = match audit_filter(
            &callback_database,
            &callback_runtime,
            &actor,
            &action,
            &entity_type,
            &entity_id,
            &from,
            &to,
        ) {
            Ok(filter) => filter,
            Err(message) => {
                window.set_status_message("".into());
                window.set_audit_busy(false);
                window.set_audit_error(message.clone().into());
                window.set_error_message(message.into());
                return;
            }
        };
        let user = callback_user.borrow().clone();
        match load_audit_view(
            &window,
            &callback_database,
            &callback_runtime,
            &filter,
            user.as_deref(),
        ) {
            Ok(count) => {
                window.set_error_message("".into());
                window.set_status_message(format!("Loaded {count} audit event(s).").into());
            }
            Err(message) => {
                window.set_status_message("".into());
                window.set_audit_busy(false);
                window.set_audit_loaded(false);
                window.set_audit_error(message.clone().into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    window.on_export_audit(move |actor, action, entity_type, entity_id, from, to| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let filter = match audit_filter(
            &callback_database,
            &callback_runtime,
            &actor,
            &action,
            &entity_type,
            &entity_id,
            &from,
            &to,
        ) {
            Ok(filter) => filter,
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
                return;
            }
        };
        let user = callback_user.borrow().clone();
        match callback_runtime.block_on(callback_database.audit_entries(&filter, user.as_deref())) {
            Ok(entries) => {
                match write_and_open("exports", "audit-log.csv", &audit_entries_csv(&entries)) {
                    Ok(path) => {
                        window.set_error_message("".into());
                        window.set_status_message(
                            format!("Audit export saved to {} and opened.", path.display()).into(),
                        );
                    }
                    Err(message) => window.set_error_message(message.into()),
                }
            }
            Err(error) => {
                window.set_status_message("".into());
                window.set_error_message(audit_error_message(&error).into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    let callback_conflicts = Rc::clone(&sync_conflicts);
    window.on_refresh_sync(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let actor = callback_user.borrow().clone();
        match refresh_sync_view(
            &window,
            &callback_database,
            &callback_runtime,
            actor.as_deref(),
            &callback_conflicts,
        ) {
            Ok(()) => {
                window.set_error_message("".into());
                window.set_status_message("Sync status refreshed.".into());
            }
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_user = Rc::clone(&session_user);
    let callback_conflicts = Rc::clone(&sync_conflicts);
    window.on_resolve_sync_conflict(move |conflict_index, resolution_index, merged_payload| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let conflict = usize::try_from(conflict_index)
            .ok()
            .and_then(|index| callback_conflicts.borrow().get(index).cloned());
        let Some(conflict) = conflict else {
            window.set_status_message("".into());
            window.set_error_message("Choose a conflict to resolve.".into());
            return;
        };
        let resolution = match resolution_index {
            1 => SyncConflictResolution::Remote,
            2 => SyncConflictResolution::Merged,
            _ => SyncConflictResolution::Local,
        };
        let merged_payload = optional_text(&merged_payload);
        let actor = callback_user.borrow().clone();
        match callback_runtime.block_on(callback_database.resolve_sync_conflict(
            &conflict.id,
            resolution,
            merged_payload.as_deref(),
            actor.as_deref(),
        )) {
            Ok(()) => {
                window.set_error_message("".into());
                window.set_status_message("Sync conflict resolution recorded.".into());
                if let Err(message) = refresh_sync_view(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    actor.as_deref(),
                    &callback_conflicts,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => window.set_error_message(sync_error_message(&error).into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_branches = Rc::clone(&branches);
    let callback_user = Rc::clone(&session_user);
    window.on_add_branch(
        move |name, address, state, gstin, invoice_prefix, drug_license_number| {
            let Some(window) = weak_window.upgrade() else {
                return;
            };
            let actor = callback_user.borrow().clone();
            let draft = BranchDraft {
                name: name.to_string(),
                address: address.to_string(),
                state: state.to_string(),
                gstin: optional_text(&gstin),
                drug_license_number: optional_text(&drug_license_number),
                invoice_prefix: invoice_prefix.to_string(),
            };
            let terminal = TerminalDraft {
                name: format!("{} POS 01", draft.name.trim()),
                code: format!("POS-{:02}", callback_branches.borrow().len() + 2),
            };

            match callback_runtime.block_on(callback_database.create_branch(
                &draft,
                &terminal,
                actor.as_deref(),
            )) {
                Ok(branch) => {
                    window.set_error_message("".into());
                    window.set_status_message(
                        format!("Branch {} created with {}.", branch.name, terminal.name).into(),
                    );
                    if let Err(message) = refresh_branches(
                        &window,
                        &callback_database,
                        &callback_runtime,
                        &callback_branches,
                    ) {
                        window.set_error_message(message.into());
                    }
                }
                Err(error) => {
                    window.set_status_message("".into());
                    window.set_error_message(branch_error_message(&error).into());
                }
            }
        },
    );

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_customers = Rc::clone(&customers);
    window.on_load_customers(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if let Err(message) = refresh_customers(
            &window,
            &callback_database,
            &callback_runtime,
            &callback_customers,
        ) {
            window.set_error_message(message.into());
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_billing_customers = Rc::clone(&billing_customers);
    let callback_user = Rc::clone(&session_user);
    window.on_search_billing_customers(move |query| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Ok(records) = callback_runtime.block_on(callback_database.customer_outstandings(true))
        else {
            window.set_error_message("Could not load customer accounts.".into());
            return;
        };
        let needle = query.trim().to_lowercase();
        let mut matches: Vec<CustomerOutstanding> = records
            .into_iter()
            .filter(|customer| {
                needle.is_empty()
                    || customer.name.to_lowercase().contains(&needle)
                    || customer.phone.contains(&needle)
            })
            .collect();
        matches.truncate(8);
        let choices = matches
            .iter()
            .map(|customer| billing_customer_choice(customer).into())
            .collect::<Vec<slint::SharedString>>();
        window.set_billing_customer_choices(ModelRc::new(VecModel::from(choices)));
        window.set_billing_customer_index(if matches.is_empty() { -1 } else { 0 });
        window.set_loyalty_redeem("".into());
        if let Some(first) = matches.first() {
            let actor = callback_user.borrow().clone();
            if let Ok(points) = callback_runtime.block_on(
                callback_database.customer_loyalty_points(&first.customer_id, actor.as_deref()),
            ) {
                window.set_loyalty_balance(points.to_string().into());
            }
        } else {
            window.set_loyalty_balance("—".into());
        }
        *callback_billing_customers.borrow_mut() = matches;
        apply_loyalty_display(&window);
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_billing_customers = Rc::clone(&billing_customers);
    let callback_user = Rc::clone(&session_user);
    window.on_billing_customer_selected(move |value| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let customer = callback_billing_customers
            .borrow()
            .iter()
            .find(|customer| billing_customer_choice(customer) == value.as_str())
            .cloned();
        window.set_loyalty_redeem("".into());
        let Some(customer) = customer else {
            window.set_loyalty_balance("—".into());
            window.set_billing_account_type("Retail account".into());
            apply_loyalty_display(&window);
            window.invoke_recalculate_bill();
            return;
        };
        let actor = callback_user.borrow().clone();
        window.set_billing_account_type(
            if customer.kind == CustomerKind::Wholesale {
                format!("Wholesale · {}% trade", customer.trade_discount_bp / 100)
            } else {
                "Retail account".to_owned()
            }
            .into(),
        );
        match callback_runtime.block_on(
            callback_database.customer_loyalty_points(&customer.customer_id, actor.as_deref()),
        ) {
            Ok(points) => {
                window.set_loyalty_balance(points.to_string().into());
                window.set_error_message("".into());
            }
            Err(error) => window.set_error_message(error.to_string().into()),
        }
        apply_loyalty_display(&window);
        window.invoke_recalculate_bill();
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_bill = Rc::clone(&bill_lines);
    let callback_billing_customers = Rc::clone(&billing_customers);
    window.on_recalculate_bill(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let cart = callback_bill.borrow().clone();
        if cart.is_empty() {
            return;
        }
        let customer_id = usize::try_from(window.get_billing_customer_index())
            .ok()
            .and_then(|index| {
                callback_billing_customers
                    .borrow()
                    .get(index)
                    .map(|customer| customer.customer_id.clone())
            });
        let draft = InvoiceDraft {
            tenders: Vec::new(),
            customer_id,
            customer_name: optional_text(&window.get_bill_customer()),
            customer_phone: optional_text(&window.get_bill_mobile()),
            patient_address: optional_text(&window.get_bill_address()),
            doctor_name: optional_text(&window.get_bill_doctor()),
            prescriber_registration_number: optional_text(&window.get_bill_registration()),
            prescription_number: optional_text(&window.get_bill_prescription()),
            payment_mode: PaymentMode::Cash,
            lines: cart
                .iter()
                .map(|line| SaleLineDraft {
                    medicine_id: line.medicine_id.clone(),
                    units: line.units,
                    discount_bp: line.discount_bp,
                })
                .collect(),
        };
        let supply = supply_details_from_window(&window);
        match callback_runtime
            .block_on(callback_database.quote_invoice_with_supply(&draft, 0, &supply))
        {
            Ok(quote) => {
                apply_bill(&window, &cart, &quote);
                window.set_error_message("".into());
            }
            Err(error) => window.set_error_message(invoice_error_message(&error).into()),
        }
    });

    let weak_window = window.as_weak();
    window.on_apply_loyalty_points(move |text| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let points = match text.trim().parse::<i64>() {
            Ok(points) if points >= 0 => points,
            _ => {
                window.set_error_message("Loyalty points must be a whole number.".into());
                return;
            }
        };
        let balance = window
            .get_loyalty_balance()
            .trim()
            .parse::<i64>()
            .unwrap_or(0);
        let subtotal = i64::from(window.get_bill_subtotal_paise().max(0));
        let points = points.min(balance).min(subtotal / 100);
        window.set_loyalty_redeem(points.to_string().into());
        window.set_error_message("".into());
        apply_loyalty_display(&window);
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_customers = Rc::clone(&customers);
    window.on_select_customer(move |index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(index) = usize::try_from(index).ok() else {
            window.set_customer_selection(-1);
            return;
        };
        let Some(record) = callback_customers.borrow().get(index).cloned() else {
            window.set_customer_selection(-1);
            return;
        };
        window.set_customer_selection(i32::try_from(index).unwrap_or(-1));
        window.set_customer_name_input(record.name.clone().into());
        window.set_customer_phone_input(record.phone.clone().into());
        window.set_customer_address_input("".into());
        window.set_customer_gstin_input("".into());
        window.set_customer_notice("".into());
        // The outstanding list carries only what the table shows; the address
        // and GSTIN come from the full master record for editing.
        if let Ok(Some(full)) =
            callback_runtime.block_on(callback_database.customer(&record.customer_id))
        {
            window.set_customer_address_input(full.address.unwrap_or_default().into());
            window.set_customer_gstin_input(full.gstin.unwrap_or_default().into());
            window.set_customer_kind_index(if full.kind == CustomerKind::Wholesale {
                1
            } else {
                0
            });
            window.set_customer_trade_input(
                if full.kind == CustomerKind::Wholesale {
                    format!("{}", full.trade_discount_bp as f64 / 100.0)
                } else {
                    String::new()
                }
                .into(),
            );
            window.set_customer_credit_limit_input(
                full.credit_limit
                    .map(|limit| money_text(limit).trim_start_matches('₹').to_owned())
                    .unwrap_or_default()
                    .into(),
            );
            window.set_customer_minimum_input(
                full.minimum_order
                    .map(|value| money_text(value).trim_start_matches('₹').to_owned())
                    .unwrap_or_default()
                    .into(),
            );
        }
        if let Err(message) = load_customer_statement(
            &window,
            &callback_database,
            &callback_runtime,
            &record.customer_id,
            0,
        ) {
            window.set_error_message(message.into());
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_customers = Rc::clone(&customers);
    window.on_save_customer(
        move |name, phone, address, gstin, kind_index, trade, credit_limit, minimum_order| {
            let Some(window) = weak_window.upgrade() else {
                return;
            };
            let trade_discount_bp = if kind_index == 1 {
                match ui_support::billing_discount_bp(&trade) {
                    Ok(value) => value,
                    Err(_) => {
                        window.set_customer_notice(
                            "Trade discount must be 0–50%, e.g. 5 or 7.5.".into(),
                        );
                        return;
                    }
                }
            } else {
                0
            };
            let credit_limit = if credit_limit.trim().is_empty() {
                None
            } else {
                match Money::parse_rupees(credit_limit.trim()) {
                    Ok(value) => Some(value),
                    Err(_) => {
                        window.set_customer_notice("Credit limit must be rupees.".into());
                        return;
                    }
                }
            };
            let minimum_order = if minimum_order.trim().is_empty() {
                None
            } else {
                match Money::parse_rupees(minimum_order.trim()) {
                    Ok(value) => Some(value),
                    Err(_) => {
                        window.set_customer_notice("Wholesale minimum must be rupees.".into());
                        return;
                    }
                }
            };
            let draft = CustomerDraft {
                name: name.to_string(),
                phone: phone.to_string(),
                address: optional_text(&address),
                gstin: optional_text(&gstin),
                kind: if kind_index == 1 {
                    CustomerKind::Wholesale
                } else {
                    CustomerKind::Retail
                },
                trade_discount_bp,
                credit_limit,
                minimum_order,
                is_active: true,
            };
            let selected = usize::try_from(window.get_customer_selection())
                .ok()
                .and_then(|index| callback_customers.borrow().get(index).cloned());

            let result =
                if let Some(existing) = selected {
                    // Preserve the account's current active flag; this form does not
                    // manage deactivation.
                    let is_active = callback_runtime
                        .block_on(callback_database.customer(&existing.customer_id))
                        .ok()
                        .flatten()
                        .is_none_or(|record| record.is_active);
                    callback_runtime.block_on(callback_database.update_customer(
                        &existing.customer_id,
                        &CustomerDraft { is_active, ..draft },
                    ))
                } else {
                    callback_runtime
                        .block_on(callback_database.create_customer(&draft))
                        .map(|_| ())
                };

            match result {
                Ok(()) => {
                    window.set_error_message("".into());
                    window.set_customer_notice("Customer saved.".into());
                    window.set_customer_selection(-1);
                    clear_customer_statement(&window);
                    window.set_customer_name_input("".into());
                    window.set_customer_phone_input("".into());
                    window.set_customer_address_input("".into());
                    window.set_customer_gstin_input("".into());
                    window.set_customer_kind_index(0);
                    window.set_customer_trade_input("".into());
                    window.set_customer_credit_limit_input("".into());
                    if let Err(message) = refresh_customers(
                        &window,
                        &callback_database,
                        &callback_runtime,
                        &callback_customers,
                    ) {
                        window.set_error_message(message.into());
                    }
                }
                Err(error) => window.set_error_message(error.to_string().into()),
            }
        },
    );

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_customers = Rc::clone(&customers);
    let callback_user = Rc::clone(&session_user);
    window.on_record_customer_payment(move |amount, note| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(customer) = usize::try_from(window.get_customer_selection())
            .ok()
            .and_then(|index| callback_customers.borrow().get(index).cloned())
        else {
            window.set_error_message("Select a customer before recording a payment.".into());
            return;
        };
        let Ok(amount) = Money::parse_rupees(amount.trim()) else {
            window.set_error_message(
                "Enter the payment as rupees, for example 250 or 250.50.".into(),
            );
            return;
        };
        let note = optional_text(&note);
        let actor = callback_user.borrow().clone();
        match callback_runtime.block_on(callback_database.record_customer_payment(
            &customer.customer_id,
            amount,
            note.as_deref(),
            actor.as_deref(),
        )) {
            Ok(()) => {
                window.set_error_message("".into());
                window.set_customer_notice(
                    format!("Recorded {} for {}.", money_text(amount), customer.name).into(),
                );
                window.set_customer_payment_amount("".into());
                window.set_customer_payment_note("".into());
                if let Err(message) = refresh_customers(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_customers,
                ) {
                    window.set_error_message(message.into());
                }
                if let Some(index) = callback_customers
                    .borrow()
                    .iter()
                    .position(|row| row.customer_id == customer.customer_id)
                {
                    window.set_customer_selection(i32::try_from(index).unwrap_or(-1));
                }
                let _ = load_customer_statement(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &customer.customer_id,
                    0,
                );
            }
            Err(error) => window.set_error_message(error.to_string().into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_customers = Rc::clone(&customers);
    window.on_load_customer_statement(move |page| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(customer) = usize::try_from(window.get_customer_selection())
            .ok()
            .and_then(|index| callback_customers.borrow().get(index).cloned())
        else {
            return;
        };
        if let Err(message) = load_customer_statement(
            &window,
            &callback_database,
            &callback_runtime,
            &customer.customer_id,
            u32::try_from(page).unwrap_or(0),
        ) {
            window.set_error_message(message.into());
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_customers = Rc::clone(&customers);
    window.on_prev_customer_statement(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(customer) = usize::try_from(window.get_customer_selection())
            .ok()
            .and_then(|index| callback_customers.borrow().get(index).cloned())
        else {
            return;
        };
        let page = u32::try_from(window.get_customer_ledger_page().saturating_sub(1)).unwrap_or(0);
        let _ = load_customer_statement(
            &window,
            &callback_database,
            &callback_runtime,
            &customer.customer_id,
            page,
        );
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_customers = Rc::clone(&customers);
    window.on_next_customer_statement(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let Some(customer) = usize::try_from(window.get_customer_selection())
            .ok()
            .and_then(|index| callback_customers.borrow().get(index).cloned())
        else {
            return;
        };
        let page = u32::try_from(window.get_customer_ledger_page() + 1).unwrap_or(0);
        let _ = load_customer_statement(
            &window,
            &callback_database,
            &callback_runtime,
            &customer.customer_id,
            page,
        );
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_branches = Rc::clone(&branches);
    let callback_medicines = Rc::clone(&medicines);
    let callback_suppliers = Rc::clone(&suppliers);
    let callback_orders = Rc::clone(&purchase_orders);
    let callback_audits = Rc::clone(&stock_audits);
    let callback_doctors = Rc::clone(&doctors);
    let callback_billing_doctors = Rc::clone(&billing_doctors);
    let callback_transfer_cart = Rc::clone(&transfer_cart);
    let callback_user = Rc::clone(&session_user);
    window.on_switch_branch(move |branch_index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        if window.get_sync_busy() {
            window.set_error_message(
                "Wait for remote sync to finish before switching branches.".into(),
            );
            return;
        }
        if window.get_purchase_busy() || window.get_mobile_review_busy() {
            window.set_error_message(
                "Wait for purchase work to finish before switching branches.".into(),
            );
            return;
        }
        let branch = usize::try_from(branch_index)
            .ok()
            .and_then(|index| callback_branches.borrow().get(index).cloned());
        let Some(branch) = branch else {
            window.set_status_message("".into());
            window.set_error_message("Choose a branch first.".into());
            return;
        };
        let actor = callback_user.borrow().clone();

        match callback_runtime.block_on(callback_database.switch_branch(
            &branch.id,
            None,
            actor.as_deref(),
        )) {
            Ok(active) => {
                window.invoke_reset_purchasing();
                window.invoke_reset_mobile();
                window.set_error_message("".into());
                window.set_status_message(format!("Switched to {}.", active.branch_name).into());
                if let Err(message) = refresh_branches(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_branches,
                ) {
                    window.set_error_message(message.into());
                }
                if let Err(message) = refresh_after_branch_switch(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_medicines,
                    &callback_suppliers,
                    &callback_orders,
                    &callback_audits,
                ) {
                    window.set_error_message(message.into());
                }
                window.set_billing_doctor_index(0);
                if let Err(message) = refresh_doctors(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_doctors,
                    &callback_billing_doctors,
                ) {
                    window.set_error_message(message.into());
                }
                window.invoke_reset_doctor();
                callback_transfer_cart.borrow_mut().clear();
                apply_transfer_cart(&window, &[]);
                window.set_transfer_notice("".into());
                window.set_transfer_error("".into());
                window.invoke_load_transfers();
            }
            Err(error) => {
                window.set_status_message("".into());
                window.set_error_message(branch_error_message(&error).into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_branches = Rc::clone(&branches);
    let callback_user = Rc::clone(&session_user);
    window.on_add_terminal(move |branch_index, name, code| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let branch = usize::try_from(branch_index)
            .ok()
            .and_then(|index| callback_branches.borrow().get(index).cloned());
        let Some(branch) = branch else {
            window.set_status_message("".into());
            window.set_error_message("Choose a branch first.".into());
            return;
        };
        let actor = callback_user.borrow().clone();
        let draft = TerminalDraft {
            name: name.to_string(),
            code: code.to_string(),
        };

        match callback_runtime.block_on(callback_database.create_terminal(
            &branch.id,
            &draft,
            actor.as_deref(),
        )) {
            Ok(terminal) => {
                window.set_error_message("".into());
                window.set_status_message(
                    format!("Terminal {} added to {}.", terminal.code, branch.name).into(),
                );
            }
            Err(error) => {
                window.set_status_message("".into());
                window.set_error_message(branch_error_message(&error).into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_medicines = Rc::clone(&medicines);
    let callback_audits = Rc::clone(&stock_audits);
    let callback_user = Rc::clone(&session_user);
    window.on_post_audit(move |medicine_index, batch_number, counted, notes| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let medicine = usize::try_from(medicine_index)
            .ok()
            .and_then(|index| callback_medicines.borrow().get(index).cloned());
        let Some(medicine) = medicine else {
            window.set_status_message("".into());
            window.set_error_message("Choose a medicine to audit.".into());
            return;
        };
        let counted = match parse_count(&counted, "Counted units") {
            Ok(counted) => counted,
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
                return;
            }
        };
        let draft = StockAuditDraft {
            date: match resolve_date(&callback_database, &callback_runtime, "") {
                Ok(date) => date,
                Err(message) => {
                    window.set_status_message("".into());
                    window.set_error_message(message.into());
                    return;
                }
            },
            notes: optional_text(&notes),
            lines: vec![StockAuditLineDraft {
                medicine_id: medicine.id,
                batch_number: batch_number.to_string(),
                counted_units: counted,
            }],
        };
        let actor = callback_user.borrow().clone();

        match callback_runtime
            .block_on(callback_database.create_stock_audit(&draft, actor.as_deref()))
        {
            Ok(audit) => {
                window.set_error_message("".into());
                window.set_status_message(
                    format!(
                        "Stock audit recorded: {} batches, variance {}.",
                        audit.line_count,
                        variance_text(audit.total_variance)
                    )
                    .into(),
                );
                if let Err(message) = refresh_inventory(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_medicines,
                ) {
                    window.set_error_message(message.into());
                }
                if let Err(message) = refresh_stock_audits(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_audits,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => {
                window.set_status_message("".into());
                window.set_error_message(inventory_error_message(&error).into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_suppliers = Rc::clone(&suppliers);
    let callback_user = Rc::clone(&session_user);
    window.on_pay_supplier(
        move |supplier_index, amount, mode_index, reference, paid_on| {
            let Some(window) = weak_window.upgrade() else {
                return;
            };
            let supplier = usize::try_from(supplier_index)
                .ok()
                .and_then(|index| callback_suppliers.borrow().get(index).cloned());
            let Some(supplier) = supplier else {
                window.set_status_message("".into());
                window.set_error_message("Add and choose a supplier first.".into());
                return;
            };
            let amount = match Money::parse_rupees(&amount) {
                Ok(amount) => amount,
                Err(error) => {
                    window.set_status_message("".into());
                    window.set_error_message(error.to_string().into());
                    return;
                }
            };
            let paid_on = match resolve_date(&callback_database, &callback_runtime, &paid_on) {
                Ok(date) => date,
                Err(message) => {
                    window.set_status_message("".into());
                    window.set_error_message(message.into());
                    return;
                }
            };
            let draft = SupplierPaymentDraft {
                supplier_id: supplier.id,
                purchase_order_id: None,
                amount,
                mode: supplier_payment_mode_from_index(mode_index),
                reference: optional_text(&reference),
                paid_on,
                notes: None,
            };
            let actor = callback_user.borrow().clone();

            match callback_runtime
                .block_on(callback_database.record_supplier_payment(&draft, actor.as_deref()))
            {
                Ok(payment) => {
                    window.set_error_message("".into());
                    window.set_status_message(
                        format!(
                            "Payment of {} to {} recorded.",
                            money_text(payment.amount),
                            payment.supplier_name
                        )
                        .into(),
                    );
                }
                Err(error) => {
                    window.set_status_message("".into());
                    window.set_error_message(purchasing_error_message(&error).into());
                }
            }
        },
    );

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_medicines = Rc::clone(&medicines);
    window.on_import_medicines(move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };

        match import_medicines_file(&callback_database, &callback_runtime) {
            Ok(ImportOutcome::Template(path)) => {
                window.set_error_message("".into());
                window.set_status_message(
                    format!(
                        "Import template created at {}. Fill the rows, save, then import again.",
                        path.display()
                    )
                    .into(),
                );
            }
            Ok(ImportOutcome::Imported(0)) => {
                window.set_error_message("".into());
                window.set_status_message("The import file has no medicine rows.".into());
            }
            Ok(ImportOutcome::Imported(count)) => {
                window.set_error_message("".into());
                window.set_status_message(format!("Imported {count} medicines.").into());
                if let Err(message) = refresh_inventory(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_medicines,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(message) => {
                window.set_status_message("".into());
                window.set_error_message(message.into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_users = Rc::clone(&users);
    let callback_user = Rc::clone(&session_user);
    let callback_role_choices = Rc::new(RefCell::new(Vec::<String>::new()));
    let role_choices_for_closure = Rc::clone(&callback_role_choices);
    window.set_role_choices(ModelRc::new(VecModel::from(
        Role::ALL
            .iter()
            .map(|role| role.label().into())
            .collect::<Vec<slint::SharedString>>(),
    )));
    for role in Role::ALL {
        role_choices_for_closure
            .borrow_mut()
            .push(role.code().to_owned());
    }
    window.on_add_user(move |username, display_name, password, role_index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let actor = callback_user.borrow().clone();
        let selected_code = callback_role_choices
            .borrow()
            .get(usize::try_from(role_index).unwrap_or(0))
            .cloned()
            .unwrap_or_else(|| Role::Cashier.code().to_owned());
        let draft = UserDraft {
            username: username.to_string(),
            display_name: display_name.to_string(),
            password: password.to_string(),
            role_codes: vec![selected_code],
        };

        match callback_runtime.block_on(callback_database.create_user(&draft, actor.as_deref())) {
            Ok(_) => {
                window.set_error_message("".into());
                window.set_status_message("User created.".into());
                if let Err(message) = refresh_users(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_users,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => {
                window.set_status_message("".into());
                window.set_error_message(access_error_message(&error).into());
            }
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_users = Rc::clone(&users);
    let callback_user = Rc::clone(&session_user);
    window.on_toggle_user(move |user_index| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let user = usize::try_from(user_index)
            .ok()
            .and_then(|index| callback_users.borrow().get(index).cloned());
        let Some(user) = user else {
            window.set_error_message("Choose an account first.".into());
            return;
        };
        let actor = callback_user.borrow().clone();

        match callback_runtime.block_on(callback_database.set_user_active(
            &user.id,
            !user.is_active,
            actor.as_deref(),
        )) {
            Ok(()) => {
                window.set_error_message("".into());
                window.set_status_message(
                    format!(
                        "{} {}.",
                        user.display_name,
                        if user.is_active {
                            "deactivated"
                        } else {
                            "activated"
                        }
                    )
                    .into(),
                );
                if let Err(message) = refresh_users(
                    &window,
                    &callback_database,
                    &callback_runtime,
                    &callback_users,
                ) {
                    window.set_error_message(message.into());
                }
            }
            Err(error) => window.set_error_message(access_error_message(&error).into()),
        }
    });

    let weak_window = window.as_weak();
    let callback_database = Arc::clone(&database);
    let callback_runtime = Arc::clone(&runtime);
    let callback_users = Rc::clone(&users);
    let callback_user = Rc::clone(&session_user);
    window.on_reset_password(move |user_index, password| {
        let Some(window) = weak_window.upgrade() else {
            return;
        };
        let user = usize::try_from(user_index)
            .ok()
            .and_then(|index| callback_users.borrow().get(index).cloned());
        let Some(user) = user else {
            window.set_error_message("Choose an account first.".into());
            return;
        };
        let actor = callback_user.borrow().clone();

        match callback_runtime.block_on(callback_database.change_user_password(
            &user.id,
            &password,
            actor.as_deref(),
        )) {
            Ok(()) => {
                window.set_error_message("".into());
                window.set_status_message(
                    format!("Password updated for {}.", user.display_name).into(),
                );
            }
            Err(error) => window.set_error_message(access_error_message(&error).into()),
        }
    });

    let result = window.run();
    window.global::<SupportUi>().invoke_cancel();
    window.global::<ForgotPasswordUi>().invoke_cancel();
    window.global::<RecoveryUi>().invoke_leave();
    drop(clock_timer);
    drop(portal_retry_timer);
    drop(mobile_worker);
    drop(remote_worker);
    drop(purchasing_worker);
    result.context("the desktop application exited with an error")?;
    Ok(())
}

fn quantity_in_units(medicine: &MedicineRecord, quantity: i64, mode: i32) -> Result<i64, String> {
    if quantity <= 0 {
        return Err("Units must be a positive whole number.".to_owned());
    }
    let units = match mode {
        1 => quantity.checked_mul(medicine.units_per_strip),
        2 => quantity
            .checked_mul(medicine.units_per_strip)
            .and_then(|value| value.checked_mul(medicine.strips_per_box)),
        _ => Some(quantity),
    };
    units
        .filter(|value| *value > 0)
        .ok_or_else(|| "Quantity is too large.".to_owned())
}

// Both barcode entry and the phone queue use this same candidate/quote path.
// A successful quote does not reserve stock or post an invoice.
async fn prepare_bill_addition(
    database: &Database,
    current: &[CartLine],
    barcode: &str,
    units: i64,
    expected_medicine: Option<&str>,
    customer_id: Option<&str>,
) -> Result<(Vec<CartLine>, Quote, String), String> {
    let medicine = database
        .medicine_by_barcode(barcode)
        .await
        .map_err(|error| invoice_error_message(&error).to_owned())?
        .ok_or_else(|| "No medicine matches that barcode.".to_owned())?;
    if expected_medicine.is_some_and(|id| id != medicine.id) {
        return Err("The barcode now maps to a different medicine. Leave this scan pending and verify the master.".to_owned());
    }
    quote_bill_addition(database, current, medicine, units, customer_id).await
}

// Resolve an active branch medicine by stable ID, including masters without barcodes.
async fn prepare_bill_addition_by_id(
    database: &Database,
    current: &[CartLine],
    medicine_id: &str,
    units: i64,
    customer_id: Option<&str>,
    qty_mode: i32,
) -> Result<(Vec<CartLine>, Quote, String), String> {
    let medicine = database
        .medicines()
        .await
        .map_err(|error| invoice_error_message(&error).to_owned())?
        .into_iter()
        .find(|medicine| medicine.id == medicine_id)
        .ok_or_else(|| {
            "This medicine is no longer active in this branch. Search again.".to_owned()
        })?;
    let units = quantity_in_units(&medicine, units, qty_mode)?;
    quote_bill_addition(database, current, medicine, units, customer_id).await
}

async fn quote_bill_addition(
    database: &Database,
    current: &[CartLine],
    medicine: MedicineRecord,
    units: i64,
    customer_id: Option<&str>,
) -> Result<(Vec<CartLine>, Quote, String), String> {
    if units <= 0 {
        return Err("Units must be a positive whole number.".to_owned());
    }
    let mut candidate = current.to_vec();
    if let Some(line) = candidate
        .iter_mut()
        .find(|line| line.medicine_id == medicine.id)
    {
        line.units = line
            .units
            .checked_add(units)
            .ok_or_else(|| "Quantity is too large.".to_owned())?;
    } else {
        candidate.push(CartLine {
            medicine_id: medicine.id,
            units,
            schedule: medicine.schedule_code,
            discount_bp: 0,
        });
    }
    let quote = database
        .quote_invoice(&cart_draft(&candidate, customer_id))
        .await
        .map_err(|error| invoice_error_message(&error).to_owned())?;
    Ok((candidate, quote, medicine.name))
}

#[derive(Default)]
struct MobileUiState {
    generation: u64,
    actor: Option<String>,
    desired_endpoint: Option<std::net::SocketAddrV4>,
    pairing_expiry: Option<i64>,
    pending: Vec<MobileCartAddition>,
    // Keep IDs after clearing/posting a cart too: acknowledgement retry must never
    // insert the same scan twice during this desktop process's lifetime.
    added: HashSet<String>,
}

#[derive(Clone, Default)]
struct MobileActor {
    id: Option<String>,
    administer: bool,
    bill: bool,
    purchase: bool,
}

enum MobileAction {
    Configure {
        actor: MobileActor,
        restart_endpoint: Option<std::net::SocketAddrV4>,
    },
    Start(std::net::SocketAddrV4),
    Stop,
    Pair(String),
    Refresh,
    Revoke(String),
    PrepareCart {
        id: String,
        original: Vec<CartLine>,
    },
    Consume(String),
    OpenBill(String),
    PostBill {
        id: String,
        draft: PurchaseBillDraft,
    },
    RetryBillStatus(String),
    DiscardBill {
        id: String,
        reason: String,
    },
    Quit,
}

struct MobileCommand {
    generation: u64,
    action: MobileAction,
}

enum MobileUpdate {
    Address(Result<String, String>),
    Started {
        port: u16,
        scope: String,
    },
    Stopped,
    Pairing {
        token: String,
        expires_at: i64,
        payload: String,
        size: i32,
        modules: Vec<(i32, i32)>,
    },
    Devices(Vec<MobileDevice>),
    Cart(Vec<MobileCartAddition>),
    Bills(Vec<MobileBillUpload>),
    BillOpened {
        upload: MobileBillUpload,
        medicines: Vec<MedicineRecord>,
        suppliers: Vec<SupplierRecord>,
        images: Vec<Result<PathBuf, String>>,
    },
    BillPosted {
        id: String,
        invoice: String,
        bill_id: String,
        acknowledged: bool,
    },
    BillDiscarded(String),
    BillFailure(String),
    BillInventory(Vec<MedicineRecord>),
    Prepared {
        id: String,
        original: Vec<CartLine>,
        candidate: Vec<CartLine>,
        quote: Quote,
        name: String,
    },
    Consumed {
        id: String,
        consumed: bool,
    },
    Done(String),
    Failure(String),
    PollFailure(String),
    ContextChanged,
}

struct MobileEvent {
    generation: u64,
    update: MobileUpdate,
}

struct MobileUiWorker {
    timer: Option<slint::Timer>,
    commands: mpsc::SyncSender<MobileCommand>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for MobileUiWorker {
    fn drop(&mut self) {
        // Drop the event receiver before joining so a full result queue cannot
        // prevent shutdown after the Slint event loop has exited.
        drop(self.timer.take());
        let _ = self.commands.send(MobileCommand {
            generation: 0,
            action: MobileAction::Quit,
        });
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                eprintln!("mobile bridge worker failed during shutdown");
            }
        }
    }
}

fn send_mobile(
    window: &MainWindow,
    commands: &mpsc::SyncSender<MobileCommand>,
    generation: u64,
    action: MobileAction,
) {
    if let Err(error) = commands.try_send(MobileCommand { generation, action }) {
        window.set_mobile_busy(false);
        window.set_mobile_cart_busy(false);
        window.set_mobile_error(match error {
            mpsc::TrySendError::Full(_) => "Mobile worker is busy. Please retry.".into(),
            mpsc::TrySendError::Disconnected(_) => {
                "Mobile worker stopped unexpectedly. Restart the desktop before using Mobile."
                    .into()
            }
        });
    }
}

fn clear_mobile_pairing(window: &MainWindow, state: &mut MobileUiState) {
    state.pairing_expiry = None;
    window.set_mobile_token("".into());
    window.set_mobile_payload("".into());
    window.set_mobile_qr(ModelRc::default());
    window.set_mobile_pairing_valid(false);
    window.set_mobile_expiry("No pairing code created.".into());
}

fn apply_mobile_cart(window: &MainWindow, state: &MobileUiState) {
    let rows: Vec<MobileCartView> = state
        .pending
        .iter()
        .map(|row| MobileCartView {
            id: row.id.clone().into(),
            name: row.medicine_name.clone().into(),
            detail: ui_support::mobile_cart_detail(row).into(),
            added: state.added.contains(&row.id),
        })
        .collect();
    window.set_mobile_cart(ModelRc::new(VecModel::from(rows)));
}

fn mobile_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
        .unwrap_or(i64::MAX)
}

#[derive(Default)]
struct MobileReviewState {
    upload: Option<MobileBillUpload>,
    lines: Vec<ui_support::MobileReviewLine>,
    selected: Option<usize>,
    images: Vec<Result<PathBuf, String>>,
    posted_id: Option<String>,
}

fn mobile_master_detail(master: &MedicineRecord) -> String {
    format!(
        "{} · GST {}% · HSN {} · {} · {} units/strip × {} strips/box. Verify classification and dispensing units.",
        master.name,
        master.gst_rate_percent,
        master.hsn_code,
        schedule_label(&master.schedule_code),
        master.units_per_strip,
        master.strips_per_box
    )
}

fn apply_mobile_review(window: &MainWindow, state: &MobileReviewState) {
    window.set_mobile_review_lines(ModelRc::new(VecModel::from(
        state
            .lines
            .iter()
            .enumerate()
            .map(|(index, line)| MobileReviewLineView {
                name: format!("{}. {}", index + 1, line.name).into(),
                detail: format!(
                    "{} units · Cost ₹{} · MRP ₹{} · Batch {} · Expiry {}",
                    line.quantity,
                    line.cost,
                    line.mrp,
                    line.batch,
                    ui_support::expiry_label(&line.expiry)
                )
                .into(),
                evidence: format!(
                    "OCR confidence {:.0}% (heuristic) · source needs_review: {}",
                    line.confidence * 100.0,
                    line.source_needs_review
                )
                .into(),
                raw: line.raw_text.clone().into(),
                issues: line.issues().into(),
                reviewed: line.reviewed,
            })
            .collect::<Vec<_>>(),
    )));
    window.set_mobile_review_total(
        ui_support::mobile_review_total(&state.lines, false)
            .map_or_else(|error| format!("Incomplete · {error}"), money_text)
            .into(),
    );
    window.set_mobile_review_ready(
        ui_support::mobile_review_total(&state.lines, true).is_ok()
            && !window.get_mobile_review_posted(),
    );
    if let Some(line) = state.selected.and_then(|index| state.lines.get(index)) {
        window.set_mobile_line_issues(line.issues().into());
        window.set_mobile_line_classification(line.classification.clone().into());
        window.set_mobile_line_reviewed(line.reviewed);
    }
}

fn apply_mobile_evidence(window: &MainWindow, state: &MobileReviewState, index: usize) {
    window.set_mobile_page_image(slint::Image::default());
    let Some(upload) = &state.upload else { return };
    let Some(page) = upload.pages.get(index) else {
        return;
    };
    window.set_mobile_page(i32::try_from(index).unwrap_or(0));
    window.set_mobile_page_count(i32::try_from(upload.pages.len()).unwrap_or(0));
    window.set_mobile_page_label(
        format!(
            "Evidence page {} / {} · {}",
            index + 1,
            upload.pages.len(),
            page.mime
        )
        .into(),
    );
    window.set_mobile_page_ocr(page.ocr_text.clone().into());
    let image = state.images.get(index).ok_or_else(|| "Image path is unavailable.".to_owned()).and_then(|result| result.clone()).and_then(|path| slint::Image::load_from_path(&path).map_err(|_| "Stored JPEG could not be decoded. OCR remains available; verify the original invoice.".to_owned()));
    match image {
        Ok(image) => {
            window.set_mobile_page_image(image);
            window.set_mobile_page_error("".into());
        }
        Err(error) => window.set_mobile_page_error(error.into()),
    }
}

#[derive(Clone)]
struct MobileReviewUi {
    window: slint::Weak<MainWindow>,
    commands: mpsc::SyncSender<MobileCommand>,
    mobile: Rc<RefCell<MobileUiState>>,
    review: Rc<RefCell<MobileReviewState>>,
    user: Rc<RefCell<Option<String>>>,
    medicines: Rc<RefCell<Vec<MedicineRecord>>>,
    suppliers: Rc<RefCell<Vec<SupplierRecord>>>,
}

impl MobileReviewUi {
    fn allowed(&self, window: &MainWindow) -> bool {
        window.get_authenticated()
            && window.get_can_purchase()
            && self.user.borrow().is_some()
            && !window.get_mobile_review_busy()
            && !window.get_purchase_busy()
    }

    fn send(&self, window: &MainWindow, action: MobileAction) {
        window.set_mobile_review_busy(true);
        window.set_mobile_review_error("".into());
        if let Err(error) = self.commands.try_send(MobileCommand {
            generation: self.mobile.borrow().generation,
            action,
        }) {
            window.set_mobile_review_busy(false);
            window.set_mobile_review_error(format!("Review worker is unavailable or busy: {error}. Retry after checking the current state.").into());
        }
    }

    fn select_line(&self, index: i32) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if !self.allowed(&window) || window.get_mobile_review_posted() {
            return;
        }
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        let mut state = self.review.borrow_mut();
        let Some(line) = state.lines.get(index) else {
            return;
        };
        window.set_mobile_line_qty(line.quantity.clone().into());
        window.set_mobile_line_cost(line.cost.clone().into());
        window.set_mobile_line_mrp(line.mrp.clone().into());
        window.set_mobile_line_batch(line.batch.clone().into());
        window.set_mobile_line_expiry(ui_support::expiry_label(&line.expiry).into());
        window.set_mobile_line_raw(line.raw_text.clone().into());
        window.set_mobile_line_classification(line.classification.clone().into());
        window.set_mobile_line_issues(line.issues().into());
        window.set_mobile_line_reviewed(line.reviewed);
        window.set_mobile_master_query("".into());
        window.set_mobile_master_choice(-1);
        state.selected = Some(index);
        window.set_mobile_review_line(i32::try_from(index).unwrap_or(-1));
        drop(state);
        self.search_master();
    }

    fn edit_line(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if !self.allowed(&window) || window.get_mobile_review_posted() {
            return;
        }
        let mut state = self.review.borrow_mut();
        let Some(index) = state.selected else { return };
        let Some(line) = state.lines.get_mut(index) else {
            return;
        };
        line.quantity = window.get_mobile_line_qty().to_string();
        line.cost = window.get_mobile_line_cost().to_string();
        line.mrp = window.get_mobile_line_mrp().to_string();
        line.batch = window.get_mobile_line_batch().to_string();
        line.set_expiry_input(&window.get_mobile_line_expiry());
        line.reviewed = false;
        apply_mobile_review(&window, &state);
    }

    fn search_master(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let query = window.get_mobile_master_query().trim().to_lowercase();
        let rows = self
            .medicines
            .borrow()
            .iter()
            .filter(|medicine| {
                query.is_empty()
                    || format!(
                        "{} {} {}",
                        medicine.name,
                        medicine.generic_name.as_deref().unwrap_or(""),
                        medicine.manufacturer.as_deref().unwrap_or("")
                    )
                    .to_lowercase()
                    .contains(&query)
            })
            .take(50)
            .map(|medicine| MobileMasterView {
                id: medicine.id.clone().into(),
                name: mobile_master_detail(medicine).into(),
            })
            .collect::<Vec<_>>();
        window.set_mobile_master_results(ModelRc::new(VecModel::from(rows)));
    }
}

fn install_mobile_review(
    window: &MainWindow,
    commands: &mpsc::SyncSender<MobileCommand>,
    mobile: &Rc<RefCell<MobileUiState>>,
    review: &Rc<RefCell<MobileReviewState>>,
    user: &Rc<RefCell<Option<String>>>,
    medicines: &Rc<RefCell<Vec<MedicineRecord>>>,
    suppliers: &Rc<RefCell<Vec<SupplierRecord>>>,
) {
    let ui = MobileReviewUi {
        window: window.as_weak(),
        commands: commands.clone(),
        mobile: Rc::clone(mobile),
        review: Rc::clone(review),
        user: Rc::clone(user),
        medicines: Rc::clone(medicines),
        suppliers: Rc::clone(suppliers),
    };
    let callback = ui.clone();
    window.on_mobile_review_bills(move || {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if !callback.allowed(&window) {
            return;
        }
        window.set_mobile_bill_entry(true);
        window.invoke_mobile_refresh();
    });
    let callback = ui.clone();
    window.on_reset_mobile_review(move || {
        *callback.review.borrow_mut() = MobileReviewState::default();
        if let Some(window) = callback.window.upgrade() {
            window.set_mobile_review_open(false);
            window.set_mobile_review_busy(false);
            window.set_mobile_review_lines(ModelRc::default());
            window.set_mobile_bill_list(ModelRc::default());
            window.set_mobile_bills_loaded(false);
            window.set_mobile_review_line(-1);
            window.set_mobile_review_posted(false);
            window.set_mobile_review_stale(false);
            window.set_mobile_review_error("".into());
            window.set_mobile_review_success("".into());
            window.set_mobile_page_image(slint::Image::default());
            window.set_mobile_page_ocr("".into());
        }
    });
    let callback = ui.clone();
    window.on_mobile_open_bill(move |id| {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if callback.allowed(&window) {
            callback.send(&window, MobileAction::OpenBill(id.to_string()));
        }
    });
    let callback = ui.clone();
    window.on_mobile_select_line(move |index| callback.select_line(index));
    let callback = ui.clone();
    window.on_mobile_edit_line(move || callback.edit_line());
    let callback = ui.clone();
    window.on_mobile_search_master(move || callback.search_master());
    let callback = ui.clone();
    window.on_mobile_map_master(move |id| {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if !callback.allowed(&window) || window.get_mobile_review_posted() {
            return;
        }
        let Some(master) = callback
            .medicines
            .borrow()
            .iter()
            .find(|medicine| medicine.id == id.as_str())
            .cloned()
        else {
            return;
        };
        let mut state = callback.review.borrow_mut();
        let Some(index) = state.selected else { return };
        let Some(line) = state.lines.get_mut(index) else {
            return;
        };
        line.medicine_id = Some(master.id.clone());
        line.name.clone_from(&master.name);
        line.classification = mobile_master_detail(&master);
        line.reviewed = false;
        apply_mobile_review(&window, &state);
    });
    let callback = ui.clone();
    window.on_mobile_approve_line(move || {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if !callback.allowed(&window) || window.get_mobile_review_posted() {
            return;
        }
        let mut state = callback.review.borrow_mut();
        let Some(index) = state.selected else { return };
        let Some(line) = state.lines.get_mut(index) else {
            return;
        };
        match line.draft() {
            Ok(_) => line.reviewed = true,
            Err(error) => window.set_mobile_review_error(error.into()),
        }
        apply_mobile_review(&window, &state);
    });
    let callback = ui.clone();
    window.on_mobile_remove_line(move |index| {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if !callback.allowed(&window) || window.get_mobile_review_posted() {
            return;
        }
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        let mut state = callback.review.borrow_mut();
        if index < state.lines.len() {
            state.lines.remove(index);
        }
        state.selected = None;
        window.set_mobile_review_line(-1);
        apply_mobile_review(&window, &state);
    });
    let callback = ui.clone();
    window.on_mobile_evidence_page(move |index| {
        if let (Some(window), Ok(index)) = (callback.window.upgrade(), usize::try_from(index)) {
            apply_mobile_evidence(&window, &callback.review.borrow(), index);
        }
    });
    let callback = ui.clone();
    window.on_mobile_post_review(move || {
        let Some(window) = callback.window.upgrade() else { return };
        if !callback.allowed(&window) || window.get_mobile_review_posted() { return; }
        let state = callback.review.borrow();
        let attempt = (|| -> Result<PurchaseBillDraft, String> {
            if !window.get_mobile_review_header_confirmed() { return Err("Confirm supplier, invoice number/date, landed prices and dispensing-unit conversion before posting.".to_owned()); }
            ui_support::mobile_review_total(&state.lines, true)?;
            let supplier = usize::try_from(window.get_mobile_review_supplier()).ok().and_then(|index| callback.suppliers.borrow().get(index).cloned()).ok_or("Choose an existing supplier in this branch.")?;
            let draft = PurchaseBillDraft { supplier_id: supplier.id, invoice_number: window.get_mobile_review_invoice().trim().to_owned(), invoice_date: BusinessDate::parse(window.get_mobile_review_date().trim()).map_err(|error| error.to_string())?, notes: None, lines: state.lines.iter().map(ui_support::MobileReviewLine::draft).collect::<Result<_, _>>()? };
            draft.validate().map_err(|error| error.to_string())?;
            Ok(draft)
        })();
        match attempt {
            Ok(draft) => { if let Some(upload) = &state.upload { callback.send(&window, MobileAction::PostBill { id: upload.id.clone(), draft }); } }
            Err(error) => window.set_mobile_review_error(error.into()),
        }
    });
    let callback = ui.clone();
    window.on_mobile_retry_bill_status(move || {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if callback.allowed(&window) {
            if let Some(id) = &callback.review.borrow().posted_id {
                callback.send(&window, MobileAction::RetryBillStatus(id.clone()));
            }
        }
    });
    let callback = ui;
    window.on_mobile_discard_bill(move || {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if !callback.allowed(&window) || window.get_mobile_review_posted() {
            return;
        }
        match ui_support::mobile_discard_reason(&window.get_mobile_discard_reason()) {
            Ok(reason) => {
                if let Some(upload) = &callback.review.borrow().upload {
                    callback.send(
                        &window,
                        MobileAction::DiscardBill {
                            id: upload.id.clone(),
                            reason,
                        },
                    );
                }
            }
            Err(error) => window.set_mobile_review_error(error.into()),
        }
    });
}

fn verified_mobile_image_path(
    upload_id: &str,
    page: &dzybills_storage::MobileBillPage,
) -> Result<PathBuf, String> {
    let unavailable = || {
        "Image is missing or outside the trusted local upload directory. OCR remains available; verify the original invoice.".to_owned()
    };
    if page.mime != "image/jpeg" {
        return Err(unavailable());
    }
    let configured_root = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or_else(unavailable)?)
        .join("DzyBills")
        .join("mobile")
        .join("bills");
    let root = std::fs::canonicalize(&configured_root).map_err(|_| unavailable())?;
    let stored = std::path::Path::new(&page.image_path);
    // Check the exact local generated shape before any file access: do not even
    // canonicalize a foreign/UNC path supplied by a damaged local record.
    if !ui_support::mobile_evidence_path_matches(&root, upload_id, page.page_no, stored)
        && !ui_support::mobile_evidence_path_matches(
            &configured_root,
            upload_id,
            page.page_no,
            stored,
        )
    {
        return Err(unavailable());
    }
    let path = std::fs::canonicalize(stored).map_err(|_| unavailable())?;
    if !ui_support::mobile_evidence_path_matches(&root, upload_id, page.page_no, &path) {
        return Err(unavailable());
    }
    let metadata = std::fs::metadata(&path).map_err(|_| unavailable())?;
    if !metadata.is_file() || metadata.len() > 750 * 1024 {
        return Err(unavailable());
    }
    Ok(path)
}

fn install_mobile(
    window: &MainWindow,
    database: &Arc<Database>,
    runtime: &Arc<Runtime>,
    path: &std::path::Path,
    session_user: &Rc<RefCell<Option<String>>>,
    bill_lines: &Rc<RefCell<Vec<CartLine>>>,
    medicines: &Rc<RefCell<Vec<MedicineRecord>>>,
    suppliers: &Rc<RefCell<Vec<SupplierRecord>>>,
) -> Result<MobileUiWorker> {
    let (commands, receiver) = mpsc::sync_channel::<MobileCommand>(32);
    let (events, updates) = mpsc::sync_channel::<MobileEvent>(16);
    let worker_database = Arc::clone(database);
    let worker_runtime = Arc::clone(runtime);
    let worker_path = path.to_owned();
    let thread = std::thread::Builder::new()
        .name("dzybills-mobile".to_owned())
        .spawn(move || {
            worker_runtime.block_on(run_mobile_worker(
                worker_database,
                worker_path,
                receiver,
                events,
            ));
        })
        .context("could not start the desktop mobile worker")?;
    let state = Rc::new(RefCell::new(MobileUiState::default()));
    let review = Rc::new(RefCell::new(MobileReviewState::default()));
    install_mobile_review(
        window,
        &commands,
        &state,
        &review,
        session_user,
        medicines,
        suppliers,
    );

    let weak = window.as_weak();
    let callback_state = Rc::clone(&state);
    let callback_user = Rc::clone(session_user);
    let sender = commands.clone();
    window.on_reset_mobile(move || {
        let Some(window) = weak.upgrade() else { return };
        let mut state = callback_state.borrow_mut();
        state.generation = state.generation.wrapping_add(1);
        state.actor = callback_user.borrow().clone();
        state.pending.clear();
        clear_mobile_pairing(&window, &mut state);
        window.set_mobile_cart(ModelRc::default());
        window.set_mobile_devices(ModelRc::default());
        window.set_mobile_revoke_id("".into());
        window.set_mobile_bill_count("—".into());
        window.set_mobile_bill_entry(false);
        window.invoke_reset_mobile_review();
        window.set_mobile_error("".into());
        window.set_mobile_message("".into());
        window.set_mobile_running(false);
        window.set_mobile_cart_busy(false);
        window.set_mobile_busy(true);
        window.set_mobile_url("".into());
        window.set_mobile_scope("Capturing active branch and terminal…".into());
        window.set_mobile_status(
            if state.desired_endpoint.is_some() {
                "Restarting…"
            } else {
                "Stopping…"
            }
            .into(),
        );
        let actor = MobileActor {
            id: state.actor.clone(),
            administer: window.get_can_administer(),
            bill: window.get_can_bill(),
            purchase: window.get_can_purchase(),
        };
        let restart_endpoint = if actor.administer && actor.id.is_some() {
            state.desired_endpoint
        } else {
            None
        };
        state.desired_endpoint = restart_endpoint;
        send_mobile(
            &window,
            &sender,
            state.generation,
            MobileAction::Configure {
                actor,
                restart_endpoint,
            },
        );
    });

    let weak = window.as_weak();
    let callback_state = Rc::clone(&state);
    let sender = commands.clone();
    window.on_mobile_start(move || {
        let Some(window) = weak.upgrade() else { return };
        if !window.get_authenticated()
            || !(window.get_can_administer() || window.get_can_bill())
            || window.get_mobile_busy()
            || window.get_mobile_running()
        {
            return;
        }
        let attempt = window
            .get_mobile_port()
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| *port > 0)
            .ok_or_else(|| "Port must be a whole number from 1 to 65535.".to_owned())
            .and_then(|port| ui_support::lan_endpoint(&window.get_mobile_address(), port));
        match attempt {
            Ok(endpoint) => {
                let mut state = callback_state.borrow_mut();
                state.desired_endpoint = Some(endpoint);
                clear_mobile_pairing(&window, &mut state);
                window.set_mobile_url(format!("https://{endpoint}").into());
                window.set_mobile_busy(true);
                window.set_mobile_error("".into());
                window.set_mobile_status("Starting…".into());
                send_mobile(
                    &window,
                    &sender,
                    state.generation,
                    MobileAction::Start(endpoint),
                );
            }
            Err(message) => window.set_mobile_error(message.into()),
        }
    });

    let weak = window.as_weak();
    let callback_state = Rc::clone(&state);
    let sender = commands.clone();
    window.on_mobile_stop(move || {
        let Some(window) = weak.upgrade() else { return };
        if !(window.get_can_administer() || window.get_can_bill())
            || window.get_mobile_busy()
            || window.get_mobile_cart_busy()
        {
            return;
        }
        let mut state = callback_state.borrow_mut();
        state.desired_endpoint = None;
        clear_mobile_pairing(&window, &mut state);
        window.set_mobile_busy(true);
        window.set_mobile_status("Stopping…".into());
        send_mobile(&window, &sender, state.generation, MobileAction::Stop);
    });

    let weak = window.as_weak();
    let callback_state = Rc::clone(&state);
    let sender = commands.clone();
    window.on_mobile_pair(move || {
        let Some(window) = weak.upgrade() else { return };
        if !(window.get_can_administer() || window.get_can_bill())
            || !window.get_mobile_running()
            || window.get_mobile_busy()
        {
            return;
        }
        let mut state = callback_state.borrow_mut();
        clear_mobile_pairing(&window, &mut state);
        window.set_mobile_busy(true);
        window.set_mobile_error("".into());
        send_mobile(
            &window,
            &sender,
            state.generation,
            MobileAction::Pair(window.get_mobile_url().to_string()),
        );
    });

    let weak = window.as_weak();
    let callback_state = Rc::clone(&state);
    let sender = commands.clone();
    window.on_mobile_refresh(move || {
        let Some(window) = weak.upgrade() else { return };
        if !window.get_authenticated()
            || !(window.get_can_administer() || window.get_can_bill() || window.get_can_purchase())
            || window.get_mobile_busy()
            || window.get_mobile_cart_busy()
        {
            return;
        }
        window.set_mobile_busy(true);
        window.set_mobile_error("".into());
        send_mobile(
            &window,
            &sender,
            callback_state.borrow().generation,
            MobileAction::Refresh,
        );
    });

    let weak = window.as_weak();
    let callback_state = Rc::clone(&state);
    let sender = commands.clone();
    window.on_mobile_revoke(move |id| {
        let Some(window) = weak.upgrade() else { return };
        if !(window.get_can_administer() || window.get_can_bill())
            || !window.get_mobile_running()
            || window.get_mobile_busy()
        {
            return;
        }
        window.set_mobile_busy(true);
        window.set_mobile_error("".into());
        send_mobile(
            &window,
            &sender,
            callback_state.borrow().generation,
            MobileAction::Revoke(id.to_string()),
        );
    });

    let weak = window.as_weak();
    let callback_state = Rc::clone(&state);
    let callback_bill = Rc::clone(bill_lines);
    let sender = commands.clone();
    window.on_mobile_add_to_bill(move |id| {
        let Some(window) = weak.upgrade() else { return };
        if !window.get_authenticated()
            || !window.get_can_bill()
            || window.get_mobile_busy()
            || window.get_mobile_cart_busy()
        {
            return;
        }
        let state = callback_state.borrow();
        if !state.pending.iter().any(|row| row.id == id.as_str()) {
            return;
        }
        window.set_mobile_cart_busy(true);
        window.set_mobile_error("".into());
        let id = id.to_string();
        let action = if state.added.contains(&id) {
            MobileAction::Consume(id)
        } else {
            MobileAction::PrepareCart {
                id,
                original: callback_bill.borrow().clone(),
            }
        };
        send_mobile(&window, &sender, state.generation, action);
    });

    let weak = window.as_weak();
    let callback_state = Rc::clone(&state);
    let callback_user = Rc::clone(session_user);
    let callback_bill = Rc::clone(bill_lines);
    let callback_review = Rc::clone(&review);
    let callback_medicines = Rc::clone(medicines);
    let callback_suppliers = Rc::clone(suppliers);
    let sender = commands.clone();
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(100), move || {
        let Some(window) = weak.upgrade() else { return };
        if callback_state.borrow().actor != *callback_user.borrow() {
            window.invoke_reset_mobile();
        }
        loop {
            let event = match updates.try_recv() {
                Ok(event) => event,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    window.set_mobile_busy(false);
                    window.set_mobile_cart_busy(false);
                    window.set_mobile_running(false);
                    window.set_mobile_status("Error · worker unavailable".into());
                    window.set_mobile_error("Mobile worker stopped unexpectedly. Restart the desktop before using Mobile.".into());
                    break;
                }
            };
            let update = match event.update {
                MobileUpdate::Address(result) => {
                    if window.get_mobile_address().is_empty() {
                        match result {
                            Ok(address) => window.set_mobile_address(address.into()),
                            Err(message) => window.set_mobile_error(message.into()),
                        }
                    }
                    continue;
                }
                update => update,
            };
            let mut state = callback_state.borrow_mut();
            if event.generation != state.generation { continue; }
            match update {
                MobileUpdate::Started { port, scope } => {
                    window.set_mobile_busy(false);
                    window.set_mobile_running(true);
                    window.set_mobile_status(format!("Running · port {port}").into());
                    window.set_mobile_scope(scope.into());
                    match ui_support::normalize_lan_url(&window.get_mobile_address(), port) {
                        Ok(url) => window.set_mobile_url(url.into()),
                        Err(message) => window.set_mobile_error(message.into()),
                    }
                }
                MobileUpdate::Stopped => {
                    window.set_mobile_busy(false);
                    window.set_mobile_running(false);
                    window.set_mobile_status("Stopped".into());
                    window.set_mobile_url("".into());
                    window.set_mobile_scope("Stopped · start to capture tenant, branch and terminal.".into());
                }
                MobileUpdate::Pairing { token, expires_at, payload, size, modules } => {
                    state.pairing_expiry = Some(expires_at);
                    window.set_mobile_token(token.into());
                    window.set_mobile_payload(payload.into());
                    window.set_mobile_qr_size(size);
                    window.set_mobile_qr(ModelRc::new(VecModel::from(modules.into_iter().map(|(column, row)| MobileQrModule { column, row }).collect::<Vec<_>>())));
                    window.set_mobile_busy(false);
                    window.set_mobile_message("Pairing code created. It can be used once before expiry.".into());
                }
                MobileUpdate::Devices(devices) => {
                    let now = mobile_now();
                    let rows = devices.iter().map(|device| MobileDeviceView {
                        id: device.id.clone().into(), name: device.name.clone().into(),
                        detail: format!("{} · Created {} · Last seen {} · Expires {}", device.id, ui_support::mobile_timestamp(Some(device.created_at)), ui_support::mobile_timestamp(device.last_seen_at), ui_support::mobile_timestamp(Some(device.expires_at))).into(),
                        state: if let Some(revoked) = device.revoked_at { format!("Revoked {}", ui_support::mobile_timestamp(Some(revoked))) } else if device.expires_at <= now { "Expired".to_owned() } else { "Paired".to_owned() }.into(),
                        revocable: device.revoked_at.is_none(),
                    }).collect::<Vec<_>>();
                    window.set_mobile_devices(ModelRc::new(VecModel::from(rows)));
                }
                MobileUpdate::Cart(rows) => { state.pending = rows; apply_mobile_cart(&window, &state); }
                MobileUpdate::Bills(uploads) => {
                    window.set_mobile_bill_count(if uploads.len() == 100 { "100 (display limit)".to_owned() } else { uploads.len().to_string() }.into());
                    window.set_mobile_bill_list(ModelRc::new(VecModel::from(uploads.iter().map(|upload| MobileBillView {
                        id: upload.id.clone().into(),
                        supplier: upload.supplier_hint.clone().unwrap_or_else(|| "Supplier unknown".to_owned()).into(),
                        detail: format!("Invoice hint: {} · {} pages · {} · Phone {}", upload.invoice_hint.as_deref().unwrap_or("Unknown"), upload.pages.len(), ui_support::mobile_timestamp(Some(upload.created_at)), upload.device_id).into(),
                        status: upload.status.clone().into(),
                    }).collect::<Vec<_>>())));
                    window.set_mobile_bills_loaded(true);
                }
                MobileUpdate::BillOpened { upload, medicines, suppliers, images } => {
                    apply_inventory_records(&window, &callback_medicines, medicines.clone());
                    window.set_supplier_choices(ModelRc::new(VecModel::from(suppliers.iter().map(|supplier| slint::SharedString::from(supplier.name.as_str())).collect::<Vec<_>>())));
                    *callback_suppliers.borrow_mut() = suppliers;
                    let mut review = callback_review.borrow_mut();
                    review.lines = upload.draft_lines.iter().map(|line| {
                        let mut editable = ui_support::MobileReviewLine::from_evidence(line);
                        if let Some(master) = medicines.iter().find(|medicine| Some(&medicine.id) == line.medicine_id.as_ref()) {
                            editable.name.clone_from(&master.name);
                            editable.classification = mobile_master_detail(master);
                        } else { editable.medicine_id = None; }
                        editable
                    }).collect();
                    window.set_mobile_review_invoice(ui_support::mobile_invoice_default(upload.invoice_hint.as_deref()).into());
                    window.set_mobile_review_date("".into());
                    window.set_mobile_review_supplier(-1);
                    window.set_mobile_review_header_confirmed(false);
                    window.set_mobile_review_hints(format!("Supplier hint: {} · Invoice hint: {}. These are unverified OCR hints. Enter the date printed on the invoice; upload time is not the invoice date.", upload.supplier_hint.as_deref().unwrap_or("Unknown"), upload.invoice_hint.as_deref().unwrap_or("Unknown")).into());
                    window.set_mobile_review_identity(format!("Upload {} · {} · {} pages", upload.id, upload.status, upload.pages.len()).into());
                    review.images = images;
                    review.upload = Some(upload);
                    review.posted_id = None;
                    review.selected = None;
                    window.set_mobile_review_open(true);
                    window.set_mobile_review_busy(false);
                    window.set_mobile_review_error("".into());
                    window.set_mobile_review_success("".into());
                    window.set_mobile_review_posted(false);
                    window.set_mobile_review_stale(false);
                    window.set_mobile_review_line(-1);
                    window.set_mobile_discard_reason("".into());
                    apply_mobile_review(&window, &review);
                    apply_mobile_evidence(&window, &review, 0);
                }
                MobileUpdate::BillPosted { id, invoice, bill_id, acknowledged } => {
                    window.set_mobile_review_identity(format!("Upload {id} · purchase posted · upload status {}", if acknowledged { "posted" } else { "stale; verify history" }).into());
                    window.set_mobile_review_busy(false);
                    window.set_mobile_review_posted(true);
                    window.set_mobile_review_stale(!acknowledged);
                    window.set_mobile_review_ready(false);
                    window.set_mobile_review_error("".into());
                    window.set_mobile_review_success(ui_support::mobile_posted_message(&invoice, &bill_id, acknowledged).into());
                    callback_review.borrow_mut().posted_id = Some(id);
                    window.invoke_refresh_purchase_history();
                }
                MobileUpdate::BillDiscarded(id) => {
                    window.set_mobile_review_identity(format!("Upload {id} · failed").into());
                    window.set_mobile_review_busy(false);
                    window.set_mobile_review_posted(true);
                    window.set_mobile_review_stale(false);
                    window.set_mobile_review_ready(false);
                    window.set_mobile_review_success(format!("Upload {id} discarded as failed. No purchase bill or stock was created.").into());
                }
                MobileUpdate::BillFailure(message) => {
                    window.set_mobile_review_busy(false);
                    window.set_mobile_review_error(message.into());
                }
                MobileUpdate::BillInventory(records) => apply_inventory_records(&window, &callback_medicines, records),
                MobileUpdate::Prepared { id, original, candidate, quote, name } => {
                    if !window.get_authenticated() || !window.get_can_bill() || *callback_bill.borrow() != original {
                        window.set_mobile_cart_busy(false);
                        window.set_mobile_error("The bill changed while validating this scan. It is still pending; retry against the current bill.".into());
                        continue;
                    }
                    if !state.added.contains(&id) {
                        *callback_bill.borrow_mut() = candidate;
                        apply_bill(&window, &callback_bill.borrow(), &quote);
                        state.added.insert(id.clone());
                        apply_mobile_cart(&window, &state);
                        window.set_mobile_message(format!("{name} added to the bill. Acknowledging the phone scan…").into());
                    }
                    // The line is now in the actual billing cart. Only now may the
                    // worker acknowledge it. Failure keeps an ack-only retry row.
                    send_mobile(&window, &sender, state.generation, MobileAction::Consume(id));
                }
                MobileUpdate::Consumed { id, consumed } => {
                    window.set_mobile_cart_busy(false);
                    if consumed {
                        state.pending.retain(|row| row.id != id);
                        apply_mobile_cart(&window, &state);
                        window.set_mobile_message("Added to the bill and acknowledged. Complete the bill in Billing when ready.".into());
                    } else {
                        window.set_mobile_error("The line was added locally, but acknowledgement returned false (already consumed, missing or outside scope). Refresh before continuing; it will not be added twice in this session.".into());
                    }
                }
                MobileUpdate::Done(message) => { window.set_mobile_busy(false); window.set_mobile_message(message.into()); }
                MobileUpdate::Failure(message) => {
                    window.set_mobile_busy(false);
                    window.set_mobile_cart_busy(false);
                    if window.get_mobile_review_busy() {
                        window.set_mobile_review_busy(false);
                        window.set_mobile_review_error(message.clone().into());
                    }
                    window.set_mobile_message("".into());
                    window.set_mobile_error(message.into());
                    if !window.get_mobile_running() {
                        state.desired_endpoint = None;
                        window.set_mobile_status("Error · stopped".into());
                    }
                }
                MobileUpdate::PollFailure(message) => window.set_mobile_error(message.into()),
                MobileUpdate::ContextChanged => { drop(state); window.invoke_reset_mobile(); }
                MobileUpdate::Address(_) => {}
            }
        }
        let state = callback_state.borrow();
        if let Some(expires_at) = state.pairing_expiry {
            let now = mobile_now();
            window.set_mobile_expiry(ui_support::mobile_expiry_label(expires_at, now).into());
            window.set_mobile_pairing_valid(expires_at > now && window.get_mobile_running());
        }
    });
    Ok(MobileUiWorker {
        timer: Some(timer),
        commands,
        thread: Some(thread),
    })
}

struct DesktopBridge {
    database: Arc<Database>,
    path: PathBuf,
    events: mpsc::SyncSender<MobileEvent>,
    generation: u64,
    actor: MobileActor,
    bridge: Option<BridgeHandle>,
    scoped: Option<Database>,
    scope_key: Option<(String, String)>,
    posted_bills: std::collections::HashMap<String, (String, String)>,
}

impl DesktopBridge {
    fn purchase_context(&self) -> Result<(&Database, &str), String> {
        if !self.actor.purchase {
            return Err("Purchase permission is required to review phone bills.".to_owned());
        }
        Ok((
            self.scoped
                .as_ref()
                .ok_or("Mobile queue scope is unavailable.")?,
            self.actor
                .id
                .as_deref()
                .ok_or("Sign in before reviewing phone bills.")?,
        ))
    }

    async fn acknowledge_mobile_bill(&self, id: &str) -> Result<(), String> {
        let (database, actor) = self.purchase_context()?;
        let (bill_id, invoice) = self.posted_bills.get(id).ok_or("No confirmed purchase post is held for this upload. Verify Purchasing history before continuing.")?;
        // Re-authorize and verify upload scope before any acknowledgement retry.
        let acknowledged = match database.mobile_bill_upload(id, actor).await {
            Ok(Some(upload)) if upload.status == "posted" => true,
            Ok(Some(_)) => database
                .set_mobile_bill_status(
                    id,
                    "posted",
                            &format!("Posted purchase bill {bill_id}; verify supplier invoice in Purchasing history."),
                    actor,
                )
                .await
                .unwrap_or(false),
            _ => false,
        };
        self.emit(MobileUpdate::BillPosted {
            id: id.to_owned(),
            invoice: invoice.clone(),
            bill_id: bill_id.clone(),
            acknowledged,
        });
        // Failures here cannot turn the confirmed post into a reported posting failure.
        if let Err(error) = self.poll(true).await {
            self.emit(MobileUpdate::BillFailure(format!(
                "The purchase posted; queue refresh failed: {error}. Do not post it again."
            )));
        }
        match database.medicines().await {
            Ok(records) => self.emit(MobileUpdate::BillInventory(records)),
            Err(error) => self.emit(MobileUpdate::BillFailure(format!("The purchase posted, but stock display refresh failed: {error}. Refresh Inventory before verifying the receipt."))),
        }
        Ok(())
    }

    fn emit(&self, update: MobileUpdate) {
        // A closed receiver means the desktop has closed. The command channel
        // then supplies Quit, and explicit shutdown still drains the listener.
        let _ = self.events.send(MobileEvent {
            generation: self.generation,
            update,
        });
    }

    async fn stop(&mut self) -> Result<(), String> {
        if let Some(bridge) = self.bridge.take() {
            bridge
                .shutdown()
                .await
                .map_err(|error| format!("Bridge shutdown failed: {error}"))?;
        }
        Ok(())
    }

    async fn capture_scope(&mut self) -> Result<(), String> {
        self.scoped = None;
        self.scope_key = None;
        if self.actor.id.is_none() {
            return Ok(());
        }
        let active = self
            .database
            .active_branch()
            .await
            .map_err(|error| error.to_string())?;
        let terminal = active
            .terminal_id
            .ok_or_else(|| "The active branch has no registered terminal.".to_owned())?;
        self.scoped = Some(
            self.database
                .scoped_to_branch(&active.branch_id, &terminal)
                .await
                .map_err(|error| error.to_string())?,
        );
        self.scope_key = Some((active.branch_id, terminal));
        Ok(())
    }

    async fn start(&mut self, endpoint: std::net::SocketAddrV4) -> Result<(), String> {
        if self.bridge.is_some() {
            return Err(
                "The LAN bridge is already running. Stop it before starting again.".to_owned(),
            );
        }
        if !self.actor.administer {
            return Err("Administer permission is required to control the bridge.".to_owned());
        }
        let actor = self
            .actor
            .id
            .as_deref()
            .ok_or_else(|| "Sign in before starting the bridge.".to_owned())?;
        let mut config = BridgeConfig::new(&self.path, actor);
        config.port = endpoint.port();
        config.advertised_ip = *endpoint.ip();
        let bridge = start_bridge(config)
            .await
            .map_err(|error| format!("Could not start LAN bridge: {error}"))?;
        let scope = bridge.scope();
        let label = format!(
            "Tenant {} · Branch {} · Terminal {} · Port {}",
            scope.tenant_id,
            scope.branch_id,
            scope.terminal_id,
            bridge.local_addr().port()
        );
        let scoped = self
            .database
            .scoped_to_branch(&scope.branch_id, &scope.terminal_id)
            .await;
        let scoped = match scoped {
            Ok(scoped) => scoped,
            Err(error) => {
                let stopped = bridge.shutdown().await;
                return Err(format!(
                    "Could not pin desktop queue scope: {error}; bridge shutdown: {stopped:?}"
                ));
            }
        };
        self.scope_key = Some((scope.branch_id.clone(), scope.terminal_id.clone()));
        self.scoped = Some(scoped);
        let port = bridge.local_addr().port();
        self.bridge = Some(bridge);
        self.emit(MobileUpdate::Started { port, scope: label });
        Ok(())
    }

    async fn scope_is_current(&self) -> Result<bool, String> {
        let Some((branch, terminal)) = &self.scope_key else {
            return Ok(true);
        };
        let active = self
            .database
            .active_branch()
            .await
            .map_err(|error| error.to_string())?;
        Ok(active.branch_id == *branch && active.terminal_id.as_deref() == Some(terminal))
    }

    async fn poll(&self, full: bool) -> Result<(), String> {
        let Some(actor) = self.actor.id.as_deref() else {
            return Ok(());
        };
        let Some(database) = &self.scoped else {
            return Err("Mobile queue scope is unavailable. Refresh or sign in again.".to_owned());
        };
        if self.actor.bill {
            let rows = database
                .pending_mobile_cart_additions(100, actor)
                .await
                .map_err(|error| format!("Could not load phone scans: {error}"))?;
            self.emit(MobileUpdate::Cart(rows));
        }
        if full && self.actor.purchase {
            let uploads = database
                .pending_mobile_bill_uploads(100, actor)
                .await
                .map_err(|error| format!("Could not count pending phone bills: {error}"))?;
            self.emit(MobileUpdate::Bills(uploads));
        }
        if full && self.actor.administer {
            if let Some(bridge) = &self.bridge {
                self.emit(MobileUpdate::Devices(bridge.devices().await.map_err(
                    |error| format!("Could not list paired devices: {error}"),
                )?));
            }
        }
        Ok(())
    }

    async fn handle(&mut self, action: MobileAction) -> Result<(), String> {
        match action {
            MobileAction::Configure {
                actor,
                restart_endpoint,
            } => {
                let stopped = self.stop().await;
                self.actor = actor;
                self.capture_scope().await?;
                stopped?;
                if let Some(endpoint) = restart_endpoint {
                    self.start(endpoint).await?;
                } else {
                    self.emit(MobileUpdate::Stopped);
                }
                self.poll(true).await?;
            }
            MobileAction::Start(endpoint) => {
                self.start(endpoint).await?;
                self.poll(true).await?;
            }
            MobileAction::Stop => {
                let result = self.stop().await;
                self.emit(MobileUpdate::Stopped);
                result?;
            }
            MobileAction::Pair(url) => {
                let bridge = self
                    .bridge
                    .as_ref()
                    .ok_or_else(|| "Start the bridge before pairing.".to_owned())?;
                if !self.actor.administer {
                    return Err("Administer permission is required for pairing.".to_owned());
                }
                let url = ui_support::normalize_lan_url(&url, bridge.local_addr().port())?;
                let pairing = bridge
                    .create_pairing_token()
                    .await
                    .map_err(|error| error.to_string())?;
                let payload = ui_support::mobile_pairing_payload(&pairing, &url)?;
                let (size, modules) = ui_support::mobile_qr_modules(&payload)?;
                self.emit(MobileUpdate::Pairing {
                    token: pairing.pairing_code(),
                    expires_at: pairing.expires_at,
                    payload,
                    size,
                    modules,
                });
            }
            MobileAction::Refresh => {
                self.poll(true).await?;
                self.emit(MobileUpdate::Done(
                    "Mobile state refreshed from the local database.".to_owned(),
                ));
            }
            MobileAction::Revoke(id) => {
                if !self.actor.administer {
                    return Err("Administer permission is required to revoke devices.".to_owned());
                }
                let bridge = self
                    .bridge
                    .as_ref()
                    .ok_or_else(|| "Start the bridge before revoking a device.".to_owned())?;
                let changed = bridge
                    .revoke_device(&id)
                    .await
                    .map_err(|error| error.to_string())?;
                let devices = bridge.devices().await.map_err(|error| error.to_string())?;
                self.emit(MobileUpdate::Devices(devices));
                self.emit(MobileUpdate::Done(if changed { "Device revoked. Its current credential no longer works." } else { "No revocation was made: this device is already revoked, absent or outside the bridge scope. The list has been refreshed." }.to_owned()));
            }
            MobileAction::PrepareCart { id, original } => {
                if !self.actor.bill {
                    return Err("Bill permission is required for phone scans.".to_owned());
                }
                let actor = self
                    .actor
                    .id
                    .as_deref()
                    .ok_or_else(|| "Sign in before adding a phone scan.".to_owned())?;
                let database = self
                    .scoped
                    .as_ref()
                    .ok_or_else(|| "Mobile queue scope is unavailable.".to_owned())?;
                let rows = database
                    .pending_mobile_cart_additions(100, actor)
                    .await
                    .map_err(|error| error.to_string())?;
                let row = rows.iter().find(|row| row.id == id).ok_or_else(|| {
                    "This scan is no longer pending in the active terminal. Refresh the queue."
                        .to_owned()
                })?;
                if !(1..=9999).contains(&row.qty) {
                    return Err("Phone scan quantity must be from 1 to 9999 units.".to_owned());
                }
                let (candidate, quote, name) = prepare_bill_addition(
                    database,
                    &original,
                    &row.barcode,
                    row.qty,
                    Some(&row.medicine_id),
                    None,
                )
                .await?;
                self.emit(MobileUpdate::Prepared {
                    id,
                    original,
                    candidate,
                    quote,
                    name,
                });
            }
            MobileAction::Consume(id) => {
                if !self.actor.bill {
                    return Err(
                        "Bill permission is required to acknowledge phone scans.".to_owned()
                    );
                }
                let actor = self
                    .actor
                    .id
                    .as_deref()
                    .ok_or_else(|| "Sign in before acknowledging a phone scan.".to_owned())?;
                let database = self
                    .scoped
                    .as_ref()
                    .ok_or_else(|| "Mobile queue scope is unavailable.".to_owned())?;
                let consumed = database.consume_mobile_cart_addition(&id, actor).await.map_err(|error| format!("The line is already in the bill, but acknowledgement failed: {error}. Retry acknowledgement; do not add the scan manually again."))?;
                self.emit(MobileUpdate::Consumed { id, consumed });
            }
            MobileAction::OpenBill(id) => {
                let (database, actor) = self.purchase_context()?;
                let upload = database.mobile_bill_upload(&id, actor).await.map_err(|error| ui_support::mobile_review_error(&error))?
                    .filter(|upload| upload.status == "needs_review")
                    .ok_or("This upload is no longer pending in the active terminal. Refresh the list.")?;
                let medicines = database
                    .medicines()
                    .await
                    .map_err(|error| error.to_string())?;
                let suppliers = database
                    .suppliers()
                    .await
                    .map_err(|error| error.to_string())?;
                let images = upload
                    .pages
                    .iter()
                    .map(|page| verified_mobile_image_path(&upload.id, page))
                    .collect();
                self.emit(MobileUpdate::BillOpened {
                    upload,
                    medicines,
                    suppliers,
                    images,
                });
                if let Some((bill_id, invoice)) = self.posted_bills.get(&id) {
                    self.emit(MobileUpdate::BillPosted {
                        id,
                        invoice: invoice.clone(),
                        bill_id: bill_id.clone(),
                        acknowledged: false,
                    });
                }
            }
            MobileAction::PostBill { id, draft } => {
                let (database, actor) = self.purchase_context()?;
                let upload = database
                    .mobile_bill_upload(&id, actor)
                    .await
                    .map_err(|error| ui_support::mobile_review_error(&error))?
                    .ok_or("Upload is missing or outside the active terminal.")?;
                if self.posted_bills.contains_key(&id) {
                    return Err("This upload has already posted. Retry status acknowledgement; do not post again.".to_owned());
                }
                if upload.status != "needs_review" {
                    return Err(
                        "This upload is no longer awaiting review. Refresh before continuing."
                            .to_owned(),
                    );
                }
                let bill = database
                    .post_purchase_bill(&draft, Some(actor))
                    .await
                    .map_err(|error| ui_support::mobile_review_error(&error))?;
                // Record confirmed success before the separate acknowledgement can fail.
                self.posted_bills
                    .insert(id.clone(), (bill.id, bill.invoice_number));
                self.acknowledge_mobile_bill(&id).await?;
            }
            MobileAction::RetryBillStatus(id) => {
                self.acknowledge_mobile_bill(&id).await?;
            }
            MobileAction::DiscardBill { id, reason } => {
                let (database, actor) = self.purchase_context()?;
                if self.posted_bills.contains_key(&id) {
                    return Err("The bill already posted. Verify Purchasing history and retry acknowledgement; it cannot be discarded.".to_owned());
                }
                let upload = database
                    .mobile_bill_upload(&id, actor)
                    .await
                    .map_err(|error| error.to_string())?
                    .filter(|upload| upload.status == "needs_review")
                    .ok_or("This upload is no longer pending in this terminal.")?;
                let reason = ui_support::mobile_discard_reason(&reason)?;
                if !database
                    .set_mobile_bill_status(&upload.id, "failed", &reason, actor)
                    .await
                    .map_err(|error| error.to_string())?
                {
                    return Err(
                        "Discard was not acknowledged. Refresh and check the upload status."
                            .to_owned(),
                    );
                }
                self.emit(MobileUpdate::BillDiscarded(id));
                self.poll(true).await?;
            }
            MobileAction::Quit => {}
        }
        Ok(())
    }
}

async fn run_mobile_worker(
    database: Arc<Database>,
    path: PathBuf,
    commands: mpsc::Receiver<MobileCommand>,
    events: mpsc::SyncSender<MobileEvent>,
) {
    let mut worker = DesktopBridge {
        database,
        path,
        events,
        generation: 0,
        actor: MobileActor::default(),
        bridge: None,
        scoped: None,
        scope_key: None,
        posted_bills: std::collections::HashMap::new(),
    };
    worker.emit(MobileUpdate::Address(detect_mobile_lan_address()));
    loop {
        match commands.recv_timeout(Duration::from_secs(3)) {
            Ok(MobileCommand {
                action: MobileAction::Quit,
                ..
            })
            | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(command) => {
                if matches!(command.action, MobileAction::Configure { .. }) {
                    worker.generation = command.generation;
                } else if command.generation != worker.generation {
                    continue;
                }
                if !matches!(
                    command.action,
                    MobileAction::Configure { .. } | MobileAction::Start(_) | MobileAction::Stop
                ) {
                    match worker.scope_is_current().await {
                        Ok(true) => {}
                        Ok(false) => {
                            worker.emit(MobileUpdate::ContextChanged);
                            continue;
                        }
                        Err(message) => {
                            worker.emit(MobileUpdate::Failure(message));
                            continue;
                        }
                    }
                }
                let review_action = matches!(
                    &command.action,
                    MobileAction::OpenBill(_)
                        | MobileAction::PostBill { .. }
                        | MobileAction::RetryBillStatus(_)
                        | MobileAction::DiscardBill { .. }
                );
                if let Err(message) = worker.handle(command.action).await {
                    worker.emit(if review_action {
                        MobileUpdate::BillFailure(message)
                    } else {
                        MobileUpdate::Failure(message)
                    });
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if worker.bridge.is_some() {
                    match worker.scope_is_current().await {
                        Ok(true) => {
                            if let Err(message) = worker.poll(false).await {
                                worker.emit(MobileUpdate::PollFailure(message));
                            }
                        }
                        Ok(false) => worker.emit(MobileUpdate::ContextChanged),
                        Err(message) => worker.emit(MobileUpdate::PollFailure(message)),
                    }
                }
            }
        }
    }
    if let Err(message) = worker.stop().await {
        eprintln!("{message}");
    }
}

fn detect_mobile_lan_address() -> Result<String, String> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .map_err(|error| format!("Could not detect LAN IPv4: {error}. Enter it manually."))?;
    // UDP connect selects a route without sending a datagram or contacting DNS.
    for destination in ["192.168.1.1:9", "10.255.255.255:9", "8.8.8.8:80"] {
        if socket.connect(destination).is_ok() {
            if let Ok(address) = socket.local_addr() {
                if ui_support::normalize_lan_url(&address.ip().to_string(), 7345).is_ok() {
                    return Ok(address.ip().to_string());
                }
            }
        }
    }
    Err("No usable private LAN IPv4 address was detected. Enter this desktop's LAN IPv4 address manually.".to_owned())
}

fn refresh_inventory(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    medicines: &RefCell<Vec<MedicineRecord>>,
) -> Result<(), String> {
    let records = runtime
        .block_on(database.medicines())
        .map_err(|error| inventory_error_message(&error))?;
    let today = runtime.block_on(database.business_date()).ok();
    apply_inventory_records_on(window, medicines, records, today.as_ref());
    let selected = usize::try_from(window.get_inventory_medicine_index())
        .ok()
        .and_then(|index| medicines.borrow().get(index).cloned());
    match selected {
        Some(medicine) => apply_medicine_detail(window, database, runtime, &medicine),
        None => clear_medicine_detail(window),
    }
    Ok(())
}

fn apply_inventory_records(
    window: &MainWindow,
    medicines: &RefCell<Vec<MedicineRecord>>,
    records: Vec<MedicineRecord>,
) {
    apply_inventory_records_on(window, medicines, records, None);
}

fn apply_inventory_records_on(
    window: &MainWindow,
    medicines: &RefCell<Vec<MedicineRecord>>,
    records: Vec<MedicineRecord>,
    today: Option<&BusinessDate>,
) {
    clear_medicine_detail(window);
    let views = records
        .iter()
        .map(|record| medicine_view(record, today))
        .collect::<Vec<_>>();
    let choices = ui_support::medicine_choice_labels(&records)
        .into_iter()
        .map(Into::into)
        .collect::<Vec<slint::SharedString>>();
    *medicines.borrow_mut() = records;
    window.set_medicines(ModelRc::new(VecModel::from(views)));
    window.set_medicine_choices(ModelRc::new(VecModel::from(choices)));
}

fn refresh_pharmacists(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    pharmacists: &RefCell<Vec<PharmacistRecord>>,
) -> Result<(), String> {
    let records = runtime
        .block_on(database.pharmacists())
        .map_err(|error| ledger_error_message(&error))?;
    let choices = records
        .iter()
        .map(|pharmacist| {
            format!("{} ({})", pharmacist.name, pharmacist.registration_number).into()
        })
        .collect::<Vec<slint::SharedString>>();
    *pharmacists.borrow_mut() = records;
    window.set_pharmacist_choices(ModelRc::new(VecModel::from(choices)));
    Ok(())
}

fn refresh_suppliers(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    suppliers: &RefCell<Vec<SupplierRecord>>,
) -> Result<(), String> {
    let records = runtime
        .block_on(database.suppliers())
        .map_err(|error| purchasing_error_message(&error))?;
    let choices = records
        .iter()
        .map(|supplier| supplier.name.clone().into())
        .collect::<Vec<slint::SharedString>>();
    *suppliers.borrow_mut() = records;
    window.set_supplier_choices(ModelRc::new(VecModel::from(choices)));
    Ok(())
}

fn refresh_purchase_orders(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    orders: &RefCell<Vec<PurchaseOrderRecord>>,
) -> Result<(), String> {
    let records = runtime
        .block_on(database.purchase_orders())
        .map_err(|error| purchasing_error_message(&error))?;
    let views = records.iter().map(po_view).collect::<Vec<_>>();
    let open = records
        .iter()
        .filter(|order| order.status_code == "open")
        .map(|order| format!("{} · {}", order.po_number, order.supplier_name).into())
        .collect::<Vec<slint::SharedString>>();
    *orders.borrow_mut() = records;
    window.set_purchase_orders(ModelRc::new(VecModel::from(views)));
    window.set_open_po_choices(ModelRc::new(VecModel::from(open)));
    Ok(())
}

fn shortbook_view(item: &dzybills_storage::ShortbookItem) -> ShortbookView {
    ShortbookView {
        id: item.medicine_id.clone().into(),
        name: item.name.clone().into(),
        detail: format!(
            "{} on hand · level {} · sold 30d {} · suggest {} · {}",
            item.units_on_hand,
            item.reorder_level_units,
            item.sold_last_30d,
            item.suggested_units,
            item.last_supplier_name
                .as_deref()
                .unwrap_or("no supplier yet")
        )
        .into(),
    }
}

fn refresh_shortbook(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    actor: Option<&str>,
) -> Result<(), String> {
    let items = runtime
        .block_on(database.shortbook(actor))
        .map_err(|error| purchasing_error_message(&error))?;
    window.set_shortbook(ModelRc::new(VecModel::from(
        items.iter().map(shortbook_view).collect::<Vec<_>>(),
    )));
    Ok(())
}

fn po_view(order: &PurchaseOrderRecord) -> PurchaseOrderView {
    let status = PurchaseOrderStatus::from_code(&order.status_code)
        .map_or("Open", PurchaseOrderStatus::label);
    let expected = order
        .expected_on
        .as_deref()
        .map_or_else(String::new, |date| format!(" · due {date}"));
    PurchaseOrderView {
        number: order.po_number.clone().into(),
        supplier: order.supplier_name.clone().into(),
        detail: format!("{status} · {} lines{expected}", order.lines.len()).into(),
        total: money_text(order.total).into(),
    }
}

fn apply_po_lines(window: &MainWindow, lines: &[PoLineState]) {
    let views = lines
        .iter()
        .map(|line| PoLineView {
            name: line.name.clone().into(),
            units: line.units.to_string().into(),
            cost: money_text(line.unit_cost).into(),
            total: money_text(Money::from_paise(
                line.units.saturating_mul(line.unit_cost.paise()),
            ))
            .into(),
        })
        .collect::<Vec<_>>();
    window.set_po_lines(ModelRc::new(VecModel::from(views)));
}

fn open_order(
    orders: &RefCell<Vec<PurchaseOrderRecord>>,
    index: i32,
) -> Option<PurchaseOrderRecord> {
    let open = orders
        .borrow()
        .iter()
        .filter(|order| order.status_code == "open")
        .cloned()
        .collect::<Vec<_>>();
    usize::try_from(index)
        .ok()
        .and_then(|index| open.get(index).cloned())
}

fn supplier_payment_mode_from_index(index: i32) -> SupplierPaymentMode {
    match index {
        1 => SupplierPaymentMode::Bank,
        2 => SupplierPaymentMode::Upi,
        _ => SupplierPaymentMode::Cash,
    }
}

fn refresh_stock_audits(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    audits: &RefCell<Vec<StockAuditRecord>>,
) -> Result<(), String> {
    let records = runtime
        .block_on(database.stock_audits())
        .map_err(|error| inventory_error_message(&error))?;
    let views = records.iter().map(stock_audit_view).collect::<Vec<_>>();
    *audits.borrow_mut() = records;
    window.set_stock_audits(ModelRc::new(VecModel::from(views)));
    Ok(())
}

fn stock_audit_view(record: &StockAuditRecord) -> StockAuditView {
    StockAuditView {
        date: record.audit_date.clone().into(),
        detail: ui_support::stock_audit_detail(record.line_count, record.notes.as_deref()).into(),
        variance: variance_text(record.total_variance).into(),
    }
}

fn refresh_users(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    users: &RefCell<Vec<UserRecord>>,
) -> Result<(), String> {
    let records = runtime
        .block_on(database.users())
        .map_err(|error| access_error_message(&error))?;
    let views = records.iter().map(user_view).collect::<Vec<_>>();
    let choices = records
        .iter()
        .map(|user| format!("{} ({})", user.display_name, user.username).into())
        .collect::<Vec<slint::SharedString>>();
    *users.borrow_mut() = records;
    window.set_users(ModelRc::new(VecModel::from(views)));
    window.set_user_choices(ModelRc::new(VecModel::from(choices)));
    Ok(())
}

fn user_view(user: &UserRecord) -> UserView {
    UserView {
        name: user.display_name.clone().into(),
        username: user.username.clone().into(),
        roles: user
            .role_codes
            .iter()
            .filter_map(|code| Role::from_code(code))
            .map(|role| role.label().to_owned())
            .collect::<Vec<_>>()
            .join(", ")
            .into(),
        status: if user.is_active { "Active" } else { "Inactive" }.into(),
    }
}

// One explicit refresh owns the dashboard aggregate and its ancillary records.
// The desktop never supplies the storage API's trusted None actor context.
fn install_home_metrics(
    window: &MainWindow,
    database: &Arc<Database>,
    runtime: &Arc<Runtime>,
    session_user: &Rc<RefCell<Option<String>>>,
) {
    let weak = window.as_weak();
    let db = Arc::clone(database);
    let rt = Arc::clone(runtime);
    let user = Rc::clone(session_user);
    window.on_refresh_home(move || {
        let Some(window) = weak.upgrade() else { return };
        if !window.get_authenticated() {
            return;
        }
        window.set_home_loaded(false);
        window.set_home_error("".into());
        window.set_home_sales("—".into());
        window.set_home_bills("—".into());
        window.set_home_items_sold("—".into());
        window.set_home_average_bill("—".into());
        window.set_home_facts(ModelRc::default());
        window.set_home_payments(ModelRc::default());
        window.set_home_stock_facts(ModelRc::default());
        window.set_home_top_medicines(ModelRc::default());
        window.set_home_recent_bills(ModelRc::default());
        let Some(actor) = user.borrow().clone() else {
            window.set_home_error("Sign in again to refresh Home.".into());
            return;
        };
        match refresh_home(&window, &db, &rt, &actor) {
            Ok(()) => window.set_home_loaded(true),
            Err(error) => {
                window.set_home_error(format!("Could not load local overview: {error}").into())
            }
        }
    });
}

fn dashboard_metric(label: &str, value: String, detail: &str) -> DashboardMetricView {
    DashboardMetricView {
        label: label.into(),
        value: value.into(),
        detail: detail.into(),
    }
}

fn refresh_home(
    window: &MainWindow,
    db: &Database,
    rt: &Runtime,
    actor: &str,
) -> Result<(), StorageError> {
    use ui_support::{dashboard_gst, dashboard_money, dashboard_units};
    let date = rt.block_on(db.business_date())?;
    let active = rt.block_on(db.active_branch())?;
    let branches = rt.block_on(db.branches())?;
    let branch = branches
        .iter()
        .find(|branch| branch.id == active.branch_id)
        .ok_or(StorageError::BranchNotFound)?;
    window.set_home_date(date.to_iso().into());
    window.set_terminal_label(
        active
            .terminal_name
            .as_deref()
            .unwrap_or("No terminal")
            .into(),
    );
    window.set_home_state(branch.state.clone().into());
    let gstin = branch
        .gstin
        .as_deref()
        .filter(|value| !value.trim().is_empty());
    window.set_home_gstin(gstin.unwrap_or("Not recorded · TN prefix 33").into());
    window.set_home_gstin_warning(!gstin.is_some_and(|value| value.starts_with("33")));
    let license = branch
        .drug_license_number
        .as_deref()
        .filter(|value| !value.trim().is_empty());
    window.set_home_license(license.unwrap_or("Not recorded").into());
    window.set_home_license_warning(license.is_none());
    window.set_home_pharmacists(rt.block_on(db.pharmacists())?.len().to_string().into());
    if !window.get_can_reports() {
        return Ok(());
    }

    let summary = rt.block_on(db.dashboard_summary(date, date, Some(actor)))?;
    window.set_home_sales(dashboard_money(summary.sales_net).into());
    window.set_home_bills(dashboard_units(summary.bill_count).into());
    window.set_home_items_sold(dashboard_units(summary.items_sold).into());
    window.set_home_average_bill(if summary.bill_count == 0 {
        "—".into()
    } else {
        dashboard_money(summary.average_bill).into()
    });
    window.set_home_facts(ModelRc::new(VecModel::from(vec![
        dashboard_metric(
            "Discounts",
            dashboard_money(summary.discount_total),
            "Completed bills today",
        ),
        dashboard_metric(
            "GST collected",
            dashboard_gst(summary.cgst, summary.sgst),
            "CGST + SGST",
        ),
        dashboard_metric(
            "Returns",
            dashboard_money(summary.returns_total),
            &format!("{} credit notes today", summary.returns_count),
        ),
        dashboard_metric(
            "Purchases",
            dashboard_money(summary.purchases_total),
            &format!("{} posted bills today", summary.purchases_count),
        ),
    ])));
    window.set_home_payments(ModelRc::new(VecModel::from(
        ui_support::dashboard_payment_rows(&summary.payment_split)
            .into_iter()
            .map(|(label, amount)| dashboard_metric(label, amount, ""))
            .collect::<Vec<_>>(),
    )));
    window.set_home_stock_facts(ModelRc::new(VecModel::from(vec![
        dashboard_metric(
            "Stock at cost",
            dashboard_money(summary.stock_value_at_cost),
            "",
        ),
        dashboard_metric(
            "Stock at MRP",
            dashboard_money(summary.stock_value_at_mrp),
            "",
        ),
        dashboard_metric(
            "Units on hand",
            dashboard_units(summary.stock_units_on_hand),
            "",
        ),
        dashboard_metric(
            "Out of stock · medicines",
            dashboard_units(summary.out_of_stock_medicine_count),
            "",
        ),
        dashboard_metric(
            "Near expiry · units ≤30d",
            dashboard_units(summary.near_expiry_units),
            "",
        ),
        dashboard_metric(
            "Expired · units",
            dashboard_units(summary.expired_units),
            "",
        ),
    ])));
    window.set_home_top_medicines(ModelRc::new(VecModel::from(
        ui_support::dashboard_top_five(&summary.top_medicines)
            .into_iter()
            .map(|(name, units, amount)| DashboardMedicineView {
                name: name.into(),
                units: units.into(),
                amount: amount.into(),
            })
            .collect::<Vec<_>>(),
    )));
    // Sign-off, recent invoices and the statutory register remain separate records.
    window.set_home_signed(rt.block_on(db.daily_ledger(date))?.signoff.is_some());
    window.set_home_recent_bills(ModelRc::new(VecModel::from(
        rt.block_on(db.recent_invoices(12))?
            .iter()
            .map(|bill| RecentBillView {
                number: bill.invoice_number.clone().into(),
                date: chrono::DateTime::from_timestamp(bill.created_at, 0)
                    .map(|time| {
                        (time + chrono::Duration::minutes(330))
                            .format("%d-%m-%y")
                            .to_string()
                    })
                    .unwrap_or_else(|| "—".to_owned())
                    .into(),
                customer: bill.customer_name.as_deref().unwrap_or("Walk-in").into(),
                payment: bill.payment_mode_code.to_uppercase().into(),
                items: bill.line_count.to_string().into(),
                total: dashboard_money(bill.total).into(),
            })
            .collect::<Vec<_>>(),
    )));
    window.set_home_register(
        rt.block_on(db.prescription_register(date, date))?
            .iter()
            .map(|record| record.items.len())
            .sum::<usize>()
            .to_string()
            .into(),
    );
    Ok(())
}

fn apply_permissions(window: &MainWindow, role_codes: &[String]) {
    let has = |permission: Permission| permits_any(role_codes, permission);
    window.set_can_administer(has(Permission::Administer));
    let can_bill = has(Permission::Bill);
    window.set_can_bill(can_bill);
    window.set_can_inventory(has(Permission::ManageInventory));
    window.set_can_purchase(has(Permission::Purchase));
    window.set_can_reports(has(Permission::ViewReports));
    window.set_can_sign_ledger(has(Permission::SignLedger));
    window.set_can_audit(has(Permission::Audit));
    window.set_can_sync(has(Permission::Sync));
    if !can_bill && has(Permission::Audit) {
        window.set_screen(11);
    }
    let display = role_codes
        .iter()
        .filter_map(|code| Role::from_code(code))
        .map(|role| role.label().to_owned())
        .collect::<Vec<_>>()
        .join(", ");
    window.set_signed_in_user(display.into());
}

fn variance_text(variance: i64) -> String {
    if variance > 0 {
        format!("+{variance}")
    } else {
        variance.to_string()
    }
}

fn import_medicines_file(database: &Database, runtime: &Runtime) -> Result<ImportOutcome, String> {
    let path = import_path()?;
    if !path.exists() {
        let template = format!(
            "{MEDICINE_CSV_HEADER}\nParacetamol 500,Paracetamol,Dzy Labs,500 mg,Tablet,general,30049099,12,10,10,20,8901234567890\n"
        );
        let path = write_and_open("import", "medicines.csv", &template)?;
        return Ok(ImportOutcome::Template(path));
    }

    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let drafts = parse_medicine_csv(&text).map_err(|error| format!("Import failed: {error}"))?;
    runtime
        .block_on(database.import_medicines(&drafts))
        .map_err(|error| inventory_error_message(&error))?;
    Ok(ImportOutcome::Imported(drafts.len()))
}

fn import_path() -> Result<PathBuf, String> {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .ok_or_else(|| "Could not find a local application data directory.".to_owned())?;
    Ok(root.join("DzyBills").join("import").join("medicines.csv"))
}

fn print_label(
    database: &Database,
    runtime: &Runtime,
    medicine: &MedicineRecord,
) -> Result<String, String> {
    let installation = runtime
        .block_on(database.installation())
        .map_err(|error| invoice_error_message(&error))?
        .ok_or_else(|| "The pharmacy setup is missing.".to_owned())?;
    let settings = runtime
        .block_on(database.print_settings(None))
        .map_err(|error| error.to_string())?;
    let barcode = medicine.barcodes.first().cloned().ok_or_else(|| {
        "Register a barcode for this medicine before printing a label.".to_owned()
    })?;
    let label = Label {
        pharmacy_name: installation.pharmacy_name,
        medicine_name: medicine.name.clone(),
        strength: medicine.strength.clone(),
        barcode,
        price: medicine.nearest_mrp,
        batch_number: None,
        expiry: medicine.nearest_expiry.clone(),
    };
    let stem = safe_file_name(&medicine.name);
    match settings.label_format {
        LabelFormat::Svg => {
            let svg = render_label_svg(&label).map_err(|error| error.to_string())?;
            let path = write_file("labels", &format!("{stem}.svg"), &svg)?;
            open_path(&path)?;
            Ok(format!(
                "Barcode label saved to {} and opened.",
                path.display()
            ))
        }
        LabelFormat::Tspl | LabelFormat::Zpl => {
            let (commands, extension) = if settings.label_format == LabelFormat::Tspl {
                (
                    render_label_tspl(&label, settings.label_width_mm, settings.label_height_mm)
                        .map_err(|error| error.to_string())?,
                    "tspl",
                )
            } else {
                (
                    render_label_zpl(&label, settings.label_width_mm, settings.label_height_mm)
                        .map_err(|error| error.to_string())?,
                    "zpl",
                )
            };
            if settings.output == PrintOutput::TextFile {
                let path = write_file("labels", &format!("{stem}.{extension}"), &commands)?;
                open_path(&path)?;
                Ok(format!(
                    "{} label commands saved to {} and opened.",
                    settings.label_format.label(),
                    path.display()
                ))
            } else {
                let target = printer::print_raw(&settings, commands.as_bytes())
                    .map_err(|error| error.replace("receipt", "label"))?;
                Ok(format!(
                    "{} label sent to {} ({} copies).",
                    settings.label_format.label(),
                    target.label(),
                    settings.copies
                ))
            }
        }
    }
}

fn refresh_branches(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    branches: &RefCell<Vec<BranchRecord>>,
) -> Result<(), String> {
    let records = runtime
        .block_on(database.branches())
        .map_err(|error| branch_error_message(&error))?;
    let active = runtime
        .block_on(database.active_branch())
        .map_err(|error| branch_error_message(&error))?;
    let views = records
        .iter()
        .map(|branch| branch_view(branch, &active))
        .collect::<Vec<_>>();
    *branches.borrow_mut() = records;
    let report_choices = std::iter::once("All branches".to_owned())
        .chain(
            branches
                .borrow()
                .iter()
                .map(|branch| format!("{} ({})", branch.name, branch.code)),
        )
        .map(Into::into)
        .collect::<Vec<slint::SharedString>>();
    window.set_report_branch_choices(ModelRc::new(VecModel::from(report_choices)));
    window.set_branch_choices(ModelRc::new(VecModel::from(
        branches
            .borrow()
            .iter()
            .map(|branch| branch.name.clone().into())
            .collect::<Vec<slint::SharedString>>(),
    )));
    window.set_branches(ModelRc::new(VecModel::from(views)));
    window.set_active_branch_name(active.branch_name.into());
    window.invoke_refresh_home();
    Ok(())
}

fn branch_view(branch: &BranchRecord, active: &ActiveBranch) -> BranchView {
    BranchView {
        name: branch.name.clone().into(),
        code: branch.code.clone().into(),
        state: branch.state.clone().into(),
        prefix: branch.invoice_prefix.clone().into(),
        terminal: branch.code.clone().into(),
        active: branch.id == active.branch_id,
    }
}
fn clear_customer_statement(window: &MainWindow) {
    window.set_customer_ledger(ModelRc::new(VecModel::from(
        Vec::<CustomerLedgerView>::new(),
    )));
    window.set_customer_ledger_label("Select an account.".into());
    window.set_customer_ledger_page(0);
    window.set_customer_ledger_has_more(false);
}

fn load_customer_statement(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    customer_id: &str,
    page: u32,
) -> Result<(), String> {
    let statement = runtime
        .block_on(database.customer_statement_page(customer_id, page))
        .map_err(|error| error.to_string())?;
    let rows = statement
        .entries
        .iter()
        .map(|entry| CustomerLedgerView {
            kind: entry.kind.to_string().into(),
            amount: money_text(entry.amount).into(),
            reference: entry
                .invoice_number
                .clone()
                .or_else(|| entry.note.clone())
                .unwrap_or_default()
                .into(),
            date: transfer_date(entry.created_at).into(),
        })
        .collect::<Vec<_>>();
    window.set_customer_ledger(ModelRc::new(VecModel::from(rows)));
    window.set_customer_ledger_page(i32::try_from(statement.page).unwrap_or(0));
    window.set_customer_ledger_has_more(statement.has_more);
    window.set_customer_ledger_label(
        format!(
            "Page {} · {} total entries",
            statement.page + 1,
            statement.total_entries
        )
        .into(),
    );
    Ok(())
}

fn refresh_customers(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    customers: &RefCell<Vec<CustomerOutstanding>>,
) -> Result<(), String> {
    let records = runtime
        .block_on(database.customer_outstandings(true))
        .map_err(|error| error.to_string())?;
    let views = records
        .iter()
        .map(|record| CustomerView {
            id: record.customer_id.clone().into(),
            name: record.name.clone().into(),
            phone: if record.phone.is_empty() {
                "—".to_owned()
            } else {
                record.phone.clone()
            }
            .into(),
            kind: record.kind.label().into(),
            trade: if record.kind == CustomerKind::Wholesale {
                format!("{}%", record.trade_discount_bp / 100)
            } else {
                "—".to_owned()
            }
            .into(),
            outstanding: money_text(record.outstanding).into(),
            status: "Active".into(),
            active: true,
        })
        .collect::<Vec<_>>();
    *customers.borrow_mut() = records;
    window.set_customers(ModelRc::new(VecModel::from(views)));
    Ok(())
}

fn clear_medicine_detail(window: &MainWindow) {
    window.set_inventory_detail_loaded(false);
    window.set_inventory_rack_input("".into());
    window.set_inventory_bin_input("".into());
    window.set_inventory_ptr_input("".into());
    window.set_mrp_history(ModelRc::new(VecModel::from(Vec::<MrpHistoryView>::new())));
    window.set_mrp_history_title("MRP history".into());
}

fn apply_medicine_detail(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    medicine: &MedicineRecord,
) {
    window.set_inventory_detail_loaded(true);
    window.set_inventory_rack_input(medicine.rack.clone().unwrap_or_default().into());
    window.set_inventory_bin_input(medicine.bin.clone().unwrap_or_default().into());
    window.set_inventory_ptr_input(
        medicine
            .ptr_per_unit
            .map(|value| value.to_string())
            .unwrap_or_default()
            .into(),
    );
    let history = runtime
        .block_on(database.mrp_history(&medicine.id))
        .unwrap_or_default();
    apply_mrp_history(window, &medicine.name, history);
}

fn apply_mrp_history(window: &MainWindow, medicine: &str, history: Vec<MrpHistoryRecord>) {
    let views = history
        .into_iter()
        .take(6)
        .map(|row| MrpHistoryView {
            date: transfer_date(row.created_at).into(),
            batch: row.batch_number.into(),
            mrp: money_text(row.mrp_per_unit).into(),
            source: match row.source.as_str() {
                "receipt" => "Receipt",
                "purchase" => "Purchase",
                "transfer_in" => "Transfer in",
                other => other,
            }
            .into(),
        })
        .collect::<Vec<_>>();
    window.set_mrp_history(ModelRc::new(VecModel::from(views)));
    window.set_mrp_history_title(format!("MRP history · {medicine}").into());
}

fn apply_transfer_cart(window: &MainWindow, cart: &[TransferCartLine]) {
    let views = cart
        .iter()
        .map(|line| TransferCartView {
            name: line.name.clone().into(),
            units: line.units.to_string().into(),
        })
        .collect::<Vec<_>>();
    window.set_transfer_cart(ModelRc::new(VecModel::from(views)));
}

fn refresh_stock_transfers(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    transfers: &RefCell<Vec<StockTransferRecord>>,
    branches: &RefCell<Vec<BranchRecord>>,
) -> Result<(), String> {
    let records = runtime
        .block_on(database.stock_transfers())
        .map_err(|error| error.to_string())?;
    let active = runtime
        .block_on(database.active_branch())
        .map_err(|error| error.to_string())?;
    let all_branches = runtime
        .block_on(database.branches())
        .map_err(|error| error.to_string())?;
    let destinations = all_branches
        .iter()
        .filter(|branch| branch.id != active.branch_id)
        .cloned()
        .collect::<Vec<_>>();
    let views = records
        .iter()
        .map(|record| StockTransferView {
            id: record.id.clone().into(),
            number: record.transfer_number.clone().into(),
            route: format!("{} → {}", record.from_branch_name, record.to_branch_name).into(),
            direction: record.direction.label().into(),
            units: record.total_units.to_string().into(),
            status: StockTransferStatus::from_code(&record.status_code)
                .map_or(record.status_code.clone(), |status| {
                    status.label().to_owned()
                })
                .into(),
            date: transfer_date(record.created_at).into(),
            direction_code: record.direction.code().into(),
            status_code: record.status_code.clone().into(),
        })
        .collect::<Vec<_>>();
    let choices = destinations
        .iter()
        .map(|branch| format!("{} ({})", branch.name, branch.code).into())
        .collect::<Vec<slint::SharedString>>();
    *transfers.borrow_mut() = records;
    *branches.borrow_mut() = destinations;
    window.set_stock_transfers(ModelRc::new(VecModel::from(views)));
    window.set_transfer_branch_choices(ModelRc::new(VecModel::from(choices)));
    if window.get_transfer_destination_index()
        >= i32::try_from(branches.borrow().len()).unwrap_or(i32::MAX)
    {
        window.set_transfer_destination_index(0);
    }
    window.set_transfer_selection(-1);
    window.set_transfer_items(ModelRc::new(VecModel::from(
        Vec::<StockTransferItemView>::new(),
    )));
    window.set_transfer_items_label("Select a transfer.".into());
    Ok(())
}

fn transfer_date(timestamp: i64) -> String {
    chrono::DateTime::from_timestamp(timestamp, 0)
        .map_or_else(|| "—".to_owned(), |time| time.format("%d %b").to_string())
}

fn location_label(rack: Option<&str>, bin: Option<&str>) -> String {
    match (rack, bin) {
        (Some(rack), Some(bin)) => format!("{rack} / {bin}"),
        (Some(rack), None) => rack.to_owned(),
        (None, Some(bin)) => bin.to_owned(),
        (None, None) => "—".to_owned(),
    }
}

fn refresh_doctors(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    doctors: &RefCell<Vec<DoctorRecord>>,
    billing_doctors: &RefCell<Vec<DoctorRecord>>,
) -> Result<(), String> {
    let records = runtime
        .block_on(database.doctors(None))
        .map_err(|error| error.to_string())?;
    let summaries = runtime
        .block_on(database.doctor_summaries(None))
        .map_err(|error| error.to_string())?;
    let views = records
        .iter()
        .map(|record| DoctorView {
            id: record.id.clone().into(),
            name: record.name.clone().into(),
            registration: if record.registration_number.is_empty() {
                "—".to_owned()
            } else {
                record.registration_number.clone()
            }
            .into(),
            specialty: if record.specialty.is_empty() {
                "—".to_owned()
            } else {
                record.specialty.clone()
            }
            .into(),
            commission: format!("{}%", doctor_commission_label(record.commission_bp)).into(),
            status: if record.is_active {
                "Active".to_owned()
            } else {
                "Inactive".to_owned()
            }
            .into(),
        })
        .collect::<Vec<_>>();
    let commission_views = summaries
        .iter()
        .map(|summary| DoctorCommissionView {
            id: summary.id.clone().into(),
            name: summary.name.clone().into(),
            earned: money_text(summary.earned).into(),
            paid: money_text(summary.paid).into(),
            outstanding: money_text(summary.outstanding).into(),
        })
        .collect::<Vec<_>>();
    let active = records
        .iter()
        .filter(|record| record.is_active)
        .cloned()
        .collect::<Vec<_>>();
    let choices = std::iter::once("No referral doctor".to_owned())
        .chain(active.iter().map(|record| {
            if record.registration_number.is_empty() {
                record.name.clone()
            } else {
                format!("{} · {}", record.name, record.registration_number)
            }
        }))
        .map(Into::into)
        .collect::<Vec<slint::SharedString>>();
    *doctors.borrow_mut() = records;
    *billing_doctors.borrow_mut() = active;
    window.set_doctors(ModelRc::new(VecModel::from(views)));
    window.set_doctor_commissions(ModelRc::new(VecModel::from(commission_views)));
    window.set_billing_doctor_choices(ModelRc::new(VecModel::from(choices)));
    if window.get_billing_doctor_index()
        >= i32::try_from(billing_doctors.borrow().len() + 1).unwrap_or(i32::MAX)
    {
        window.set_billing_doctor_index(0);
    }
    Ok(())
}

fn doctor_commission_label(basis_points: u16) -> String {
    if basis_points % 100 == 0 {
        (basis_points / 100).to_string()
    } else {
        format!("{}.{:02}", basis_points / 100, basis_points % 100)
    }
}

fn doctor_payout_mode_from_index(index: i32) -> DoctorPayoutMode {
    match index {
        1 => DoctorPayoutMode::Bank,
        2 => DoctorPayoutMode::Upi,
        _ => DoctorPayoutMode::Cash,
    }
}

fn doctor_error_message(error: &StorageError) -> String {
    error.to_string()
}

fn refresh_offers(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    offers: &RefCell<Vec<OfferRecord>>,
    medicines: &RefCell<Vec<MedicineRecord>>,
    actor_user_id: Option<&str>,
) -> Result<(), String> {
    let records = runtime
        .block_on(database.offers(actor_user_id))
        .map_err(|error| error.to_string())?;
    if medicines.borrow().is_empty() {
        *medicines.borrow_mut() = runtime
            .block_on(database.medicines())
            .map_err(|error| error.to_string())?;
    }
    let medicine_choices = std::iter::once("All medicines".to_owned())
        .chain(medicines.borrow().iter().map(medicine_choice))
        .map(Into::into)
        .collect::<Vec<slint::SharedString>>();
    let views = records
        .iter()
        .map(|record| OfferView {
            id: record.id.clone().into(),
            name: record.name.clone().into(),
            medicine: record
                .medicine_name
                .clone()
                .unwrap_or_else(|| "All medicines".to_owned())
                .into(),
            benefit: record.kind.label().into(),
            validity: format!(
                "{} → {}",
                record.starts_on.to_iso(),
                record.ends_on.to_iso()
            )
            .into(),
            status: if record.is_active {
                "Active"
            } else {
                "Inactive"
            }
            .into(),
        })
        .collect::<Vec<_>>();
    *offers.borrow_mut() = records;
    window.set_offers(ModelRc::new(VecModel::from(views)));
    window.set_offer_medicine_choices(ModelRc::new(VecModel::from(medicine_choices)));
    Ok(())
}

fn refresh_after_branch_switch(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    medicines: &Rc<RefCell<Vec<MedicineRecord>>>,
    suppliers: &Rc<RefCell<Vec<SupplierRecord>>>,
    purchase_orders: &Rc<RefCell<Vec<PurchaseOrderRecord>>>,
    stock_audits: &Rc<RefCell<Vec<StockAuditRecord>>>,
) -> Result<(), String> {
    refresh_inventory(window, database, runtime, medicines)?;
    refresh_suppliers(window, database, runtime, suppliers)?;
    refresh_purchase_orders(window, database, runtime, purchase_orders)?;
    refresh_stock_audits(window, database, runtime, stock_audits)?;
    Ok(())
}

fn branch_error_message(error: &StorageError) -> String {
    match error {
        StorageError::Administration(branch_error) => {
            format!("Check the branch details: {branch_error}.")
        }
        StorageError::BranchNotFound => "That branch or terminal does not exist.".to_owned(),
        StorageError::Forbidden => "Your role does not allow this action.".to_owned(),
        StorageError::NotConfigured => "Finish the pharmacy setup first.".to_owned(),
        _ => "Could not update the branch setup. Please try again.".to_owned(),
    }
}

fn access_error_message(error: &StorageError) -> String {
    match error {
        StorageError::Access(access_error) => format!("Check the account: {access_error}."),
        StorageError::DuplicateUsername(username) => {
            format!("Username {username} is already taken.")
        }
        StorageError::RoleNotFound(role) => format!("Role {role} is not configured."),
        StorageError::UserNotFound => "That user no longer exists.".to_owned(),
        StorageError::NoRoles => "Assign at least one role.".to_owned(),
        StorageError::Forbidden => "Your role does not allow this action.".to_owned(),
        StorageError::NotConfigured => "Finish the pharmacy setup first.".to_owned(),
        _ => "Could not update the account. Please try again.".to_owned(),
    }
}

fn purchasing_error_message(error: &StorageError) -> String {
    match error {
        StorageError::Purchasing(purchasing_error) => {
            format!("Check the purchase: {purchasing_error}.")
        }
        StorageError::SupplierNotFound => "Choose a supplier first.".to_owned(),
        StorageError::PurchaseOrderNotFound => "That purchase order no longer exists.".to_owned(),
        StorageError::PurchaseOrderClosed => "This purchase order is already closed.".to_owned(),
        StorageError::MedicineNotFound => "That medicine is not in the catalogue.".to_owned(),
        StorageError::Forbidden => "Your role does not allow this action.".to_owned(),
        StorageError::NotConfigured => "Finish the pharmacy setup first.".to_owned(),
        _ => "Could not save the purchase order. Please try again.".to_owned(),
    }
}

fn resolve_date(
    database: &Database,
    runtime: &Runtime,
    text: &str,
) -> Result<BusinessDate, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        runtime
            .block_on(database.business_date())
            .map_err(|error| ledger_error_message(&error))
    } else {
        BusinessDate::parse(trimmed).map_err(|error| error.to_string())
    }
}

fn load_register_view(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    from_text: &str,
    to_text: &str,
    state: &RefCell<Option<RegisterState>>,
) -> Result<usize, String> {
    let from = resolve_date(database, runtime, from_text)?;
    let to = resolve_date(database, runtime, to_text)?;
    let records = runtime
        .block_on(database.prescription_register(from, to))
        .map_err(|error| invoice_error_message(&error))?;
    let entries = register_entries(&records);
    let count = entries.len();
    *state.borrow_mut() = Some(RegisterState { records, from, to });
    window.set_register_lines(ModelRc::new(VecModel::from(entries)));
    Ok(count)
}

fn register_entries(records: &[PrescriptionRecord]) -> Vec<RegisterLine> {
    records
        .iter()
        .flat_map(|record| {
            record
                .items
                .iter()
                .map(|item| RegisterLine {
                    date: record.invoice_date.clone().into(),
                    invoice: record.invoice_number.clone().into(),
                    patient: record.patient_name.clone().into(),
                    prescriber: match record.prescriber_registration_number.as_deref() {
                        Some(registration) => {
                            format!("{} ({registration})", record.prescriber_name)
                        }
                        None => record.prescriber_name.clone(),
                    }
                    .into(),
                    medicine: format!(
                        "{} · {}",
                        item.medicine_name,
                        item.schedule_code.to_uppercase()
                    )
                    .into(),
                    units: format!("{} units", item.units).into(),
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn load_ledger_view(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    date_text: &str,
) -> Result<(), String> {
    let date = resolve_date(database, runtime, date_text)?;
    let day = runtime
        .block_on(database.daily_ledger(date))
        .map_err(|error| ledger_error_message(&error))?;
    let book = runtime
        .block_on(database.day_book(date, None))
        .map_err(|error| ledger_error_message(&error))?;
    let reconciliation = runtime
        .block_on(database.cash_reconciliation(date, None))
        .map_err(|error| ledger_error_message(&error))?;
    apply_ledger(window, &day);
    apply_day_book(window, &book);
    apply_reconciliation(window, &reconciliation, day.signoff.is_some());
    Ok(())
}

fn apply_ledger(window: &MainWindow, day: &LedgerDay) {
    window.set_ledger_invoices(day.summary.invoice_count.to_string().into());
    window.set_ledger_sales(money_text(day.summary.total).into());
    window.set_ledger_gst(
        money_text(Money::from_paise(
            day.summary.cgst.paise() + day.summary.sgst.paise(),
        ))
        .into(),
    );
    window.set_ledger_cash(money_text(day.summary.cash).into());
    window.set_ledger_upi(money_text(day.summary.upi).into());
    window.set_ledger_card(money_text(day.summary.card).into());
    window.set_ledger_credit(money_text(day.summary.credit).into());
    window.set_ledger_date_text(day.summary.date.to_iso().into());

    let status = match &day.signoff {
        Some(signoff) => format!(
            "Signed off by {} ({}). Fingerprint {}.",
            signoff.pharmacist_name,
            signature_label(&signoff.signature_method_code),
            signoff.record_hash
        ),
        None => format!(
            "{}: {} bills, not signed off yet.",
            day.summary.date, day.summary.invoice_count
        ),
    };
    window.set_ledger_status(status.into());
}

fn apply_day_book(window: &MainWindow, entries: &[DayBookEntry]) {
    let rows = entries
        .iter()
        .map(|entry| {
            let time = chrono::DateTime::from_timestamp(entry.occurred_at, 0)
                .map(|time| {
                    time.with_timezone(&chrono::Local)
                        .format("%H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            DayBookView {
                id: entry.id.clone().into(),
                time: time.into(),
                kind: entry.kind.label().into(),
                reference: entry.reference.clone().into(),
                party: entry.party.clone().unwrap_or_default().into(),
                mode: entry.mode.clone().unwrap_or_default().into(),
                amount: money_text(entry.amount).into(),
                note: entry.note.clone().unwrap_or_default().into(),
                negative: entry.amount.is_negative(),
            }
        })
        .collect::<Vec<_>>();
    window.set_ledger_day_book(ModelRc::new(VecModel::from(rows)));
}

fn apply_reconciliation(window: &MainWindow, reconciliation: &CashReconciliation, signed: bool) {
    window.set_ledger_opening_input(reconciliation.opening_cash.to_string().into());
    window.set_ledger_counted_input(
        reconciliation
            .counted_cash
            .map(|cash| cash.to_string())
            .unwrap_or_default()
            .into(),
    );
    window.set_ledger_variance(
        reconciliation
            .variance
            .map_or_else(|| "—".to_owned(), money_text)
            .into(),
    );
    window.set_ledger_recon_note(reconciliation.note.clone().unwrap_or_default().into());
    window.set_ledger_recon_cash_sales(money_text(reconciliation.cash_sales).into());
    window.set_ledger_cash_expenses(money_text(reconciliation.cash_expenses).into());
    window.set_ledger_cash_refunds(money_text(reconciliation.cash_refunds).into());
    window.set_ledger_cash_supplier(money_text(reconciliation.cash_supplier_payments).into());
    window.set_ledger_expected(money_text(reconciliation.expected_cash).into());
    window.set_ledger_signed(signed);
    window.set_ledger_recon_status(
        reconciliation
            .reconciled_at
            .map_or_else(
                || "Drawer not reconciled yet.".to_owned(),
                |at| {
                    chrono::DateTime::from_timestamp(at, 0).map_or_else(
                        || "Drawer count saved.".to_owned(),
                        |time| {
                            format!(
                                "Drawer count saved {}.",
                                time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M")
                            )
                        },
                    )
                },
            )
            .into(),
    );
}

fn signature_from_index(index: i32) -> SignatureMethod {
    match index {
        1 => SignatureMethod::Printed,
        _ => SignatureMethod::Electronic,
    }
}

fn signature_label(code: &str) -> &'static str {
    SignatureMethod::from_code(code).map_or("Printed", SignatureMethod::label)
}

fn load_return_bill_view(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    detail: &RefCell<Option<InvoiceDetail>>,
    invoice_number: &str,
) -> Result<(), String> {
    if invoice_number.trim().is_empty() {
        return Err("Enter or scan an invoice number.".to_owned());
    }
    let loaded = runtime
        .block_on(database.invoice_by_number(invoice_number))
        .map_err(|error| return_error_message(&error))?;
    let Some(loaded) = loaded else {
        return Err("No bill matches that invoice number.".to_owned());
    };

    let views = loaded
        .lines
        .iter()
        .map(return_line_view)
        .collect::<Vec<_>>();
    let choices = loaded
        .lines
        .iter()
        .map(|line| {
            format!(
                "{} · batch {} · {} returnable",
                line.medicine_name, line.batch_number, line.returnable_units
            )
            .into()
        })
        .collect::<Vec<slint::SharedString>>();
    window.set_return_lines(ModelRc::new(VecModel::from(views)));
    window.set_return_choices(ModelRc::new(VecModel::from(choices)));
    window.set_return_summary(
        format!(
            "Invoice {} · {} · {} lines",
            loaded.invoice.invoice_number,
            money_text(loaded.invoice.total),
            loaded.invoice.line_count
        )
        .into(),
    );
    *detail.borrow_mut() = Some(loaded);
    Ok(())
}

fn return_line_view(line: &InvoiceDetailLine) -> ReturnLineView {
    ReturnLineView {
        name: format!("{} · batch {}", line.medicine_name, line.batch_number).into(),
        sold: line.sold_units.to_string().into(),
        returned: line.returned_units.to_string().into(),
        returnable: line.returnable_units.to_string().into(),
        price: money_text(line.total).into(),
    }
}

fn load_gst_view(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    from_text: &str,
    to_text: &str,
) -> Result<GstReport, String> {
    let from = resolve_date(database, runtime, from_text)?;
    let to = resolve_date(database, runtime, to_text)?;
    let report = runtime
        .block_on(database.gst_report(from, to))
        .map_err(|error| ledger_error_message(&error))?;

    let rows = report
        .rates
        .iter()
        .map(|row| GstRateView {
            rate: format!("{}%", row.rate_percent).into(),
            taxable: money_text(row.taxable).into(),
            cgst: money_text(row.cgst).into(),
            sgst: money_text(row.sgst).into(),
            igst: money_text(row.igst).into(),
            total: money_text(row.total).into(),
        })
        .collect::<Vec<_>>();
    window.set_gst_rates(ModelRc::new(VecModel::from(rows)));
    let doctor_rows = report
        .doctors
        .iter()
        .map(|row| GstDoctorView {
            doctor: row.doctor.clone().into(),
            registration: if row.registration.is_empty() {
                "—".to_owned()
            } else {
                row.registration.clone()
            }
            .into(),
            bills: row.invoice_count.to_string().into(),
            taxable: money_text(row.taxable).into(),
            cgst: money_text(row.cgst).into(),
            sgst: money_text(row.sgst).into(),
            igst: money_text(row.igst).into(),
            total: money_text(row.total).into(),
        })
        .collect::<Vec<_>>();
    window.set_gst_doctors(ModelRc::new(VecModel::from(doctor_rows)));
    window.set_gst_wholesale_revenue(money_text(report.wholesale_margin.taxable).into());
    window.set_gst_wholesale_cost(money_text(report.wholesale_margin.cost).into());
    window.set_gst_wholesale_margin(money_text(report.wholesale_margin.margin).into());
    window.set_gst_invoices(report.invoice_count.to_string().into());
    window.set_gst_taxable(money_text(report.taxable).into());
    window.set_gst_cgst(money_text(report.cgst).into());
    window.set_gst_sgst(money_text(report.sgst).into());
    window.set_gst_igst(money_text(report.igst).into());
    window.set_gst_total(money_text(report.total).into());
    Ok(report)
}

fn report_filter(
    database: &Database,
    runtime: &Runtime,
    from_text: &str,
    to_text: &str,
    branch_id: Option<String>,
) -> Result<ReportFilter, String> {
    let from = resolve_date(database, runtime, from_text)?;
    let to = resolve_date(database, runtime, to_text)?;
    if from > to {
        return Err("The report end date must not precede the start date.".to_owned());
    }
    Ok(ReportFilter {
        from,
        to,
        branch_id,
    })
}

fn margin_percent(bp: i64) -> String {
    let sign = if bp < 0 { "-" } else { "" };
    let abs = bp.unsigned_abs();
    format!("{sign}{}.{:02}%", abs / 100, abs % 100)
}

fn trading_line_views(report: &dzybills_domain::TradingReport) -> Vec<TradingLineView> {
    let mut lines = Vec::new();
    for row in report
        .by_branch
        .iter()
        .chain(std::iter::once(&report.consolidated))
    {
        let push = |lines: &mut Vec<TradingLineView>, label: String, value: String| {
            lines.push(TradingLineView {
                label: label.into(),
                value: value.into(),
            });
        };
        push(&mut lines, row.branch_name.clone(), String::new());
        push(
            &mut lines,
            "Net sales (ex-GST)".to_owned(),
            money_text(row.net_taxable),
        );
        push(
            &mut lines,
            "GST collected (net)".to_owned(),
            money_text(row.net_gst),
        );
        push(
            &mut lines,
            "Net sales incl. GST".to_owned(),
            money_text(row.net_total),
        );
        push(
            &mut lines,
            "COGS (net)".to_owned(),
            money_text(row.net_cogs),
        );
        push(
            &mut lines,
            "Gross profit".to_owned(),
            money_text(row.gross_profit),
        );
        push(
            &mut lines,
            "Gross margin".to_owned(),
            margin_percent(row.gross_margin_bp),
        );
        push(
            &mut lines,
            "Purchases (ex-GST)".to_owned(),
            money_text(row.purchases_taxable),
        );
        push(
            &mut lines,
            "Input tax".to_owned(),
            money_text(row.purchases_tax),
        );
        push(
            &mut lines,
            "Expenses".to_owned(),
            money_text(row.total_expenses),
        );
        for expense in &row.expenses {
            push(
                &mut lines,
                format!("Expense · {}", expense.label),
                money_text(expense.amount),
            );
        }
        push(
            &mut lines,
            "Net profit".to_owned(),
            money_text(row.net_profit),
        );
    }
    lines
}

fn load_cross_report_view(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    filter: &ReportFilter,
    actor_user_id: Option<&str>,
) -> Result<CrossBranchReport, String> {
    let report = runtime
        .block_on(database.cross_branch_report(filter, actor_user_id))
        .map_err(|error| report_error_message(&error))?;
    let mut rows = report
        .sales_by_branch
        .iter()
        .map(|sales| {
            let stock = report
                .stock_by_branch
                .iter()
                .find(|stock| stock.branch_id == sales.branch_id);
            BranchReportView {
                branch: sales.branch_name.clone().into(),
                bills: sales.invoice_count.to_string().into(),
                sales: money_text(sales.total).into(),
                cash: money_text(sales.payments.cash).into(),
                upi: money_text(sales.payments.upi).into(),
                card: money_text(sales.payments.card).into(),
                credit: money_text(sales.payments.credit).into(),
                cost: stock
                    .map_or_else(|| "—".to_owned(), |value| money_text(value.value_at_cost))
                    .into(),
                mrp: stock
                    .map_or_else(|| "—".to_owned(), |value| money_text(value.value_at_mrp))
                    .into(),
                near_expiry: stock
                    .map_or_else(
                        || "—".to_owned(),
                        |value| value.units_near_expiry.to_string(),
                    )
                    .into(),
                expired: stock
                    .map_or_else(|| "—".to_owned(), |value| value.units_expired.to_string())
                    .into(),
            }
        })
        .collect::<Vec<_>>();
    let cost_paise = report
        .stock_by_branch
        .iter()
        .try_fold(0_i64, |sum, row| sum.checked_add(row.value_at_cost.paise()))
        .ok_or_else(|| "The stock valuation is too large to total safely.".to_owned())?;
    let mrp_paise = report
        .stock_by_branch
        .iter()
        .try_fold(0_i64, |sum, row| sum.checked_add(row.value_at_mrp.paise()))
        .ok_or_else(|| "The stock valuation is too large to total safely.".to_owned())?;
    let near_expiry = report
        .stock_by_branch
        .iter()
        .try_fold(0_i64, |sum, row| sum.checked_add(row.units_near_expiry))
        .ok_or_else(|| "The expiry unit total is too large.".to_owned())?;
    let expired = report
        .stock_by_branch
        .iter()
        .try_fold(0_i64, |sum, row| sum.checked_add(row.units_expired))
        .ok_or_else(|| "The expired unit total is too large.".to_owned())?;
    let consolidated = &report.consolidated_sales;
    rows.push(BranchReportView {
        branch: "All branches".into(),
        bills: consolidated.invoice_count.to_string().into(),
        sales: money_text(consolidated.total).into(),
        cash: money_text(consolidated.payments.cash).into(),
        upi: money_text(consolidated.payments.upi).into(),
        card: money_text(consolidated.payments.card).into(),
        credit: money_text(consolidated.payments.credit).into(),
        cost: money_text(Money::from_paise(cost_paise)).into(),
        mrp: money_text(Money::from_paise(mrp_paise)).into(),
        near_expiry: near_expiry.to_string().into(),
        expired: expired.to_string().into(),
    });
    window.set_branch_report_rows(ModelRc::new(VecModel::from(rows)));

    let mut gst_rows = report
        .gst_rates
        .iter()
        .map(|row| ReportGstView {
            branch: row.branch_name.clone().into(),
            kind: "Slab".into(),
            key: format!("{}%", row.rate_percent).into(),
            units: "—".into(),
            taxable: money_text(row.taxable).into(),
            cgst: money_text(row.cgst).into(),
            sgst: money_text(row.sgst).into(),
            igst: money_text(row.igst).into(),
            total: money_text(row.total).into(),
        })
        .collect::<Vec<_>>();
    gst_rows.extend(report.gst_hsn.iter().map(|row| ReportGstView {
        branch: row.branch_name.clone().into(),
        kind: "HSN".into(),
        key: format!("{} · {}%", row.hsn_code, row.rate_percent).into(),
        units: row.units.to_string().into(),
        taxable: money_text(row.taxable).into(),
        cgst: money_text(row.cgst).into(),
        sgst: money_text(row.sgst).into(),
        igst: money_text(row.igst).into(),
        total: money_text(row.total).into(),
    }));
    window.set_report_gst_rows(ModelRc::new(VecModel::from(gst_rows)));

    let trading = runtime
        .block_on(database.trading_report(filter, actor_user_id))
        .map_err(|error| report_error_message(&error))?;
    window.set_trading_rows(ModelRc::new(VecModel::from(trading_line_views(&trading))));
    Ok(report)
}

fn audit_filter(
    database: &Database,
    runtime: &Runtime,
    actor: &str,
    action: &str,
    entity_type: &str,
    entity_id: &str,
    from: &str,
    to: &str,
) -> Result<AuditFilter, String> {
    let from = if from.trim().is_empty() {
        None
    } else {
        Some(resolve_date(database, runtime, from)?)
    };
    let to = if to.trim().is_empty() {
        None
    } else {
        Some(resolve_date(database, runtime, to)?)
    };
    if from.zip(to).is_some_and(|(from, to)| from > to) {
        return Err("The audit end date must not precede the start date.".to_owned());
    }
    Ok(AuditFilter {
        actor_user_id: optional_text(actor),
        action: optional_text(action),
        entity_type: optional_text(entity_type),
        entity_id: optional_text(entity_id),
        from,
        to,
    })
}

fn load_audit_view(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    filter: &AuditFilter,
    actor_user_id: Option<&str>,
) -> Result<usize, String> {
    let entries = runtime
        .block_on(database.audit_entries(filter, actor_user_id))
        .map_err(|error| audit_error_message(&error))?;
    let count = entries.len();
    let views = audit_views(&entries);
    window.set_audit_log_rows(ModelRc::new(VecModel::from(views)));
    window.set_audit_selection(if count == 0 { -1 } else { 0 });
    window.set_audit_loaded(true);
    window.set_audit_busy(false);
    window.set_audit_error("".into());
    Ok(count)
}

fn audit_views(entries: &[AuditEntry]) -> Vec<AuditLogView> {
    entries
        .iter()
        .map(|entry| AuditLogView {
            timestamp: entry.occurred_at_local.clone().into(),
            branch: entry.branch_name.clone().into(),
            actor: entry
                .actor_name
                .clone()
                .unwrap_or_else(|| "System".to_owned())
                .into(),
            action: entry.action.clone().into(),
            entity: ui_support::audit_entity_label(&entry.entity_type, &entry.entity_id).into(),
            payload: entry.payload_json.clone().into(),
        })
        .collect()
}

fn refresh_sync_view(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    actor_user_id: Option<&str>,
    conflicts_state: &RefCell<Vec<SyncConflict>>,
) -> Result<(), String> {
    let pending = runtime
        .block_on(database.pending_sync_events(actor_user_id, 1000))
        .map_err(|error| sync_error_message(&error))?;
    window.set_sync_pending_count(pending.len().to_string().into());
    let active = runtime
        .block_on(database.active_branch())
        .map_err(|error| branch_error_message(&error))?;
    let cursor = runtime
        .block_on(database.sync_cursor(
            Some(&active.branch_id),
            active.terminal_id.as_deref(),
            actor_user_id,
        ))
        .map_err(|error| sync_error_message(&error))?;
    window.set_sync_last_cursor(
        cursor
            .map_or_else(|| "No cursor yet".to_owned(), |value| value.to_string())
            .into(),
    );
    let conflicts = runtime
        .block_on(database.sync_conflicts(actor_user_id))
        .map_err(|error| sync_error_message(&error))?;
    let choices = conflicts
        .iter()
        .map(|conflict| {
            format!(
                "{} · {} · {}",
                conflict.entity_type,
                conflict.entity_id,
                conflict.resolution.code()
            )
            .into()
        })
        .collect::<Vec<slint::SharedString>>();
    let views = conflicts
        .iter()
        .map(|conflict| SyncConflictView {
            entity: format!("{} · {}", conflict.entity_type, conflict.entity_id).into(),
            detail: format!(
                "Local {} · remote {} · event {}",
                conflict.local_payload_json, conflict.remote_payload_json, conflict.event_id
            )
            .into(),
            resolution: conflict.resolution.code().into(),
        })
        .collect::<Vec<_>>();
    *conflicts_state.borrow_mut() = conflicts;
    window.set_sync_conflict_choices(ModelRc::new(VecModel::from(choices)));
    window.set_sync_conflicts(ModelRc::new(VecModel::from(views)));
    if window.get_can_sync() {
        let remote = runtime
            .block_on(database.remote_sync_settings(actor_user_id))
            .map_err(|error| sync_error_message(&error))?;
        if let Some(remote) = remote {
            window.set_sync_endpoint(remote.config.endpoint.into());
            window.set_sync_device_id(remote.config.device_id.into());
            window.set_sync_last_cursor(remote.cursor.to_string().into());
            window.set_sync_remote_error(remote.last_error.unwrap_or_default().into());
        } else {
            window.set_sync_endpoint("".into());
            window.set_sync_device_id("".into());
            window.set_sync_last_cursor("0".into());
            window.set_sync_remote_error("".into());
        }
        let tenant = runtime
            .block_on(database.installation())
            .map_err(|error| sync_error_message(&error))?
            .ok_or_else(|| "Finish pharmacy setup before configuring sync.".to_owned())?
            .tenant_id;
        window.set_sync_scope_label(
            format!(
                "Tenant: {tenant}\nBranch: {}\nTerminal: {}",
                active.branch_id,
                active
                    .terminal_id
                    .as_deref()
                    .unwrap_or("Register a terminal")
            )
            .into(),
        );
    }
    Ok(())
}

fn report_error_message(error: &StorageError) -> String {
    match error {
        StorageError::Forbidden => {
            "Your role does not allow viewing cross-branch reports.".to_owned()
        }
        StorageError::BranchNotFound => "That branch is not part of this pharmacy.".to_owned(),
        StorageError::Report(validation) => format!("Check the report filter: {validation}."),
        _ => "Could not load the consolidated report. Please try again.".to_owned(),
    }
}

fn audit_error_message(error: &StorageError) -> String {
    match error {
        StorageError::Forbidden => "Your role does not allow reviewing the audit log.".to_owned(),
        StorageError::Report(validation) => format!("Check the audit filter: {validation}."),
        _ => "Could not load the audit log. Please try again.".to_owned(),
    }
}

fn sync_error_message(error: &StorageError) -> String {
    match error {
        StorageError::Forbidden => "Your role does not allow reviewing sync status.".to_owned(),
        StorageError::Sync(validation) => format!("Check the sync event: {validation}."),
        StorageError::SyncRecordNotFound => "That sync record no longer exists.".to_owned(),
        StorageError::SyncConflictResolved => {
            "That sync conflict has already been resolved.".to_owned()
        }
        StorageError::InvalidMergedPayload => {
            "Enter a valid JSON object or array for the merged payload.".to_owned()
        }
        StorageError::RemoteConfiguration(message) => message.clone(),
        _ => "Could not load or update sync status. Please try again.".to_owned(),
    }
}

fn backup_settings_from_form(window: &MainWindow) -> Result<backup::BackupSettings, String> {
    let retention = window
        .get_backup_retention()
        .trim()
        .parse::<u32>()
        .map_err(|_| "Retention must be a whole number from 1 to 365.".to_owned())?;
    let settings = backup::BackupSettings {
        schedule: window.get_backup_schedule().to_string(),
        retention,
        offsite: window.get_backup_offsite().to_string(),
        encrypt: window.get_backup_encrypt(),
    };
    settings.validate()?;
    Ok(settings)
}

fn install_backup(
    window: &MainWindow,
    database: &Arc<Database>,
    runtime: &Arc<Runtime>,
    database_path: &std::path::Path,
    session_user: &Rc<RefCell<Option<String>>>,
) {
    let data_root = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf();
    if let Err(error) = backup::run_scheduled_backup(database, runtime, &data_root) {
        eprintln!("scheduled backup failed: {error}");
    }
    let weak = window.as_weak();
    let root = data_root.clone();
    window.on_backup_load(move || {
        let Some(window) = weak.upgrade() else { return };
        if !window.get_can_administer() {
            window
                .set_backup_error("Administrator permission is required to manage backups.".into());
            return;
        }
        window.set_backup_error("".into());
        let settings = backup::read_settings(&root);
        window.set_backup_schedule(settings.schedule.into());
        window.set_backup_retention(settings.retention.to_string().into());
        window.set_backup_offsite(settings.offsite.into());
        window.set_backup_encrypt(settings.encrypt);
        let latest = backup::latest_backup(&root);
        if let Some(path) = latest.as_ref() {
            window.set_backup_last_path(path.display().to_string().into());
            if window.get_backup_input().trim().is_empty() {
                window.set_backup_input(path.display().to_string().into());
            }
        } else {
            window.set_backup_last_path("".into());
        }
        match backup::pending_restore(&root) {
            Some(marker) => {
                window.set_backup_pending(true);
                window.set_backup_pending_detail(
                    format!(
                        "{} · {} · {} invoice(s), {} customer(s), {} medicine(s)",
                        marker
                            .tenant_name
                            .unwrap_or_else(|| "Unknown pharmacy".to_owned()),
                        marker
                            .branch_name
                            .unwrap_or_else(|| "Unknown branch".to_owned()),
                        marker.invoices,
                        marker.customers,
                        marker.medicines
                    )
                    .into(),
                );
                if marker.evidence_files > 0 {
                    let detail = format!(
                        "{} | {} phone image(s)",
                        window.get_backup_pending_detail(),
                        marker.evidence_files
                    );
                    window.set_backup_pending_detail(detail.into());
                }
            }
            None => {
                window.set_backup_pending(false);
                window.set_backup_pending_detail("".into());
            }
        }
    });

    let weak = window.as_weak();
    let root = data_root.clone();
    window.on_backup_export_key(move |path| {
        let Some(window) = weak.upgrade() else { return };
        if !window.get_can_administer() {
            window.set_backup_error("Administrator permission is required.".into());
            return;
        }
        match backup::export_recovery_key(&root, &path) {
            Ok(path) => {
                window.set_backup_error("".into());
                window.set_backup_status(
                    format!(
                        "Recovery key exported to {}. Store it offline, separately from backups.",
                        path.display()
                    )
                    .into(),
                );
            }
            Err(message) => window.set_backup_error(message.into()),
        }
    });

    let weak = window.as_weak();
    let root = data_root.clone();
    window.on_backup_import_key(move |path| {
        let Some(window) = weak.upgrade() else { return };
        if !window.get_can_administer() {
            window.set_backup_error("Administrator permission is required.".into());
            return;
        }
        match backup::import_recovery_key(&root, &path) {
            Ok(()) => {
                window.set_backup_error("".into());
                window.set_backup_status("Recovery key imported for this Windows account.".into());
            }
            Err(message) => window.set_backup_error(message.into()),
        }
    });

    let weak = window.as_weak();
    window.on_backup_browse(move || {
        let Some(window) = weak.upgrade() else { return };
        if !window.get_can_administer() {
            window.set_backup_error("Administrator permission is required.".into());
            return;
        }
        match backup::choose_restore_source() {
            Ok(Some(path)) => {
                window.set_backup_error("".into());
                window.set_backup_input(path.into());
            }
            Ok(None) => {}
            Err(message) => window.set_backup_error(message.into()),
        }
    });

    let weak = window.as_weak();
    let root = data_root.clone();
    window.on_backup_save_settings(move |schedule, retention, offsite, encrypt| {
        let Some(window) = weak.upgrade() else { return };
        if !window.get_can_administer() {
            window.set_backup_error("Administrator permission is required.".into());
            return;
        }
        let _ = (schedule, retention, offsite, encrypt);
        let settings = match backup_settings_from_form(&window) {
            Ok(settings) => settings,
            Err(message) => {
                window.set_backup_error(message.into());
                return;
            }
        };
        match backup::save_settings(&root, &settings) {
            Ok(()) => {
                window.set_backup_error("".into());
                window.set_backup_status("Backup settings saved.".into());
            }
            Err(message) => window.set_backup_error(message.into()),
        }
    });

    let weak = window.as_weak();
    let db = Arc::clone(database);
    let rt = Arc::clone(runtime);
    let root = data_root.clone();
    window.on_backup_now(move || {
        let Some(window) = weak.upgrade() else { return };
        if !window.get_can_administer() {
            window.set_backup_error("Administrator permission is required.".into());
            return;
        }
        window.set_backup_error("".into());
        window.set_backup_status("Writing a consistent database snapshot…".into());
        let settings = match backup_settings_from_form(&window) {
            Ok(settings) => settings,
            Err(message) => {
                window.set_backup_error(message.into());
                return;
            }
        };
        match backup::create_backup_with_settings(&db, &rt, &root, &settings) {
            Ok(folder) => {
                window.set_backup_last_path(folder.display().to_string().into());
                window.set_backup_input(folder.display().to_string().into());
                window.set_backup_status(format!("Backup saved to {}.", folder.display()).into());
            }
            Err(message) => {
                window.set_backup_status("".into());
                window.set_backup_error(format!("Backup failed: {message}").into());
            }
        }
    });

    let weak = window.as_weak();
    let db = Arc::clone(database);
    let rt = Arc::clone(runtime);
    let root = data_root.clone();
    let user = Rc::clone(session_user);
    window.on_backup_restore(move || {
        let Some(window) = weak.upgrade() else { return };
        if !window.get_can_administer() {
            window.set_backup_error("Administrator permission is required.".into());
            return;
        }
        if user.borrow().is_none() {
            window.set_backup_error("Sign in again before restoring a backup.".into());
            return;
        }
        window.set_backup_error("".into());
        window.set_backup_status("Validating and staging the backup…".into());
        let schema = match rt.block_on(db.schema_version()) {
            Ok(version) => version,
            Err(error) => {
                window.set_backup_status("".into());
                window
                    .set_backup_error(format!("Could not read the current schema: {error}").into());
                return;
            }
        };
        match backup::stage_restore(&rt, &window.get_backup_input(), &root, schema) {
            Ok(marker) => {
                window.set_backup_pending(true);
                window.set_backup_pending_detail(
                    format!(
                        "Source {} · {} invoice(s), {} customer(s), {} medicine(s)",
                        marker.source, marker.invoices, marker.customers, marker.medicines
                    )
                    .into(),
                );
                if marker.evidence_files > 0 {
                    let detail = format!(
                        "{} | {} phone image(s)",
                        window.get_backup_pending_detail(),
                        marker.evidence_files
                    );
                    window.set_backup_pending_detail(detail.into());
                }
                window.set_backup_status(
                    "Backup validated and staged. Restart DzyBills to apply it.".into(),
                );
            }
            Err(message) => {
                window.set_backup_status("".into());
                window.set_backup_error(message.into());
            }
        }
    });

    let weak = window.as_weak();
    let root = data_root.clone();
    window.on_backup_cancel_restore(move || {
        let Some(window) = weak.upgrade() else { return };
        if !window.get_can_administer() {
            return;
        }
        match backup::cancel_pending_restore(&root) {
            Ok(()) => {
                window.set_backup_pending(false);
                window.set_backup_pending_detail("".into());
                window.set_backup_error("".into());
                window.set_backup_status(
                    "Staged restore cancelled; the live database is unchanged.".into(),
                );
            }
            Err(message) => window.set_backup_error(message.into()),
        }
    });

    let weak = window.as_weak();
    window.on_backup_restart(move || {
        let Some(window) = weak.upgrade() else { return };
        if !window.get_can_administer() {
            return;
        }
        if let Err(message) = backup::restart_app() {
            window.set_backup_error(message.into());
        }
    });
}

fn supply_details_from_window(window: &MainWindow) -> SupplyDetails {
    let supply_type = usize::try_from(window.get_bill_supply_type())
        .ok()
        .and_then(|index| SupplyType::ALL.get(index).copied())
        .unwrap_or_default();
    SupplyDetails {
        supply_type,
        place_of_supply: optional_text(&window.get_bill_place_of_supply()),
        ship_to_gstin: optional_text(&window.get_bill_ship_to_gstin()),
        ship_to_name: optional_text(&window.get_bill_ship_to_name()),
        ship_to_address: optional_text(&window.get_bill_ship_to_address()),
    }
}

fn portal_retry_rows(records: &[PortalRetryRecord]) -> Vec<PortalRetryView> {
    records
        .iter()
        .map(|record| PortalRetryView {
            kind: record.kind.label().into(),
            invoice: record.invoice_number.clone().into(),
            attempts: record.attempts.to_string().into(),
            next: format_portal_time(record.next_attempt_at).into(),
            status: record.status.clone().into(),
            error: record.last_error.clone().unwrap_or_default().into(),
        })
        .collect()
}

fn format_portal_time(timestamp: i64) -> String {
    chrono::DateTime::from_timestamp(timestamp, 0)
        .map(|utc| {
            utc.with_timezone(&chrono::Local)
                .format("%d %b %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| timestamp.to_string())
}

fn install_portal_retries(
    window: &MainWindow,
    database: &Arc<Database>,
    runtime: &Arc<Runtime>,
    session_user: &Rc<RefCell<Option<String>>>,
) -> slint::Timer {
    let weak = window.as_weak();
    let db = Arc::clone(database);
    let rt = Arc::clone(runtime);
    let user = Rc::clone(session_user);
    window.on_load_portal_retries(move || {
        let Some(window) = weak.upgrade() else { return };
        match rt.block_on(db.portal_retry_queue(user.borrow().as_deref())) {
            Ok(records) => {
                window
                    .set_portal_retries(ModelRc::new(VecModel::from(portal_retry_rows(&records))));
                window.set_portal_retry_status(
                    if records.is_empty() {
                        "No failed portal submissions waiting.".to_owned()
                    } else {
                        format!("{} portal retry entry(ies) waiting.", records.len())
                    }
                    .into(),
                );
            }
            Err(error) => window.set_portal_retry_status(error.to_string().into()),
        }
    });
    let weak = window.as_weak();
    let db = Arc::clone(database);
    let rt = Arc::clone(runtime);
    let user = Rc::clone(session_user);
    window.on_retry_portal_now(move || {
        let Some(window) = weak.upgrade() else { return };
        let Some(actor) = user.borrow().clone() else {
            window.set_portal_retry_status(
                "Sign in again before retrying portal submissions.".into(),
            );
            return;
        };
        match rt.block_on(db.retry_portal_operations_now(Some(&actor))) {
            Ok(report) => {
                let summary = format!(
                    "Portal retries: attempted {} | submitted {} | failed {} | abandoned {}.",
                    report.attempted, report.submitted, report.failed, report.abandoned
                );
                match rt.block_on(db.portal_retry_queue(Some(&actor))) {
                    Ok(records) => {
                        window.set_portal_retries(ModelRc::new(VecModel::from(portal_retry_rows(
                            &records,
                        ))));
                        window.set_portal_retry_status(summary.into());
                    }
                    Err(error) => window.set_portal_retry_status(error.to_string().into()),
                }
            }
            Err(error) => window.set_portal_retry_status(error.to_string().into()),
        }
    });
    let weak = window.as_weak();
    let db = Arc::clone(database);
    let rt = Arc::clone(runtime);
    let user = Rc::clone(session_user);
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(300),
        move || {
            let Some(_window) = weak.upgrade() else {
                return;
            };
            let actor = user.borrow().clone();
            if actor.is_none() {
                return;
            }
            let _ = rt.block_on(db.retry_due_portal_operations(actor.as_deref()));
        },
    );
    timer
}

fn install_print_settings(
    window: &MainWindow,
    database: &Arc<Database>,
    runtime: &Arc<Runtime>,
    session_user: &Rc<RefCell<Option<String>>>,
) {
    let weak = window.as_weak();
    let db = Arc::clone(database);
    let rt = Arc::clone(runtime);
    let user = Rc::clone(session_user);
    window.global::<PrintUi>().on_load(move || {
        let Some(window) = weak.upgrade() else { return };
        let ui = window.global::<PrintUi>();
        ui.set_loaded(false);
        ui.set_editable(window.get_can_administer());
        ui.set_error("".into());
        ui.set_success("".into());
        ui.set_preview_text("".into());
        let Some(actor) = user
            .borrow()
            .clone()
            .filter(|_| window.get_authenticated() && window.get_can_reports())
        else {
            ui.set_error("Reports permission is required to read print settings.".into());
            return;
        };
        match rt.block_on(db.print_settings(Some(&actor))) {
            Ok(settings) => {
                apply_print_settings(&window, &settings);
                update_receipt_preview(&window);
            }
            Err(error) => ui.set_error(format!("Could not load print settings: {error}").into()),
        }
    });
    let weak = window.as_weak();
    window.global::<PrintUi>().on_preview(move || {
        if let Some(window) = weak.upgrade() {
            update_receipt_preview(&window);
        }
    });
    let weak = window.as_weak();
    let db = Arc::clone(database);
    let rt = Arc::clone(runtime);
    let user = Rc::clone(session_user);
    window.global::<PrintUi>().on_save(move || {
        let Some(window) = weak.upgrade() else { return };
        let ui = window.global::<PrintUi>();
        ui.set_success("".into());
        let Some(actor) = user
            .borrow()
            .clone()
            .filter(|_| window.get_authenticated() && window.get_can_administer())
        else {
            ui.set_error("Administrator permission is required to save print settings.".into());
            return;
        };
        if !ui.get_loaded() {
            ui.set_error("Reload the print settings before saving.".into());
            return;
        }
        let result = print_settings_from_form(&window).and_then(|settings| {
            rt.block_on(db.set_print_settings(&settings, Some(&actor)))
                .map_err(|error| format!("Could not save print settings: {error}"))?;
            Ok(settings)
        });
        match result {
            Ok(settings) => {
                apply_print_settings(&window, &settings);
                update_receipt_preview(&window);
                ui.set_success("Success · print settings saved on this computer.".into());
            }
            Err(message) => ui.set_error(message.into()),
        }
    });
    let weak = window.as_weak();
    window.global::<PrintUi>().on_test_label(move || {
        let Some(window) = weak.upgrade() else { return };
        let ui = window.global::<PrintUi>();
        ui.set_success("".into());
        let settings = match print_settings_from_form(&window) {
            Ok(settings) => settings,
            Err(message) => {
                ui.set_error(message.into());
                return;
            }
        };
        if settings.output == PrintOutput::TextFile {
            ui.set_error("Choose Windows printer or Network printer before testing.".into());
            return;
        }
        let label = Label {
            pharmacy_name: settings.pharmacy_name.clone(),
            medicine_name: "Printer test".to_owned(),
            strength: Some("50 mg".to_owned()),
            barcode: "TEST123".to_owned(),
            price: None,
            batch_number: None,
            expiry: None,
        };
        let rendered = match settings.label_format {
            LabelFormat::Tspl => {
                render_label_tspl(&label, settings.label_width_mm, settings.label_height_mm)
            }
            LabelFormat::Zpl => {
                render_label_zpl(&label, settings.label_width_mm, settings.label_height_mm)
            }
            LabelFormat::Svg => {
                ui.set_error("Choose TSPL or ZPL for a direct label test.".into());
                return;
            }
        };
        let rendered = match rendered {
            Ok(rendered) => rendered,
            Err(error) => {
                ui.set_error(format!("Test label could not be rendered: {error}").into());
                return;
            }
        };
        match printer::print_raw(&settings, rendered.as_bytes()) {
            Ok(target) => ui.set_success(
                format!(
                    "Test {} label sent to {} ({} {}).",
                    settings.label_format.label(),
                    target.label(),
                    settings.copies,
                    if settings.copies == 1 {
                        "copy"
                    } else {
                        "copies"
                    }
                )
                .into(),
            ),
            Err(message) => ui.set_error(format!("Test label failed: {message}").into()),
        }
    });
    let weak = window.as_weak();
    window.global::<PrintUi>().on_test_print(move || {
        let Some(window) = weak.upgrade() else { return };
        let ui = window.global::<PrintUi>();
        ui.set_success("".into());
        let settings = match print_settings_from_form(&window) {
            Ok(settings) => settings,
            Err(message) => {
                ui.set_error(message.into());
                return;
            }
        };
        let sample = ui_support::sample_receipt();
        if matches!(settings.media, PrintMedia::A4 | PrintMedia::A3) {
            match write_file(
                "exports",
                "test-invoice.html",
                &render_invoice_html(&sample, &settings),
            )
            .and_then(|path| open_path(&path).map(|()| path))
            {
                Ok(path) => ui.set_success(
                    format!(
                        "Test {} invoice opened from {}. Choose {} in the browser print dialog.",
                        settings.media.label(),
                        path.display(),
                        settings.media.label()
                    )
                    .into(),
                ),
                Err(message) => ui.set_error(format!("Test document failed: {message}").into()),
            }
            return;
        }
        if settings.output == PrintOutput::TextFile && settings.media == PrintMedia::Thermal {
            ui.set_error(
                "Choose Windows printer or Network printer before testing thermal output.".into(),
            );
            return;
        }
        let rendered = if settings.media == PrintMedia::DotMatrix {
            render_receipt_with_options(&sample, &settings)
        } else {
            String::from_utf8_lossy(&render_receipt_escpos(&sample, &settings)).into_owned()
        };
        if settings.output == PrintOutput::TextFile {
            match write_file("receipts", "test-receipt.txt", &rendered)
                .and_then(|path| open_path(&path).map(|()| path))
            {
                Ok(path) => ui.set_success(
                    format!(
                        "Test {} text saved to {} and opened.",
                        settings.media.label(),
                        path.display()
                    )
                    .into(),
                ),
                Err(message) => ui.set_error(format!("Test print failed: {message}").into()),
            }
            return;
        }
        match printer::print_raw(&settings, rendered.as_bytes()) {
            Ok(target) => ui.set_success(
                format!(
                    "Test {} receipt sent to {} ({} {}).",
                    settings.media.label(),
                    target.label(),
                    settings.copies,
                    if settings.copies == 1 {
                        "copy"
                    } else {
                        "copies"
                    }
                )
                .into(),
            ),
            Err(message) => ui.set_error(format!("Test print failed: {message}").into()),
        }
    });
}

fn apply_print_settings(window: &MainWindow, settings: &PrintSettings) {
    let ui = window.global::<PrintUi>();
    ui.set_pharmacy_name(settings.pharmacy_name.clone().into());
    ui.set_address(settings.address.clone().into());
    ui.set_gstin(settings.gstin.as_deref().unwrap_or_default().into());
    ui.set_footer(settings.footer_terms.clone().into());
    ui.set_show_gstin(settings.show_gstin);
    ui.set_show_doctor(settings.show_doctor);
    ui.set_show_patient(settings.show_patient);
    ui.set_show_batch_expiry(settings.show_batch_expiry);
    ui.set_show_gst_breakup(settings.show_gst_breakup);
    ui.set_media(settings.media.code().into());
    ui.set_logo_path(settings.logo_path.clone().into());
    ui.set_paper_width(settings.paper_width_chars.to_string().into());
    ui.set_copies(settings.copies.to_string().into());
    ui.set_auto_print(settings.auto_print);
    ui.set_output_mode(settings.output.code().into());
    ui.set_printer_name(settings.printer_name.clone().into());
    ui.set_network_host(settings.network_host.clone().into());
    ui.set_network_port(settings.network_port.to_string().into());
    ui.set_cut_paper(settings.cut_paper);
    ui.set_open_cash_drawer(settings.open_cash_drawer);
    ui.set_label_format(settings.label_format.code().into());
    ui.set_label_width(settings.label_width_mm.to_string().into());
    ui.set_label_height(settings.label_height_mm.to_string().into());
    ui.set_loaded(true);
}

fn print_settings_from_form(window: &MainWindow) -> Result<PrintSettings, String> {
    let ui = window.global::<PrintUi>();
    let output = PrintOutput::from_code(&ui.get_output_mode())
        .ok_or_else(|| "Choose a receipt destination.".to_owned())?;
    let network_port = match output {
        PrintOutput::NetworkPrinter => ui
            .get_network_port()
            .trim()
            .parse::<u16>()
            .map_err(|_| "Network port must be a whole number from 1 to 65535.".to_owned())?,
        PrintOutput::TextFile | PrintOutput::WindowsPrinter => {
            ui.get_network_port().trim().parse::<u16>().unwrap_or(9100)
        }
    };
    ui_support::parse_print_settings(
        PrintSettings {
            pharmacy_name: ui.get_pharmacy_name().to_string(),
            address: ui.get_address().to_string(),
            gstin: optional_text(&ui.get_gstin()),
            footer_terms: ui.get_footer().to_string(),
            show_gstin: ui.get_show_gstin(),
            show_doctor: ui.get_show_doctor(),
            show_patient: ui.get_show_patient(),
            show_batch_expiry: ui.get_show_batch_expiry(),
            show_gst_breakup: ui.get_show_gst_breakup(),
            media: PrintMedia::from_code(&ui.get_media())
                .ok_or_else(|| "Choose a paper or document medium.".to_owned())?,
            logo_path: ui.get_logo_path().to_string(),
            paper_width_chars: 42,
            copies: 1,
            auto_print: ui.get_auto_print(),
            output,
            printer_name: ui.get_printer_name().to_string(),
            network_host: ui.get_network_host().to_string(),
            network_port,
            cut_paper: ui.get_cut_paper(),
            open_cash_drawer: ui.get_open_cash_drawer(),
            label_format: LabelFormat::from_code(&ui.get_label_format())
                .ok_or_else(|| "Choose SVG, TSPL or ZPL for labels.".to_owned())?,
            label_width_mm: ui
                .get_label_width()
                .trim()
                .parse::<u16>()
                .map_err(|_| "Label width must be 20 to 120 mm.".to_owned())?,
            label_height_mm: ui
                .get_label_height()
                .trim()
                .parse::<u16>()
                .map_err(|_| "Label height must be 20 to 120 mm.".to_owned())?,
        },
        &ui.get_paper_width(),
        &ui.get_copies(),
    )
}

fn update_receipt_preview(window: &MainWindow) {
    let ui = window.global::<PrintUi>();
    ui.set_success("".into());
    if !ui.get_loaded() {
        return;
    }
    match print_settings_from_form(window) {
        Ok(settings) => {
            ui.set_error("".into());
            ui.set_preview_text(
                render_receipt_with_options(&ui_support::sample_receipt(), &settings).into(),
            );
        }
        Err(message) => {
            ui.set_preview_text("Fix the form to preview this receipt.".into());
            ui.set_error(message.into());
        }
    }
}

enum ReceiptTrigger {
    Manual,
    AfterSave,
}

struct ReceiptOutput {
    delivery: ReceiptDelivery,
    copies: u8,
}

enum ReceiptDelivery {
    TextFile(PathBuf),
    Document(PathBuf),
    Printer(String),
}

impl ReceiptOutput {
    fn message(&self, automatic: bool) -> String {
        match &self.delivery {
            ReceiptDelivery::TextFile(path) => ui_support::receipt_output_message(
                &path.display().to_string(),
                self.copies,
                automatic,
            ),
            ReceiptDelivery::Document(path) => {
                let action = if automatic {
                    "automatically opened"
                } else {
                    "opened"
                };
                format!(
                    "Invoice document saved to {} and {action}. Choose paper size in the browser print dialog.",
                    path.display()
                )
            }
            ReceiptDelivery::Printer(target) => {
                let action = if automatic {
                    "automatically sent"
                } else {
                    "sent"
                };
                let copies = if self.copies == 1 { "copy" } else { "copies" };
                format!(
                    "Receipt {action} to {target}. {} {copies} submitted; no Notepad window opened.",
                    self.copies
                )
            }
        }
    }
}

fn print_receipt(
    database: &Database,
    runtime: &Runtime,
    completed: &CompletedInvoice,
    actor: &str,
    trigger: ReceiptTrigger,
) -> Result<Option<ReceiptOutput>, String> {
    let settings = runtime
        .block_on(database.print_settings(Some(actor)))
        .map_err(|error| {
            format!("Could not load receipt settings (Reports permission required): {error}")
        })?;
    if matches!(trigger, ReceiptTrigger::AfterSave) && !settings.auto_print {
        return Ok(None);
    }
    let receipt = completed_receipt(database, runtime, completed)?;
    if matches!(settings.media, PrintMedia::A4 | PrintMedia::A3) {
        let file_name = format!("{}.html", safe_file_name(&completed.invoice.invoice_number));
        let path = write_and_open(
            "invoices",
            &file_name,
            &render_invoice_html(&receipt, &settings),
        )?;
        return Ok(Some(ReceiptOutput {
            delivery: ReceiptDelivery::Document(path),
            copies: 1,
        }));
    }
    if settings.media == PrintMedia::DotMatrix {
        let text = render_receipt_with_options(&receipt, &settings);
        if settings.output != PrintOutput::TextFile {
            let target = printer::print_raw(&settings, text.as_bytes())
                .map_err(|error| format!("Dot-matrix printing failed: {error}"))?;
            return Ok(Some(ReceiptOutput {
                delivery: ReceiptDelivery::Printer(target.label()),
                copies: settings.copies,
            }));
        }
        let file_name = format!("{}.txt", safe_file_name(&completed.invoice.invoice_number));
        let path = write_and_open("receipts", &file_name, &text)?;
        return Ok(Some(ReceiptOutput {
            delivery: ReceiptDelivery::TextFile(path),
            copies: settings.copies,
        }));
    }
    if settings.output != PrintOutput::TextFile {
        let bytes = render_receipt_escpos(&receipt, &settings);
        let target = printer::print_raw(&settings, &bytes)
            .map_err(|error| format!("Receipt printing failed: {error}"))?;
        return Ok(Some(ReceiptOutput {
            delivery: ReceiptDelivery::Printer(target.label()),
            copies: settings.copies,
        }));
    }
    let file_name = format!("{}.txt", safe_file_name(&completed.invoice.invoice_number));
    let path = write_and_open(
        "receipts",
        &file_name,
        &render_receipt_with_options(&receipt, &settings),
    )?;
    Ok(Some(ReceiptOutput {
        delivery: ReceiptDelivery::TextFile(path),
        copies: settings.copies,
    }))
}

fn completed_receipt(
    database: &Database,
    runtime: &Runtime,
    completed: &CompletedInvoice,
) -> Result<Receipt, String> {
    let installation = runtime
        .block_on(database.installation())
        .map_err(|error| invoice_error_message(&error))?
        .ok_or_else(|| "The pharmacy setup is missing.".to_owned())?;
    let date = runtime
        .block_on(database.business_date())
        .map_err(|error| ledger_error_message(&error))?;
    Ok(Receipt {
        tenders: completed
            .invoice
            .tenders
            .iter()
            .map(|tender| dzybills_domain::ReceiptTender {
                label: PaymentMode::from_code(&tender.mode_code)
                    .map_or("Cash", PaymentMode::label)
                    .to_owned(),
                amount: tender.amount,
            })
            .collect(),
        pharmacy_name: installation.pharmacy_name,
        address: installation.address,
        gstin: installation.gstin,
        invoice_number: completed.invoice.invoice_number.clone(),
        date: date.to_iso(),
        customer: completed.invoice.customer_name.clone(),
        doctor: completed.invoice.doctor_name.clone(),
        payment_mode: PaymentMode::from_code(&completed.invoice.payment_mode_code)
            .map_or("Cash", PaymentMode::label)
            .to_owned(),
        taxable: completed.invoice.taxable,
        cgst: completed.invoice.cgst,
        sgst: completed.invoice.sgst,
        igst: completed.invoice.igst,
        round_off: completed.invoice.round_off,
        loyalty_discount: completed.invoice.loyalty_discount,
        loyalty_points_redeemed: completed.invoice.loyalty_points_redeemed,
        loyalty_points_earned: completed.invoice.loyalty_points_earned,
        total: completed.invoice.total,
        lines: completed
            .lines
            .iter()
            .map(|line| ReceiptLine {
                name: line.medicine_name.clone(),
                batch_number: line.batch_number.clone(),
                expiry: line.expiry.clone(),
                units: line.units,
                free_units: line.free_units,
                unit_price: line.unit_price,
                total: line.total,
            })
            .collect(),
    })
}

fn share_last_bill(
    database: &Database,
    runtime: &Runtime,
    completed: &CompletedInvoice,
    actor: &str,
) -> Result<(), String> {
    let settings = runtime
        .block_on(database.print_settings(Some(actor)))
        .map_err(|error| {
            format!("Could not load receipt settings (Reports permission required): {error}")
        })?;
    let receipt = completed_receipt(database, runtime, completed)?;
    let text = render_receipt_with_options(&receipt, &settings);
    open_url(&whatsapp_share_url(None, &text))
}

fn remind_customer_whatsapp(
    database: &Database,
    runtime: &Runtime,
    customer: &CustomerOutstanding,
) -> Result<(), String> {
    if customer.outstanding.paise() <= 0 {
        return Err("This customer has no outstanding balance to remind about.".to_owned());
    }
    let installation = runtime
        .block_on(database.installation())
        .map_err(|error| invoice_error_message(&error))?
        .ok_or_else(|| "The pharmacy setup is missing.".to_owned())?;
    let text = payment_reminder_text(
        &installation.pharmacy_name,
        &customer.name,
        customer.outstanding,
    );
    let phone = (!customer.phone.trim().is_empty()).then_some(customer.phone.as_str());
    open_url(&whatsapp_share_url(phone, &text))
}

fn open_url(url: &str) -> Result<(), String> {
    std::process::Command::new("cmd")
        .args(["/C", "start", ""])
        .arg(url)
        .spawn()
        .map_err(|error| format!("Could not open the WhatsApp link: {error}"))?;
    Ok(())
}

fn print_register_sheet(
    database: &Database,
    runtime: &Runtime,
    state: &RegisterState,
) -> Result<PathBuf, String> {
    let installation = runtime
        .block_on(database.installation())
        .map_err(|error| invoice_error_message(&error))?
        .ok_or_else(|| "The pharmacy setup is missing.".to_owned())?;
    let entries = state
        .records
        .iter()
        .flat_map(|record| {
            record.items.iter().map(|item| RegisterEntry {
                date: record.invoice_date.clone(),
                invoice_number: record.invoice_number.clone(),
                patient_name: record.patient_name.clone(),
                patient_address: record.patient_address.clone().unwrap_or_default(),
                prescriber_name: record.prescriber_name.clone(),
                prescriber_registration_number: record
                    .prescriber_registration_number
                    .clone()
                    .unwrap_or_default(),
                prescription_number: record.prescription_number.clone().unwrap_or_default(),
                medicine_name: item.medicine_name.clone(),
                schedule: item.schedule_code.to_uppercase(),
                batch_number: item.batch_number.clone(),
                units: item.units,
            })
        })
        .collect();
    let sheet = PrescriptionSheet {
        pharmacy_name: installation.pharmacy_name,
        from: state.from.to_iso(),
        to: state.to.to_iso(),
        entries,
    };
    let file_name = format!(
        "register-{}-to-{}.txt",
        safe_file_name(&state.from.to_iso()),
        safe_file_name(&state.to.to_iso())
    );
    write_and_open("registers", &file_name, &render_prescription_sheet(&sheet))
}

fn reconcile_gstr2_file(
    database: &Database,
    runtime: &Runtime,
    from: BusinessDate,
    to: BusinessDate,
    path: &str,
    actor: Option<&str>,
) -> Result<(Gstr2Reconciliation, PathBuf, bool), String> {
    let path = gstr2_path(path)?;
    let text = std::fs::read_to_string(&path).map_err(|error| {
        format!(
            "Could not read {}: {error}. Place the portal GSTR-2B/2A JSON there, or enter its path.",
            path.display()
        )
    })?;
    let statement = parse_gstr2(&text).map_err(|error| error.to_string())?;
    let report = runtime
        .block_on(database.gstr2_reconciliation(from, to, &statement))
        .map_err(|error| error.to_string())?;
    let fingerprint = gstr2_fingerprint(&text);
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("gstr2b.json");
    let archive = runtime
        .block_on(database.archive_gstr2_statement(
            &report.period,
            &statement,
            file_name,
            &fingerprint,
            actor,
        ))
        .map_err(|error| error.to_string())?;
    Ok((report, path, archive.created))
}

fn resolve_gst_range(
    database: &Database,
    runtime: &Runtime,
    from: &str,
    to: &str,
) -> Result<(BusinessDate, BusinessDate, String), String> {
    let from = resolve_date(database, runtime, from)?;
    let to = resolve_date(database, runtime, to)?;
    if gst_period(from) != gst_period(to) {
        return Err("Select dates inside one GST return month.".to_owned());
    }
    Ok((from, to, gst_period(from)))
}

fn refresh_itc_reversals(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    period: &str,
) -> Result<usize, String> {
    let records = runtime
        .block_on(database.itc_reversals(period))
        .map_err(|error| error.to_string())?;
    let totals = runtime
        .block_on(database.itc_reversal_totals(period))
        .map_err(|error| error.to_string())?;
    window.set_itc_reversals(ModelRc::new(VecModel::from(itc_reversal_rows(&records))));
    window.set_itc_summary(
        format!(
            "ITC reversed for {period}: CGST {} | SGST {} | IGST {} ({} entries)",
            money_text(totals.cgst),
            money_text(totals.sgst),
            money_text(totals.igst),
            totals.count
        )
        .into(),
    );
    Ok(records.len())
}

fn itc_reversal_rows(records: &[ItcReversalRecord]) -> Vec<ItcReversalView> {
    records
        .iter()
        .map(|record| ItcReversalView {
            id: record.id.clone().into(),
            label: record.document_label.clone().into(),
            reason: record.reason.label().into(),
            note: record.note.clone().unwrap_or_default().into(),
            cgst: rupee_input(record.cgst).into(),
            sgst: rupee_input(record.sgst).into(),
            igst: rupee_input(record.igst).into(),
        })
        .collect()
}

fn rupee_input(amount: Money) -> String {
    amount.to_string()
}

fn gstr2_row_suggestable(row: &Gstr2ReconcileRow) -> bool {
    row.itc_blocked()
        && matches!(
            row.kind,
            dzybills_domain::Gstr2DocumentKind::Invoice
                | dzybills_domain::Gstr2DocumentKind::Amendment
        )
        && (row.portal_cgst.paise() > 0
            || row.portal_sgst.paise() > 0
            || row.portal_igst.paise() > 0)
}

fn gstr2_path(input: &str) -> Result<PathBuf, String> {
    let input = input.trim();
    if !input.is_empty() {
        return Ok(PathBuf::from(input));
    }
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .ok_or_else(|| "Could not find a local application data directory.".to_owned())?;
    Ok(root.join("DzyBills").join("import").join("gstr2b.json"))
}

fn gstr2_summary(report: &Gstr2Reconciliation) -> String {
    let summary = &report.summary;
    format!(
        "Matched {} · Mismatch {} · Missing in books {} · Missing in portal {} · GSTIN missing {} · Notes {} · ITC review {}",
        summary.matched,
        summary.mismatched,
        summary.missing_in_books,
        summary.missing_in_portal,
        summary.gstin_missing,
        summary.notes,
        summary.itc_blocked
    )
}

fn gstr2_rows(report: &Gstr2Reconciliation) -> Vec<Gstr2RowView> {
    report
        .rows
        .iter()
        .map(|row| Gstr2RowView {
            supplier: if row.supplier_gstin.is_empty() {
                row.supplier_name.clone()
            } else {
                format!("{} · {}", row.supplier_name, row.supplier_gstin)
            }
            .into(),
            invoice: row.invoice_number.clone().into(),
            date: row.invoice_date.clone().into(),
            status: {
                let base = match row.kind {
                    dzybills_domain::Gstr2DocumentKind::CreditNote => "Credit note",
                    dzybills_domain::Gstr2DocumentKind::DebitNote => "Debit note",
                    _ => row.status.label(),
                };
                if row.itc_blocked()
                    && !matches!(
                        row.kind,
                        dzybills_domain::Gstr2DocumentKind::CreditNote
                            | dzybills_domain::Gstr2DocumentKind::DebitNote
                    )
                {
                    format!("{base} · ITC review")
                } else {
                    base.to_owned()
                }
            }
            .into(),
            book: money_text(row.book_total).into(),
            portal: money_text(row.portal_total).into(),
            difference: money_text(row.difference()).into(),
            note: row.note.clone().into(),
            gstin: row.supplier_gstin.clone().into(),
            reverse: gstr2_row_suggestable(row).into(),
            cgst: rupee_input(row.portal_cgst).into(),
            sgst: rupee_input(row.portal_sgst).into(),
            igst: rupee_input(row.portal_igst).into(),
        })
        .collect()
}

fn write_and_open(folder: &str, file_name: &str, contents: &str) -> Result<PathBuf, String> {
    let path = write_file(folder, file_name, contents)?;
    std::process::Command::new("notepad.exe")
        .arg(&path)
        .spawn()
        .map_err(|error| {
            format!(
                "Saved {} but Notepad could not open: {error}",
                path.display()
            )
        })?;
    Ok(path)
}

fn write_file(folder: &str, file_name: &str, contents: &str) -> Result<PathBuf, String> {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .ok_or_else(|| "Could not find a local application data directory.".to_owned())?;
    let directory = root.join("DzyBills").join(folder);
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("Could not create {}: {error}", directory.display()))?;
    let path = directory.join(file_name);
    std::fs::write(&path, contents)
        .map_err(|error| format!("Could not write {}: {error}", path.display()))?;
    Ok(path)
}

fn open_path(path: &std::path::Path) -> Result<(), String> {
    std::process::Command::new("cmd")
        .args(["/C", "start", ""])
        .arg(path)
        .spawn()
        .map_err(|error| format!("Saved {} but it could not open: {error}", path.display()))?;
    Ok(())
}

fn safe_file_name(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '.' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect()
}

fn return_error_message(error: &StorageError) -> String {
    match error {
        StorageError::Billing(billing_error) => format!("Check the return: {billing_error}."),
        StorageError::Inventory(inventory_error) => format!("Stock check: {inventory_error}."),
        StorageError::InvoiceLineNotFound => "That bill line is no longer available.".to_owned(),
        StorageError::NotConfigured => {
            "Finish the pharmacy setup before recording returns.".to_owned()
        }
        _ => "Could not record the return. Please try again.".to_owned(),
    }
}

fn medicine_view(record: &MedicineRecord, today: Option<&BusinessDate>) -> MedicineView {
    let mut detail_parts = Vec::new();
    if let Some(generic_name) = record.generic_name.as_deref() {
        detail_parts.push(generic_name.to_owned());
    }
    if let Some(strength) = record.strength.as_deref() {
        detail_parts.push(strength.to_owned());
    }
    detail_parts.push(record.dosage_form.clone());
    detail_parts.push(schedule_label(&record.schedule_code).to_owned());
    detail_parts.push(format!("GST {}%", record.gst_rate_percent));
    detail_parts.push(format!("Reorder at {}", record.reorder_level_units));

    MedicineView {
        name: record.name.clone().into(),
        schedule: schedule_label(&record.schedule_code).into(),
        detail: detail_parts.join(" · ").into(),
        gst_hsn: format!("{}% / {}", record.gst_rate_percent, record.hsn_code).into(),
        stock: record.units_on_hand.to_string().into(),
        expiry: record
            .nearest_expiry
            .as_deref()
            .map_or_else(|| "—".to_owned(), ui_support::expiry_label)
            .into(),
        barcode: record.barcodes.first().cloned().unwrap_or_default().into(),
        location: location_label(record.rack.as_deref(), record.bin.as_deref()).into(),
        stock_state: stock_state(record).into(),
        expiry_state: expiry_state(record, today).into(),
    }
}

// Presentation-only chips derived from the stored stock, reorder level and the
// branch business date; the reports use the same 90-day near-expiry window.
fn stock_state(record: &MedicineRecord) -> &'static str {
    if record.units_on_hand <= 0 {
        "Out"
    } else if record.units_on_hand <= record.reorder_level_units {
        "Low"
    } else {
        ""
    }
}

fn expiry_state(record: &MedicineRecord, today: Option<&BusinessDate>) -> &'static str {
    let (Some(today), Some(expiry)) = (today, record.nearest_expiry.as_deref()) else {
        return "";
    };
    let Ok(today) = chrono::NaiveDate::parse_from_str(&today.to_iso(), "%Y-%m-%d") else {
        return "";
    };
    let Ok(expiry) = chrono::NaiveDate::parse_from_str(expiry, "%Y-%m-%d") else {
        return "";
    };
    if expiry < today {
        "Expired"
    } else if expiry <= today + chrono::Duration::days(90) {
        "Near"
    } else {
        ""
    }
}

fn medicine_choice(record: &MedicineRecord) -> String {
    match record.strength.as_deref() {
        Some(strength) => format!("{} ({strength})", record.name),
        None => record.name.clone(),
    }
}

fn cart_draft(cart: &[CartLine], customer_id: Option<&str>) -> InvoiceDraft {
    InvoiceDraft {
        tenders: Vec::new(),
        customer_id: customer_id.map(str::to_owned),
        customer_name: None,
        customer_phone: None,
        patient_address: None,
        doctor_name: None,
        prescriber_registration_number: None,
        prescription_number: None,
        payment_mode: PaymentMode::Cash,
        lines: cart
            .iter()
            .map(|line| SaleLineDraft {
                medicine_id: line.medicine_id.clone(),
                units: line.units,
                discount_bp: line.discount_bp,
            })
            .collect(),
    }
}

fn show_bill_suggestions(window: &MainWindow, query: &str, results: &[MedicineRecord]) {
    let views = results
        .iter()
        .map(|medicine| BillSuggestion {
            id: medicine.id.clone().into(),
            name: medicine_choice(medicine).into(),
            detail: format!(
                "{} · {}/strip · {} strips/box · {} · GST {}% · {} units",
                medicine.dosage_form,
                medicine.units_per_strip,
                medicine.strips_per_box,
                ui_support::billing_schedule_label(&medicine.schedule_code),
                medicine.gst_rate_percent,
                medicine.units_on_hand
            )
            .into(),
        })
        .collect::<Vec<_>>();
    window.set_bill_suggestions(ModelRc::new(VecModel::from(views)));
    window.set_bill_results_query(query.trim().into());
    window.set_bill_search_index(if results.is_empty() { -1 } else { 0 });
    window.set_bill_search_message(if results.is_empty() {
        "No medicine found. Check the name or barcode.".into()
    } else {
        format!(
            "{} match{} · Up/Down to select · Enter to add · Esc to close",
            results.len(),
            if results.len() == 1 { "" } else { "es" }
        )
        .into()
    });
    window.set_bill_search_open(!query.trim().is_empty());
}

fn apply_bill(window: &MainWindow, cart: &[CartLine], quote: &Quote) {
    let views = quote
        .lines
        .iter()
        .map(|quoted| BillLine {
            name: quoted.medicine_name.clone().into(),
            schedule: ui_support::billing_schedule_label(&quoted.schedule_code).into(),
            batch: ui_support::billing_mixed_label(quoted.batch_number.as_deref()).into(),
            expiry: ui_support::billing_expiry_label(quoted.expiry.as_deref()).into(),
            units: if quoted.free_units > 0 {
                format!("{}+{}", quoted.units, quoted.free_units).into()
            } else {
                quoted.units.to_string().into()
            },
            purchase: ui_support::billing_money_label(quoted.purchase_rate).into(),
            sale: ui_support::billing_money_label(quoted.sales_rate).into(),
            mrp: ui_support::billing_money_label(quoted.mrp).into(),
            discount_percent: ui_support::billing_discount_label(quoted.discount_bp).into(),
            discount: quoted.discount.to_string().into(),
            total: quoted.total.to_string().into(),
            offer: quoted.offer_name.clone().unwrap_or_default().into(),
        })
        .collect::<Vec<_>>();
    window.set_bill_lines(ModelRc::new(VecModel::from(views)));
    let gross = quote
        .lines
        .iter()
        .try_fold(0_i64, |sum, line| sum.checked_add(line.gross.paise()));
    let discount = quote
        .lines
        .iter()
        .try_fold(0_i64, |sum, line| sum.checked_add(line.discount.paise()));
    window.set_bill_gross(
        gross
            .map_or_else(
                || "Unavailable".to_owned(),
                |paise| money_text(Money::from_paise(paise)),
            )
            .into(),
    );
    window.set_bill_discount(
        discount
            .map_or_else(
                || "Unavailable".to_owned(),
                |paise| money_text(Money::from_paise(paise)),
            )
            .into(),
    );
    let index = usize::try_from(window.get_bill_selected_line())
        .ok()
        .filter(|index| *index < cart.len())
        .or_else(|| cart.len().checked_sub(1));
    if let Some(index) = index {
        window.set_bill_selected_line(i32::try_from(index).unwrap_or(-1));
        window.set_bill_discount_input(
            ui_support::billing_discount_label(cart[index].discount_bp).into(),
        );
    }
    window.set_bill_taxable(money_text(quote.totals.taxable).into());
    window.set_bill_cgst(money_text(quote.totals.cgst).into());
    window.set_bill_sgst(money_text(quote.totals.sgst).into());
    window.set_bill_igst(money_text(quote.totals.igst).into());
    window.set_bill_round_off(money_text(quote.totals.round_off).into());
    window.set_bill_subtotal_paise(
        i32::try_from(quote.totals.grand_total.paise()).unwrap_or(i32::MAX),
    );
    apply_loyalty_display(window);
    window.set_bill_needs_prescription(cart.iter().any(|line| line.schedule != "general"));
    window.invoke_calculate_change(window.get_cash_tendered());
}

fn apply_loyalty_display(window: &MainWindow) {
    let subtotal = window.get_bill_subtotal_paise().max(0);
    let balance = window
        .get_loyalty_balance()
        .trim()
        .parse::<i64>()
        .unwrap_or(0)
        .max(0);
    let requested = window
        .get_loyalty_redeem()
        .trim()
        .parse::<i64>()
        .unwrap_or(0)
        .max(0);
    let points = requested.min(balance).min(i64::from(subtotal) / 100);
    let discount = points * 100;
    window.set_bill_loyalty(money_text(Money::from_paise(discount)).into());
    window.set_bill_total(money_text(Money::from_paise(i64::from(subtotal) - discount)).into());
    window.invoke_calculate_change(window.get_cash_tendered());
}

fn clear_bill_display(window: &MainWindow) {
    window.set_bill_lines(ModelRc::new(VecModel::from(Vec::<BillLine>::new())));
    window.set_bill_gross("₹0.00".into());
    window.set_bill_discount("₹0.00".into());
    window.set_bill_selected_line(-1);
    window.set_bill_discount_input("0".into());
    window.set_bill_query("".into());
    window.set_bill_search_open(false);
    window.set_bill_search_index(-1);
    window.set_bill_results_query("".into());
    window.set_bill_suggestions(ModelRc::new(VecModel::from(Vec::<BillSuggestion>::new())));
    window.set_bill_held(false);
    window.set_bill_customer("".into());
    window.set_bill_mobile("".into());
    window.set_bill_address("".into());
    window.set_bill_doctor("".into());
    window.set_bill_registration("".into());
    window.set_bill_prescription("".into());
    window.set_bill_payment(0);
    window.set_bill_split(false);
    window.set_bill_tender_cash("".into());
    window.set_bill_tender_upi("".into());
    window.set_bill_tender_card("".into());
    window.set_bill_tender_credit("".into());
    window.set_bill_tender_remaining("".into());
    window.set_bill_place_of_supply("".into());
    window.set_bill_supply_type(0);
    window.set_bill_ship_to_gstin("".into());
    window.set_bill_ship_to_name("".into());
    window.set_bill_ship_to_address("".into());
    window.set_bill_subtotal_paise(0);
    window.set_bill_loyalty("₹0.00".into());
    window.set_loyalty_balance("—".into());
    window.set_loyalty_redeem("".into());
    window.set_billing_customer_query("".into());
    window.set_billing_customer_index(-1);
    window.set_billing_customer_choices(ModelRc::new(VecModel::from(
        Vec::<slint::SharedString>::new(),
    )));
    window.set_bill_taxable("₹0.00".into());
    window.set_bill_cgst("₹0.00".into());
    window.set_bill_sgst("₹0.00".into());
    window.set_bill_igst("₹0.00".into());
    window.set_bill_round_off("₹0.00".into());
    window.set_bill_total("₹0.00".into());
    window.set_bill_needs_prescription(false);
    window.set_cash_tendered("".into());
    window.invoke_calculate_change("".into());
}

fn signed_qr_svg(payload: &str) -> Result<String, String> {
    let code = qrcode::QrCode::new(payload.as_bytes())
        .map_err(|error| format!("Could not encode signed QR: {error}"))?;
    let width = code.width();
    let scale = 6_i32;
    let margin = 4_i32;
    let size = i32::try_from(width).map_err(|error| error.to_string())? * scale + margin * 2;
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{size}\" height=\"{size}\" viewBox=\"0 0 {size} {size}\"><rect width=\"100%\" height=\"100%\" fill=\"white\"/><path fill=\"black\" d=\""
    );
    for row in 0..width {
        for column in 0..width {
            if code[(column, row)] == qrcode::Color::Dark {
                let x = i32::try_from(column).map_err(|error| error.to_string())? * scale + margin;
                let y = i32::try_from(row).map_err(|error| error.to_string())? * scale + margin;
                let _ = write!(svg, "M{x} {y}h{scale}v{scale}h-{scale}z");
            }
        }
    }
    svg.push_str("\"/></svg>");
    Ok(svg)
}

fn money_text(amount: Money) -> String {
    format!("₹{amount}")
}

fn billing_customer_choice(customer: &CustomerOutstanding) -> String {
    let phone = if customer.phone.is_empty() {
        "no mobile"
    } else {
        customer.phone.as_str()
    };
    let kind = if customer.kind == CustomerKind::Wholesale {
        format!(" · Wholesale {}%", customer.trade_discount_bp / 100)
    } else {
        String::new()
    };
    format!(
        "{} · {}{} · owes {}",
        customer.name,
        phone,
        kind,
        money_text(customer.outstanding)
    )
}

fn payment_mode_from_index(index: i32) -> PaymentMode {
    match index {
        1 => PaymentMode::Upi,
        2 => PaymentMode::Card,
        3 => PaymentMode::Credit,
        _ => PaymentMode::Cash,
    }
}

fn payment_mode_to_index(mode: PaymentMode) -> i32 {
    match mode {
        PaymentMode::Cash => 0,
        PaymentMode::Upi => 1,
        PaymentMode::Card => 2,
        PaymentMode::Credit => 3,
    }
}

fn tender_fields(window: &MainWindow) -> Result<Vec<TenderDraft>, String> {
    if !window.get_bill_split() {
        return Ok(Vec::new());
    }
    let mut tenders = Vec::new();
    for (mode, text) in [
        (PaymentMode::Cash, window.get_bill_tender_cash()),
        (PaymentMode::Upi, window.get_bill_tender_upi()),
        (PaymentMode::Card, window.get_bill_tender_card()),
        (PaymentMode::Credit, window.get_bill_tender_credit()),
    ] {
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let amount = Money::parse_rupees(text)
            .map_err(|_| format!("{} amount must be rupees.", mode.label()))?;
        if amount.paise() <= 0 {
            return Err(format!(
                "{} amount must be greater than zero.",
                mode.label()
            ));
        }
        tenders.push(TenderDraft { mode, amount });
    }
    Ok(tenders)
}

fn apply_tender_fields(window: &MainWindow, tenders: &[TenderDraft]) {
    window.set_bill_split(!tenders.is_empty());
    window.set_bill_tender_cash("".into());
    window.set_bill_tender_upi("".into());
    window.set_bill_tender_card("".into());
    window.set_bill_tender_credit("".into());
    for tender in tenders {
        let text = tender.amount.to_string();
        match tender.mode {
            PaymentMode::Cash => window.set_bill_tender_cash(text.into()),
            PaymentMode::Upi => window.set_bill_tender_upi(text.into()),
            PaymentMode::Card => window.set_bill_tender_card(text.into()),
            PaymentMode::Credit => window.set_bill_tender_credit(text.into()),
        }
    }
    window.set_bill_tender_remaining("".into());
}

fn update_tender_remaining(window: &MainWindow) {
    if !window.get_bill_split() {
        window.set_bill_tender_remaining("".into());
        return;
    }
    let payable = match Money::parse_rupees(window.get_bill_total().trim().trim_start_matches('₹'))
    {
        Ok(amount) => amount,
        Err(_) => {
            window.set_bill_tender_remaining("Check tender amounts.".into());
            return;
        }
    };
    let tenders = match tender_fields(window) {
        Ok(tenders) => tenders,
        Err(message) => {
            window.set_bill_tender_remaining(message.into());
            return;
        }
    };
    let total: i64 = tenders.iter().map(|tender| tender.amount.paise()).sum();
    let remaining = payable.paise() - total;
    window.set_bill_tender_remaining(
        if remaining == 0 {
            "Tenders match the bill total.".to_owned()
        } else if remaining > 0 {
            format!("Still to pay {}", money_text(Money::from_paise(remaining)))
        } else {
            format!("Over by {}", money_text(Money::from_paise(remaining.abs())))
        }
        .into(),
    );
}

fn promise_view(record: &dzybills_storage::PromiseOrderRecord) -> PromiseView {
    PromiseView {
        id: record.id.clone().into(),
        name: record.medicine_name.clone().into(),
        detail: format!(
            "{} unit(s) · {} · {}",
            record.quantity,
            record.customer_name.as_deref().unwrap_or("Walk-in"),
            match &record.substitute_name {
                Some(name) => format!("substitute {name}"),
                None => "no substitute".to_owned(),
            }
        )
        .into(),
    }
}

fn refresh_promises(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    actor: Option<&str>,
) -> Result<(), String> {
    let records = runtime
        .block_on(database.promise_orders(false, actor))
        .map_err(|error| error.to_string())?;
    window.set_promises(ModelRc::new(VecModel::from(
        records.iter().map(promise_view).collect::<Vec<_>>(),
    )));
    Ok(())
}

fn held_bill_view(record: &HeldBillRecord) -> HeldBillView {
    HeldBillView {
        id: record.id.clone().into(),
        name: record.label.clone().into(),
        detail: format!(
            "{} item(s) · {} · {}",
            record.draft.lines.len(),
            record.draft.customer_name.as_deref().unwrap_or("Walk-in"),
            record
                .draft
                .payment_mode()
                .map_or("Cash", PaymentMode::label)
        )
        .into(),
    }
}

fn refresh_held_bills(
    window: &MainWindow,
    database: &Database,
    runtime: &Runtime,
    actor: Option<&str>,
) -> Result<(), String> {
    let bills = runtime
        .block_on(database.held_bills(actor))
        .map_err(|error| error.to_string())?;
    window.set_held_bills(ModelRc::new(VecModel::from(
        bills.iter().map(held_bill_view).collect::<Vec<_>>(),
    )));
    Ok(())
}

fn held_draft_snapshot(
    window: &MainWindow,
    cart: &[CartLine],
    billing_customers: &[CustomerOutstanding],
    billing_doctors: &[DoctorRecord],
) -> Result<HeldBillDraft, String> {
    let customer_id = usize::try_from(window.get_billing_customer_index())
        .ok()
        .and_then(|index| billing_customers.get(index))
        .map(|customer| customer.customer_id.clone());
    let doctor_id = usize::try_from(window.get_billing_doctor_index())
        .ok()
        .filter(|index| *index > 0)
        .and_then(|index| billing_doctors.get(index - 1))
        .map(|doctor| doctor.id.clone());
    let loyalty_text = window.get_loyalty_redeem();
    let loyalty_points = if loyalty_text.trim().is_empty() {
        0
    } else {
        loyalty_text
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|points| *points >= 0)
            .ok_or_else(|| "Loyalty points must be a whole number.".to_owned())?
    };
    Ok(HeldBillDraft {
        customer_id,
        customer_name: optional_text(&window.get_bill_customer()),
        customer_phone: optional_text(&window.get_bill_mobile()),
        patient_address: optional_text(&window.get_bill_address()),
        doctor_id,
        doctor_name: optional_text(&window.get_bill_doctor()),
        prescriber_registration_number: optional_text(&window.get_bill_registration()),
        prescription_number: optional_text(&window.get_bill_prescription()),
        place_of_supply_state: optional_text(&window.get_bill_place_of_supply()),
        payment_mode_code: payment_mode_from_index(window.get_bill_payment())
            .code()
            .to_owned(),
        loyalty_points,
        tenders: tender_fields(window)?
            .iter()
            .map(|tender| HeldBillTender {
                mode_code: tender.mode.code().to_owned(),
                amount_paise: tender.amount.paise(),
            })
            .collect(),
        lines: cart
            .iter()
            .map(|line| HeldBillLineDraft {
                medicine_id: line.medicine_id.clone(),
                units: line.units,
                discount_bp: line.discount_bp,
            })
            .collect(),
    })
}

fn schedule_from_index(index: i32) -> DrugSchedule {
    match index {
        1 => DrugSchedule::H,
        2 => DrugSchedule::H1,
        3 => DrugSchedule::X,
        _ => DrugSchedule::General,
    }
}

fn schedule_label(code: &str) -> &'static str {
    DrugSchedule::from_code(code).map_or("General", DrugSchedule::label)
}

fn parse_count(text: &str, label: &str) -> Result<i64, String> {
    text.trim()
        .parse::<i64>()
        .map_err(|_| format!("{label} must be a whole number."))
}

fn parse_gst_percent(text: &str) -> Result<u8, String> {
    text.trim()
        .parse::<u8>()
        .map_err(|_| "GST rate must be 0, 5, 12, or 18.".to_owned())
}

fn database_path() -> Result<PathBuf> {
    let data_root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .context("could not determine a local application data directory")?;
    let application_directory = data_root.join("DzyBills");
    std::fs::create_dir_all(&application_directory)
        .with_context(|| format!("failed to create {}", application_directory.display()))?;
    Ok(application_directory.join("dzybills.sqlite"))
}

fn optional_text(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn onboarding_error_message(error: &StorageError) -> &str {
    match error {
        StorageError::Validation(_) => "Check the required fields and try again.",
        StorageError::AlreadyConfigured => "This pharmacy workspace already exists.",
        _ => "Could not save the pharmacy setup to this computer.",
    }
}

fn login_error_message(error: &StorageError) -> &str {
    match error {
        StorageError::AuthenticationFailed => "Username or password is incorrect.",
        _ => "Could not verify the local account. Please try again.",
    }
}

fn inventory_error_message(error: &StorageError) -> String {
    match error {
        StorageError::Inventory(inventory_error) => format!("Check the form: {inventory_error}."),
        StorageError::DuplicateBarcode(barcode) => {
            format!("Barcode {barcode} is already assigned to another medicine.")
        }
        StorageError::MedicineNotFound => "That medicine is no longer available.".to_owned(),
        StorageError::BatchNotFound => {
            "No batch with that number has stock for this medicine.".to_owned()
        }
        StorageError::NotConfigured => {
            "Finish the pharmacy setup before changing inventory.".to_owned()
        }
        _ => "Could not save the inventory change. Please try again.".to_owned(),
    }
}

fn invoice_error_message(error: &StorageError) -> String {
    match error {
        StorageError::Billing(billing_error) => format!("Check the bill: {billing_error}."),
        StorageError::Inventory(inventory_error) => format!("Stock check: {inventory_error}."),
        StorageError::MedicineNotFound => "That medicine is not in the catalogue.".to_owned(),
        StorageError::CreditLimitExceeded { outstanding, limit } => format!(
            "Credit limit exceeded: outstanding {} plus this bill is over the {} limit.",
            money_text(Money::from_paise(*outstanding)),
            money_text(Money::from_paise(*limit))
        ),
        StorageError::TenderMismatch { expected, actual } => format!(
            "Payments total {} but the bill payable is {}. Adjust the tender amounts.",
            money_text(Money::from_paise(*actual)),
            money_text(Money::from_paise(*expected))
        ),
        StorageError::MinimumOrderNotMet { minimum, actual } => format!(
            "Wholesale minimum is {}; this bill is {} before loyalty.",
            money_text(Money::from_paise(*minimum)),
            money_text(Money::from_paise(*actual))
        ),
        StorageError::NotConfigured => "Finish the pharmacy setup before billing.".to_owned(),
        _ => "Could not save the bill. Please try again.".to_owned(),
    }
}

fn ledger_error_message(error: &StorageError) -> String {
    match error {
        StorageError::AlreadySignedOff => "This ledger day is already signed off.".to_owned(),
        StorageError::DayBook(error) => error.to_string(),
        StorageError::ExpenseNotFound => "That expense no longer exists.".to_owned(),
        StorageError::PharmacistNotFound => "Choose an active pharmacist.".to_owned(),
        StorageError::Forbidden => "Your role cannot sign off the ledger.".to_owned(),
        StorageError::NotConfigured => {
            "Finish the pharmacy setup before using the ledger.".to_owned()
        }
        _ => "Could not update the daily ledger. Please try again.".to_owned(),
    }
}
