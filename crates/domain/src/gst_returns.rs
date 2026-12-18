//! Statutory GST return exports and offline e-invoice/IRN generation.

use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::supply::SupplyType;
use crate::{BusinessDate, Money};

/// A GST return export failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum GstReturnError {
    /// The seller GSTIN is missing.
    #[error("register the branch GSTIN before exporting GST returns")]
    MissingGstin,
    /// The invoice is not attributable to a registered buyer.
    #[error("the customer needs a GSTIN for an e-invoice")]
    MissingBuyerGstin,
    /// A required invoice field is missing.
    #[error("{field} is required for the e-invoice")]
    MissingField {
        /// The field shown to the user.
        field: &'static str,
    },
    /// A GSTR-1/3B export mixed more than one return period.
    #[error("select dates inside one GST return month")]
    PeriodRange,
    /// An out-of-state B2B invoice was charged intra-state CGST/SGST.
    #[error("out-of-state B2B invoice cannot be exported as an intra-state supply")]
    OutOfStateSupply,
    /// A GSTR-9 range crossed financial years.
    #[error("select dates inside one financial year for GSTR-9")]
    FiscalYearRange,
    /// The invoice is below the e-way bill value threshold.
    #[error("e-way bill requires an invoice value of at least ₹50,000")]
    EwayBelowThreshold,
    /// The vehicle number is not a usable registration number.
    #[error("vehicle number must be 6-15 letters or digits")]
    InvalidVehicleNumber,
    /// The transporter ID is malformed.
    #[error("transporter ID must be 15 letters or digits")]
    InvalidTransporterId,
    /// The transport distance is unusable.
    #[error("transport distance must be between 1 and 100000 km")]
    InvalidTransportDistance,
    /// The transport document number/date pair is unusable.
    #[error(
        "transport document number and date must be provided together and use valid characters"
    )]
    InvalidTransportDocument,
}

/// One GST-rate line on a GSTR-1 invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr1Line {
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
}

/// One outward invoice in GSTR-1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr1Invoice {
    /// The invoice number.
    pub invoice_number: String,
    /// The invoice date in `DD-MM-YYYY` form.
    pub invoice_date: String,
    /// The registered buyer GSTIN, when the sale is B2B.
    pub buyer_gstin: Option<String>,
    /// The buyer name.
    pub buyer_name: Option<String>,
    /// The place-of-supply state code.
    pub place_of_supply: String,
    /// The invoice value including tax and round-off.
    pub invoice_value: Money,
    /// The rate-wise taxable and tax values.
    pub lines: Vec<Gstr1Line>,
    /// The supply classification (regular, export, SEZ).
    pub supply_type: SupplyType,
    /// The ship-to GSTIN for bill-to/ship-to B2B supplies, when present.
    pub ship_to_gstin: Option<String>,
    /// The ship-to recipient name.
    pub ship_to_name: Option<String>,
    /// The ship-to address.
    pub ship_to_address: Option<String>,
}

/// One credit note in GSTR-1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr1CreditNote {
    /// The credit-note number.
    pub credit_note_number: String,
    /// The credit-note date in `DD-MM-YYYY` form.
    pub credit_note_date: String,
    /// The original invoice number.
    pub invoice_number: String,
    /// The registered buyer GSTIN, when the original sale is B2B.
    pub buyer_gstin: Option<String>,
    /// The buyer name.
    pub buyer_name: Option<String>,
    /// The place-of-supply state code.
    pub place_of_supply: String,
    /// The credit-note value.
    pub credit_note_value: Money,
    /// The rate-wise taxable and tax values.
    pub lines: Vec<Gstr1Line>,
}

/// One HSN row in GSTR-1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr1Hsn {
    /// The HSN classification.
    pub hsn_code: String,
    /// The GST slab in percent.
    pub rate_percent: i64,
    /// Dispensing units sold.
    pub units: i64,
    /// The taxable value.
    pub taxable: Money,
    /// The central GST.
    pub cgst: Money,
    /// The state GST.
    pub sgst: Money,
    /// The integrated GST.
    pub igst: Money,
    /// Whether this HSN row belongs to B2B invoices.
    pub b2b: bool,
}

/// A GSTR-1 working report for one branch and period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr1Report {
    /// The seller GSTIN.
    pub gstin: String,
    /// The first date in the export, in `YYYY-MM-DD` form.
    pub from: String,
    /// The last date in the export, in `YYYY-MM-DD` form.
    pub to: String,
    /// The return period in `MMYYYY` form.
    pub period: String,
    /// The outward invoices.
    pub invoices: Vec<Gstr1Invoice>,
    /// The credit notes issued in the period.
    pub credit_notes: Vec<Gstr1CreditNote>,
    /// The HSN totals.
    pub hsn: Vec<Gstr1Hsn>,
}

/// A GSTR-3B outward-supply working summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr3bReport {
    /// The seller GSTIN.
    pub gstin: String,
    /// The return period in `MMYYYY` form.
    pub period: String,
    /// The number of completed bills covered.
    pub invoice_count: i64,
    /// The number of credit notes deducted.
    pub credit_note_count: i64,
    /// The taxable outward value.
    pub taxable: Money,
    /// The central GST payable.
    pub cgst: Money,
    /// The state GST payable.
    pub sgst: Money,
    /// The integrated GST payable.
    pub igst: Money,
    /// The invoice value including tax and round-off.
    pub total: Money,
    /// Input-tax-credit taxable value from purchase invoices.
    pub itc_taxable: Money,
    /// Input CGST.
    pub itc_cgst: Money,
    /// Input SGST.
    pub itc_sgst: Money,
    /// Input IGST.
    pub itc_igst: Money,
    /// Inter-state (IGST) outward taxable value net of credit notes (3.2).
    pub inter_state_taxable: Money,
    /// Inter-state outward CGST (always nil for inter-state supplies).
    pub inter_state_cgst: Money,
    /// Inter-state outward SGST (always nil for inter-state supplies).
    pub inter_state_sgst: Money,
    /// Inter-state outward IGST.
    pub inter_state_igst: Money,
    /// Intra-state (CGST/SGST) outward taxable value net of credit notes (3.2).
    pub intra_state_taxable: Money,
    /// Intra-state outward CGST.
    pub intra_state_cgst: Money,
    /// Intra-state outward SGST.
    pub intra_state_sgst: Money,
    /// Intra-state outward IGST (nil for intra-state supplies).
    pub intra_state_igst: Money,
    /// Input CGST reversed (4(B), manual register plus 2B rule-based).
    pub itc_reversed_cgst: Money,
    /// Input SGST reversed.
    pub itc_reversed_sgst: Money,
    /// Input IGST reversed.
    pub itc_reversed_igst: Money,
    /// Net eligible input CGST (4(D) = 4(A) minus 4(B)).
    pub itc_net_cgst: Money,
    /// Net eligible input SGST.
    pub itc_net_sgst: Money,
    /// Net eligible input IGST.
    pub itc_net_igst: Money,
    /// Zero-rated outward taxable value net of credit notes (3.1(b)).
    pub zero_rated_taxable: Money,
    /// IGST paid on zero-rated outward supplies (3.1(b)).
    pub zero_rated_igst: Money,
}

/// Annual outward, credit-note and ITC totals for one GST rate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr9RateRow {
    /// The GST slab in percent.
    pub rate_percent: i64,
    /// Gross outward taxable value.
    pub outward_taxable: Money,
    /// Gross outward CGST.
    pub outward_cgst: Money,
    /// Gross outward SGST.
    pub outward_sgst: Money,
    /// Gross outward IGST.
    pub outward_igst: Money,
    /// Customer credit-note taxable value.
    pub credit_taxable: Money,
    /// Customer credit-note CGST.
    pub credit_cgst: Money,
    /// Customer credit-note SGST.
    pub credit_sgst: Money,
    /// Customer credit-note IGST.
    pub credit_igst: Money,
    /// Purchase ITC taxable value.
    pub itc_taxable: Money,
    /// Purchase input CGST.
    pub itc_cgst: Money,
    /// Purchase input SGST.
    pub itc_sgst: Money,
    /// Purchase input IGST.
    pub itc_igst: Money,
}

/// One month of annual outward and ITC totals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr9MonthRow {
    /// The month in `YYYY-MM` form.
    pub month: String,
    /// Gross outward taxable value.
    pub outward_taxable: Money,
    /// Gross outward CGST.
    pub outward_cgst: Money,
    /// Gross outward SGST.
    pub outward_sgst: Money,
    /// Gross outward IGST.
    pub outward_igst: Money,
    /// Customer credit-note taxable value.
    pub credit_taxable: Money,
    /// Customer credit-note CGST.
    pub credit_cgst: Money,
    /// Customer credit-note SGST.
    pub credit_sgst: Money,
    /// Customer credit-note IGST.
    pub credit_igst: Money,
    /// Purchase ITC taxable value.
    pub itc_taxable: Money,
    /// Purchase input CGST.
    pub itc_cgst: Money,
    /// Purchase input SGST.
    pub itc_sgst: Money,
    /// Purchase input IGST.
    pub itc_igst: Money,
}

