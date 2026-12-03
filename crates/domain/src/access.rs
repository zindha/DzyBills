//! Roles, permissions, and user account rules.

use core::fmt::{self, Display, Formatter};

use thiserror::Error;

/// The maximum length accepted for user text fields.
const MAX_TEXT_LENGTH: usize = 120;

/// A user administration rule failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum AccessError {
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
    /// A password did not meet the local minimum.
    #[error("password must contain at least 8 characters")]
    PasswordTooShort,
    /// A username contains unsupported characters.
    #[error("username must contain 3-40 lowercase letters, digits, dots, or underscores")]
    InvalidUsername,
    /// A user was submitted without any role.
    #[error("assign at least one role to the user")]
    NoRoles,
    /// The same role appears more than once.
    #[error("each role can be assigned only once")]
    DuplicateRole,
}

/// The duties a user may hold in a pharmacy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    /// Full control of the tenant and branch setup.
    Owner,
    /// Dispensing and ledger sign-off duties.
    Pharmacist,
    /// Billing and counter duties.
    Cashier,
    /// Stock, purchasing, and reporting duties.
    Manager,
    /// Read-only audit review duties.
    Auditor,
}

impl Role {
    /// Every role in the system.
    pub const ALL: [Self; 5] = [
        Self::Owner,
        Self::Pharmacist,
        Self::Cashier,
        Self::Manager,
        Self::Auditor,
    ];

    /// Returns the stable code stored in the database.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Owner => "OWNER",
            Self::Pharmacist => "PHARMACIST",
            Self::Cashier => "CASHIER",
            Self::Manager => "MANAGER",
            Self::Auditor => "AUDITOR",
        }
    }

    /// Returns the label shown to pharmacy staff.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Owner => "Owner",
            Self::Pharmacist => "Pharmacist",
            Self::Cashier => "Cashier",
            Self::Manager => "Manager",
            Self::Auditor => "Auditor",
        }
    }

    /// Reads a role from its stable code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim() {
            "OWNER" => Some(Self::Owner),
            "PHARMACIST" => Some(Self::Pharmacist),
            "CASHIER" => Some(Self::Cashier),
            "MANAGER" => Some(Self::Manager),
            "AUDITOR" => Some(Self::Auditor),
            _ => None,
        }
    }
}

impl Display for Role {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// A capability that a screen or operation can require.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    /// Issue bills and process customer returns.
    Bill,
    /// Manage the medicine master, batches, and stock audits.
    ManageInventory,
    /// Record supplier orders and payments.
    Purchase,
    /// Sign off the pharmacist daily ledger.
    SignLedger,
    /// View GST, sales, and register reports.
    ViewReports,
    /// Create branches, terminals, and users.
    Administer,
    /// Review the immutable audit trail.
    Audit,
    /// Exchange local outbox events and resolve sync conflicts.
    Sync,
}

impl Permission {
    /// Returns the stable code for the permission.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Bill => "bill",
            Self::ManageInventory => "manage_inventory",
            Self::Purchase => "purchase",
            Self::SignLedger => "sign_ledger",
            Self::ViewReports => "view_reports",
            Self::Administer => "administer",
            Self::Audit => "audit",
            Self::Sync => "sync",
        }
    }
}

impl Role {
    /// Reports whether the role grants a capability.
    #[must_use]
    pub const fn permits(self, permission: Permission) -> bool {
        match self {
            Self::Owner => true,
            Self::Pharmacist => matches!(
                permission,
                Permission::Bill
                    | Permission::ManageInventory
                    | Permission::SignLedger
                    | Permission::ViewReports
            ),
            Self::Cashier => matches!(permission, Permission::Bill | Permission::ViewReports),
            Self::Manager => matches!(
                permission,
                Permission::Bill
                    | Permission::ManageInventory
                    | Permission::Purchase
                    | Permission::ViewReports
                    | Permission::Administer
                    | Permission::Sync
            ),
            Self::Auditor => matches!(permission, Permission::Audit),
        }
    }
}

/// Reports whether any of the given role codes grants a capability.
#[must_use]
pub fn permits_any(role_codes: &[String], permission: Permission) -> bool {
    role_codes
        .iter()
        .filter_map(|code| Role::from_code(code))
        .any(|role| role.permits(permission))
}

/// The fields needed to create a local user account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserDraft {
    /// The login username.
    pub username: String,
    /// The display name shown in the app.
    pub display_name: String,
    /// The initial password before hashing.
    pub password: String,
    /// The roles to assign.
    pub role_codes: Vec<String>,
}

