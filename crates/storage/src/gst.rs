//! GST summaries over completed bills.

use core::fmt::Write as _;

use dzybills_domain::{BusinessDate, Money};
use sqlx::Row;

use super::{Database, StorageError};

/// One GST slab in the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GstRateRow {
    /// The GST slab in percent.
    pub rate_percent: i64,
    /// The taxable value at this slab.
    pub taxable: Money,
    /// The central GST at this slab.
    pub cgst: Money,
    /// The state GST at this slab.
    pub sgst: Money,
    /// The integrated GST at this slab.
    pub igst: Money,
    /// The tax-inclusive value at this slab.
    pub total: Money,
}

/// One HSN classification in the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GstHsnRow {
    /// The GST HSN classification.
    pub hsn_code: String,
    /// The GST slab in percent.
    pub rate_percent: i64,
    /// Units billed under this HSN.
    pub units: i64,
    /// The taxable value under this HSN.
    pub taxable: Money,
    /// The central GST under this HSN.
    pub cgst: Money,
    /// The state GST under this HSN.
    pub sgst: Money,
    /// The integrated GST under this HSN.
    pub igst: Money,
    /// The tax-inclusive value under this HSN.
    pub total: Money,
}

/// Doctor-wise sales and GST for the report range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GstDoctorRow {
    /// Doctor name, or a walk-in label for unattributed bills.
    pub doctor: String,
    /// Council registration, empty when unavailable.
    pub registration: String,
    /// Number of bills attributed to this doctor.
    pub invoice_count: i64,
    /// The taxable value.
    pub taxable: Money,
    /// The central GST.
    pub cgst: Money,
    /// The state GST.
    pub sgst: Money,
    /// The integrated GST.
    pub igst: Money,
    /// The tax-inclusive value.
    pub total: Money,
}

/// Wholesale sales versus landed cost for the report range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WholesaleMargin {
    /// Number of wholesale invoices.
    pub invoice_count: i64,
    /// Taxable wholesale revenue.
    pub taxable: Money,
    /// Landed cost of units sold, including free units.
    pub cost: Money,
    /// Taxable revenue minus landed cost.
    pub margin: Money,
}

/// The GST report for a date range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GstReport {
    /// The first date covered, in `YYYY-MM-DD` form.
    pub from: String,
    /// The last date covered, in `YYYY-MM-DD` form.
    pub to: String,
    /// The number of completed bills.
    pub invoice_count: i64,
    /// The taxable value across the bills.
    pub taxable: Money,
    /// The central GST across the bills.
    pub cgst: Money,
    /// The state GST across the bills.
    pub sgst: Money,
    /// The integrated GST across the bills.
    pub igst: Money,
    /// The payable amount across the bills.
    pub total: Money,
    /// The slab totals.
    pub rates: Vec<GstRateRow>,
    /// The HSN totals.
    pub hsn: Vec<GstHsnRow>,
    /// Doctor-wise sales and GST.
    pub doctors: Vec<GstDoctorRow>,
    /// Wholesale revenue and margin.
    pub wholesale_margin: WholesaleMargin,
}

/// Renders a GST report as CSV text with summary, slab, and HSN sections.
#[must_use]
pub fn gst_report_csv(report: &GstReport) -> String {
    let mut csv = String::new();
    let _ = writeln!(csv, "Section,Key,Units,Taxable,CGST,SGST,IGST,Total");
    let _ = writeln!(
        csv,
        "Summary,{} to {},{},{},{},{},{},{}",
        report.from,
        report.to,
        report.invoice_count,
        report.taxable,
        report.cgst,
        report.sgst,
        report.igst,
        report.total
    );
    for row in &report.rates {
        let _ = writeln!(
            csv,
            "Rate,{}%,,{},{},{},{},{}",
            row.rate_percent, row.taxable, row.cgst, row.sgst, row.igst, row.total
        );
    }
    for row in &report.hsn {
        let _ = writeln!(
            csv,
            "HSN,{} ({}%),{},{},{},{},{},{}",
            row.hsn_code,
            row.rate_percent,
            row.units,
            row.taxable,
            row.cgst,
            row.sgst,
            row.igst,
            row.total
        );
    }
    for row in &report.doctors {
        let key = if row.registration.is_empty() {
            csv_field(&row.doctor)
        } else {
            csv_field(&format!("{} ({})", row.doctor, row.registration))
        };
        let _ = writeln!(
            csv,
            "Doctor,{},{},{},{},{},{},{}",
            key, row.invoice_count, row.taxable, row.cgst, row.sgst, row.igst, row.total
        );
    }
    csv
}