/// A working annual GSTR-9 summary for one branch and financial year.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr9Report {
    /// The seller GSTIN.
    pub gstin: String,
    /// The financial year label, for example `26-27`.
    pub financial_year: String,
    /// The annual return period in `MMYYYY` form (March of the FY end).
    pub period: String,
    /// The first date covered, in `YYYY-MM-DD` form.
    pub from: String,
    /// The last date covered, in `YYYY-MM-DD` form.
    pub to: String,
    /// Completed invoices in the year.
    pub invoice_count: i64,
    /// Customer credit notes in the year.
    pub credit_note_count: i64,
    /// Posted purchase bills in the year.
    pub purchase_bill_count: i64,
    /// Gross outward taxable value.
    pub outward_taxable: Money,
    /// Gross outward CGST.
    pub outward_cgst: Money,
    /// Gross outward SGST.
    pub outward_sgst: Money,
    /// Gross outward IGST.
    pub outward_igst: Money,
    /// Gross outward invoice value.
    pub outward_total: Money,
    /// Customer credit-note taxable value.
    pub credit_taxable: Money,
    /// Customer credit-note CGST.
    pub credit_cgst: Money,
    /// Customer credit-note SGST.
    pub credit_sgst: Money,
    /// Customer credit-note IGST.
    pub credit_igst: Money,
    /// Customer credit-note invoice value.
    pub credit_total: Money,
    /// Net outward taxable value.
    pub net_taxable: Money,
    /// Net outward CGST.
    pub net_cgst: Money,
    /// Net outward SGST.
    pub net_sgst: Money,
    /// Net outward IGST.
    pub net_igst: Money,
    /// Net outward invoice value.
    pub net_total: Money,
    /// Purchase ITC taxable value.
    pub itc_taxable: Money,
    /// Purchase input CGST.
    pub itc_cgst: Money,
    /// Purchase input SGST.
    pub itc_sgst: Money,
    /// Purchase input IGST.
    pub itc_igst: Money,
    /// Rate-wise annual totals.
    pub rates: Vec<Gstr9RateRow>,
    /// Month-wise annual totals.
    pub months: Vec<Gstr9MonthRow>,
}

/// One side of the GSTR-9C reconciliation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gstr9cAmounts {
    /// Turnover before tax.
    pub turnover: Money,
    /// Central GST.
    pub cgst: Money,
    /// State GST.
    pub sgst: Money,
    /// Integrated GST.
    pub igst: Money,
    /// Input CGST.
    pub itc_cgst: Money,
    /// Input SGST.
    pub itc_sgst: Money,
    /// Input IGST.
    pub itc_igst: Money,
}

impl Gstr9cAmounts {
    /// Returns `self - other` per line.
    #[must_use]
    pub const fn difference(self, other: Self) -> Self {
        Self {
            turnover: Money::from_paise(self.turnover.paise() - other.turnover.paise()),
            cgst: Money::from_paise(self.cgst.paise() - other.cgst.paise()),
            sgst: Money::from_paise(self.sgst.paise() - other.sgst.paise()),
            igst: Money::from_paise(self.igst.paise() - other.igst.paise()),
            itc_cgst: Money::from_paise(self.itc_cgst.paise() - other.itc_cgst.paise()),
            itc_sgst: Money::from_paise(self.itc_sgst.paise() - other.itc_sgst.paise()),
            itc_igst: Money::from_paise(self.itc_igst.paise() - other.itc_igst.paise()),
        }
    }
}

/// A working GSTR-9C reconciliation between audited books and GSTR-9.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr9cReport {
    /// The seller GSTIN.
    pub gstin: String,
    /// The financial year label, for example `26-27`.
    pub financial_year: String,
    /// The first date covered, in `YYYY-MM-DD` form.
    pub from: String,
    /// The last date covered, in `YYYY-MM-DD` form.
    pub to: String,
    /// Whether audited figures were supplied.
    pub audited: bool,
    /// GST-return figures from the local annual summary.
    pub gstr9: Gstr9cAmounts,
    /// Audited book figures.
    pub books: Gstr9cAmounts,
    /// `books - gstr9` per line.
    pub difference: Gstr9cAmounts,
}

impl Gstr9cReport {
    /// Renders the working reconciliation as JSON.
    #[must_use]
    pub fn json(&self) -> String {
        let amounts = |value: &Gstr9cAmounts| {
            serde_json::json!({
                "turnover": rupees(value.turnover),
                "camt": rupees(value.cgst),
                "samt": rupees(value.sgst),
                "iamt": rupees(value.igst),
                "itc_camt": rupees(value.itc_cgst),
                "itc_samt": rupees(value.itc_sgst),
                "itc_iamt": rupees(value.itc_igst),
            })
        };
        serde_json::to_string_pretty(&serde_json::json!({
            "gstin": self.gstin,
            "fy": self.financial_year,
            "from": self.from,
            "to": self.to,
            "gstr9c": {
                "audited_inputs_supplied": self.audited,
                "part_ii_turnover": {
                    "as_per_books": rupees(self.books.turnover),
                    "as_per_gstr9": rupees(self.gstr9.turnover),
                    "difference": rupees(self.difference.turnover),
                },
                "part_iii_tax": {
                    "books": amounts(&self.books),
                    "gstr9": amounts(&self.gstr9),
                    "difference": amounts(&self.difference),
                },
            },
            "dzybills": { "working_reconciliation": true, "not_portal_ready": true },
        }))
        .unwrap_or_else(|_| "{}".to_owned())
    }

    /// Renders the working reconciliation as CSV.
    #[must_use]
    pub fn csv(&self) -> String {
        use core::fmt::Write as _;
        let mut csv = String::new();
        let _ = writeln!(csv, "Section,Line,Books,GSTR9,Difference");
        let _ = writeln!(
            csv,
            "Part II,Turnover,{},{},{}",
            self.books.turnover, self.gstr9.turnover, self.difference.turnover
        );
        for (line, books, gstr9, difference) in [
            (
                "CGST",
                self.books.cgst,
                self.gstr9.cgst,
                self.difference.cgst,
            ),
            (
                "SGST",
                self.books.sgst,
                self.gstr9.sgst,
                self.difference.sgst,
            ),
            (
                "IGST",
                self.books.igst,
                self.gstr9.igst,
                self.difference.igst,
            ),
            (
                "ITC CGST",
                self.books.itc_cgst,
                self.gstr9.itc_cgst,
                self.difference.itc_cgst,
            ),
            (
                "ITC SGST",
                self.books.itc_sgst,
                self.gstr9.itc_sgst,
                self.difference.itc_sgst,
            ),
            (
                "ITC IGST",
                self.books.itc_igst,
                self.gstr9.itc_igst,
                self.difference.itc_igst,
            ),
        ] {
            let _ = writeln!(csv, "Part III,{line},{books},{gstr9},{difference}");
        }
        csv
    }
}

/// One item on an e-invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EInvoiceLine {
    /// The product description.
    pub description: String,
    /// The HSN classification.
    pub hsn_code: String,
    /// Dispensing units.
    pub quantity: i64,
    /// The unit price before tax.
    pub unit_price: Money,
    /// The taxable value.
    pub taxable: Money,
    /// The GST slab in percent.
    pub gst_rate_percent: i64,
    /// The central GST.
    pub cgst: Money,
    /// The state GST.
    pub sgst: Money,
    /// The integrated GST.
    pub igst: Money,
    /// The line value including tax.
    pub line_total: Money,
}

/// The seller, buyer and invoice fields needed for an e-invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EInvoiceData {
    /// Seller GSTIN.
    pub seller_gstin: String,
    /// Seller legal name.
    pub seller_name: String,
    /// Seller address line.
    pub seller_address: String,
    /// Seller state code.
    pub seller_state: String,
    /// Buyer GSTIN.
    pub buyer_gstin: Option<String>,
    /// Buyer legal name.
    pub buyer_name: String,
    /// Buyer address line.
    pub buyer_address: String,
    /// Buyer state code.
    pub buyer_state: String,
    /// The invoice number.
    pub invoice_number: String,
    /// The invoice date in `DD/MM/YYYY` form.
    pub invoice_date: String,
    /// The fiscal-year label used in the IRN hash.
    pub fiscal_year: String,
    /// The place-of-supply state code.
    pub place_of_supply: String,
    /// The supply classification (regular, export, SEZ).
    pub supply_type: SupplyType,
    /// The ship-to GSTIN, when the buyer ships elsewhere.
    pub ship_to_gstin: Option<String>,
    /// The ship-to recipient name, when present.
    pub ship_to_name: Option<String>,
    /// The ship-to address, when present.
    pub ship_to_address: Option<String>,
    /// The ship-to state code, when present.
    pub ship_to_state: Option<String>,
    /// The taxable value.
    pub taxable: Money,
    /// The central GST.
    pub cgst: Money,
    /// The state GST.
    pub sgst: Money,
    /// The integrated GST.
    pub igst: Money,
    /// The whole-rupee adjustment.
    pub round_off: Money,
    /// The invoice value.
    pub total: Money,
    /// The goods.
    pub lines: Vec<EInvoiceLine>,
}

