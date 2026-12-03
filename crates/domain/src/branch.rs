//! Branch and terminal administration.

use thiserror::Error;

/// The maximum length accepted for branch or terminal text fields.
const MAX_TEXT_LENGTH: usize = 200;

/// The maximum length accepted for a terminal code.
const MAX_TERMINAL_CODE_LENGTH: usize = 40;

/// A branch administration rule failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum BranchError {
    /// A required text field was empty.
    #[error("{field} is required")]
    RequiredField {
        /// The field shown to the user.
        field: &'static str,
    },
    /// A text field exceeded the supported length.
    #[error("{field} must be at most {max} characters")]
    FieldTooLong {
        /// The field shown to the user.
        field: &'static str,
        /// The longest accepted value.
        max: usize,
    },
    /// A terminal code contains unsupported characters.
    #[error("terminal code must contain 1-40 letters, digits, hyphens, or slashes")]
    InvalidTerminalCode,
    /// The invoice prefix is too long to leave room for a year and sequence.
    #[error("invoice prefix must contain 1-6 letters, numbers, hyphens, or slashes")]
    InvalidInvoicePrefix,
}

/// The fields needed to create a branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchDraft {
    /// The branch name shown on invoices.
    pub name: String,
    /// The branch street address.
    pub address: String,
    /// The state where the branch operates.
    pub state: String,
    /// The optional branch GSTIN.
    pub gstin: Option<String>,
    /// The optional retail drug licence number.
    pub drug_license_number: Option<String>,
    /// The invoice-series prefix.
    pub invoice_prefix: String,
}

impl BranchDraft {
    /// Validates the branch fields.
    ///
    /// # Errors
    ///
    /// Returns the first missing or invalid field found in the draft.
    pub fn validate(&self) -> Result<(), BranchError> {
        validate_text("branch name", &self.name)?;
        validate_text("branch address", &self.address)?;
        validate_text("state", &self.state)?;
        validate_optional("branch GSTIN", self.gstin.as_deref())?;
        validate_optional("drug licence number", self.drug_license_number.as_deref())?;
        let prefix = self.invoice_prefix.trim();
        let length = prefix.chars().count();
        if !(1..=6).contains(&length)
            || !prefix.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '/')
            })
        {
            return Err(BranchError::InvalidInvoicePrefix);
        }
        Ok(())
    }
}

/// The fields needed to create a terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalDraft {
    /// The terminal name such as `POS 02`.
    pub name: String,
    /// The terminal code such as `POS-02`.
    pub code: String,
}

impl TerminalDraft {
    /// Validates the terminal fields.
    ///
    /// # Errors
    ///
    /// Returns the first missing or invalid field found in the draft.
    pub fn validate(&self) -> Result<(), BranchError> {
        validate_text("terminal name", &self.name)?;
        let code = self.code.trim();
        let length = code.chars().count();
        if !(1..=MAX_TERMINAL_CODE_LENGTH).contains(&length)
            || !code.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '/' | '_')
            })
        {
            return Err(BranchError::InvalidTerminalCode);
        }
        Ok(())
    }
}

fn validate_text(field: &'static str, value: &str) -> Result<(), BranchError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(BranchError::RequiredField { field });
    }
    if trimmed.chars().count() > MAX_TEXT_LENGTH {
        return Err(BranchError::FieldTooLong {
            field,
            max: MAX_TEXT_LENGTH,
        });
    }
    Ok(())
}

fn validate_optional(field: &'static str, value: Option<&str>) -> Result<(), BranchError> {
    let Some(text) = value else {
        return Ok(());
    };
    let trimmed = text.trim();
    if !trimmed.is_empty() && trimmed.chars().count() > MAX_TEXT_LENGTH {
        return Err(BranchError::FieldTooLong {
            field,
            max: MAX_TEXT_LENGTH,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{BranchDraft, BranchError, TerminalDraft};

    fn branch() -> BranchDraft {
        BranchDraft {
            name: "Koyambedu".to_owned(),
            address: "Koyambedu Market, Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: Some("33ABCDE1234F1Z5".to_owned()),
            drug_license_number: Some("TN-20002".to_owned()),
            invoice_prefix: "B2".to_owned(),
        }
    }

    fn terminal() -> TerminalDraft {
        TerminalDraft {
            name: "POS 02".to_owned(),
            code: "POS-02".to_owned(),
        }
    }

    #[test]
    fn a_complete_branch_is_accepted() {
        assert_eq!(branch().validate(), Ok(()));
    }

    #[test]
    fn branches_require_core_fields() {
        let mut draft = branch();
        draft.name = " ".to_owned();
        assert_eq!(
            draft.validate(),
            Err(BranchError::RequiredField {
                field: "branch name"
            })
        );

        let mut draft = branch();
        draft.invoice_prefix = "TOOLONG".to_owned();
        assert_eq!(draft.validate(), Err(BranchError::InvalidInvoicePrefix));

        let mut draft = branch();
        draft.invoice_prefix = "B_2".to_owned();
        assert_eq!(draft.validate(), Err(BranchError::InvalidInvoicePrefix));

        let mut draft = branch();
        draft.state.clear();
        assert_eq!(
            draft.validate(),
            Err(BranchError::RequiredField { field: "state" })
        );
    }

    #[test]
    fn terminals_require_a_name_and_valid_code() {
        assert_eq!(terminal().validate(), Ok(()));

        let mut draft = terminal();
        draft.code = "POS 02".to_owned();
        assert_eq!(draft.validate(), Err(BranchError::InvalidTerminalCode));
    }
}
