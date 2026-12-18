//! Business types and invariants for `DzyBills`.

mod access;
mod billing;
mod branch;
mod csv_import;
mod customers;
mod daybook;
mod doctors;
mod gst_returns;
mod gstr2;
mod held_bills;
mod inventory;
mod itc;
mod labels;
mod ledger;
mod loyalty;
mod offers;
mod printing;
mod promise_orders;
mod purchase_bills;
mod purchase_import;
mod purchasing;
mod remote;
mod reports;
mod share;
mod supply;
mod sync;
mod transfers;
mod ui_metrics;

pub use access::{AccessError, Permission, Role, UserDraft, permits_any, validate_password_change};
pub use billing::{
    BillingError, InvoiceDraft, InvoiceTotals, LineTotals, PaymentMode, SaleLineDraft, TenderDraft,
    fiscal_year_label, fiscal_year_start, format_credit_note_number, format_invoice_number,
    format_invoice_number_with_code, invoice_totals, tax_inclusive_line,
    tax_inclusive_line_with_discount, tax_inclusive_line_with_place, tax_inclusive_line_with_split,
};
pub use branch::{BranchDraft, BranchError, TerminalDraft};
pub use csv_import::{CsvError, MEDICINE_CSV_HEADER, parse_medicine_csv};
pub use customers::{
    CustomerAgeing, CustomerDraft, CustomerError, CustomerKind, CustomerLedgerEntry,
    CustomerLedgerKind, CustomerRecord, CustomerStatement, unique_phones,
};
pub use daybook::{
    CashReconciliation, DayBookEntry, DayBookError, DayBookKind, ExpenseCategory, ExpenseDraft,
    ExpenseMode, ExpenseRecord,
};
pub use doctors::{
    DoctorDraft, DoctorError, DoctorPayoutDraft, DoctorPayoutMode, DoctorRecord, DoctorSummary,
    commission_amount,
};
pub use gst_returns::{
    EInvoiceData, EInvoiceLine, EwayTransport, GeneratedEInvoice, GeneratedEwayBill,
    GstReturnError, Gstr1CreditNote, Gstr1Hsn, Gstr1Invoice, Gstr1Line, Gstr1Report, Gstr3bReport,
    Gstr9MonthRow, Gstr9RateRow, Gstr9Report, Gstr9cAmounts, Gstr9cReport, generate_einvoice,
    generate_eway_bill, gst_period, state_code_from_gstin,
};
pub use gstr2::{
    Gstr2DocumentKind, Gstr2Error, Gstr2Invoice, Gstr2Statement, gstr2_fingerprint, parse_gstr2,
};
pub use held_bills::{HeldBillDraft, HeldBillError, HeldBillLineDraft, HeldBillTender};
pub use inventory::{
    Allocation, BusinessDate, DrugSchedule, InventoryError, MedicineDraft, Money,
    PackConfiguration, StockAuditDraft, StockAuditLineDraft, StockLot, StockMovementKind,
    StockReceipt, allocate_fefo, validate_medicine_location,
};
pub use itc::{
    ItcReversalDraft, ItcReversalError, ItcReversalReason, valid_period as valid_gst_period,
};
pub use labels::{Label, LabelError, render_label_svg, render_label_tspl, render_label_zpl};
pub use ledger::{DailyLedgerSummary, SignatureMethod};
pub use loyalty::{
    LoyaltyError, PAISE_PER_LOYALTY_POINT, points_earned, redemption_value, validate_redemption,
};
pub use offers::{OfferApplication, OfferDraft, OfferError, OfferKind, OfferRecord};
pub use printing::{
    LabelFormat, PrescriptionSheet, PrintMedia, PrintOutput, PrintSettings, PrintSettingsError,
    Receipt, ReceiptLine, ReceiptTender, RegisterEntry, encode_receipt_escpos_text,
    render_invoice_html, render_prescription_sheet, render_receipt, render_receipt_escpos,
    render_receipt_with_options,
};
pub use promise_orders::{PromiseOrderDraft, PromiseOrderError};
pub use purchase_bills::{PurchaseBillDraft, PurchaseBillError, PurchaseBillLineDraft};
pub use purchase_import::{
    ImportedPurchaseLine, PurchaseImport, PurchaseImportError, PurchaseImportRowError, QtyBasis,
    parse_purchase_records, parse_purchase_text,
};
pub use purchasing::{
    PurchaseOrderDraft, PurchaseOrderLineDraft, PurchaseOrderStatus, PurchasingError,
    SupplierDraft, SupplierPaymentDraft, SupplierPaymentMode, format_purchase_order_number,
};
pub use remote::{
    DeviceCredentials, PullResponse, PulledEvent, PushOutcome, PushRequest, PushResponse,
    PushResult, SyncScope, TokenResponse,
};
pub use reports::{
    BranchSalesSummary, BranchTradingSummary, CrossBranchReport, DashboardMedicine,
    DashboardSummary, ExpenseCategoryTotal, GstHsnSummary, GstRateSummary, PaymentSplit,
    ReportError, ReportFilter, StockSummary, TradingReport,
};
pub use share::{payment_reminder_text, whatsapp_share_url};
pub use supply::{GstSplit, ResolvedSupply, SupplyDetails, SupplyType};
pub use sync::{SyncConflict, SyncConflictResolution, SyncError, SyncEvent, SyncStatus};
pub use transfers::{
    StockTransferDraft, StockTransferLineDraft, StockTransferStatus, TransferError,
};
pub use ui_metrics::{CashBalance, UiLanguage, cash_balance, native_memory_label};