/// Part B transport details attached to an e-way bill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EwayTransport {
    /// The transporter GSTIN/ID, when known.
    pub transporter_id: Option<String>,
    /// The vehicle registration number.
    pub vehicle_number: String,
    /// Road distance in kilometres.
    pub distance_km: i64,
    /// Optional transport document number.
    pub transport_document_number: Option<String>,
    /// Optional transport document date.
    pub transport_document_date: Option<BusinessDate>,
}

impl EwayTransport {
    /// Validates and normalizes Part B transport fields.
    ///
    /// # Errors
    ///
    /// Returns [`GstReturnError::InvalidTransporterId`],
    /// [`GstReturnError::InvalidVehicleNumber`], or
    /// [`GstReturnError::InvalidTransportDistance`].
    pub fn validate(&self) -> Result<(), GstReturnError> {
        if let Some(transporter) = self.transporter_id.as_deref() {
            let transporter = transporter.trim();
            if !transporter.is_empty()
                && (transporter.len() != 15
                    || !transporter
                        .chars()
                        .all(|character| character.is_ascii_alphanumeric()))
            {
                return Err(GstReturnError::InvalidTransporterId);
            }
        }
        let vehicle: String = self
            .vehicle_number
            .chars()
            .filter(|character| !character.is_whitespace() && *character != '-')
            .collect();
        if !(6..=15).contains(&vehicle.len())
            || !vehicle
                .chars()
                .all(|character| character.is_ascii_alphanumeric())
        {
            return Err(GstReturnError::InvalidVehicleNumber);
        }
        if !(1..=100_000).contains(&self.distance_km) {
            return Err(GstReturnError::InvalidTransportDistance);
        }
        let document_number = self
            .transport_document_number
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        if self.transport_document_date.is_some() != document_number.is_some() {
            return Err(GstReturnError::InvalidTransportDocument);
        }
        if let Some(number) = document_number
            && (number.len() > 50
                || !number.chars().all(|character| {
                    character.is_ascii_alphanumeric() || matches!(character, '-' | '/')
                }))
        {
            return Err(GstReturnError::InvalidTransportDocument);
        }
        Ok(())
    }

    fn normalized_vehicle(&self) -> String {
        self.vehicle_number
            .chars()
            .filter(|character| !character.is_whitespace() && *character != '-')
            .flat_map(char::to_uppercase)
            .collect()
    }
}

/// A generated e-way bill working payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedEwayBill {
    /// The e-way bill part-A JSON payload.
    pub json: String,
}

/// Builds a working e-way bill part-A payload from invoice data.
///
/// # Errors
///
/// Returns [`GstReturnError::MissingGstin`], [`GstReturnError::MissingField`],
/// or [`GstReturnError::EwayBelowThreshold`].
pub fn generate_eway_bill(
    data: &EInvoiceData,
    transport: Option<&EwayTransport>,
) -> Result<GeneratedEwayBill, GstReturnError> {
    if data.seller_gstin.trim().is_empty() {
        return Err(GstReturnError::MissingGstin);
    }
    if data.invoice_number.trim().is_empty() || data.invoice_date.trim().is_empty() {
        return Err(GstReturnError::MissingField {
            field: "invoice number and date",
        });
    }
    if data.total.paise() < 5_000_000 {
        return Err(GstReturnError::EwayBelowThreshold);
    }
    let is_export = data.supply_type.is_export();
    if let Some(transport) = transport {
        transport.validate()?;
    }
    let items = data
        .lines
        .iter()
        .map(|line| {
            serde_json::json!({
                "hsn": line.hsn_code,
                "qty": line.quantity,
                "taxable": rupees(line.taxable),
                "cgst": rupees(line.cgst),
                "sgst": rupees(line.sgst),
                "igst": rupees(line.igst),
                "cess": 0,
                "total": rupees(line.line_total),
            })
        })
        .collect::<Vec<_>>();
    let json = serde_json::to_string_pretty(&serde_json::json!({
        "draft": transport.is_none(),
        "subSupplyType": if is_export { 3 } else { 1 },
        "subSupplyDesc": if is_export { "Export" } else { "Supply" },
        "fromGstin": data.seller_gstin,
        "fromTrdName": data.seller_name,
        "fromAddr1": data.seller_address,
        "fromPlace": data.seller_state,
        "fromStateCode": data.seller_state.parse::<i64>().ok(),
        "toGstin": data.buyer_gstin.as_deref().unwrap_or("URP"),
        "toTrdName": data.buyer_name,
        "toAddr1": data.buyer_address,
        "toPlace": data.place_of_supply,
        "toStateCode": data.buyer_state.parse::<i64>().ok(),
        "docNo": data.invoice_number,
        "docDate": data.invoice_date,
        "totalValue": rupees(data.total),
        "cgstValue": rupees(data.cgst),
        "sgstValue": rupees(data.sgst),
        "igstValue": rupees(data.igst),
        "cessValue": 0,
        "totInvValue": rupees(data.total),
        "transDistance": transport.map(|transport| transport.distance_km),
        "vehicleNo": transport.map(EwayTransport::normalized_vehicle),
        "transporterId": transport
            .and_then(|transport| transport.transporter_id.as_deref())
            .map(str::trim)
            .filter(|value| !value.is_empty()),
        "transDocNo": transport
            .and_then(|transport| transport.transport_document_number.as_deref())
            .map(str::trim)
            .filter(|value| !value.is_empty()),
        "transDocDate": transport
            .and_then(|transport| transport.transport_document_date)
            .map(|date| {
                let iso = date.to_iso();
                format!("{}/{}/{}", &iso[8..10], &iso[5..7], &iso[0..4])
            }),
        "itemList": items
            .iter()
            .zip(data.lines.iter())
            .map(|(item, line)| {
                let inter_state = line.igst.paise() > 0;
                serde_json::json!({
                    "hsnCode": line.hsn_code,
                    "quantity": line.quantity,
                    "qtyUnit": "NOS",
                    "taxableAmount": rupees(line.taxable),
                    "cgstRate": if inter_state { 0 } else { line.gst_rate_percent / 2 },
                    "sgstRate": if inter_state { 0 } else { line.gst_rate_percent / 2 },
                    "igstRate": if inter_state { line.gst_rate_percent } else { 0 },
                    "cgstAmount": item["cgst"],
                    "sgstAmount": item["sgst"],
                    "igstAmount": item["igst"],
                    "cessAmount": 0,
                })
            })
            .collect::<Vec<_>>(),
    }))
    .unwrap_or_else(|_| "{}".to_owned());
    Ok(GeneratedEwayBill { json })
}

/// A generated e-invoice payload and its deterministic IRN hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedEInvoice {
    /// The 64-character IRN hash.
    pub irn: String,
    /// The INV-01-style JSON payload.
    pub json: String,
}