impl UserDraft {
    /// Validates the user fields.
    ///
    /// # Errors
    ///
    /// Returns the first missing or invalid field found in the draft.
    pub fn validate(&self) -> Result<(), AccessError> {
        let username = self.username.trim().to_lowercase();
        if !(3..=40).contains(&username.len())
            || !username.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_')
            })
        {
            return Err(AccessError::InvalidUsername);
        }

        require_text("display name", &self.display_name)?;
        if self.password.chars().count() < 8 {
            return Err(AccessError::PasswordTooShort);
        }

        if self.role_codes.is_empty() {
            return Err(AccessError::NoRoles);
        }
        let mut seen = std::collections::HashSet::with_capacity(self.role_codes.len());
        for code in &self.role_codes {
            if Role::from_code(code).is_none() {
                return Err(AccessError::InvalidUsername);
            }
            if !seen.insert(code.trim()) {
                return Err(AccessError::DuplicateRole);
            }
        }

        Ok(())
    }
}

/// Validates a replacement password.
///
/// # Errors
///
/// Returns [`AccessError::PasswordTooShort`] when the password is too short.
pub fn validate_password_change(password: &str) -> Result<(), AccessError> {
    if password.chars().count() < 8 {
        return Err(AccessError::PasswordTooShort);
    }
    Ok(())
}

fn require_text(field: &'static str, value: &str) -> Result<(), AccessError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(AccessError::RequiredField { field });
    }
    if trimmed.chars().count() > MAX_TEXT_LENGTH {
        return Err(AccessError::FieldTooLong {
            field,
            max: MAX_TEXT_LENGTH,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{AccessError, Permission, Role, UserDraft, permits_any, validate_password_change};

    fn draft() -> UserDraft {
        UserDraft {
            username: "cashier.one".to_owned(),
            display_name: "Meena".to_owned(),
            password: "correct-horse".to_owned(),
            role_codes: vec!["CASHIER".to_owned()],
        }
    }

    #[test]
    fn a_complete_user_draft_is_accepted() {
        assert_eq!(draft().validate(), Ok(()));
    }

    #[test]
    fn usernames_are_normalized_and_validated() {
        let mut user = draft();
        user.username = "ab".to_owned();
        assert_eq!(user.validate(), Err(AccessError::InvalidUsername));

        user.username = "Cashier One".to_owned();
        assert_eq!(user.validate(), Err(AccessError::InvalidUsername));

        user.username = "  cashier.one  ".to_owned();
        assert_eq!(user.validate(), Ok(()));
    }

    #[test]
    fn users_need_a_display_name_password_and_role() {
        let mut user = draft();
        user.display_name = " ".to_owned();
        assert_eq!(
            user.validate(),
            Err(AccessError::RequiredField {
                field: "display name"
            })
        );

        let mut user = draft();
        user.password = "short".to_owned();
        assert_eq!(user.validate(), Err(AccessError::PasswordTooShort));

        let mut user = draft();
        user.role_codes.clear();
        assert_eq!(user.validate(), Err(AccessError::NoRoles));

        let mut user = draft();
        user.role_codes.push("CASHIER".to_owned());
        assert_eq!(user.validate(), Err(AccessError::DuplicateRole));
    }

    #[test]
    fn roles_map_to_the_expected_permissions() {
        assert!(Role::Owner.permits(Permission::Administer));
        assert!(Role::Owner.permits(Permission::SignLedger));

        assert!(Role::Cashier.permits(Permission::Bill));
        assert!(!Role::Cashier.permits(Permission::ManageInventory));
        assert!(!Role::Cashier.permits(Permission::SignLedger));
        assert!(!Role::Cashier.permits(Permission::Administer));

        assert!(Role::Pharmacist.permits(Permission::SignLedger));
        assert!(!Role::Pharmacist.permits(Permission::Purchase));
        assert!(!Role::Pharmacist.permits(Permission::Administer));

        assert!(Role::Manager.permits(Permission::Purchase));
        assert!(Role::Manager.permits(Permission::Administer));
        assert!(Role::Manager.permits(Permission::Sync));
        assert!(!Role::Manager.permits(Permission::SignLedger));

        assert!(Role::Auditor.permits(Permission::Audit));
        assert!(!Role::Auditor.permits(Permission::Administer));
        assert!(!Role::Auditor.permits(Permission::ViewReports));
        assert!(!Role::Auditor.permits(Permission::Sync));
    }

    #[test]
    fn any_matching_role_grants_a_permission() {
        let codes = vec!["CASHIER".to_owned(), "PHARMACIST".to_owned()];
        assert!(permits_any(&codes, Permission::SignLedger));
        assert!(permits_any(&codes, Permission::Bill));
        assert!(!permits_any(&codes, Permission::Administer));
        assert!(!permits_any(&[], Permission::Bill));
    }

    #[test]
    fn role_codes_round_trip() {
        for role in Role::ALL {
            assert_eq!(Role::from_code(role.code()), Some(role));
        }
        assert_eq!(Role::from_code("unknown"), None);
    }

    #[test]
    fn password_changes_enforce_the_minimum() {
        assert_eq!(validate_password_change("long-enough"), Ok(()));
        assert_eq!(
            validate_password_change("short"),
            Err(AccessError::PasswordTooShort)
        );
    }
}
