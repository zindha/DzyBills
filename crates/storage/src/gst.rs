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
    /// The tax-inclusive value under this HSN.
    pub total: Money,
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
    /// The payable amount across the bills.
    pub total: Money,
    /// The slab totals.
    pub rates: Vec<GstRateRow>,
    /// The HSN totals.
    pub hsn: Vec<GstHsnRow>,
}

/// Renders a GST report as CSV text with summary, slab, and HSN sections.
#[must_use]
pub fn gst_report_csv(report: &GstReport) -> String {
    let mut csv = String::new();
    let _ = writeln!(csv, "Section,Key,Units,Taxable,CGST,SGST,Total");
    let _ = writeln!(
        csv,
        "Summary,{} to {},{},{},{},{},{}",
        report.from,
        report.to,
        report.invoice_count,
        report.taxable,
        report.cgst,
        report.sgst,
        report.total
    );
    for row in &report.rates {
        let _ = writeln!(
            csv,
            "Rate,{}%,,{},{},{},{}",
            row.rate_percent, row.taxable, row.cgst, row.sgst, row.total
        );
    }
    for row in &report.hsn {
        let _ = writeln!(
            csv,
            "HSN,{} ({}%),{},{},{},{},{}",
            row.hsn_code, row.rate_percent, row.units, row.taxable, row.cgst, row.sgst, row.total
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
                    COALESCE(SUM(total_paise), 0) AS total
             FROM invoices
             WHERE branch_id = ? AND status = 'completed'
               AND date(created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?",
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
                    COALESCE(SUM(l.line_total_paise), 0) AS total
             FROM invoice_lines l
             JOIN invoices i ON i.id = l.invoice_id
             WHERE i.branch_id = ? AND i.status = 'completed'
               AND date(i.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?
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
                    COALESCE(SUM(l.line_total_paise), 0) AS total
             FROM invoice_lines l
             JOIN invoices i ON i.id = l.invoice_id
             WHERE i.branch_id = ? AND i.status = 'completed'
               AND date(i.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?
             GROUP BY l.hsn_code, l.gst_rate
             ORDER BY l.hsn_code, l.gst_rate",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_all(&self.pool)
        .await?;

        let rates = rate_rows
            .iter()
            .map(|row| {
                Ok(GstRateRow {
                    rate_percent: row.try_get("gst_rate")?,
                    taxable: Money::from_paise(row.try_get("taxable")?),
                    cgst: Money::from_paise(row.try_get("cgst")?),
                    sgst: Money::from_paise(row.try_get("sgst")?),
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
                    total: Money::from_paise(row.try_get("total")?),
                })
            })
            .collect::<Result<Vec<_>, StorageError>>()?;

        Ok(GstReport {
            from: from_text,
            to: to_text,
            invoice_count: totals.try_get("invoice_count")?,
            taxable: Money::from_paise(totals.try_get("taxable")?),
            cgst: Money::from_paise(totals.try_get("cgst")?),
            sgst: Money::from_paise(totals.try_get("sgst")?),
            total: Money::from_paise(totals.try_get("total")?),
            rates,
            hsn,
        })
    }
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{
        BusinessDate, DrugSchedule, InvoiceDraft, MedicineDraft, Money, PackConfiguration,
        PaymentMode, SaleLineDraft, StockReceipt,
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

        assert!(csv.starts_with("Section,Key,Units,Taxable,CGST,SGST,Total"));
        assert!(csv.contains("Summary,"));
        assert!(csv.contains("Rate,12%"));
        assert!(csv.contains("HSN,30049099 (12%),2,"));
        assert!(csv.contains("400.00"));
    }
}