impl Gstr1Report {
    /// Renders the working GSTR-1 data as JSON.
    #[must_use]
    #[expect(
        clippy::too_many_lines,
        reason = "the statutory JSON keeps B2B, B2C, credit-note and HSN sections together"
    )]
    #[expect(
        clippy::similar_names,
        reason = "B2B/B2C/CDNR/CDNUR are statutory names"
    )]
    pub fn json(&self) -> String {
        let mut b2b = std::collections::BTreeMap::<String, Vec<serde_json::Value>>::new();
        let seller_state = state_code_from_gstin(Some(&self.gstin));
        let mut b2cl = std::collections::BTreeMap::<String, Vec<serde_json::Value>>::new();
        let mut exports = std::collections::BTreeMap::<&'static str, Vec<serde_json::Value>>::new();
        let mut b2c_totals = std::collections::BTreeMap::<(String, i64, bool), [i64; 5]>::new();
        for invoice in &self.invoices {
            let items = invoice
                .lines
                .iter()
                .enumerate()
                .map(|(index, line)| {
                    serde_json::json!({
                        "num": index + 1,
                        "itm_det": {
                            "rt": line.rate_percent,
                            "txval": rupees(line.taxable),
                            "camt": rupees(line.cgst),
                            "samt": rupees(line.sgst),
                            "iamt": rupees(line.igst),
                            "csamt": 0,
                        }
                    })
                })
                .collect::<Vec<_>>();
            if invoice.supply_type.is_export() {
                let exp_typ = if invoice.supply_type.is_zero_rated() {
                    "WOPAY"
                } else {
                    "WPAY"
                };
                exports.entry(exp_typ).or_default().push(serde_json::json!({
                    "inum": invoice.invoice_number,
                    "idt": invoice.invoice_date,
                    "val": rupees(invoice.invoice_value),
                    "itms": items,
                }));
            } else if let Some(buyer_gstin) = invoice.buyer_gstin.as_deref() {
                let inv_typ = if invoice.supply_type.is_sez() {
                    "S"
                } else {
                    "R"
                };
                let entry = serde_json::json!({
                    "inum": invoice.invoice_number,
                    "idt": invoice.invoice_date,
                    "val": rupees(invoice.invoice_value),
                    "pos": invoice.place_of_supply,
                    "rchrg": "N",
                    "inv_typ": inv_typ,
                    "itms": items,
                });
                b2b.entry(buyer_gstin.to_owned()).or_default().push(entry);
            } else if invoice.place_of_supply != seller_state
                && invoice.invoice_value.paise() > 25_000_000
            {
                let items = invoice
                    .lines
                    .iter()
                    .enumerate()
                    .map(|(index, line)| {
                        serde_json::json!({
                            "num": index + 1,
                            "itm_det": {
                                "rt": line.rate_percent,
                                "txval": rupees(line.taxable),
                                "iamt": rupees(line.igst),
                                "csamt": 0,
                            }
                        })
                    })
                    .collect::<Vec<_>>();
                b2cl.entry(invoice.place_of_supply.clone())
                    .or_default()
                    .push(serde_json::json!({
                        "inum": invoice.invoice_number,
                        "idt": invoice.invoice_date,
                        "val": rupees(invoice.invoice_value),
                        "itms": items,
                    }));
            } else {
                let inter_state = invoice.place_of_supply != seller_state;
                for line in &invoice.lines {
                    let key = (
                        invoice.place_of_supply.clone(),
                        line.rate_percent,
                        inter_state,
                    );
                    let entry = b2c_totals.entry(key).or_insert([0; 5]);
                    entry[0] += line.taxable.paise();
                    entry[1] += line.cgst.paise();
                    entry[2] += line.sgst.paise();
                    entry[3] += line.igst.paise();
                    entry[4] += invoice.invoice_value.paise();
                }
            }
        }
        let b2b = b2b
            .into_iter()
            .map(|(ctin, inv)| serde_json::json!({ "ctin": ctin, "inv": inv }))
            .collect::<Vec<_>>();
        let b2cs = b2c_totals
            .into_iter()
            .map(|((pos, rate, inter_state), totals)| {
                serde_json::json!({
                    "pos": pos,
                    "sply_ty": if inter_state { "INTER" } else { "INTRA" },
                    "rt": rate,
                    "txval": rupees(Money::from_paise(totals[0])),
                    "camt": rupees(Money::from_paise(totals[1])),
                    "samt": rupees(Money::from_paise(totals[2])),
                    "iamt": rupees(Money::from_paise(totals[3])),
                    "csamt": 0,
                })
            })
            .collect::<Vec<_>>();
        let b2cl = b2cl
            .into_iter()
            .map(|(pos, inv)| serde_json::json!({ "pos": pos, "inv": inv }))
            .collect::<Vec<_>>();
        let exp = exports
            .into_iter()
            .map(|(exp_typ, inv)| serde_json::json!({ "exp_typ": exp_typ, "inv": inv }))
            .collect::<Vec<_>>();
        let mut cdnr = std::collections::BTreeMap::<String, Vec<serde_json::Value>>::new();
        let mut cdnur = Vec::new();
        for note in &self.credit_notes {
            let items = note
                .lines
                .iter()
                .enumerate()
                .map(|(index, line)| {
                    serde_json::json!({
                        "num": index + 1,
                        "itm_det": {
                            "rt": line.rate_percent,
                            "txval": rupees(line.taxable),
                            "camt": rupees(line.cgst),
                            "samt": rupees(line.sgst),
                            "iamt": rupees(line.igst),
                            "csamt": 0,
                        }
                    })
                })
                .collect::<Vec<_>>();
            if let Some(buyer_gstin) = note.buyer_gstin.as_deref() {
                cdnr.entry(buyer_gstin.to_owned())
                    .or_default()
                    .push(serde_json::json!({
                        "nt_num": note.credit_note_number,
                        "nt_dt": note.credit_note_date,
                        "p_gst": "N",
                        "inum": note.invoice_number,
                        "val": rupees(note.credit_note_value),
                        "itms": items,
                    }));
            } else {
                for line in &note.lines {
                    cdnur.push(serde_json::json!({
                        "typ": "B2C",
                        "nt_num": note.credit_note_number,
                        "nt_dt": note.credit_note_date,
                        "pos": note.place_of_supply,
                        "val": rupees(note.credit_note_value),
                        "itms": [{
                            "num": 1,
                            "itm_det": {
                                "rt": line.rate_percent,
                                "txval": rupees(line.taxable),
                                "camt": rupees(line.cgst),
                                "samt": rupees(line.sgst),
                                "iamt": 0,
                                "csamt": 0,
                            }
                        }],
                    }));
                }
            }
        }
        let cdnr = cdnr
            .into_iter()
            .map(|(ctin, nt)| serde_json::json!({ "ctin": ctin, "nt": nt }))
            .collect::<Vec<_>>();

        let hsn_row = |index: usize, row: &Gstr1Hsn| {
            serde_json::json!({
                "num": index + 1,
                "hsn_sc": row.hsn_code,
                "desc": "Goods",
                "uqc": "NOS",
                "qty": row.units,
                "txval": rupees(row.taxable),
                "rt": row.rate_percent,
                "camt": rupees(row.cgst),
                "samt": rupees(row.sgst),
                "iamt": rupees(row.igst),
                "csamt": 0,
            })
        };
        let hsn_b2b = self
            .hsn
            .iter()
            .filter(|row| row.b2b)
            .enumerate()
            .map(|(index, row)| hsn_row(index, row))
            .collect::<Vec<_>>();
        let hsn_b2c = self
            .hsn
            .iter()
            .filter(|row| !row.b2b)
            .enumerate()
            .map(|(index, row)| hsn_row(index, row))
            .collect::<Vec<_>>();
        let gross = self.invoices.iter().fold(Money::ZERO, |sum, invoice| {
            Money::from_paise(sum.paise() + invoice.invoice_value.paise())
        });
        serde_json::to_string_pretty(&serde_json::json!({
            "version": "GST2.2",
            "gstin": self.gstin,
            "fp": self.period,
            "gt": rupees(gross),
            "cur_gt": rupees(gross),
            "b2b": b2b,
            "b2cl": b2cl,
            "b2cs": b2cs,
            "exp": exp,
            "cdnr": cdnr,
            "cdnur": cdnur,
            "hsn": { "hsn_b2b": hsn_b2b, "hsn_b2c": hsn_b2c },
        }))
        .unwrap_or_else(|_| "{}".to_owned())
    }

    /// Renders the working GSTR-1 data as sectioned CSV.
    #[must_use]
    pub fn csv(&self) -> String {
        use core::fmt::Write as _;
        let mut csv = String::new();
        let _ = writeln!(
            csv,
            "Section,Invoice,Date,Buyer GSTIN,Buyer,POS,Rate,Taxable,CGST,SGST,Invoice value"
        );
        for invoice in &self.invoices {
            for line in &invoice.lines {
                let section = if invoice.supply_type.is_export() {
                    "EXP"
                } else if invoice.supply_type.is_sez() {
                    "SEZ"
                } else if invoice.buyer_gstin.is_some() {
                    "B2B"
                } else {
                    "B2CS"
                };
                let _ = writeln!(
                    csv,
                    "{section},{},{},{},{},{},{},{},{},{},{}",
                    csv_text(&invoice.invoice_number),
                    invoice.invoice_date,
                    invoice.buyer_gstin.as_deref().unwrap_or(""),
                    csv_text(invoice.buyer_name.as_deref().unwrap_or("")),
                    invoice.place_of_supply,
                    line.rate_percent,
                    line.taxable,
                    line.cgst,
                    line.sgst,
                    invoice.invoice_value
                );
            }
        }
        for note in &self.credit_notes {
            for line in &note.lines {
                let section = if note.buyer_gstin.is_some() {
                    "CDNR"
                } else {
                    "CDNUR"
                };
                let _ = writeln!(
                    csv,
                    "{section},{},{},{},{},{},{},{},{},{},{}",
                    csv_text(&note.credit_note_number),
                    note.credit_note_date,
                    note.buyer_gstin.as_deref().unwrap_or(""),
                    csv_text(note.buyer_name.as_deref().unwrap_or("")),
                    note.place_of_supply,
                    line.rate_percent,
                    line.taxable,
                    line.cgst,
                    line.sgst,
                    note.credit_note_value
                );
            }
        }
        let _ = writeln!(csv, "Section,HSN,Rate,Units,Taxable,CGST,SGST");
        for row in &self.hsn {
            let _ = writeln!(
                csv,
                "HSN,{},{},{},{},{},{}",
                csv_text(&row.hsn_code),
                row.rate_percent,
                row.units,
                row.taxable,
                row.cgst,
                row.sgst
            );
        }
        csv
    }
}