use thiserror::Error;

/// The data collected by the first-run pharmacy onboarding flow.
pub struct OnboardingDraft {
    /// The legal or trading name shown on the pharmacy's invoices.
    pub pharmacy_name: String,
    /// The proprietor or owner name.
    pub proprietor_name: String,
    /// The pharmacy street address.
    pub address: String,
    /// The state where the pharmacy operates.
    pub state: String,
    /// The optional GST registration number.
    pub gstin: Option<String>,
    /// The optional retail drug licence number.
    pub drug_license_number: Option<String>,
    /// The registered pharmacist's name.
    pub pharmacist_name: String,
    /// The registered pharmacist's registration number.
    pub pharmacist_registration_number: String,
    /// The first invoice-series prefix.
    pub invoice_prefix: String,
    /// The primary login username.
    pub username: String,
    /// The primary login password before hashing.
    pub password: String,
}

/// An onboarding validation failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum OnboardingValidationError {
    /// A required text field was empty.
    #[error("{field} is required")]
    RequiredField { field: &'static str },
    /// A password did not meet the local account minimum.
    #[error("password must contain at least 8 characters")]
    PasswordTooShort,
    /// The invoice prefix is too long to leave room for a year and sequence.
    #[error("invoice prefix must contain 1-6 letters, numbers, hyphens, or slashes")]
    InvalidInvoicePrefix,
}

impl OnboardingDraft {
    /// Validates the fields required to create the first pharmacy identity.
    ///
    /// # Errors
    ///
    /// Returns the first missing or invalid field found in the draft.
    pub fn validate(&self) -> Result<(), OnboardingValidationError> {
        let required_fields = [
            (self.pharmacy_name.as_str(), "pharmacy name"),
            (self.proprietor_name.as_str(), "proprietor name"),
            (self.address.as_str(), "address"),
            (self.state.as_str(), "state"),
            (self.pharmacist_name.as_str(), "pharmacist name"),
            (
                self.pharmacist_registration_number.as_str(),
                "pharmacist registration number",
            ),
            (self.username.as_str(), "username"),
        ];

        for (value, field) in required_fields {
            if value.trim().is_empty() {
                return Err(OnboardingValidationError::RequiredField { field });
            }
        }

        if self.password.chars().count() < 8 {
            return Err(OnboardingValidationError::PasswordTooShort);
        }

        let invoice_prefix = self.invoice_prefix.trim();
        let prefix_length = invoice_prefix.chars().count();
        if !(1..=6).contains(&prefix_length)
            || !invoice_prefix.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '/')
            })
        {
            return Err(OnboardingValidationError::InvalidInvoicePrefix);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{OnboardingDraft, OnboardingValidationError};

    fn valid_draft() -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: "Dzy Pharmacy".to_owned(),
            proprietor_name: "Kumar".to_owned(),
            address: "Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: None,
            drug_license_number: Some("TN-12345".to_owned()),
            pharmacist_name: "Dr. Priya".to_owned(),
            pharmacist_registration_number: "TN-PH-001".to_owned(),
            invoice_prefix: "B1P1".to_owned(),
            username: "owner".to_owned(),
            password: "correct-horse".to_owned(),
        }
    }

    #[test]
    fn accepts_a_complete_onboarding_draft() {
        assert_eq!(valid_draft().validate(), Ok(()));
    }

    #[test]
    fn rejects_a_missing_pharmacy_name() {
        let mut draft = valid_draft();
        draft.pharmacy_name.clear();

        assert_eq!(
            draft.validate(),
            Err(OnboardingValidationError::RequiredField {
                field: "pharmacy name"
            })
        );
    }

    #[test]
    fn rejects_short_passwords() {
        let mut draft = valid_draft();
        draft.password = "short".to_owned();

        assert_eq!(
            draft.validate(),
            Err(OnboardingValidationError::PasswordTooShort)
        );
    }

    #[test]
    fn rejects_invoice_prefixes_that_are_only_whitespace() {
        let mut draft = valid_draft();
        draft.invoice_prefix = "   ".to_owned();

        assert_eq!(
            draft.validate(),
            Err(OnboardingValidationError::InvalidInvoicePrefix)
        );
    }
}
