//! GST supply classification: regular (intra/inter), exports and SEZ, with ship-to.

use crate::billing::BillingError;
use crate::gst_returns::state_code_from_gstin;

/// The longest accepted ship-to name or address.
const MAX_SHIP_TO_TEXT: usize = 200;

/// The GST treatment of an outward supply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SupplyType {
    /// Regular sale: intra-state or inter-state from the place of supply.
    #[default]
    Regular,
    /// Export of goods with IGST paid.
    ExportWithIgst,
    /// Zero-rated export under LUT or bond (no IGST).
    ExportUnderLut,
    /// SEZ supply with IGST paid.
    SezWithIgst,
    /// Zero-rated SEZ supply under LUT or bond (no IGST).
    SezUnderLut,
}

impl SupplyType {
    /// Every supply type in UI order.
    pub const ALL: [Self; 5] = [
        Self::Regular,
        Self::ExportWithIgst,
        Self::ExportUnderLut,
        Self::SezWithIgst,
        Self::SezUnderLut,
    ];

    /// Returns the stable code stored in the database and sync payloads.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Regular => "regular",
            Self::ExportWithIgst => "export_with_igst",
            Self::ExportUnderLut => "export_under_lut",
            Self::SezWithIgst => "sez_with_igst",
            Self::SezUnderLut => "sez_under_lut",
        }
    }

    /// Parses a stored code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim() {
            "regular" => Some(Self::Regular),
            "export_with_igst" => Some(Self::ExportWithIgst),
            "export_under_lut" => Some(Self::ExportUnderLut),
            "sez_with_igst" => Some(Self::SezWithIgst),
            "sez_under_lut" => Some(Self::SezUnderLut),
            _ => None,
        }
    }

    /// Returns the label shown in billing and returns.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Regular => "Regular",
            Self::ExportWithIgst => "Export with IGST",
            Self::ExportUnderLut => "Export under LUT/bond",
            Self::SezWithIgst => "SEZ supply with IGST",
            Self::SezUnderLut => "SEZ supply under LUT/bond",
        }
    }

    /// Whether this is an export supply.
    #[must_use]
    pub const fn is_export(self) -> bool {
        matches!(self, Self::ExportWithIgst | Self::ExportUnderLut)
    }

    /// Whether this is an SEZ supply.
    #[must_use]
    pub const fn is_sez(self) -> bool {
        matches!(self, Self::SezWithIgst | Self::SezUnderLut)
    }

    /// Whether this supply is zero-rated under LUT/bond.
    #[must_use]
    pub const fn is_zero_rated(self) -> bool {
        matches!(self, Self::ExportUnderLut | Self::SezUnderLut)
    }

    /// Whether this supply charges IGST at the full slab rate.
    #[must_use]
    pub const fn charges_igst(self) -> bool {
        matches!(self, Self::ExportWithIgst | Self::SezWithIgst)
    }
}

/// How GST is split across a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GstSplit {
    /// CGST + SGST.
    #[default]
    IntraState,
    /// IGST at the full rate.
    InterState,
    /// Zero-rated: no tax, the full discounted price is taxable value.
    ZeroRated,
}

/// Supply classification and optional ship-to details entered at billing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SupplyDetails {
    /// The supply treatment (regular by default).
    pub supply_type: SupplyType,
    /// The explicit place-of-supply state code, when entered.
    pub place_of_supply: Option<String>,
    /// The ship-to GSTIN for bill-to/ship-to B2B supplies.
    pub ship_to_gstin: Option<String>,
    /// The ship-to recipient name.
    pub ship_to_name: Option<String>,
    /// The ship-to address.
    pub ship_to_address: Option<String>,
}

/// The resolved supply snapshot stored with the invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSupply {
    /// The supply treatment.
    pub supply_type: SupplyType,
    /// The buyer GSTIN stored on the invoice (cleared for exports).
    pub customer_gstin: Option<String>,
    /// The effective place-of-supply state code.
    pub place_of_supply: String,
    /// The ship-to GSTIN, when present.
    pub ship_to_gstin: Option<String>,
    /// The ship-to recipient name.
    pub ship_to_name: Option<String>,
    /// The ship-to address.
    pub ship_to_address: Option<String>,
    /// The ship-to state code derived from the ship-to GSTIN.
    pub ship_to_state: Option<String>,
    /// How line tax is split.
    pub split: GstSplit,
}