impl Gstr3bReport {
    /// Renders the outward-supply working summary as JSON.
    #[must_use]
    pub fn json(&self) -> String {
        serde_json::to_string_pretty(&serde_json::json!({
            "gstin": self.gstin,
            "ret_period": self.period,
            "sup_details": {
                "osup_det": {
                    "txval": rupees(self.taxable),
                    "camt": rupees(self.cgst),
                    "samt": rupees(self.sgst),
                    "iamt": rupees(self.igst),
                    "csamt": 0,
                },
                "inter_sup": {
                    "txval": rupees(self.inter_state_taxable),
                    "camt": rupees(self.inter_state_cgst),
                    "samt": rupees(self.inter_state_sgst),
                    "iamt": rupees(self.inter_state_igst),
                    "csamt": 0,
                },
                "intra_sup": {
                    "txval": rupees(self.intra_state_taxable),
                    "camt": rupees(self.intra_state_cgst),
                    "samt": rupees(self.intra_state_sgst),
                    "iamt": rupees(self.intra_state_igst),
                    "csamt": 0,
                },
                "zero_rated": {
                    "txval": rupees(self.zero_rated_taxable),
                    "iamt": rupees(self.zero_rated_igst),
                },
            },
            "itc_elg": {
                "itc_avl": [{
                    "ty": "IMPG",
                    "txval": rupees(self.itc_taxable),
                    "camt": rupees(self.itc_cgst),
                    "samt": rupees(self.itc_sgst),
                    "iamt": rupees(self.itc_igst),
                    "csamt": 0,
                }],
                "itc_rev": {
                    "rev_camt": rupees(self.itc_reversed_cgst),
                    "rev_samt": rupees(self.itc_reversed_sgst),
                    "rev_iamt": rupees(self.itc_reversed_igst),
                    "rev_csamt": 0,
                },
                "itc_net": {
                    "camt": rupees(self.itc_net_cgst),
                    "samt": rupees(self.itc_net_sgst),
                    "iamt": rupees(self.itc_net_igst),
                    "csamt": 0,
                }
            },
            "dzybills": {
                "invoice_count": self.invoice_count,
                "credit_note_count": self.credit_note_count,
                "invoice_value": rupees(self.total),
            },
        }))
        .unwrap_or_else(|_| "{}".to_owned())
    }

    /// Renders the outward-supply working summary as CSV.
    #[must_use]
    pub fn csv(&self) -> String {
        use core::fmt::Write as _;
        let mut csv = String::new();
        let _ = writeln!(
            csv,
            "Section,Description,Taxable,CGST,SGST,IGST,Cess,Invoice value"
        );
        let _ = writeln!(
            csv,
            "3.1(a),Outward taxable supplies net of credit notes,{},{},{},{},0,{}",
            self.taxable, self.cgst, self.sgst, self.igst, self.total
        );
        let _ = writeln!(
            csv,
            "4A,ITC available (IMPG),{},{},{},{},0,0",
            self.itc_taxable, self.itc_cgst, self.itc_sgst, self.itc_igst
        );
        let _ = writeln!(
            csv,
            "3.2,Inter-state outward supplies (IGST),{},{},{},{},0,0",
            self.inter_state_taxable,
            self.inter_state_cgst,
            self.inter_state_sgst,
            self.inter_state_igst
        );
        let _ = writeln!(
            csv,
            "3.2,Intra-state outward supplies (CGST/SGST),{},{},{},{},0,0",
            self.intra_state_taxable,
            self.intra_state_cgst,
            self.intra_state_sgst,
            self.intra_state_igst
        );
        let _ = writeln!(
            csv,
            "3.1(b),Zero-rated outward supplies (exports / SEZ),{},0,0,{},0,0",
            self.zero_rated_taxable, self.zero_rated_igst
        );
        let _ = writeln!(
            csv,
            "4B,ITC reversed (manual register + 2B rule-based),0,{},{},{},0,0",
            self.itc_reversed_cgst, self.itc_reversed_sgst, self.itc_reversed_igst
        );
        let _ = writeln!(
            csv,
            "4D,Net ITC available,0,{},{},{},0,0",
            self.itc_net_cgst, self.itc_net_sgst, self.itc_net_igst
        );
        let _ = writeln!(csv, "# Invoices,{}", self.invoice_count);
        csv
    }
}

impl Gstr9Report {
    /// Renders the working annual summary as JSON.
    #[must_use]
    pub fn json(&self) -> String {
        serde_json::to_string_pretty(&serde_json::json!({
            "gstin": self.gstin,
            "fp": self.period,
            "fy": self.financial_year,
            "from": self.from,
            "to": self.to,
            "gstr9": {
                "outward": {
                    "txval": rupees(self.outward_taxable),
                    "camt": rupees(self.outward_cgst),
                    "samt": rupees(self.outward_sgst),
                    "iamt": rupees(self.outward_igst),
                    "total": rupees(self.outward_total),
                    "invoices": self.invoice_count,
                },
                "credit_notes": {
                    "txval": rupees(self.credit_taxable),
                    "camt": rupees(self.credit_cgst),
                    "samt": rupees(self.credit_sgst),
                    "iamt": rupees(self.credit_igst),
                    "total": rupees(self.credit_total),
                    "notes": self.credit_note_count,
                },
                "net_outward": {
                    "txval": rupees(self.net_taxable),
                    "camt": rupees(self.net_cgst),
                    "samt": rupees(self.net_sgst),
                    "iamt": rupees(self.net_igst),
                    "total": rupees(self.net_total),
                },
                "itc": {
                    "txval": rupees(self.itc_taxable),
                    "camt": rupees(self.itc_cgst),
                    "samt": rupees(self.itc_sgst),
                    "iamt": rupees(self.itc_igst),
                    "bills": self.purchase_bill_count,
                },
                "rates": self.rates.iter().map(|row| serde_json::json!({
                    "rt": row.rate_percent,
                    "out_txval": rupees(row.outward_taxable),
                    "out_camt": rupees(row.outward_cgst),
                    "out_samt": rupees(row.outward_sgst),
                    "out_iamt": rupees(row.outward_igst),
                    "cn_txval": rupees(row.credit_taxable),
                    "cn_camt": rupees(row.credit_cgst),
                    "cn_samt": rupees(row.credit_sgst),
                    "cn_iamt": rupees(row.credit_igst),
                    "itc_txval": rupees(row.itc_taxable),
                    "itc_camt": rupees(row.itc_cgst),
                    "itc_samt": rupees(row.itc_sgst),
                    "itc_iamt": rupees(row.itc_igst),
                })).collect::<Vec<_>>(),
                "months": self.months.iter().map(|row| serde_json::json!({
                    "month": row.month,
                    "out_txval": rupees(row.outward_taxable),
                    "out_camt": rupees(row.outward_cgst),
                    "out_samt": rupees(row.outward_sgst),
                    "out_iamt": rupees(row.outward_igst),
                    "cn_txval": rupees(row.credit_taxable),
                    "cn_camt": rupees(row.credit_cgst),
                    "cn_samt": rupees(row.credit_sgst),
                    "cn_iamt": rupees(row.credit_igst),
                    "itc_txval": rupees(row.itc_taxable),
                    "itc_camt": rupees(row.itc_cgst),
                    "itc_samt": rupees(row.itc_sgst),
                    "itc_iamt": rupees(row.itc_igst),
                })).collect::<Vec<_>>(),
            },
            "dzybills": { "working_summary": true, "annual": true },
        }))
        .unwrap_or_else(|_| "{}".to_owned())
    }

    /// Renders the working annual summary as CSV.
    #[must_use]
    pub fn csv(&self) -> String {
        use core::fmt::Write as _;
        let mut csv = String::new();
        let _ = writeln!(
            csv,
            "Section,Period,Rate,Taxable,CGST,SGST,IGST,Total,Count"
        );
        let _ = writeln!(
            csv,
            "Outward,{},,{},{},{},{},{},{}",
            self.from,
            self.outward_taxable,
            self.outward_cgst,
            self.outward_sgst,
            self.outward_igst,
            self.outward_total,
            self.invoice_count
        );
        let _ = writeln!(
            csv,
            "Credit notes,{},,{},{},{},{},{},{}",
            self.to,
            self.credit_taxable,
            self.credit_cgst,
            self.credit_sgst,
            self.credit_igst,
            self.credit_total,
            self.credit_note_count
        );
        let _ = writeln!(
            csv,
            "Net outward,{},,{},{},{},{},{},",
            self.to, self.net_taxable, self.net_cgst, self.net_sgst, self.net_igst, self.net_total
        );
        let _ = writeln!(
            csv,
            "ITC,{},,{},{},{},{},,{}",
            self.to,
            self.itc_taxable,
            self.itc_cgst,
            self.itc_sgst,
            self.itc_igst,
            self.purchase_bill_count
        );
        for row in &self.rates {
            let _ = writeln!(
                csv,
                "Rate,{},{},{},{},{},{},,",
                self.to,
                row.rate_percent,
                row.outward_taxable,
                row.outward_cgst,
                row.outward_sgst,
                row.outward_igst
            );
        }
        for row in &self.months {
            let _ = writeln!(
                csv,
                "Month,{},,{},{},{},{},,",
                row.month,
                row.outward_taxable,
                row.outward_cgst,
                row.outward_sgst,
                row.outward_igst
            );
        }
        csv
    }
}

