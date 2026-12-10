//! Inter-branch stock transfer requests.

use thiserror::Error;

/// The maximum number of distinct medicines in one transfer.
const MAX_TRANSFER_LINES: usize = 100;
/// The maximum length of transfer notes.
const MAX_NOTES_LENGTH: usize = 500;

/// A stock transfer request failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum TransferError {
    /// The destination branch is missing.
    #[error("choose a destination branch")]
    MissingDestination,
    /// The transfer has no medicine lines.
    #[error("add at least one medicine to the transfer")]
    EmptyTransfer,
    /// The transfer exceeds the supported line count.
    #[error("a transfer can contain at most {max} medicines")]
    TooManyLines {
        /// The maximum accepted line count.
        max: usize,
    },
    /// A line quantity is zero or negative.
    #[error("transfer units must be greater than zero")]
    InvalidUnits,
    /// The same medicine appears more than once.
    #[error("the same medicine can appear only once in a transfer")]
    DuplicateMedicine,
    /// Notes exceed the supported length.
    #[error("transfer notes must be at most {max} characters")]
    NotesTooLong {
        /// The maximum accepted length.
        max: usize,
    },
    /// Source and destination are the same branch.
    #[error("the destination must be a different branch")]
    SameBranch,
    /// A receipt quantity is outside zero..remaining.
    #[error("received units must be between zero and the remaining transfer units")]
    InvalidReceivedUnits,
    /// A partially received transfer cannot be cancelled at the source.
    #[error("a partially received transfer cannot be cancelled")]
    PartiallyReceived,
}

/// One medicine and quantity requested in a transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockTransferLineDraft {
    /// The medicine identity in the sending branch.
    pub medicine_id: String,
    /// Dispensing units to move.
    pub units: i64,
}

/// A request to move stock between two branches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockTransferDraft {
    /// The receiving branch identity.
    pub to_branch_id: String,
    /// Optional transfer notes.
    pub notes: Option<String>,
    /// The medicines and quantities to move.
    pub lines: Vec<StockTransferLineDraft>,
}

impl StockTransferDraft {
    /// Validates a transfer request before stock is touched.
    ///
    /// # Errors
    ///
    /// Returns the first missing or invalid field.
    pub fn validate(&self) -> Result<(), TransferError> {
        if self.to_branch_id.trim().is_empty() {
            return Err(TransferError::MissingDestination);
        }
        if let Some(notes) = self.notes.as_deref() {
            if notes.trim().chars().count() > MAX_NOTES_LENGTH {
                return Err(TransferError::NotesTooLong {
                    max: MAX_NOTES_LENGTH,
                });
            }
        }
        if self.lines.is_empty() {
            return Err(TransferError::EmptyTransfer);
        }
        if self.lines.len() > MAX_TRANSFER_LINES {
            return Err(TransferError::TooManyLines {
                max: MAX_TRANSFER_LINES,
            });
        }
        let mut seen = std::collections::HashSet::with_capacity(self.lines.len());
        for line in &self.lines {
            if line.medicine_id.trim().is_empty() {
                return Err(TransferError::EmptyTransfer);
            }
            if line.units <= 0 {
                return Err(TransferError::InvalidUnits);
            }
            if !seen.insert(line.medicine_id.trim()) {
                return Err(TransferError::DuplicateMedicine);
            }
        }
        Ok(())
    }
}

/// The lifecycle state of a stock transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StockTransferStatus {
    /// Stock left the source and is waiting at the destination.
    InTransit,
    /// The destination received the stock.
    Received,
    /// The source cancelled before receipt and restored the lots.
    Cancelled,
}

impl StockTransferStatus {
    /// Returns the stable database code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::InTransit => "in_transit",
            Self::Received => "received",
            Self::Cancelled => "cancelled",
        }
    }

    /// Reads a status from its stable code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "in_transit" => Some(Self::InTransit),
            "received" => Some(Self::Received),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    /// Returns the display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::InTransit => "In transit",
            Self::Received => "Received",
            Self::Cancelled => "Cancelled",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{StockTransferDraft, StockTransferLineDraft, TransferError};

    fn request() -> StockTransferDraft {
        StockTransferDraft {
            to_branch_id: "branch-2".to_owned(),
            notes: None,
            lines: vec![StockTransferLineDraft {
                medicine_id: "medicine-1".to_owned(),
                units: 4,
            }],
        }
    }

    #[test]
    fn transfer_validation_rejects_empty_duplicate_and_non_positive_lines() {
        assert!(request().validate().is_ok());

        let mut empty = request();
        empty.lines.clear();
        assert_eq!(empty.validate(), Err(TransferError::EmptyTransfer));

        let mut duplicate = request();
        duplicate.lines.push(duplicate.lines[0].clone());
        assert_eq!(duplicate.validate(), Err(TransferError::DuplicateMedicine));

        let mut zero = request();
        zero.lines[0].units = 0;
        assert_eq!(zero.validate(), Err(TransferError::InvalidUnits));

        let mut missing = request();
        missing.to_branch_id = " ".to_owned();
        assert_eq!(missing.validate(), Err(TransferError::MissingDestination));
    }

    #[test]
    fn status_codes_round_trip() {
        use super::StockTransferStatus;
        for status in [
            StockTransferStatus::InTransit,
            StockTransferStatus::Received,
            StockTransferStatus::Cancelled,
        ] {
            assert_eq!(StockTransferStatus::from_code(status.code()), Some(status));
        }
    }
}