impl SupplyDetails {
    /// Validates the supply details against the customer GSTIN and branch state.
    ///
    /// # Errors
    ///
    /// Returns [`BillingError`] for a malformed place/ship-to field, missing
    /// buyer GSTIN for ship-to or SEZ, mismatched place of supply, or ship-to
    /// details on an export.
    #[expect(
        clippy::too_many_lines,
        reason = "one resolver normalizes fields and applies the regular/export/SEZ rules together"
    )]
    pub fn resolve(
        &self,
        customer_gstin: Option<&str>,
        seller_state: &str,
    ) -> Result<ResolvedSupply, BillingError> {
        let customer_gstin = customer_gstin
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_uppercase);
        let explicit = self
            .place_of_supply
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        if let Some(code) = explicit
            && (code.len() != 2 || !code.bytes().all(|byte| byte.is_ascii_digit()) || code == "00")
        {
            return Err(BillingError::InvalidPlaceOfSupply);
        }
        let ship_to_gstin = self
            .ship_to_gstin
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_uppercase);
        let ship_to_name = self
            .ship_to_name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        let ship_to_address = self
            .ship_to_address
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        for (field, value) in [
            ("ship-to name", ship_to_name.as_deref()),
            ("ship-to address", ship_to_address.as_deref()),
        ] {
            if value.is_some_and(|text| text.chars().count() > MAX_SHIP_TO_TEXT) {
                return Err(BillingError::FieldTooLong {
                    field,
                    max: MAX_SHIP_TO_TEXT,
                });
            }
        }
        if let Some(gstin) = ship_to_gstin.as_deref()
            && (gstin.len() != 15 || !gstin.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        {
            return Err(BillingError::InvalidShipToGstin);
        }
        let has_ship_to =
            ship_to_gstin.is_some() || ship_to_name.is_some() || ship_to_address.is_some();
        if has_ship_to && ship_to_gstin.is_none() {
            return Err(BillingError::InvalidShipToGstin);
        }
        if self.supply_type.is_export() {
            if has_ship_to {
                return Err(BillingError::ExportShipToNotAllowed);
            }
            if let Some(code) = explicit
                && code != "96"
            {
                return Err(BillingError::ExportPlaceOfSupply);
            }
            let split = if self.supply_type.is_zero_rated() {
                GstSplit::ZeroRated
            } else {
                GstSplit::InterState
            };
            return Ok(ResolvedSupply {
                supply_type: self.supply_type,
                customer_gstin: None,
                place_of_supply: "96".to_owned(),
                ship_to_gstin: None,
                ship_to_name: None,
                ship_to_address: None,
                ship_to_state: None,
                split,
            });
        }
        if self.supply_type.is_sez()
            && customer_gstin
                .as_deref()
                .is_none_or(|value| value.len() < 2)
        {
            return Err(BillingError::SezRequiresBuyerGstin);
        }
        if has_ship_to && customer_gstin.is_none() {
            return Err(BillingError::ShipToRequiresBuyerGstin);
        }
        let ship_state = ship_to_gstin
            .as_deref()
            .map(|gstin| state_code_from_gstin(Some(gstin)));
        let expected = ship_state.clone().or_else(|| {
            customer_gstin
                .as_deref()
                .map(|gstin| state_code_from_gstin(Some(gstin)))
        });
        if let (Some(code), Some(expected)) = (explicit, expected.as_deref())
            && code != expected
        {
            return Err(BillingError::PlaceOfSupplyMismatch);
        }
        let place = explicit
            .or(expected.as_deref())
            .unwrap_or(seller_state)
            .to_owned();
        let split = if self.supply_type.is_zero_rated() {
            GstSplit::ZeroRated
        } else if self.supply_type.charges_igst() || place != seller_state {
            GstSplit::InterState
        } else {
            GstSplit::IntraState
        };
        Ok(ResolvedSupply {
            supply_type: self.supply_type,
            customer_gstin,
            place_of_supply: place,
            ship_to_gstin,
            ship_to_name,
            ship_to_address,
            ship_to_state: ship_state,
            split,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{GstSplit, SupplyDetails, SupplyType};
    use crate::BillingError;

    fn details(supply_type: SupplyType) -> SupplyDetails {
        SupplyDetails {
            supply_type,
            ..SupplyDetails::default()
        }
    }

    #[test]
    fn regular_ship_to_drives_place_of_supply_and_requires_buyer_gstin() {
        let ship_to = SupplyDetails {
            supply_type: SupplyType::Regular,
            place_of_supply: None,
            ship_to_gstin: Some("29ABCDE1234F1Z5".to_owned()),
            ship_to_name: Some("Bengaluru depot".to_owned()),
            ship_to_address: Some("MG Road".to_owned()),
        };
        let resolved = ship_to.resolve(Some("33ABCDE1234F1Z5"), "33").unwrap();
        assert_eq!(resolved.place_of_supply, "29");
        assert_eq!(resolved.customer_gstin.as_deref(), Some("33ABCDE1234F1Z5"));
        assert_eq!(resolved.ship_to_state.as_deref(), Some("29"));
        assert_eq!(resolved.split, GstSplit::InterState);

        let error = ship_to.resolve(None, "33").unwrap_err();
        assert_eq!(error, BillingError::ShipToRequiresBuyerGstin);
        let mut bad_gstin = ship_to.clone();
        bad_gstin.ship_to_gstin = Some("29BAD".to_owned());
        assert_eq!(
            bad_gstin
                .resolve(Some("33ABCDE1234F1Z5"), "33")
                .unwrap_err(),
            BillingError::InvalidShipToGstin
        );
        let mut mismatch = ship_to;
        mismatch.place_of_supply = Some("33".to_owned());
        assert_eq!(
            mismatch.resolve(Some("33ABCDE1234F1Z5"), "33").unwrap_err(),
            BillingError::PlaceOfSupplyMismatch
        );
    }

    #[test]
    fn exports_fix_place_of_supply_96_and_choose_igst_or_zero_rating() {
        let with_igst = details(SupplyType::ExportWithIgst)
            .resolve(Some("33ABCDE1234F1Z5"), "33")
            .unwrap();
        assert_eq!(with_igst.place_of_supply, "96");
        assert_eq!(with_igst.customer_gstin, None);
        assert_eq!(with_igst.split, GstSplit::InterState);
        let lut = details(SupplyType::ExportUnderLut)
            .resolve(None, "33")
            .unwrap();
        assert_eq!(lut.place_of_supply, "96");
        assert_eq!(lut.split, GstSplit::ZeroRated);
        let mut bad_place = details(SupplyType::ExportUnderLut);
        bad_place.place_of_supply = Some("33".to_owned());
        assert_eq!(
            bad_place.resolve(None, "33").unwrap_err(),
            BillingError::ExportPlaceOfSupply
        );
        let mut with_ship = details(SupplyType::ExportWithIgst);
        with_ship.ship_to_gstin = Some("29ABCDE1234F1Z5".to_owned());
        assert_eq!(
            with_ship.resolve(None, "33").unwrap_err(),
            BillingError::ExportShipToNotAllowed
        );
    }

    #[test]
    fn sez_needs_buyer_gstin_and_maps_under_lut_to_zero_rated() {
        let sez = details(SupplyType::SezUnderLut);
        assert_eq!(
            sez.resolve(None, "33").unwrap_err(),
            BillingError::SezRequiresBuyerGstin
        );
        let resolved = sez.resolve(Some("29SEZAB1234F1Z5"), "33").unwrap();
        assert_eq!(resolved.place_of_supply, "29");
        assert_eq!(resolved.split, GstSplit::ZeroRated);
        let with_igst = details(SupplyType::SezWithIgst)
            .resolve(Some("29SEZAB1234F1Z5"), "33")
            .unwrap();
        assert_eq!(with_igst.split, GstSplit::InterState);
    }

    #[test]
    fn supply_type_codes_round_trip() {
        for supply_type in SupplyType::ALL {
            assert_eq!(SupplyType::from_code(supply_type.code()), Some(supply_type));
        }
        assert_eq!(SupplyType::from_code("bogus"), None);
        assert!(SupplyType::ExportUnderLut.is_export());
        assert!(SupplyType::ExportUnderLut.is_zero_rated());
        assert!(SupplyType::SezWithIgst.charges_igst());
    }
}