/// Builds an INV-01-style e-invoice and its deterministic IRN hash.
///
/// This is an offline payload preview; it does not call the IRP or claim an
/// acknowledgement number.
///
/// # Errors
///
/// Returns [`GstReturnError::MissingGstin`], [`GstReturnError::MissingBuyerGstin`],
/// or a missing invoice/party field.
#[expect(
    clippy::too_many_lines,
    reason = "one INV-01 payload assembles header, parties, ship-to, items and totals"
)]
pub fn generate_einvoice(data: &EInvoiceData) -> Result<GeneratedEInvoice, GstReturnError> {
    if data.seller_gstin.trim().is_empty() {
        return Err(GstReturnError::MissingGstin);
    }
    let buyer_gstin = if data.supply_type.is_export() {
        "URP".to_owned()
    } else {
        data.buyer_gstin
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or(GstReturnError::MissingBuyerGstin)?
            .to_owned()
    };
    if data.seller_name.trim().is_empty() {
        return Err(GstReturnError::MissingField {
            field: "seller name",
        });
    }
    if data.invoice_number.trim().is_empty() {
        return Err(GstReturnError::MissingField {
            field: "invoice number",
        });
    }
    if data.lines.is_empty() {
        return Err(GstReturnError::MissingField {
            field: "invoice lines",
        });
    }
    let irn = format!(
        "{:x}",
        Sha256::digest(
            format!(
                "{}{}INV{}",
                data.seller_gstin.trim(),
                data.fiscal_year.trim(),
                data.invoice_number.trim()
            )
            .as_bytes()
        )
    );
    let items = data
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            serde_json::json!({
                "SlNo": (index + 1).to_string(),
                "PrdDesc": line.description,
                "IsServc": "N",
                "HsnCd": line.hsn_code,
                "Qty": line.quantity,
                "Unit": "NOS",
                "UnitPrice": rupees(line.unit_price),
                "TotAmt": rupees(line.taxable),
                "AssAmt": rupees(line.taxable),
                "GstRt": line.gst_rate_percent,
                "CgstAmt": rupees(line.cgst),
                "SgstAmt": rupees(line.sgst),
                "IgstAmt": rupees(line.igst),
                "CesAmt": 0,
                "TotItemVal": rupees(line.line_total),
            })
        })
        .collect::<Vec<_>>();
    let sup_typ = match data.supply_type {
        SupplyType::ExportWithIgst => "EXPWP",
        SupplyType::ExportUnderLut => "EXPWOP",
        _ => "B2B",
    };
    let mut payload = serde_json::json!({
        "Version": "1.1",
        "TranDtls": { "TaxSch": "GST", "SupTyp": sup_typ, "RegRev": "N", "IgstOnIntra": "N" },
        "DocDtls": { "Typ": "INV", "No": data.invoice_number, "Dt": data.invoice_date },
        "SellerDtls": {
            "Gstin": data.seller_gstin,
            "LglNm": data.seller_name,
            "Addr1": data.seller_address,
            "Loc": data.seller_address,
            "Stcd": data.seller_state,
        },
        "BuyerDtls": {
            "Gstin": buyer_gstin,
            "LglNm": data.buyer_name,
            "Addr1": data.buyer_address,
            "Loc": data.buyer_address,
            "Pos": data.place_of_supply,
            "Stcd": data.buyer_state,
        },
        "ItemList": items,
        "ValDtls": {
            "AssVal": rupees(data.taxable),
            "CgstVal": rupees(data.cgst),
            "SgstVal": rupees(data.sgst),
            "IgstVal": rupees(data.igst),
            "CesVal": 0,
            "RndOffAmt": rupees(data.round_off),
            "TotInvVal": rupees(data.total),
        },
    });
    if let Some(ship_gstin) = data.ship_to_gstin.as_deref() {
        let ship_name = data.ship_to_name.as_deref().unwrap_or(&data.buyer_name);
        let ship_address = data
            .ship_to_address
            .as_deref()
            .unwrap_or(&data.buyer_address);
        payload["ShipDtls"] = serde_json::json!({
            "Gstin": ship_gstin,
            "LglNm": ship_name,
            "Addr1": ship_address,
            "Loc": ship_address,
            "Stcd": data.ship_to_state.as_deref().unwrap_or(&data.buyer_state),
        });
    }
    let json = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_owned());
    Ok(GeneratedEInvoice { irn, json })
}

/// Returns the GST return period (`MMYYYY`) for a date.
#[must_use]
pub fn gst_period(date: BusinessDate) -> String {
    let iso = date.to_iso();
    format!("{}{}", &iso[5..7], &iso[0..4])
}

/// Returns a two-state code from a GSTIN, falling back to Tamil Nadu.
#[must_use]
pub fn state_code_from_gstin(gstin: Option<&str>) -> String {
    gstin
        .map(str::trim)
        .filter(|value| value.len() >= 2 && value.as_bytes()[0..2].iter().all(u8::is_ascii_digit))
        .map_or_else(|| "33".to_owned(), |value| value[0..2].to_owned())
}

#[expect(
    clippy::cast_precision_loss,
    reason = "B2B JSON tax amounts use decimal rupees"
)]
fn rupees(amount: Money) -> serde_json::Value {
    serde_json::Number::from_f64(amount.paise() as f64 / 100.0)
        .map_or_else(|| serde_json::Value::from(0), serde_json::Value::Number)
}