impl Database {
    /// Builds the GST summary for completed bills in a date range.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database
    /// error when the report cannot be read.
    #[expect(
        clippy::too_many_lines,
        reason = "summary, rate, HSN and doctor sections share one report query"
    )]
    pub async fn gst_report(
        &self,
        from: BusinessDate,
        to: BusinessDate,
    ) -> Result<GstReport, StorageError> {
        let context = self.branch_context().await?;
        let from_text = from.to_iso();
        let to_text = to.to_iso();

        let totals = sqlx::query(
            "SELECT COUNT(*) AS invoice_count,
                    COALESCE(SUM(taxable_paise), 0) AS taxable,
                    COALESCE(SUM(cgst_paise), 0) AS cgst,
                    COALESCE(SUM(sgst_paise), 0) AS sgst,
                    COALESCE(SUM(igst_paise), 0) AS igst,
                    COALESCE(SUM(total_paise), 0) AS total
             FROM invoices
             WHERE branch_id = ? AND status = 'completed'
               AND invoice_date BETWEEN ? AND ?",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_one(&self.pool)
        .await?;

        let rate_rows = sqlx::query(
            "SELECT l.gst_rate,
                    COALESCE(SUM(l.taxable_paise), 0) AS taxable,
                    COALESCE(SUM(l.cgst_paise), 0) AS cgst,
                    COALESCE(SUM(l.sgst_paise), 0) AS sgst,
                    COALESCE(SUM(l.igst_paise), 0) AS igst,
                    COALESCE(SUM(l.line_total_paise), 0) AS total
             FROM invoice_lines l
             JOIN invoices i ON i.id = l.invoice_id
             WHERE i.branch_id = ? AND i.status = 'completed'
               AND i.invoice_date BETWEEN ? AND ?
             GROUP BY l.gst_rate
             ORDER BY l.gst_rate",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_all(&self.pool)
        .await?;

        let hsn_rows = sqlx::query(
            "SELECT l.hsn_code, l.gst_rate,
                    COALESCE(SUM(l.units), 0) AS units,
                    COALESCE(SUM(l.taxable_paise), 0) AS taxable,
                    COALESCE(SUM(l.cgst_paise), 0) AS cgst,
                    COALESCE(SUM(l.sgst_paise), 0) AS sgst,
                    COALESCE(SUM(l.igst_paise), 0) AS igst,
                    COALESCE(SUM(l.line_total_paise), 0) AS total
             FROM invoice_lines l
             JOIN invoices i ON i.id = l.invoice_id
             WHERE i.branch_id = ? AND i.status = 'completed'
               AND i.invoice_date BETWEEN ? AND ?
             GROUP BY l.hsn_code, l.gst_rate
             ORDER BY l.hsn_code, l.gst_rate",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_all(&self.pool)
        .await?;

        let doctor_rows = sqlx::query(
            "SELECT COALESCE(d.name, i.doctor_name, 'Walk-in / no doctor') AS doctor,
                    COALESCE(d.registration_number, '') AS registration,
                    COUNT(*) AS invoice_count,
                    COALESCE(SUM(i.taxable_paise), 0) AS taxable,
                    COALESCE(SUM(i.cgst_paise), 0) AS cgst,
                    COALESCE(SUM(i.sgst_paise), 0) AS sgst,
                    COALESCE(SUM(i.igst_paise), 0) AS igst,
                    COALESCE(SUM(i.total_paise), 0) AS total
             FROM invoices i
             LEFT JOIN doctors d ON d.id = i.doctor_id
             WHERE i.branch_id = ? AND i.status = 'completed'
               AND i.invoice_date BETWEEN ? AND ?
             GROUP BY i.doctor_id, doctor, registration
             ORDER BY taxable DESC, doctor",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_all(&self.pool)
        .await?;
        let doctors = doctor_rows
            .iter()
            .map(|row| {
                Ok(GstDoctorRow {
                    doctor: row.try_get("doctor")?,
                    registration: row.try_get("registration")?,
                    invoice_count: row.try_get("invoice_count")?,
                    taxable: Money::from_paise(row.try_get("taxable")?),
                    cgst: Money::from_paise(row.try_get("cgst")?),
                    sgst: Money::from_paise(row.try_get("sgst")?),
                    igst: Money::from_paise(row.try_get("igst")?),
                    total: Money::from_paise(row.try_get("total")?),
                })
            })
            .collect::<Result<Vec<_>, StorageError>>()?;

        let rates = rate_rows
            .iter()
            .map(|row| {
                Ok(GstRateRow {
                    rate_percent: row.try_get("gst_rate")?,
                    taxable: Money::from_paise(row.try_get("taxable")?),
                    cgst: Money::from_paise(row.try_get("cgst")?),
                    sgst: Money::from_paise(row.try_get("sgst")?),
                    igst: Money::from_paise(row.try_get("igst")?),
                    total: Money::from_paise(row.try_get("total")?),
                })
            })
            .collect::<Result<Vec<_>, StorageError>>()?;

        let hsn = hsn_rows
            .iter()
            .map(|row| {
                Ok(GstHsnRow {
                    hsn_code: row.try_get("hsn_code")?,
                    rate_percent: row.try_get("gst_rate")?,
                    units: row.try_get("units")?,
                    taxable: Money::from_paise(row.try_get("taxable")?),
                    cgst: Money::from_paise(row.try_get("cgst")?),
                    sgst: Money::from_paise(row.try_get("sgst")?),
                    igst: Money::from_paise(row.try_get("igst")?),
                    total: Money::from_paise(row.try_get("total")?),
                })
            })
            .collect::<Result<Vec<_>, StorageError>>()?;

        let margin_row = sqlx::query(
            "SELECT COUNT(*) AS invoice_count,
                    COALESCE(SUM(i.taxable_paise), 0) AS taxable,
                    (SELECT COALESCE(SUM(l.cost_per_unit_paise * l.units), 0)
                     FROM invoice_lines l
                     JOIN invoices wi ON wi.id = l.invoice_id
                     WHERE wi.branch_id = ? AND wi.channel = 'wholesale'
                       AND wi.invoice_date BETWEEN ? AND ?) AS cost
             FROM invoices i
             WHERE i.branch_id = ? AND i.channel = 'wholesale'
               AND i.invoice_date BETWEEN ? AND ?",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_one(&self.pool)
        .await?;
        let margin_taxable = Money::from_paise(margin_row.try_get("taxable")?);
        let margin_cost = Money::from_paise(margin_row.try_get("cost")?);
        let wholesale_margin = WholesaleMargin {
            invoice_count: margin_row.try_get("invoice_count")?,
            taxable: margin_taxable,
            cost: margin_cost,
            margin: Money::from_paise(margin_taxable.paise().saturating_sub(margin_cost.paise())),
        };

        Ok(GstReport {
            from: from_text,
            to: to_text,
            invoice_count: totals.try_get("invoice_count")?,
            taxable: Money::from_paise(totals.try_get("taxable")?),
            cgst: Money::from_paise(totals.try_get("cgst")?),
            sgst: Money::from_paise(totals.try_get("sgst")?),
            igst: Money::from_paise(totals.try_get("igst")?),
            total: Money::from_paise(totals.try_get("total")?),
            rates,
            hsn,
            doctors,
            wholesale_margin,
        })
    }
}

fn csv_field(value: &str) -> String {
    if value.contains(',') || value.contains('"') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    use dzybills_domain::{
        BusinessDate, CustomerDraft, CustomerKind, DrugSchedule, EwayTransport, Gstr2DocumentKind,
        Gstr2Invoice, Gstr2Statement, InvoiceDraft, ItcReversalDraft, ItcReversalReason,
        MedicineDraft, Money, PackConfiguration, PaymentMode, PurchaseBillDraft,
        PurchaseBillLineDraft, SaleLineDraft, StockReceipt, SupplierDraft, SupplyDetails,
        SupplyType, gst_period,
    };

    use super::Database;
    use crate::OnboardingDraft;

    fn onboarding_draft() -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: "Dzy Pharmacy".to_owned(),
            proprietor_name: "Kumar".to_owned(),
            address: "Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: Some("33ABCDE1234F1Z5".to_owned()),
            drug_license_number: Some("TN-12345".to_owned()),
            pharmacist_name: "Dr. Priya".to_owned(),
            pharmacist_registration_number: "TN-PH-001".to_owned(),
            invoice_prefix: "B1P1".to_owned(),
            username: "owner".to_owned(),
            password: "correct-horse".to_owned(),
        }
    }

    fn medicine_draft() -> MedicineDraft {
        MedicineDraft {
            name: "Paracetamol 500".to_owned(),
            generic_name: Some("Paracetamol".to_owned()),
            manufacturer: Some("Dzy Labs".to_owned()),
            strength: Some("500 mg".to_owned()),
            dosage_form: "Tablet".to_owned(),
            schedule: DrugSchedule::General,
            hsn_code: "30049099".to_owned(),
            gst_rate_percent: 12,
            pack: PackConfiguration {
                units_per_strip: 10,
                strips_per_box: 10,
            },
            reorder_level_units: 20,
            barcode: Some("8901234567890".to_owned()),
        }
    }

    fn receipt() -> StockReceipt {
        StockReceipt {
            batch_number: "B-001".to_owned(),
            expiry: BusinessDate::parse("2999-12-31").unwrap(),
            units: 20,
            cost_per_unit: Money::from_paise(12_500),
            mrp_per_unit: Money::from_paise(20_000),
        }
    }

    fn bill(medicine_id: &str, units: i64) -> InvoiceDraft {
        InvoiceDraft {
            tenders: Vec::new(),
            customer_id: None,
            customer_name: None,
            customer_phone: None,
            patient_address: None,
            doctor_name: None,
            prescriber_registration_number: None,
            prescription_number: None,
            payment_mode: PaymentMode::Cash,
            lines: vec![SaleLineDraft {
                medicine_id: medicine_id.to_owned(),
                units,
                discount_bp: 0,
            }],
        }
    }

    async fn invoiced_database() -> (tempfile::TempDir, Database) {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&onboarding_draft()).await.unwrap();
        let medicine_id = database.create_medicine(&medicine_draft()).await.unwrap();
        database
            .receive_stock(&medicine_id, &receipt(), None)
            .await
            .unwrap();
        database
            .create_invoice(&bill(&medicine_id, 2), None)
            .await
            .unwrap();
        (directory, database)
    }

    #[tokio::test]
    async fn the_report_groups_tax_by_slab_and_hsn() {
        let (_directory, database) = invoiced_database().await;
        let date = database.business_date().await.unwrap();

        let report = database.gst_report(date, date).await.unwrap();

        assert_eq!(report.invoice_count, 1);
        assert_eq!(report.taxable, Money::from_paise(35_714));
        assert_eq!(report.cgst, Money::from_paise(2_143));
        assert_eq!(report.sgst, Money::from_paise(2_143));
        assert_eq!(report.total, Money::from_paise(40_000));

        assert_eq!(report.rates.len(), 1);
        assert_eq!(report.rates[0].rate_percent, 12);
        assert_eq!(report.rates[0].taxable, Money::from_paise(35_714));
        assert_eq!(report.rates[0].total, Money::from_paise(40_000));

        assert_eq!(report.hsn.len(), 1);
        assert_eq!(report.hsn[0].hsn_code, "30049099");
        assert_eq!(report.hsn[0].units, 2);
        assert_eq!(report.hsn[0].rate_percent, 12);
    }

    #[tokio::test]
    async fn the_report_attributes_bills_to_doctors_and_walk_ins() {
        use dzybills_domain::DoctorDraft;

        let (_directory, database) = invoiced_database().await;
        let doctor_id = database
            .create_doctor(
                &DoctorDraft {
                    name: "Dr. Priya".to_owned(),
                    registration_number: "TN-MC-1234".to_owned(),
                    specialty: "General medicine".to_owned(),
                    phone: "9876543210".to_owned(),
                    commission_bp: 500,
                    is_active: true,
                },
                None,
            )
            .await
            .unwrap();
        let medicine_id = database.medicines().await.unwrap()[0].id.clone();
        database
            .create_invoice_with_doctor(&bill(&medicine_id, 2), &doctor_id, 0, None)
            .await
            .unwrap();
        let date = database.business_date().await.unwrap();
        let report = database.gst_report(date, date).await.unwrap();
        assert_eq!(report.doctors.len(), 2);
        let doctor = report
            .doctors
            .iter()
            .find(|row| row.doctor == "Dr. Priya")
            .unwrap();
        assert_eq!(doctor.registration, "TN-MC-1234");
        assert_eq!(doctor.invoice_count, 1);
        assert_eq!(doctor.taxable, Money::from_paise(35_714));
        assert!(
            report
                .doctors
                .iter()
                .any(|row| row.doctor.contains("Walk-in"))
        );
        assert!(report.doctors.iter().any(|row| row.invoice_count == 1));
        let csv = super::gst_report_csv(&report);
        assert!(csv.contains("Doctor,Dr. Priya (TN-MC-1234),1,"));
    }

    #[tokio::test]
    async fn wholesale_margin_uses_ptr_revenue_and_landed_cost() {
        use dzybills_domain::{CustomerDraft, CustomerKind};

        let (_directory, database) = invoiced_database().await;
        let medicine_id = database.medicines().await.unwrap()[0].id.clone();
        database
            .update_medicine_terms(
                &medicine_id,
                None,
                None,
                Some(Money::from_paise(15_000)),
                None,
            )
            .await
            .unwrap();
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "Wholesale".to_owned(),
                phone: String::new(),
                address: None,
                gstin: None,
                kind: CustomerKind::Wholesale,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        database
            .create_invoice(
                &InvoiceDraft {
                    tenders: Vec::new(),
                    customer_id: Some(customer_id),
                    customer_name: Some("Wholesale".to_owned()),
                    customer_phone: None,
                    patient_address: None,
                    doctor_name: None,
                    prescriber_registration_number: None,
                    prescription_number: None,
                    payment_mode: PaymentMode::Upi,
                    lines: vec![SaleLineDraft {
                        medicine_id,
                        units: 2,
                        discount_bp: 0,
                    }],
                },
                None,
            )
            .await
            .unwrap();
        let date = database.business_date().await.unwrap();
        let report = database.gst_report(date, date).await.unwrap();
        assert_eq!(report.wholesale_margin.invoice_count, 1);
        assert_eq!(report.wholesale_margin.taxable, Money::from_paise(30_000));
        assert_eq!(report.wholesale_margin.cost, Money::from_paise(25_000));
        assert_eq!(report.wholesale_margin.margin, Money::from_paise(5_000));
    }

    #[tokio::test]
    async fn gstr3b_reports_purchase_itc_from_pre_gst_lines() {
        let (_directory, database) = invoiced_database().await;
        let supplier_id = database
            .create_supplier(&SupplierDraft {
                name: "Distributor".to_owned(),
                phone: None,
                gstin: Some("33AAACB1234C1Z5".to_owned()),
            })
            .await
            .unwrap();
        let medicine_id = database.medicines().await.unwrap()[0].id.clone();
        let date = database.business_date().await.unwrap();
        let bill = database
            .post_purchase_bill(
                &PurchaseBillDraft {
                    supplier_id,
                    invoice_number: "PUR-ITC-1".to_owned(),
                    invoice_date: date,
                    notes: None,
                    lines: vec![PurchaseBillLineDraft {
                        medicine_id,
                        units: 1,
                        free_units: 0,
                        unit_cost: Money::from_paise(10_000),
                        mrp: Money::from_paise(20_000),
                        batch_number: "ITC-BATCH".to_owned(),
                        expiry: BusinessDate::parse("2999-12-31").unwrap(),
                        gst_rate_percent: 12,
                        inter_state: false,
                    }],
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(bill.total, Money::from_paise(10_000));
        assert_eq!(bill.tax, Money::from_paise(1_200));
        assert_eq!(bill.grand_total, Money::from_paise(11_200));
        assert_eq!(bill.lines[0].taxable, Money::from_paise(10_000));
        let report = database.gstr3b_report(date, date).await.unwrap();
        assert_eq!(report.itc_taxable, Money::from_paise(10_000));
        assert_eq!(report.itc_cgst, Money::from_paise(600));
        assert_eq!(report.itc_sgst, Money::from_paise(600));
        assert_eq!(report.itc_igst, Money::ZERO);
        assert!(report.json().contains("itc_elg"));
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one fixture covers B2C/B2B IGST, B2CL and e-way Part B persistence"
    )]
    #[tokio::test]
    async fn interstate_b2c_and_b2b_bills_use_igst_and_b2cl() {
        let (_directory, database) = invoiced_database().await;
        let medicine_id = database.medicines().await.unwrap()[0].id.clone();
        database
            .receive_stock(
                &medicine_id,
                &StockReceipt {
                    batch_number: "HIGH-MRP".to_owned(),
                    expiry: BusinessDate::parse("2999-12-30").unwrap(),
                    units: 20,
                    cost_per_unit: Money::from_paise(1_000),
                    mrp_per_unit: Money::from_paise(3_000_000),
                },
                None,
            )
            .await
            .unwrap();
        let date = database.business_date().await.unwrap();
        let mut b2c = bill(&medicine_id, 10);
        let completed = database
            .create_invoice_with_loyalty_and_place(&b2c, 0, Some("29"), None)
            .await
            .unwrap();
        assert_eq!(completed.invoice.cgst, Money::ZERO);
        assert_eq!(completed.invoice.sgst, Money::ZERO);
        assert_eq!(completed.invoice.igst, Money::from_paise(3_214_286));
        assert_eq!(completed.invoice.total, Money::from_paise(30_000_000));
        let report = database.gstr1_report(date, date).await.unwrap();
        let json: serde_json::Value = serde_json::from_str(&report.json()).unwrap();
        assert_eq!(json["b2cl"][0]["pos"], "29");
        assert_eq!(
            json["b2cl"][0]["inv"][0]["itms"][0]["itm_det"]["iamt"],
            32142.86
        );
        let gstr3b = database.gstr3b_report(date, date).await.unwrap();
        assert_eq!(gstr3b.igst, Money::from_paise(3_214_286));
        assert_eq!(gstr3b.inter_state_igst, Money::from_paise(3_214_286));
        assert_eq!(gstr3b.inter_state_taxable, Money::from_paise(26_785_714));
        assert_eq!(gstr3b.intra_state_taxable, Money::from_paise(35_714));
        assert_eq!(gstr3b.intra_state_cgst, Money::from_paise(2_143));
        assert_eq!(gstr3b.intra_state_sgst, Money::from_paise(2_143));
        let eway_input = database
            .einvoice_data(&completed.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(eway_input.buyer_gstin, None);
        assert_eq!(eway_input.buyer_state, "29");
        assert_eq!(eway_input.place_of_supply, "29");
        let eway = dzybills_domain::generate_eway_bill(&eway_input, None).unwrap();
        let eway_json: serde_json::Value = serde_json::from_str(&eway.json).unwrap();
        assert_eq!(eway_json["toGstin"], "URP");
        assert_eq!(eway_json["toStateCode"], 29);
        assert_eq!(eway_json["toPlace"], "29");
        let transport = EwayTransport {
            transporter_id: Some("29AAACB1234C1Z5".to_owned()),
            vehicle_number: "ka 01 ab 1234".to_owned(),
            distance_km: 350,
            transport_document_number: Some("TRN/42".to_owned()),
            transport_document_date: Some(BusinessDate::parse("2026-12-15").unwrap()),
        };
        assert!(
            database
                .save_eway_transport(&completed.invoice.invoice_number, &transport, None)
                .await
                .unwrap()
        );
        assert_eq!(
            database
                .eway_transport(&completed.invoice.invoice_number)
                .await
                .unwrap(),
            Some(EwayTransport {
                transporter_id: Some("29AAACB1234C1Z5".to_owned()),
                vehicle_number: "KA01AB1234".to_owned(),
                distance_km: 350,
                transport_document_number: Some("TRN/42".to_owned()),
                transport_document_date: Some(BusinessDate::parse("2026-12-15").unwrap()),
            })
        );
        let with_part_b =
            dzybills_domain::generate_eway_bill(&eway_input, Some(&transport)).unwrap();
        let part_b: serde_json::Value = serde_json::from_str(&with_part_b.json).unwrap();
        assert_eq!(part_b["draft"], false);
        assert_eq!(part_b["vehicleNo"], "KA01AB1234");
        assert_eq!(part_b["transDistance"], 350);
        assert_eq!(part_b["transDocNo"], "TRN/42");
        assert_eq!(part_b["transDocDate"], "15/12/2026");
        assert!(
            !database
                .save_eway_transport("missing", &transport, None)
                .await
                .unwrap()
        );

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let captured = Arc::new(Mutex::new(String::new()));
        let captured_request = Arc::clone(&captured);
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0_u8; 4096];
            let header_end = loop {
                let count = stream.read(&mut buffer).unwrap();
                assert!(count > 0);
                request.extend_from_slice(&buffer[..count]);
                if let Some(index) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                    break index + 4;
                }
            };
            let headers = String::from_utf8_lossy(&request[..header_end]).to_lowercase();
            let content_length = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            while request.len() < header_end + content_length {
                let count = stream.read(&mut buffer).unwrap();
                assert!(count > 0);
                request.extend_from_slice(&buffer[..count]);
            }
            *captured_request.lock().unwrap() = String::from_utf8_lossy(&request).to_string();
            let body = r#"{"status":"1","ewb_no":"EWB123","ewayBillDate":"15/12/2026","validUpto":"16/12/2026"}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });
        database
            .save_eway_portal_config(
                &crate::EwayPortalConfig {
                    endpoint: format!("http://{address}/eway"),
                    token: "test-token-123456".to_owned(),
                },
                None,
            )
            .await
            .unwrap();
        let submission = database
            .submit_eway_bill(&completed.invoice.invoice_number, None)
            .await
            .unwrap();
        assert_eq!(submission.status, "submitted");
        assert_eq!(submission.eway_bill_no.as_deref(), Some("EWB123"));
        server.join().unwrap();
        let request = captured.lock().unwrap().to_lowercase();
        assert!(request.contains("authorization: bearer test-token-123456"));
        assert!(request.contains("\"fromgstin\""));
        assert!(request.contains("\"transdocno\":\"trn/42\""));

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let captured = Arc::new(Mutex::new(Vec::<String>::new()));
        let captured_requests = Arc::clone(&captured);
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buffer = [0_u8; 4096];
                let header_end = loop {
                    let count = stream.read(&mut buffer).unwrap();
                    request.extend_from_slice(&buffer[..count]);
                    if let Some(index) = request.windows(4).position(|window| window == b"\r\n\r\n")
                    {
                        break index + 4;
                    }
                };
                let headers = String::from_utf8_lossy(&request[..header_end]).to_lowercase();
                let length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                while request.len() < header_end + length {
                    let count = stream.read(&mut buffer).unwrap();
                    request.extend_from_slice(&buffer[..count]);
                }
                captured_requests
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&request).to_string());
                let body = r#"{"status":"1"}"#;
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
            }
        });
        database
            .save_eway_portal_config(
                &crate::EwayPortalConfig {
                    endpoint: format!("http://{address}/eway"),
                    token: "test-token-123456".to_owned(),
                },
                None,
            )
            .await
            .unwrap();
        let cancelled = database
            .cancel_eway_bill(
                &completed.invoice.invoice_number,
                2,
                Some("phone test"),
                None,
            )
            .await
            .unwrap();
        assert_eq!(cancelled.status, "submitted");
        let updated = database
            .update_eway_vehicle(&completed.invoice.invoice_number, None)
            .await
            .unwrap();
        assert_eq!(updated.status, "submitted");
        server.join().unwrap();
        {
            let requests = captured.lock().unwrap();
            assert!(requests[0].contains("\"action\":\"CANCEL\""));
            assert!(requests[0].contains("\"reason_code\":2"));
            assert!(requests[1].contains("\"action\":\"UPDATE_PARTB\""));
            assert!(requests[1].contains("\"vehicleNo\":\"KA01AB1234\""));
        }

        let customer = database
            .create_customer(&CustomerDraft {
                name: "Karnataka Buyer".to_owned(),
                phone: String::new(),
                address: Some("Bengaluru".to_owned()),
                gstin: Some("29ABCDE1234F1Z5".to_owned()),
                kind: CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        b2c = bill(&medicine_id, 1).for_customer(customer);
        let b2b = database
            .create_invoice_with_loyalty_and_place(&b2c, 0, None, None)
            .await
            .unwrap();
        assert!(b2b.invoice.igst.paise() > 0);
        assert_eq!(b2b.invoice.cgst, Money::ZERO);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let captured = Arc::new(Mutex::new(String::new()));
        let captured_request = Arc::clone(&captured);
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0_u8; 4096];
            let header_end = loop {
                let count = stream.read(&mut buffer).unwrap();
                assert!(count > 0);
                request.extend_from_slice(&buffer[..count]);
                if let Some(index) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                    break index + 4;
                }
            };
            let headers = String::from_utf8_lossy(&request[..header_end]).to_lowercase();
            let content_length = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            while request.len() < header_end + content_length {
                let count = stream.read(&mut buffer).unwrap();
                assert!(count > 0);
                request.extend_from_slice(&buffer[..count]);
            }
            *captured_request.lock().unwrap() = String::from_utf8_lossy(&request).to_string();
            let body = r#"{"Irn":"IRN-123","AckNo":"ACK-9","AckDt":"15/12/2026","SignedQRCode":"signed-qr-data"}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });
        database
            .save_irp_portal_config(
                &crate::IrpPortalConfig {
                    endpoint: format!("http://{address}/irp"),
                    token: "irp-token-123456".to_owned(),
                },
                None,
            )
            .await
            .unwrap();
        let submission = database
            .submit_einvoice(&b2b.invoice.invoice_number, None)
            .await
            .unwrap();
        assert_eq!(submission.status, "submitted");
        assert_eq!(submission.irn.as_deref(), Some("IRN-123"));
        assert_eq!(submission.ack_no.as_deref(), Some("ACK-9"));
        assert_eq!(submission.signed_qr.as_deref(), Some("signed-qr-data"));
        server.join().unwrap();
        let request = captured.lock().unwrap().to_lowercase();
        assert!(request.contains("authorization: bearer irp-token-123456"));
        assert!(request.contains("\"einvoice\""));

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let captured = Arc::new(Mutex::new(String::new()));
        let captured_request = Arc::clone(&captured);
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0_u8; 4096];
            let header_end = loop {
                let count = stream.read(&mut buffer).unwrap();
                request.extend_from_slice(&buffer[..count]);
                if let Some(index) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                    break index + 4;
                }
            };
            let headers = String::from_utf8_lossy(&request[..header_end]).to_lowercase();
            let length = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            while request.len() < header_end + length {
                let count = stream.read(&mut buffer).unwrap();
                request.extend_from_slice(&buffer[..count]);
            }
            *captured_request.lock().unwrap() = String::from_utf8_lossy(&request).to_string();
            let body = r#"{"status":"1","message":"cancelled"}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        });
        database
            .save_irp_portal_config(
                &crate::IrpPortalConfig {
                    endpoint: format!("http://{address}/irp"),
                    token: "irp-token-123456".to_owned(),
                },
                None,
            )
            .await
            .unwrap();
        database
            .cancel_einvoice(&b2b.invoice.invoice_number, 2, Some("test"), None)
            .await
            .unwrap();
        server.join().unwrap();
        {
            let request = captured.lock().unwrap();
            assert!(request.contains("\"action\":\"CANCEL\""));
            assert!(request.contains("\"irn\":\"IRN-123\""));
        }

        assert!(matches!(
            database
                .create_invoice_with_loyalty_and_place(
                    &bill(&medicine_id, 1),
                    0,
                    Some("29"),
                    None
                )
                .await
                .unwrap()
                .invoice
                .igst,
            value if value.paise() > 0
        ));
        assert!(matches!(
            database
                .create_invoice_with_loyalty_and_place(&bill(&medicine_id, 1), 0, Some("0X"), None)
                .await,
            Err(crate::StorageError::Billing(
                dzybills_domain::BillingError::InvalidPlaceOfSupply
            ))
        ));
    }

    fn spawn_portal(
        responses: Vec<(u16, &'static str)>,
    ) -> (String, std::thread::JoinHandle<usize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut count = 0;
            for (code, body) in responses {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut request = Vec::new();
                let mut buffer = [0_u8; 4096];
                let header_end = loop {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break request.len();
                    }
                    request.extend_from_slice(&buffer[..read]);
                    if let Some(index) = request.windows(4).position(|window| window == b"\r\n\r\n")
                    {
                        break index + 4;
                    }
                };
                let headers = String::from_utf8_lossy(&request[..header_end]).to_lowercase();
                let length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                while request.len() < header_end + length {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                let status = if code == 200 { "OK" } else { "ERROR" };
                write!(
                    stream,
                    "HTTP/1.1 {code} {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .unwrap();
                count += 1;
            }
            count
        });
        (format!("http://{address}/portal"), server)
    }

    async fn large_invoice(database: &Database, place: &str) -> crate::CompletedInvoice {
        let medicine_id = database.medicines().await.unwrap()[0].id.clone();
        database
            .receive_stock(
                &medicine_id,
                &StockReceipt {
                    batch_number: "BIG-VALUE".to_owned(),
                    expiry: BusinessDate::parse("2999-12-30").unwrap(),
                    units: 40,
                    cost_per_unit: Money::from_paise(1_000),
                    mrp_per_unit: Money::from_paise(3_000_000),
                },
                None,
            )
            .await
            .unwrap();
        database
            .create_invoice_with_loyalty_and_place(&bill(&medicine_id, 10), 0, Some(place), None)
            .await
            .unwrap()
    }

    fn eway_transport() -> EwayTransport {
        EwayTransport {
            transporter_id: Some("29ABCDE1234F1Z5".to_owned()),
            vehicle_number: "KA 01 AB 1234".to_owned(),
            distance_km: 350,
            transport_document_number: Some("TRN/42".to_owned()),
            transport_document_date: Some(BusinessDate::parse("2026-12-15").unwrap()),
        }
    }

    #[tokio::test]
    async fn failed_eway_submit_queues_and_retries_to_success() {
        let (_directory, database) = invoiced_database().await;
        let invoice = large_invoice(&database, "29").await;
        let number = invoice.invoice.invoice_number.clone();
        database
            .save_eway_transport(&number, &eway_transport(), None)
            .await
            .unwrap();
        let (failing, failing_server) = spawn_portal(vec![
            (500, r#"{"status":"0","message":"portal down"}"#),
            (500, r#"{"status":"0","message":"portal down"}"#),
        ]);
        database
            .save_eway_portal_config(
                &crate::EwayPortalConfig {
                    endpoint: failing,
                    token: "test-token-123456".to_owned(),
                },
                None,
            )
            .await
            .unwrap();
        let first = database.submit_eway_bill(&number, None).await.unwrap();
        assert_eq!(first.status, "failed");
        let queue = database.portal_retry_queue(None).await.unwrap();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].kind, crate::PortalRetryKind::EwaySubmit);
        assert_eq!(queue[0].invoice_number, number);
        assert_eq!(queue[0].attempts, 1);
        assert_eq!(queue[0].status, "pending");
        assert!(
            queue[0]
                .last_error
                .as_deref()
                .unwrap_or_default()
                .contains("portal down")
        );
        let skipped = database.retry_due_portal_operations(None).await.unwrap();
        assert_eq!(skipped.attempted, 0);
        let failed_retry = database.retry_portal_operations_now(None).await.unwrap();
        assert_eq!(failed_retry.attempted, 1);
        assert_eq!(failed_retry.failed, 1);
        assert_eq!(failing_server.join().unwrap(), 2);
        let queue = database.portal_retry_queue(None).await.unwrap();
        assert_eq!(queue[0].attempts, 1);
        assert_eq!(queue[0].status, "pending");

        let (working, working_server) = spawn_portal(vec![(
            200,
            r#"{"status":"1","ewb_no":"EWB-RETRY","ewayBillDate":"17/12/2026","validUpto":"18/12/2026"}"#,
        )]);
        database
            .save_eway_portal_config(
                &crate::EwayPortalConfig {
                    endpoint: working,
                    token: "test-token-123456".to_owned(),
                },
                None,
            )
            .await
            .unwrap();
        let report = database.retry_portal_operations_now(None).await.unwrap();
        assert_eq!(report.attempted, 1);
        assert_eq!(report.submitted, 1);
        assert_eq!(working_server.join().unwrap(), 1);
        assert!(database.portal_retry_queue(None).await.unwrap().is_empty());
        let stored: (String, Option<String>) = sqlx::query_as(
            "SELECT status, eway_bill_no FROM eway_submissions WHERE invoice_id =
                (SELECT id FROM invoices WHERE invoice_number = ?)",
        )
        .bind(&number)
        .fetch_one(database.pool())
        .await
        .unwrap();
        assert_eq!(
            stored,
            ("submitted".to_owned(), Some("EWB-RETRY".to_owned()))
        );
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "one test walks the full IRP cancel queue and retry path"
    )]
    async fn irp_cancel_failure_queues_and_retries() {
        let (_directory, database) = invoiced_database().await;
        let medicine_id = database.medicines().await.unwrap()[0].id.clone();
        database
            .receive_stock(
                &medicine_id,
                &StockReceipt {
                    batch_number: "BIG-VALUE".to_owned(),
                    expiry: BusinessDate::parse("2999-12-30").unwrap(),
                    units: 40,
                    cost_per_unit: Money::from_paise(1_000),
                    mrp_per_unit: Money::from_paise(3_000_000),
                },
                None,
            )
            .await
            .unwrap();
        let customer = database
            .create_customer(&CustomerDraft {
                name: "Karnataka Buyer".to_owned(),
                phone: String::new(),
                address: Some("Bengaluru".to_owned()),
                gstin: Some("29ABCDE1234F1Z5".to_owned()),
                kind: CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let b2b = database
            .create_invoice_with_loyalty_and_place(
                &bill(&medicine_id, 1).for_customer(customer),
                0,
                None,
                None,
            )
            .await
            .unwrap();
        let number = b2b.invoice.invoice_number.clone();
        let (working, working_server) = spawn_portal(vec![(
            200,
            r#"{"Irn":"IRN-QUEUE","AckNo":"ACK-1","AckDt":"17/12/2026","SignedQRCode":"qr"}"#,
        )]);
        database
            .save_irp_portal_config(
                &crate::IrpPortalConfig {
                    endpoint: working,
                    token: "irp-token-123456".to_owned(),
                },
                None,
            )
            .await
            .unwrap();
        let submission = database.submit_einvoice(&number, None).await.unwrap();
        assert_eq!(submission.status, "submitted");
        assert_eq!(working_server.join().unwrap(), 1);

        let (failing, failing_server) =
            spawn_portal(vec![(500, r#"{"status":"0","message":"IRP busy"}"#)]);
        database
            .save_irp_portal_config(
                &crate::IrpPortalConfig {
                    endpoint: failing,
                    token: "irp-token-123456".to_owned(),
                },
                None,
            )
            .await
            .unwrap();
        assert!(
            database
                .cancel_einvoice(&number, 2, Some("test"), None)
                .await
                .is_err()
        );
        assert_eq!(failing_server.join().unwrap(), 1);
        let queue = database.portal_retry_queue(None).await.unwrap();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].kind, crate::PortalRetryKind::IrpCancel);
        assert!(
            queue[0]
                .last_error
                .as_deref()
                .unwrap_or_default()
                .contains("IRP busy")
        );

        let (cancel_ok, cancel_server) =
            spawn_portal(vec![(200, r#"{"status":"1","message":"cancelled"}"#)]);
        database
            .save_irp_portal_config(
                &crate::IrpPortalConfig {
                    endpoint: cancel_ok,
                    token: "irp-token-123456".to_owned(),
                },
                None,
            )
            .await
            .unwrap();
        let report = database.retry_portal_operations_now(None).await.unwrap();
        assert_eq!(report.submitted, 1);
        assert_eq!(cancel_server.join().unwrap(), 1);
        assert!(database.portal_retry_queue(None).await.unwrap().is_empty());
        let submitted_actions: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM irp_actions WHERE action = 'cancel' AND status = 'submitted'",
        )
        .fetch_one(database.pool())
        .await
        .unwrap();
        let failed_actions: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM irp_actions WHERE action = 'cancel' AND status = 'failed'",
        )
        .fetch_one(database.pool())
        .await
        .unwrap();
        assert_eq!((failed_actions, submitted_actions), (1, 1));
    }

    #[tokio::test]
    async fn portal_retry_abandons_after_eight_failed_attempts() {
        let (_directory, database) = invoiced_database().await;
        let invoice = large_invoice(&database, "29").await;
        let number = invoice.invoice.invoice_number.clone();
        database
            .save_eway_transport(&number, &eway_transport(), None)
            .await
            .unwrap();
        let (failing, failing_server) =
            spawn_portal(vec![(500, r#"{"status":"0","message":"portal down"}"#); 8]);
        database
            .save_eway_portal_config(
                &crate::EwayPortalConfig {
                    endpoint: failing,
                    token: "test-token-123456".to_owned(),
                },
                None,
            )
            .await
            .unwrap();
        let first = database.submit_eway_bill(&number, None).await.unwrap();
        assert_eq!(first.status, "failed");
        for expected in 2..=8 {
            sqlx::query(
                "UPDATE portal_retry_queue SET next_attempt_at = 0 WHERE status = 'pending'",
            )
            .execute(database.pool())
            .await
            .unwrap();
            let report = database.retry_due_portal_operations(None).await.unwrap();
            assert_eq!(report.attempted, 1);
            let queue = database.portal_retry_queue(None).await.unwrap();
            assert_eq!(queue[0].attempts, expected);
            if expected == 8 {
                assert_eq!(queue[0].status, "abandoned");
                assert_eq!(report.abandoned, 1);
            } else {
                assert_eq!(queue[0].status, "pending");
                assert_eq!(report.failed, 1);
            }
        }
        assert_eq!(failing_server.join().unwrap(), 8);
        let skipped = database.retry_due_portal_operations(None).await.unwrap();
        assert_eq!(skipped.attempted, 0);
        let (working, working_server) =
            spawn_portal(vec![(200, r#"{"status":"1","ewb_no":"EWB-FINAL"}"#)]);
        database
            .save_eway_portal_config(
                &crate::EwayPortalConfig {
                    endpoint: working,
                    token: "test-token-123456".to_owned(),
                },
                None,
            )
            .await
            .unwrap();
        let report = database.retry_portal_operations_now(None).await.unwrap();
        assert_eq!(report.submitted, 1);
        assert_eq!(working_server.join().unwrap(), 1);
        assert!(database.portal_retry_queue(None).await.unwrap().is_empty());
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "one end-to-end scenario covers five supply types and every statutory output"
    )]
    async fn export_sez_and_ship_to_invoices_feed_gst_returns() {
        let (_directory, database) = invoiced_database().await;
        let medicine_id = database.medicines().await.unwrap()[0].id.clone();
        let date = database.business_date().await.unwrap();
        let lut = database
            .create_invoice_with_loyalty_and_supply(
                &bill(&medicine_id, 2),
                0,
                &SupplyDetails {
                    supply_type: SupplyType::ExportUnderLut,
                    ..SupplyDetails::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(lut.invoice.taxable, Money::from_paise(40_000));
        assert_eq!(lut.invoice.cgst, Money::ZERO);
        assert_eq!(lut.invoice.igst, Money::ZERO);
        assert_eq!(lut.invoice.total, Money::from_paise(40_000));
        let paid = database
            .create_invoice_with_loyalty_and_supply(
                &bill(&medicine_id, 2),
                0,
                &SupplyDetails {
                    supply_type: SupplyType::ExportWithIgst,
                    ..SupplyDetails::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(paid.invoice.igst, Money::from_paise(4_286));
        assert_eq!(paid.invoice.cgst, Money::ZERO);
        let snapshot: (String, String, Option<String>) = sqlx::query_as(
            "SELECT supply_type, place_of_supply, customer_gstin FROM invoices WHERE id = ?",
        )
        .bind(&lut.invoice.id)
        .fetch_one(database.pool())
        .await
        .unwrap();
        assert_eq!(
            snapshot,
            ("export_under_lut".to_owned(), "96".to_owned(), None)
        );

        let customer = database
            .create_customer(&CustomerDraft {
                name: "TN Buyer".to_owned(),
                phone: "9876543210".to_owned(),
                address: Some("Chennai".to_owned()),
                gstin: Some("33ABCDE1234F1Z5".to_owned()),
                kind: CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let ship = database
            .create_invoice_with_loyalty_and_supply(
                &bill(&medicine_id, 2).for_customer(customer),
                0,
                &SupplyDetails {
                    supply_type: SupplyType::Regular,
                    place_of_supply: None,
                    ship_to_gstin: Some("29ABCDE1234F1Z5".to_owned()),
                    ship_to_name: Some("Bengaluru depot".to_owned()),
                    ship_to_address: Some("MG Road".to_owned()),
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(ship.invoice.igst, Money::from_paise(4_286));
        assert_eq!(ship.invoice.cgst, Money::ZERO);
        let ship_row: (String, String, Option<String>, Option<String>) = sqlx::query_as(
            "SELECT place_of_supply, supply_type, ship_to_state, ship_to_name
             FROM invoices WHERE id = ?",
        )
        .bind(&ship.invoice.id)
        .fetch_one(database.pool())
        .await
        .unwrap();
        assert_eq!(
            ship_row,
            (
                "29".to_owned(),
                "regular".to_owned(),
                Some("29".to_owned()),
                Some("Bengaluru depot".to_owned())
            )
        );
        let without_buyer = database
            .create_invoice_with_loyalty_and_supply(
                &bill(&medicine_id, 1),
                0,
                &SupplyDetails {
                    supply_type: SupplyType::Regular,
                    place_of_supply: None,
                    ship_to_gstin: Some("29ABCDE1234F1Z5".to_owned()),
                    ..SupplyDetails::default()
                },
                None,
            )
            .await;
        assert!(matches!(
            without_buyer,
            Err(crate::StorageError::Billing(
                dzybills_domain::BillingError::ShipToRequiresBuyerGstin
            ))
        ));

        let lut_detail = database
            .invoice_by_number(&lut.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap();
        let lut_line = lut_detail.lines[0].id.clone();
        let export_return = database
            .create_sales_return(
                &lut.invoice.invoice_number,
                &lut_line,
                1,
                Some("export return"),
                None,
            )
            .await
            .unwrap();
        assert_eq!(export_return.taxable, Money::from_paise(20_000));
        assert_eq!(export_return.cgst, Money::ZERO);
        assert_eq!(export_return.sgst, Money::ZERO);
        assert_eq!(export_return.igst, Money::ZERO);
        assert_eq!(export_return.total, Money::from_paise(20_000));

        let gstr1 = database.gstr1_report(date, date).await.unwrap();
        let json: serde_json::Value = serde_json::from_str(&gstr1.json()).unwrap();
        let exp = json["exp"].as_array().unwrap();
        assert!(exp.iter().any(|group| {
            group["exp_typ"] == "WOPAY"
                && group["inv"][0]["inum"].as_str() == Some(lut.invoice.invoice_number.as_str())
        }));
        assert!(exp.iter().any(|group| {
            group["exp_typ"] == "WPAY"
                && group["inv"][0]["inum"].as_str() == Some(paid.invoice.invoice_number.as_str())
        }));
        assert!(
            json["b2b"].as_array().unwrap().iter().any(|group| {
                group["ctin"] == "33ABCDE1234F1Z5" && group["inv"][0]["pos"] == "29"
            })
        );

        let gstr3b = database.gstr3b_report(date, date).await.unwrap();
        assert_eq!(gstr3b.taxable, Money::from_paise(35_714 + 35_714));
        assert_eq!(gstr3b.igst, Money::from_paise(4_286));
        assert_eq!(
            gstr3b.zero_rated_taxable,
            Money::from_paise(40_000 + 35_714 - 20_000)
        );
        assert_eq!(gstr3b.zero_rated_igst, Money::from_paise(4_286));
        assert_eq!(gstr3b.inter_state_taxable, Money::from_paise(35_714));
        assert_eq!(gstr3b.intra_state_taxable, Money::from_paise(35_714));

        let lut_data = database
            .einvoice_data(&lut.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(lut_data.supply_type, SupplyType::ExportUnderLut);
        assert_eq!(lut_data.place_of_supply, "96");
        assert_eq!(lut_data.buyer_gstin, None);
        let generated: serde_json::Value =
            serde_json::from_str(&dzybills_domain::generate_einvoice(&lut_data).unwrap().json)
                .unwrap();
        assert_eq!(generated["TranDtls"]["SupTyp"], "EXPWOP");
        let ship_data = database
            .einvoice_data(&ship.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ship_data.ship_to_gstin.as_deref(), Some("29ABCDE1234F1Z5"));
        assert_eq!(ship_data.ship_to_state.as_deref(), Some("29"));
        let generated: serde_json::Value =
            serde_json::from_str(&dzybills_domain::generate_einvoice(&ship_data).unwrap().json)
                .unwrap();
        assert_eq!(generated["ShipDtls"]["Gstin"], "29ABCDE1234F1Z5");

        let events = database.pending_sync_events(None, 100).await.unwrap();
        let event = events
            .iter()
            .find(|event| event.entity_type == "invoice" && event.entity_id == lut.invoice.id)
            .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&event.payload_json).unwrap();
        assert_eq!(payload["supply_type"], "export_under_lut");
        assert_eq!(payload["place_of_supply"], "96");
        assert!(payload["ship_to_gstin"].is_null());
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one fixture covers outward, credit notes, ITC, rates and month buckets"
    )]
    #[tokio::test]
    async fn gstr9_annual_report_includes_credit_notes_rates_and_months() {
        let (_directory, database) = invoiced_database().await;
        let medicine_id = database.medicines().await.unwrap()[0].id.clone();
        let date = database.business_date().await.unwrap();
        let first_invoice = database
            .recent_invoices(1)
            .await
            .unwrap()
            .remove(0)
            .invoice_number;
        let first_line = database
            .invoice_by_number(&first_invoice)
            .await
            .unwrap()
            .unwrap()
            .lines
            .remove(0)
            .id;
        database
            .create_sales_return(&first_invoice, &first_line, 1, Some("Annual test"), None)
            .await
            .unwrap();

        database
            .create_invoice(&bill(&medicine_id, 1), None)
            .await
            .unwrap();
        let second_invoice = database
            .recent_invoices(1)
            .await
            .unwrap()
            .remove(0)
            .invoice_number;
        sqlx::query("UPDATE invoices SET invoice_date = ? WHERE invoice_number = ?")
            .bind("2026-06-15")
            .bind(&second_invoice)
            .execute(&database.pool)
            .await
            .unwrap();

        let supplier_id = database
            .create_supplier(&SupplierDraft {
                name: "Annual Distributor".to_owned(),
                phone: None,
                gstin: Some("33AAACB1234C1Z5".to_owned()),
            })
            .await
            .unwrap();
        for (invoice, cost, invoice_date) in [
            ("PUR-ANNUAL-1", 10_000, date),
            (
                "PUR-ANNUAL-2",
                5_000,
                BusinessDate::parse("2026-06-10").unwrap(),
            ),
        ] {
            database
                .post_purchase_bill(
                    &PurchaseBillDraft {
                        supplier_id: supplier_id.clone(),
                        invoice_number: invoice.to_owned(),
                        invoice_date,
                        notes: None,
                        lines: vec![PurchaseBillLineDraft {
                            medicine_id: medicine_id.clone(),
                            units: 1,
                            free_units: 0,
                            unit_cost: Money::from_paise(cost),
                            mrp: Money::from_paise(20_000),
                            batch_number: format!("ANNUAL-{invoice}"),
                            expiry: BusinessDate::parse("2999-12-31").unwrap(),
                            gst_rate_percent: 12,
                            inter_state: false,
                        }],
                    },
                    None,
                )
                .await
                .unwrap();
        }

        let report = database.gstr9_report(date, date).await.unwrap();
        let input = crate::Gstr9cInput {
            turnover: report.net_taxable,
            cgst: report.net_cgst,
            sgst: report.net_sgst,
            igst: report.net_igst,
            itc_cgst: report.itc_cgst,
            itc_sgst: report.itc_sgst,
            itc_igst: report.itc_igst,
        };
        database
            .save_gstr9c_inputs(&report.financial_year, input, None)
            .await
            .unwrap();
        let reconciliation = database.gstr9c_report(date, date, None).await.unwrap();
        assert!(reconciliation.audited);
        assert_eq!(reconciliation.difference.turnover.paise(), 0);
        assert_eq!(reconciliation.difference.cgst.paise(), 0);
        assert_eq!(report.financial_year, "26-27");
        assert_eq!(report.period, "032027");
        assert_eq!(report.from, "2026-04-01");
        assert_eq!(report.to, "2027-03-31");
        assert_eq!(report.invoice_count, 2);
        assert_eq!(report.credit_note_count, 1);
        assert_eq!(report.purchase_bill_count, 2);
        assert_eq!(report.itc_taxable, Money::from_paise(15_000));
        assert_eq!(report.itc_cgst, Money::from_paise(900));
        assert_eq!(report.credit_taxable, Money::from_paise(17_857));
        assert_eq!(
            report.net_taxable,
            Money::from_paise(report.outward_taxable.paise() - report.credit_taxable.paise())
        );
        assert_eq!(report.rates.len(), 1);
        assert_eq!(report.rates[0].rate_percent, 12);
        assert_eq!(report.rates[0].credit_taxable, report.credit_taxable);
        assert_eq!(report.rates[0].itc_taxable, Money::from_paise(15_000));
        let june = report
            .months
            .iter()
            .find(|row| row.month == "2026-06")
            .unwrap();
        assert_eq!(june.outward_taxable, Money::from_paise(17_857));
        assert_eq!(june.itc_taxable, Money::from_paise(5_000));
        let december = report
            .months
            .iter()
            .find(|row| row.month == "2026-12")
            .unwrap();
        assert_eq!(december.outward_taxable, Money::from_paise(35_714));
        assert_eq!(december.credit_taxable, Money::from_paise(17_857));
        assert_eq!(december.itc_taxable, Money::from_paise(10_000));
        assert!(report.json().contains("\"fp\": \"032027\""));
        assert!(report.csv().contains("ITC,2027-03-31,"));
        assert!(matches!(
            database
                .gstr9_report(BusinessDate::parse("2025-03-31").unwrap(), date)
                .await,
            Err(crate::StorageError::GstReturn(
                dzybills_domain::GstReturnError::FiscalYearRange
            ))
        ));
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one fixture covers every reconciliation status"
    )]
    #[tokio::test]
    async fn gstr2_reconciliation_classifies_matches_and_gaps() {
        let (_directory, database) = invoiced_database().await;
        let medicine_id = database.medicines().await.unwrap()[0].id.clone();
        let date = database.business_date().await.unwrap();
        let gstin = "33ABCDE1234F1Z5".to_owned();
        let supplier_id = database
            .create_supplier(&SupplierDraft {
                name: "Reconcile Supplier".to_owned(),
                phone: None,
                gstin: Some(gstin.clone()),
            })
            .await
            .unwrap();
        let no_gstin_supplier = database
            .create_supplier(&SupplierDraft {
                name: "No GSTIN Supplier".to_owned(),
                phone: None,
                gstin: None,
            })
            .await
            .unwrap();
        for (invoice, supplier, cost) in [
            ("PUR-MATCH", &supplier_id, 1_000),
            ("PUR-MISMATCH", &supplier_id, 2_000),
            ("PUR-BOOK", &supplier_id, 3_000),
            ("PUR-NOGST", &no_gstin_supplier, 4_000),
        ] {
            database
                .post_purchase_bill(
                    &PurchaseBillDraft {
                        supplier_id: supplier.clone(),
                        invoice_number: invoice.to_owned(),
                        invoice_date: date,
                        notes: None,
                        lines: vec![PurchaseBillLineDraft {
                            medicine_id: medicine_id.clone(),
                            units: 1,
                            free_units: 0,
                            unit_cost: Money::from_paise(cost),
                            mrp: Money::from_paise(20_000),
                            batch_number: format!("B-{invoice}"),
                            expiry: BusinessDate::parse("2999-12-31").unwrap(),
                            gst_rate_percent: 12,
                            inter_state: false,
                        }],
                    },
                    None,
                )
                .await
                .unwrap();
        }
        database
            .post_purchase_bill(
                &PurchaseBillDraft {
                    supplier_id: supplier_id.clone(),
                    invoice_number: "PUR-CROSS".to_owned(),
                    invoice_date: BusinessDate::parse("2000-01-15").unwrap(),
                    notes: None,
                    lines: vec![PurchaseBillLineDraft {
                        medicine_id: medicine_id.clone(),
                        units: 1,
                        free_units: 0,
                        unit_cost: Money::from_paise(500),
                        mrp: Money::from_paise(20_000),
                        batch_number: "B-PUR-CROSS".to_owned(),
                        expiry: BusinessDate::parse("2999-12-31").unwrap(),
                        gst_rate_percent: 12,
                        inter_state: false,
                    }],
                },
                None,
            )
            .await
            .unwrap();
        let invoice = |kind, number: &str, taxable: i64, tax_available: bool| Gstr2Invoice {
            kind,
            supplier_gstin: gstin.clone(),
            supplier_name: "Reconcile Supplier".to_owned(),
            invoice_number: number.to_owned(),
            invoice_date: date.to_iso(),
            invoice_value: Money::from_paise(taxable + taxable * 12 / 100),
            taxable: Money::from_paise(taxable),
            cgst: Money::from_paise(taxable * 6 / 100),
            sgst: Money::from_paise(taxable * 6 / 100),
            igst: Money::ZERO,
            cess: Money::ZERO,
            itc_available: tax_available,
            reverse_charge: false,
            reason: String::new(),
        };
        let statement = Gstr2Statement {
            source: "GSTR-2B".to_owned(),
            gstin: Some(gstin.clone()),
            period: Some(gst_period(date)),
            invoices: vec![
                invoice(Gstr2DocumentKind::Invoice, "PUR-MATCH", 1_000, false),
                invoice(Gstr2DocumentKind::Invoice, "PUR-MISMATCH", 1_500, true),
                invoice(Gstr2DocumentKind::Invoice, "PUR-PORTAL", 500, true),
                invoice(Gstr2DocumentKind::Invoice, "PUR-CROSS", 500, true),
                invoice(Gstr2DocumentKind::CreditNote, "CN/1", 100, true),
            ],
        };
        let report = database
            .gstr2_reconciliation(date, date, &statement)
            .await
            .unwrap();
        assert_eq!(report.source, "GSTR-2B");
        assert_eq!(report.summary.matched, 2);
        assert_eq!(report.summary.mismatched, 1);
        assert_eq!(report.summary.missing_in_books, 1);
        assert_eq!(report.summary.missing_in_portal, 1);
        assert_eq!(report.summary.gstin_missing, 1);
        assert_eq!(report.summary.notes, 1);
        assert_eq!(report.summary.itc_blocked, 4);
        assert_eq!(report.summary.book_taxable, Money::from_paise(10_500));
        assert_eq!(report.summary.portal_taxable, Money::from_paise(3_400));
        assert_eq!(report.rows.len(), 7);
        assert_eq!(
            report
                .rows
                .iter()
                .find(|row| row.invoice_number == "PUR-MATCH")
                .unwrap()
                .status,
            crate::Gstr2MatchStatus::Matched
        );
        assert!(
            report
                .rows
                .iter()
                .find(|row| row.invoice_number == "PUR-CROSS")
                .unwrap()
                .note
                .contains("Booked outside selected period")
        );
        assert_eq!(
            report
                .rows
                .iter()
                .find(|row| row.invoice_number == "PUR-MISMATCH")
                .unwrap()
                .status,
            crate::Gstr2MatchStatus::AmountMismatch
        );
        assert_eq!(
            report
                .rows
                .iter()
                .find(|row| row.invoice_number == "PUR-BOOK")
                .unwrap()
                .status,
            crate::Gstr2MatchStatus::MissingInPortal
        );
        let csv = crate::gstr2_csv(&report);
        assert!(csv.contains("Missing in books"));
        assert!(csv.contains("Portal note"));
        assert!(csv.contains("Credit note"));
        let mut wrong_period = statement.clone();
        wrong_period.period = Some("012026".to_owned());
        assert!(matches!(
            database
                .gstr2_reconciliation(date, date, &wrong_period)
                .await,
            Err(crate::StorageError::Gstr2PeriodMismatch)
        ));
        let mut wrong_gstin = statement.clone();
        wrong_gstin.gstin = Some("29ZZZZZ9999Z1Z9".to_owned());
        assert!(matches!(
            database
                .gstr2_reconciliation(date, date, &wrong_gstin)
                .await,
            Err(crate::StorageError::Gstr2GstinMismatch)
        ));
    }

    #[tokio::test]
    async fn gstr2_archive_is_idempotent_and_reloads_latest_snapshot() {
        let (_directory, database) = invoiced_database().await;
        let date = database.business_date().await.unwrap();
        let period = gst_period(date);
        let gstin = "33ABCDE1234F1Z5".to_owned();
        let invoice = |kind, number: &str, taxable: i64, available: bool| Gstr2Invoice {
            kind,
            supplier_gstin: gstin.clone(),
            supplier_name: "Reconcile Supplier".to_owned(),
            invoice_number: number.to_owned(),
            invoice_date: date.to_iso(),
            invoice_value: Money::from_paise(taxable + taxable * 12 / 100),
            taxable: Money::from_paise(taxable),
            cgst: Money::from_paise(taxable * 6 / 100),
            sgst: Money::from_paise(taxable * 6 / 100),
            igst: Money::ZERO,
            cess: Money::ZERO,
            itc_available: available,
            reverse_charge: false,
            reason: String::new(),
        };
        let first = Gstr2Statement {
            source: "GSTR-2B".to_owned(),
            gstin: Some(gstin.clone()),
            period: Some(period.clone()),
            invoices: vec![
                invoice(Gstr2DocumentKind::Invoice, "INV-1", 1_000, true),
                invoice(Gstr2DocumentKind::CreditNote, "CN-1", 100, true),
            ],
        };
        let hash_a = "a".repeat(64);
        let archived = database
            .archive_gstr2_statement(&period, &first, "gstr2b-dec.json", &hash_a, None)
            .await
            .unwrap();
        assert!(archived.created);
        let repeat = database
            .archive_gstr2_statement(&period, &first, "gstr2b-dec.json", &hash_a, None)
            .await
            .unwrap();
        assert!(!repeat.created);
        assert_eq!(repeat.id, archived.id);

        let reloaded = database
            .gstr2_archived_statement(&period)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reloaded.meta.id, archived.id);
        assert_eq!(reloaded.meta.file_name, "gstr2b-dec.json");
        assert_eq!(reloaded.meta.document_count, 2);
        assert_eq!(reloaded.meta.taxable, Money::from_paise(900));
        assert_eq!(reloaded.statement.invoices.len(), 2);
        assert_eq!(
            reloaded.statement.invoices[1].kind,
            Gstr2DocumentKind::CreditNote
        );
        let report = database
            .gstr2_reconciliation(date, date, &reloaded.statement)
            .await
            .unwrap();
        assert_eq!(report.summary.missing_in_books, 1);
        assert_eq!(report.summary.notes, 1);

        let mut second = first.clone();
        second.invoices = vec![invoice(Gstr2DocumentKind::Invoice, "INV-2", 2_000, true)];
        let newer = database
            .archive_gstr2_statement(
                &period,
                &second,
                "gstr2b-dec-v2.json",
                &"b".repeat(64),
                None,
            )
            .await
            .unwrap();
        assert!(newer.created);
        let latest = database
            .gstr2_archived_statement(&period)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(latest.meta.file_name, "gstr2b-dec-v2.json");
        assert_eq!(latest.statement.invoices.len(), 1);
        assert_eq!(latest.statement.invoices[0].invoice_number, "INV-2");
        assert_eq!(
            database.gstr2_archive_periods().await.unwrap(),
            vec![period.clone()]
        );
        let mut wrong_gstin = second.clone();
        wrong_gstin.gstin = Some("29ZZZZZ9999Z1Z9".to_owned());
        assert!(matches!(
            database
                .archive_gstr2_statement(&period, &wrong_gstin, "x.json", &"d".repeat(64), None)
                .await,
            Err(crate::StorageError::Gstr2GstinMismatch)
        ));
    }

    #[tokio::test]
    async fn itc_reversals_link_archived_documents_and_feed_gstr3b() {
        let (_directory, database) = invoiced_database().await;
        let date = database.business_date().await.unwrap();
        let period = gst_period(date);
        let gstin = "33ABCDE1234F1Z5".to_owned();
        let blocked_invoice = |number: &str, taxable: i64| Gstr2Invoice {
            kind: Gstr2DocumentKind::Invoice,
            supplier_gstin: gstin.clone(),
            supplier_name: "Reconcile Supplier".to_owned(),
            invoice_number: number.to_owned(),
            invoice_date: date.to_iso(),
            invoice_value: Money::from_paise(taxable + taxable * 12 / 100),
            taxable: Money::from_paise(taxable),
            cgst: Money::from_paise(taxable * 6 / 100),
            sgst: Money::from_paise(taxable * 6 / 100),
            igst: Money::ZERO,
            cess: Money::ZERO,
            itc_available: false,
            reverse_charge: false,
            reason: "ITC blocked".to_owned(),
        };
        let statement = Gstr2Statement {
            source: "GSTR-2B".to_owned(),
            gstin: Some(gstin.clone()),
            period: Some(period.clone()),
            invoices: vec![
                blocked_invoice("INV-BLOCK", 1_000),
                blocked_invoice("INV-BLOCK-2", 1_000),
            ],
        };
        database
            .archive_gstr2_statement(&period, &statement, "gstr2b.json", &"c".repeat(64), None)
            .await
            .unwrap();
        let draft = ItcReversalDraft {
            period: period.clone(),
            supplier_gstin: Some(gstin.clone()),
            invoice_number: Some("INV-BLOCK".to_owned()),
            document_label: "INV-BLOCK".to_owned(),
            reason: ItcReversalReason::Ineligible,
            note: Some("blocked credit".to_owned()),
            cgst: Money::from_paise(60),
            sgst: Money::from_paise(60),
            igst: Money::ZERO,
        };
        let id = database.save_itc_reversal(&draft, None).await.unwrap();
        let records = database.itc_reversals(&period).await.unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].id, id);
        assert_eq!(records[0].reason, ItcReversalReason::Ineligible);
        assert!(records[0].source_document_id.is_some());
        let totals = database.itc_reversal_totals(&period).await.unwrap();
        assert_eq!(totals.count, 1);
        assert_eq!(totals.cgst, Money::from_paise(60));
        assert_eq!(totals.sgst, Money::from_paise(60));
        assert_eq!(totals.igst, Money::ZERO);

        // Only the unreversed blocked document remains for rule-based 4(B)(2).
        let report = database.gstr3b_report(date, date).await.unwrap();
        assert_eq!(report.itc_reversed_cgst, Money::from_paise(120));
        assert_eq!(report.itc_reversed_sgst, Money::from_paise(120));
        assert_eq!(report.itc_net_cgst, Money::from_paise(-120));
        assert_eq!(report.itc_net_sgst, Money::from_paise(-120));
        // The single fixture invoice is intra-state (place of supply 33).
        assert_eq!(report.intra_state_taxable, report.taxable);
        assert_eq!(report.intra_state_cgst, report.cgst);
        assert_eq!(report.inter_state_taxable, Money::ZERO);
        assert_eq!(report.inter_state_igst, Money::ZERO);

        assert!(database.delete_itc_reversal(&id, None).await.unwrap());
        assert!(!database.delete_itc_reversal(&id, None).await.unwrap());
        let after = database.gstr3b_report(date, date).await.unwrap();
        assert_eq!(after.itc_reversed_cgst, Money::from_paise(120));
        assert!(database.itc_reversals(&period).await.unwrap().is_empty());
        // Draft validation errors surface through storage as well.
        let mut bad = draft.clone();
        bad.cgst = Money::ZERO;
        bad.sgst = Money::ZERO;
        assert!(matches!(
            database.save_itc_reversal(&bad, None).await,
            Err(crate::StorageError::ItcReversal(_))
        ));
    }

    #[tokio::test]
    async fn an_empty_range_reports_zero() {
        let (_directory, database) = invoiced_database().await;
        let report = database
            .gst_report(
                BusinessDate::parse("2000-01-01").unwrap(),
                BusinessDate::parse("2000-01-31").unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(report.invoice_count, 0);
        assert_eq!(report.taxable, Money::ZERO);
        assert_eq!(report.total, Money::ZERO);
        assert!(report.rates.is_empty());
        assert!(report.hsn.is_empty());
    }

    #[tokio::test]
    async fn the_csv_export_contains_summary_and_hsn_rows() {
        let (_directory, database) = invoiced_database().await;
        let date = database.business_date().await.unwrap();
        let report = database.gst_report(date, date).await.unwrap();

        let csv = super::gst_report_csv(&report);

        assert!(csv.starts_with("Section,Key,Units,Taxable,CGST,SGST,IGST,Total"));
        assert!(csv.contains("Summary,"));
        assert!(csv.contains("Rate,12%"));
        assert!(csv.contains("HSN,30049099 (12%),2,"));
        assert!(csv.contains("400.00"));
    }
}
