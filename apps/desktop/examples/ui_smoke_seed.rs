//! Creates an isolated, explicitly named UI verification database; never overwrites one.

use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use dzybills_domain::{
    BusinessDate, DrugSchedule, InvoiceDraft, MedicineDraft, Money, OnboardingDraft,
    PackConfiguration, PaymentMode, SaleLineDraft, StockReceipt,
};
use dzybills_storage::Database;

fn main() -> Result<()> {
    tokio::runtime::Runtime::new()?.block_on(seed())
}

async fn seed() -> Result<()> {
    let path = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .context("provide a new SQLite path")?,
    );
    ensure!(!path.exists(), "refusing to overwrite an existing database");
    std::fs::create_dir_all(path.parent().context("database path needs a parent")?)?;
    let db = Database::connect(&path).await?;
    let setup = db
        .onboard(&OnboardingDraft {
            pharmacy_name: "DzyBills UI verification".into(),
            proprietor_name: "Verification operator".into(),
            address: "Chennai".into(),
            state: "Tamil Nadu".into(),
            gstin: Some("33ABCDE1234F1Z5".into()),
            drug_license_number: Some("TN-UI-VERIFY".into()),
            pharmacist_name: "Verification pharmacist".into(),
            pharmacist_registration_number: "TN-UI-001".into(),
            invoice_prefix: "UI".into(),
            username: "ui-check".into(),
            password: "local-smoke-only".into(),
        })
        .await?;
    let mut scheduled_id = String::new();
    for (name, schedule, barcode) in [
        ("Paracetamol 500 mg", DrugSchedule::General, "890000000001"),
        ("Amoxicillin 250 mg", DrugSchedule::H1, "890000000002"),
        ("Schedule X verification", DrugSchedule::X, "890000000003"),
    ] {
        let medicine = db
            .create_medicine(&MedicineDraft {
                name: name.into(),
                generic_name: None,
                manufacturer: None,
                strength: None,
                dosage_form: "Tablet".into(),
                schedule,
                hsn_code: "30049099".into(),
                gst_rate_percent: 12,
                pack: PackConfiguration {
                    units_per_strip: 10,
                    strips_per_box: 10,
                },
                reorder_level_units: 20,
                barcode: Some(barcode.into()),
            })
            .await?;
        db.receive_stock(
            &medicine,
            &StockReceipt {
                batch_number: "VERIFY-01".into(),
                expiry: BusinessDate::parse("2999-12-31")?,
                units: 100,
                cost_per_unit: Money::from_paise(500),
                mrp_per_unit: Money::from_paise(1_000),
            },
            Some(&setup.primary_user_id),
        )
        .await?;
        if schedule == DrugSchedule::H1 {
            scheduled_id = medicine;
        }
    }
    db.create_invoice(
        &InvoiceDraft {
            tenders: Vec::new(),
            customer_id: None,
            customer_name: Some("Verification patient".into()),
            customer_phone: None,
            patient_address: Some("Chennai".into()),
            doctor_name: Some("Verification prescriber".into()),
            prescriber_registration_number: Some("VERIFY-RMP".into()),
            prescription_number: Some("VERIFY-RX-01".into()),
            payment_mode: PaymentMode::Cash,
            lines: vec![SaleLineDraft {
                medicine_id: scheduled_id,
                units: 2,
                discount_bp: 0,
            }],
        },
        Some(&setup.primary_user_id),
    )
    .await?;
    println!("Created isolated UI fixture at {}", path.display());
    Ok(())
}