fn csv_text(value: &str) -> String {
    if value.contains(',') || value.contains('"') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EInvoiceData, EInvoiceLine, EwayTransport, GstReturnError, Gstr1Invoice, Gstr1Line,
        Gstr1Report, Gstr3bReport, Gstr9MonthRow, Gstr9RateRow, Gstr9Report, generate_einvoice,
        generate_eway_bill, gst_period, state_code_from_gstin,
    };
    use crate::{BusinessDate, Money, SupplyType};
    use sha2::{Digest, Sha256};

    const GSTR1_SCHEMA_SHA256: &str =
        "34848899f1d816bf11d1373333b8404c3e0997c9df5894e1ec6e777c1c3602ad";

    fn validate_schema(schema: &serde_json::Value, value: &serde_json::Value, path: &str) {
        if let Some(kind) = schema.get("type").and_then(|v| v.as_str()) {
            let ok = match kind {
                "object" => value.is_object(),
                "array" => value.is_array(),
                "string" => value.is_string(),
                "number" => value.is_number(),
                "integer" => value.as_i64().is_some(),
                "boolean" => value.is_boolean(),
                _ => true,
            };
            assert!(ok, "{path}: expected {kind}, got {value}");
        }
        if let Some(required) = schema.get("required").and_then(|v| v.as_array()) {
            for key in required {
                let key = key.as_str().unwrap();
                assert!(
                    value.get(key).is_some(),
                    "{path}: missing required key {key}"
                );
            }
        }
        if let Some(properties) = schema.get("properties").and_then(|v| v.as_object()) {
            for (key, child) in properties {
                if let Some(child_value) = value.get(key) {
                    validate_schema(child, child_value, &format!("{path}.{key}"));
                }
            }
        }
        if let Some(items) = schema.get("items") {
            if let Some(array) = value.as_array() {
                for (index, item) in array.iter().enumerate() {
                    validate_schema(items, item, &format!("{path}[{index}]"));
                }
            }
        }
    }

    fn invoice() -> Gstr1Invoice {
        Gstr1Invoice {
            invoice_number: "UI/26-27/0001".to_owned(),
            invoice_date: "01-12-2026".to_owned(),
            buyer_gstin: Some("33ABCDE1234F1Z5".to_owned()),
            buyer_name: Some("Buyer".to_owned()),
            place_of_supply: "33".to_owned(),
            invoice_value: Money::from_paise(11200),
            lines: vec![Gstr1Line {
                rate_percent: 12,
                taxable: Money::from_paise(10000),
                cgst: Money::from_paise(600),
                sgst: Money::from_paise(600),
                igst: Money::ZERO,
            }],
            supply_type: SupplyType::Regular,
            ship_to_gstin: None,
            ship_to_name: None,
            ship_to_address: None,
        }
    }

    fn einvoice() -> EInvoiceData {
        EInvoiceData {
            seller_gstin: "33ABCDE1234F1Z5".to_owned(),
            seller_name: "Dzy Pharmacy".to_owned(),
            seller_address: "Chennai".to_owned(),
            seller_state: "33".to_owned(),
            buyer_gstin: Some("33ABCDE1234F1Z5".to_owned()),
            buyer_name: "Buyer".to_owned(),
            buyer_address: "Chennai".to_owned(),
            buyer_state: "33".to_owned(),
            invoice_number: "UI/26-27/0001".to_owned(),
            invoice_date: "01/12/2026".to_owned(),
            fiscal_year: "2026-27".to_owned(),
            place_of_supply: "33".to_owned(),
            supply_type: SupplyType::Regular,
            ship_to_gstin: None,
            ship_to_name: None,
            ship_to_address: None,
            ship_to_state: None,
            taxable: Money::from_paise(10000),
            cgst: Money::from_paise(600),
            sgst: Money::from_paise(600),
            igst: Money::ZERO,
            round_off: Money::ZERO,
            total: Money::from_paise(11200),
            lines: vec![EInvoiceLine {
                description: "Paracetamol".to_owned(),
                hsn_code: "30049099".to_owned(),
                quantity: 2,
                unit_price: Money::from_paise(5000),
                taxable: Money::from_paise(10000),
                gst_rate_percent: 12,
                cgst: Money::from_paise(600),
                sgst: Money::from_paise(600),
                igst: Money::ZERO,
                line_total: Money::from_paise(11200),
            }],
        }
    }

    #[test]
    fn gstr1_json_carries_b2b_tax_and_hsn() {
        let report = Gstr1Report {
            gstin: "33ABCDE1234F1Z5".to_owned(),
            from: "2026-12-01".to_owned(),
            to: "2026-12-31".to_owned(),
            period: "122026".to_owned(),
            invoices: vec![invoice()],
            credit_notes: Vec::new(),
            hsn: Vec::new(),
        };
        let json: serde_json::Value = serde_json::from_str(&report.json()).unwrap();
        assert_eq!(json["version"], "GST2.2");
        assert_eq!(json["fp"], "122026");
        assert_eq!(json["b2b"][0]["inv"][0]["itms"][0]["itm_det"]["camt"], 6.0);
        assert!(json["hsn"]["hsn_b2b"].is_array());
        let schema_bytes = include_bytes!("../tests/fixtures/gstr1_portal_schema.json");
        assert_eq!(
            format!("{:x}", Sha256::digest(schema_bytes)),
            GSTR1_SCHEMA_SHA256
        );
        let schema: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/gstr1_portal_schema.json"))
                .unwrap();
        validate_schema(&schema, &json, "$");
        assert!(report.csv().contains("B2B"));
    }

    #[test]
    fn gstr1_b2c_and_split_hsn_rows_validate_against_the_pinned_schema() {
        let mut b2c = invoice();
        b2c.buyer_gstin = None;
        b2c.buyer_name = None;
        let report = Gstr1Report {
            gstin: "33ABCDE1234F1Z5".to_owned(),
            from: "2026-12-01".to_owned(),
            to: "2026-12-31".to_owned(),
            period: "122026".to_owned(),
            invoices: vec![b2c],
            credit_notes: Vec::new(),
            hsn: vec![super::Gstr1Hsn {
                hsn_code: "30049099".to_owned(),
                rate_percent: 12,
                units: 2,
                taxable: Money::from_paise(10_000),
                cgst: Money::from_paise(600),
                sgst: Money::from_paise(600),
                igst: Money::ZERO,
                b2b: false,
            }],
        };
        let json: serde_json::Value = serde_json::from_str(&report.json()).unwrap();
        assert_eq!(json["b2cs"][0]["sply_ty"], "INTRA");
        assert_eq!(json["hsn"]["hsn_b2c"][0]["hsn_sc"], "30049099");
        assert_eq!(json["hsn"]["hsn_b2b"].as_array().unwrap().len(), 0);
        let schema: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/gstr1_portal_schema.json"))
                .unwrap();
        validate_schema(&schema, &json, "$");
    }

    #[test]
    fn gstr3b_and_period_helpers_are_deterministic() {
        let report = Gstr3bReport {
            gstin: "33ABCDE1234F1Z5".to_owned(),
            period: "122026".to_owned(),
            invoice_count: 1,
            credit_note_count: 0,
            taxable: Money::from_paise(10000),
            cgst: Money::from_paise(600),
            sgst: Money::from_paise(600),
            igst: Money::ZERO,
            total: Money::from_paise(11200),
            itc_taxable: Money::ZERO,
            itc_cgst: Money::ZERO,
            itc_sgst: Money::ZERO,
            itc_igst: Money::ZERO,
            inter_state_taxable: Money::ZERO,
            inter_state_cgst: Money::ZERO,
            inter_state_sgst: Money::ZERO,
            inter_state_igst: Money::ZERO,
            intra_state_taxable: Money::from_paise(10_000),
            intra_state_cgst: Money::from_paise(600),
            intra_state_sgst: Money::from_paise(600),
            intra_state_igst: Money::ZERO,
            itc_reversed_cgst: Money::from_paise(100),
            itc_reversed_sgst: Money::from_paise(100),
            itc_reversed_igst: Money::ZERO,
            itc_net_cgst: Money::from_paise(-100),
            itc_net_sgst: Money::from_paise(-100),
            itc_net_igst: Money::ZERO,
            zero_rated_taxable: Money::from_paise(5_000),
            zero_rated_igst: Money::from_paise(250),
        };
        let json: serde_json::Value = serde_json::from_str(&report.json()).unwrap();
        assert_eq!(json["sup_details"]["osup_det"]["txval"], 100.0);
        assert_eq!(json["sup_details"]["osup_det"]["camt"], 6.0);
        assert_eq!(json["sup_details"]["intra_sup"]["txval"], 100.0);
        assert_eq!(json["sup_details"]["inter_sup"]["txval"], 0.0);
        assert_eq!(json["itc_elg"]["itc_rev"]["rev_camt"], 1.0);
        assert_eq!(json["itc_elg"]["itc_net"]["camt"], -1.0);
        assert_eq!(json["sup_details"]["zero_rated"]["txval"], 50.0);
        assert_eq!(json["sup_details"]["zero_rated"]["iamt"], 2.5);
        let csv = report.csv();
        assert!(csv.contains("3.1(b),Zero-rated outward supplies"));
        assert!(csv.contains("3.2,Intra-state outward supplies"));
        assert!(csv.contains("4B,ITC reversed"));
        assert!(csv.contains("4D,Net ITC available,0,-1.00,-1.00,0.00,0,0"));
        assert_eq!(
            gst_period(BusinessDate::parse("2026-12-05").unwrap()),
            "122026"
        );
        assert_eq!(state_code_from_gstin(Some("33ABCDE")), "33");
        assert_eq!(state_code_from_gstin(None), "33");
    }

    #[test]
    fn gstr1_exports_and_sez_validate_against_the_pinned_schema() {
        let export_lut = Gstr1Invoice {
            invoice_number: "EXP/26-27/0001".to_owned(),
            invoice_date: "02-12-2026".to_owned(),
            buyer_gstin: None,
            buyer_name: Some("Foreign Buyer".to_owned()),
            place_of_supply: "96".to_owned(),
            invoice_value: Money::from_paise(10_000),
            lines: vec![Gstr1Line {
                rate_percent: 12,
                taxable: Money::from_paise(10_000),
                cgst: Money::ZERO,
                sgst: Money::ZERO,
                igst: Money::ZERO,
            }],
            supply_type: SupplyType::ExportUnderLut,
            ship_to_gstin: None,
            ship_to_name: None,
            ship_to_address: None,
        };
        let mut export_paid = export_lut.clone();
        export_paid.invoice_number = "EXP/26-27/0002".to_owned();
        export_paid.invoice_value = Money::from_paise(11_200);
        export_paid.lines[0].igst = Money::from_paise(1_200);
        export_paid.supply_type = SupplyType::ExportWithIgst;
        let mut sez = invoice();
        sez.invoice_number = "SEZ/26-27/0001".to_owned();
        sez.buyer_gstin = Some("29SEZAB1234F1Z5".to_owned());
        sez.place_of_supply = "29".to_owned();
        sez.supply_type = SupplyType::SezUnderLut;
        sez.lines[0].cgst = Money::ZERO;
        sez.lines[0].sgst = Money::ZERO;
        let report = Gstr1Report {
            gstin: "33ABCDE1234F1Z5".to_owned(),
            from: "2026-12-01".to_owned(),
            to: "2026-12-31".to_owned(),
            period: "122026".to_owned(),
            invoices: vec![export_lut, export_paid, sez],
            credit_notes: Vec::new(),
            hsn: Vec::new(),
        };
        let json: serde_json::Value = serde_json::from_str(&report.json()).unwrap();
        let exp = json["exp"].as_array().unwrap();
        assert_eq!(exp.len(), 2);
        let without_payment = exp
            .iter()
            .find(|group| group["exp_typ"] == "WOPAY")
            .unwrap();
        assert_eq!(without_payment["inv"][0]["inum"], "EXP/26-27/0001");
        assert_eq!(without_payment["inv"][0]["itms"][0]["itm_det"]["iamt"], 0.0);
        let with_payment = exp.iter().find(|group| group["exp_typ"] == "WPAY").unwrap();
        assert_eq!(with_payment["inv"][0]["itms"][0]["itm_det"]["iamt"], 12.0);
        assert_eq!(json["b2b"][0]["ctin"], "29SEZAB1234F1Z5");
        assert_eq!(json["b2b"][0]["inv"][0]["inv_typ"], "S");
        assert!(json["b2cs"].as_array().unwrap().is_empty());
        let schema: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/gstr1_portal_schema.json"))
                .unwrap();
        validate_schema(&schema, &json, "$");
        let csv = report.csv();
        assert!(csv.contains("EXP,EXP/26-27/0001"));
        assert!(csv.contains("SEZ,SEZ/26-27/0001"));
    }

    #[test]
    fn einvoice_and_eway_carry_ship_to_and_export_fields() {
        let mut data = einvoice();
        data.ship_to_gstin = Some("29ABCDE1234F1Z5".to_owned());
        data.ship_to_name = Some("Bengaluru depot".to_owned());
        data.ship_to_address = Some("MG Road".to_owned());
        data.ship_to_state = Some("29".to_owned());
        let generated = generate_einvoice(&data).unwrap();
        let json: serde_json::Value = serde_json::from_str(&generated.json).unwrap();
        assert_eq!(json["TranDtls"]["SupTyp"], "B2B");
        assert_eq!(json["ShipDtls"]["Gstin"], "29ABCDE1234F1Z5");
        assert_eq!(json["ShipDtls"]["Stcd"], "29");

        let mut export = einvoice();
        export.buyer_gstin = None;
        export.supply_type = SupplyType::ExportUnderLut;
        export.place_of_supply = "96".to_owned();
        export.taxable = Money::from_paise(6_000_000);
        export.cgst = Money::ZERO;
        export.sgst = Money::ZERO;
        export.igst = Money::ZERO;
        export.total = Money::from_paise(6_000_000);
        export.lines[0].taxable = Money::from_paise(6_000_000);
        export.lines[0].cgst = Money::ZERO;
        export.lines[0].sgst = Money::ZERO;
        export.lines[0].igst = Money::ZERO;
        export.lines[0].line_total = Money::from_paise(6_000_000);
        let generated = generate_einvoice(&export).unwrap();
        let json: serde_json::Value = serde_json::from_str(&generated.json).unwrap();
        assert_eq!(json["TranDtls"]["SupTyp"], "EXPWOP");
        assert_eq!(json["BuyerDtls"]["Gstin"], "URP");
        let eway = generate_eway_bill(&export, None).unwrap();
        let eway_json: serde_json::Value = serde_json::from_str(&eway.json).unwrap();
        assert_eq!(eway_json["subSupplyType"], 3);
        assert_eq!(eway_json["subSupplyDesc"], "Export");
        let mut paid = export.clone();
        paid.supply_type = SupplyType::ExportWithIgst;
        paid.igst = Money::from_paise(720_000);
        let generated = generate_einvoice(&paid).unwrap();
        let json: serde_json::Value = serde_json::from_str(&generated.json).unwrap();
        assert_eq!(json["TranDtls"]["SupTyp"], "EXPWP");
    }

    #[test]
    fn gstr9_json_and_csv_cover_annual_totals() {
        let report = Gstr9Report {
            gstin: "33ABCDE1234F1Z5".to_owned(),
            financial_year: "26-27".to_owned(),
            period: "032027".to_owned(),
            from: "2026-04-01".to_owned(),
            to: "2027-03-31".to_owned(),
            invoice_count: 10,
            credit_note_count: 1,
            purchase_bill_count: 4,
            outward_taxable: Money::from_paise(100_000),
            outward_cgst: Money::from_paise(6_000),
            outward_sgst: Money::from_paise(6_000),
            outward_igst: Money::ZERO,
            outward_total: Money::from_paise(112_000),
            credit_taxable: Money::from_paise(1_000),
            credit_cgst: Money::from_paise(60),
            credit_sgst: Money::from_paise(60),
            credit_igst: Money::ZERO,
            credit_total: Money::from_paise(1_120),
            net_taxable: Money::from_paise(99_000),
            net_cgst: Money::from_paise(5_940),
            net_sgst: Money::from_paise(5_940),
            net_igst: Money::ZERO,
            net_total: Money::from_paise(110_880),
            itc_taxable: Money::from_paise(50_000),
            itc_cgst: Money::from_paise(3_000),
            itc_sgst: Money::from_paise(3_000),
            itc_igst: Money::ZERO,
            rates: vec![Gstr9RateRow {
                rate_percent: 12,
                outward_taxable: Money::from_paise(100_000),
                outward_cgst: Money::from_paise(6_000),
                outward_sgst: Money::from_paise(6_000),
                outward_igst: Money::ZERO,
                credit_taxable: Money::from_paise(1_000),
                credit_cgst: Money::from_paise(60),
                credit_sgst: Money::from_paise(60),
                credit_igst: Money::ZERO,
                itc_taxable: Money::from_paise(50_000),
                itc_cgst: Money::from_paise(3_000),
                itc_sgst: Money::from_paise(3_000),
                itc_igst: Money::ZERO,
            }],
            months: vec![Gstr9MonthRow {
                month: "2026-04".to_owned(),
                outward_taxable: Money::from_paise(100_000),
                outward_cgst: Money::from_paise(6_000),
                outward_sgst: Money::from_paise(6_000),
                outward_igst: Money::ZERO,
                credit_taxable: Money::from_paise(1_000),
                credit_cgst: Money::from_paise(60),
                credit_sgst: Money::from_paise(60),
                credit_igst: Money::ZERO,
                itc_taxable: Money::from_paise(50_000),
                itc_cgst: Money::from_paise(3_000),
                itc_sgst: Money::from_paise(3_000),
                itc_igst: Money::ZERO,
            }],
        };
        let json: serde_json::Value = serde_json::from_str(&report.json()).unwrap();
        assert_eq!(json["fp"], "032027");
        assert_eq!(json["fy"], "26-27");
        assert_eq!(json["gstr9"]["net_outward"]["txval"], 990.0);
        assert_eq!(json["gstr9"]["itc"]["camt"], 30.0);
        let csv = report.csv();
        assert!(csv.starts_with("Section,Period,Rate,Taxable,CGST,SGST,IGST,Total,Count"));
        assert!(csv.contains("Outward,2026-04-01,"));
        assert!(csv.contains("Rate,2027-03-31,12,"));
    }

    #[test]
    fn einvoice_requires_buyer_gstin_and_hashes_the_irn() {
        let generated = generate_einvoice(&einvoice()).unwrap();
        assert_eq!(generated.irn.len(), 64);
        assert!(!generated.json.contains("\"IrN\""));
        let mut missing = einvoice();
        missing.buyer_gstin = None;
        assert_eq!(
            generate_einvoice(&missing),
            Err(GstReturnError::MissingBuyerGstin)
        );
        let mut out_of_state = einvoice();
        out_of_state.place_of_supply = "27".to_owned();
        let generated = generate_einvoice(&out_of_state).unwrap();
        assert!(generated.json.contains("\"Pos\": \"27\""));
        assert_eq!(
            generate_eway_bill(&einvoice(), None),
            Err(GstReturnError::EwayBelowThreshold)
        );
        let mut eway_input = einvoice();
        eway_input.total = Money::from_paise(6_000_000);
        let eway = generate_eway_bill(&eway_input, None).unwrap();
        assert!(eway.json.contains("\"draft\": true"));
        assert!(eway.json.contains("\"fromGstin\""));
        assert!(eway.json.contains("\"docNo\""));
        let transport = EwayTransport {
            transporter_id: Some("33ABCDE1234F1Z5".to_owned()),
            vehicle_number: "tn 01-ab 1234".to_owned(),
            distance_km: 42,
            transport_document_number: Some("TRN/42".to_owned()),
            transport_document_date: Some(BusinessDate::parse("2026-12-15").unwrap()),
        };
        let with_part_b = generate_eway_bill(&eway_input, Some(&transport)).unwrap();
        let json: serde_json::Value = serde_json::from_str(&with_part_b.json).unwrap();
        assert_eq!(json["draft"], false);
        assert_eq!(json["vehicleNo"], "TN01AB1234");
        assert_eq!(json["transDistance"], 42);
        assert_eq!(json["transporterId"], "33ABCDE1234F1Z5");
        assert_eq!(json["transDocNo"], "TRN/42");
        assert_eq!(json["transDocDate"], "15/12/2026");
        assert_eq!(
            generate_eway_bill(
                &eway_input,
                Some(&EwayTransport {
                    transporter_id: None,
                    vehicle_number: "bad".to_owned(),
                    distance_km: 0,
                    transport_document_number: None,
                    transport_document_date: None,
                })
            ),
            Err(GstReturnError::InvalidVehicleNumber)
        );
        assert_eq!(
            generate_eway_bill(
                &eway_input,
                Some(&EwayTransport {
                    transporter_id: None,
                    vehicle_number: "TN01AB1234".to_owned(),
                    distance_km: 12,
                    transport_document_number: Some("TRN/9".to_owned()),
                    transport_document_date: None,
                })
            ),
            Err(GstReturnError::InvalidTransportDocument)
        );
    }
}
