//! Tenant-scoped audit trail search and export.

use core::fmt::Write as _;

use dzybills_domain::{BusinessDate, Permission};
use sqlx::Row;

use super::{Database, StorageError};

/// Optional criteria for searching a tenant's audit history.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditFilter {
    /// Exact actor user identity.
    pub actor_user_id: Option<String>,
    /// Exact event/action code.
    pub action: Option<String>,
    /// Exact entity type.
    pub entity_type: Option<String>,
    /// Exact entity identity.
    pub entity_id: Option<String>,
    /// Inclusive first business date.
    pub from: Option<BusinessDate>,
    /// Inclusive last business date.
    pub to: Option<BusinessDate>,
}

/// One immutable audit history entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    /// Audit row identity.
    pub id: String,
    /// Branch identity.
    pub branch_id: String,
    /// Branch display name.
    pub branch_name: String,
    /// Acting user identity, when available.
    pub actor_user_id: Option<String>,
    /// Acting user's display name, when available.
    pub actor_name: Option<String>,
    /// Stable event/action code.
    pub action: String,
    /// Entity kind.
    pub entity_type: String,
    /// Entity identity.
    pub entity_id: String,
    /// Event timestamp in Unix seconds.
    pub occurred_at: i64,
    /// Human-readable local timestamp.
    pub occurred_at_local: String,
    /// Event payload JSON.
    pub payload_json: String,
}

impl Database {
    /// Searches audit rows within the active tenant.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without audit access and a database
    /// error when the search cannot be run.
    pub async fn audit_entries(
        &self,
        filter: &AuditFilter,
        actor_user_id: Option<&str>,
    ) -> Result<Vec<AuditEntry>, StorageError> {
        self.require_permission(actor_user_id, Permission::Audit)
            .await?;
        let context = self.branch_context().await?;
        if filter
            .from
            .zip(filter.to)
            .is_some_and(|(from, to)| from > to)
        {
            return Err(dzybills_domain::ReportError::ReversedDateRange.into());
        }
        let actor = normalized_filter(filter.actor_user_id.as_deref());
        let action = normalized_filter(filter.action.as_deref());
        let entity_type = normalized_filter(filter.entity_type.as_deref());
        let entity_id = normalized_filter(filter.entity_id.as_deref());
        let from = filter.from.map(BusinessDate::to_iso);
        let to = filter.to.map(BusinessDate::to_iso);
        let rows = sqlx::query(
            "SELECT a.id, a.branch_id, b.name AS branch_name, a.actor_user_id,
                    u.display_name AS actor_name, a.event_type, a.entity_type,
                    a.entity_id, a.occurred_at,
                    datetime(a.occurred_at, 'unixepoch', 'localtime') AS occurred_at_local,
                    a.payload_json
             FROM audit_logs a
             JOIN branches b ON b.id = a.branch_id AND b.tenant_id = a.tenant_id
             LEFT JOIN users u ON u.id = a.actor_user_id AND u.tenant_id = a.tenant_id
             WHERE a.tenant_id = ?
               AND (? IS NULL OR a.actor_user_id = ?)
               AND (? IS NULL OR a.event_type = ?)
               AND (? IS NULL OR a.entity_type = ?)
               AND (? IS NULL OR a.entity_id = ?)
               AND (? IS NULL OR date(a.occurred_at, 'unixepoch', 'localtime') >= ?)
               AND (? IS NULL OR date(a.occurred_at, 'unixepoch', 'localtime') <= ?)
             ORDER BY a.occurred_at DESC, a.id DESC LIMIT 2000",
        )
        .bind(&context.tenant_id)
        .bind(&actor)
        .bind(&actor)
        .bind(&action)
        .bind(&action)
        .bind(&entity_type)
        .bind(&entity_type)
        .bind(&entity_id)
        .bind(&entity_id)
        .bind(&from)
        .bind(&from)
        .bind(&to)
        .bind(&to)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(AuditEntry {
                    id: row.try_get("id")?,
                    branch_id: row.try_get("branch_id")?,
                    branch_name: row.try_get("branch_name")?,
                    actor_user_id: row.try_get("actor_user_id")?,
                    actor_name: row.try_get("actor_name")?,
                    action: row.try_get("event_type")?,
                    entity_type: row.try_get("entity_type")?,
                    entity_id: row.try_get("entity_id")?,
                    occurred_at: row.try_get("occurred_at")?,
                    occurred_at_local: row.try_get("occurred_at_local")?,
                    payload_json: row.try_get("payload_json")?,
                })
            })
            .collect()
    }
}

/// Renders audit events as a CSV file.
#[must_use]
pub fn audit_entries_csv(entries: &[AuditEntry]) -> String {
    let mut csv = String::new();
    let _ = writeln!(
        csv,
        "Timestamp,Branch,Actor,Action,Entity type,Entity id,Payload"
    );
    for entry in entries {
        let _ = writeln!(
            csv,
            "{},{},{},{},{},{},{}",
            entry.occurred_at,
            csv_field(&entry.branch_name),
            csv_field(entry.actor_name.as_deref().unwrap_or("System")),
            csv_field(&entry.action),
            csv_field(&entry.entity_type),
            csv_field(&entry.entity_id),
            csv_field(&entry.payload_json)
        );
    }
    csv
}

fn normalized_filter(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn csv_field(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{Permission, Role};

    use super::{AuditFilter, Database, audit_entries_csv};
    use crate::{OnboardingDraft, StorageError};

    fn draft() -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: "Audit Pharmacy".to_owned(),
            proprietor_name: "Owner".to_owned(),
            address: "Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: None,
            drug_license_number: None,
            pharmacist_name: "Pharmacist".to_owned(),
            pharmacist_registration_number: "TN-1".to_owned(),
            invoice_prefix: "A".to_owned(),
            username: "owner".to_owned(),
            password: "correct-horse".to_owned(),
        }
    }

    async fn db() -> (tempfile::TempDir, Database, String) {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::connect(dir.path().join("audit.sqlite"))
            .await
            .unwrap();
        let owner = db.onboard(&draft()).await.unwrap().primary_user_id;
        (dir, db, owner)
    }

    #[tokio::test]
    async fn audit_filters_are_permission_gated_and_auditor_is_read_only() {
        let (_dir, db, owner) = db().await;
        let auditor = db
            .create_user(
                &dzybills_domain::UserDraft {
                    username: "read.audit".to_owned(),
                    display_name: "Auditor".to_owned(),
                    password: "correct-horse".to_owned(),
                    role_codes: vec![Role::Auditor.code().to_owned()],
                },
                Some(&owner),
            )
            .await
            .unwrap();
        assert!(auditor.permits(Permission::Audit));
        assert!(!auditor.permits(Permission::Administer));
        assert!(matches!(
            db.create_branch(
                &dzybills_domain::BranchDraft {
                    name: "Unauthorized".to_owned(),
                    address: "Chennai".to_owned(),
                    state: "Tamil Nadu".to_owned(),
                    gstin: None,
                    drug_license_number: None,
                    invoice_prefix: "B".to_owned(),
                },
                &dzybills_domain::TerminalDraft {
                    name: "POS".to_owned(),
                    code: "POS".to_owned(),
                },
                Some(&auditor.id),
            )
            .await,
            Err(StorageError::Forbidden)
        ));
        assert!(matches!(
            db.create_user(
                &dzybills_domain::UserDraft {
                    username: "auditor.created".to_owned(),
                    display_name: "Unauthorized user".to_owned(),
                    password: "correct-horse".to_owned(),
                    role_codes: vec![Role::Cashier.code().to_owned()],
                },
                Some(&auditor.id),
            )
            .await,
            Err(StorageError::Forbidden)
        ));
        let today = db.business_date().await.unwrap();
        let filter = AuditFilter {
            actor_user_id: Some(owner.clone()),
            action: Some("USER_CREATED".to_owned()),
            entity_type: Some("user".to_owned()),
            entity_id: Some(auditor.id.clone()),
            from: Some(today),
            to: Some(today),
        };
        let rows = db.audit_entries(&filter, Some(&auditor.id)).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].actor_user_id.as_deref(), Some(owner.as_str()));
        assert_eq!(rows[0].action, "USER_CREATED");
        let csv = audit_entries_csv(&rows);
        assert!(csv.starts_with("Timestamp,Branch,Actor,Action,Entity type,Entity id,Payload\n"));
        assert!(csv.contains("USER_CREATED"));
        assert_eq!(
            db.audit_entries(&filter, Some(&owner)).await.unwrap().len(),
            1
        );

        assert!(matches!(
            db.audit_entries(&AuditFilter::default(), Some("not-a-user"))
                .await,
            Err(StorageError::Forbidden)
        ));
    }

    #[tokio::test]
    async fn audit_search_excludes_other_tenants() {
        let (_dir, db, owner) = db().await;
        sqlx::query(
            "INSERT INTO tenants (id, name, proprietor_name, created_at, updated_at)
             VALUES ('foreign-tenant', 'Foreign pharmacy', 'Foreign owner', 0, 0)",
        )
        .execute(&db.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO branches
                (id, tenant_id, name, code, address, state, invoice_prefix, created_at, updated_at)
             VALUES ('foreign-branch', 'foreign-tenant', 'Foreign branch', 'MAIN',
                     'Elsewhere', 'Tamil Nadu', 'X', 0, 0)",
        )
        .execute(&db.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO audit_logs
                (id, tenant_id, branch_id, event_type, entity_type, entity_id,
                 occurred_at, payload_json)
             VALUES ('foreign-audit', 'foreign-tenant', 'foreign-branch',
                     'FOREIGN_EVENT', 'user', 'foreign-user', 0, '{}')",
        )
        .execute(&db.pool)
        .await
        .unwrap();

        let rows = db
            .audit_entries(
                &AuditFilter {
                    action: Some("FOREIGN_EVENT".to_owned()),
                    ..AuditFilter::default()
                },
                Some(&owner),
            )
            .await
            .unwrap();
        assert!(rows.is_empty());
    }

    #[tokio::test]
    async fn each_user_admin_action_writes_one_audit_entry() {
        let (_dir, db, owner) = db().await;
        let user = db
            .create_user(
                &dzybills_domain::UserDraft {
                    username: "staff.one".to_owned(),
                    display_name: "Staff".to_owned(),
                    password: "correct-horse".to_owned(),
                    role_codes: vec![Role::Cashier.code().to_owned()],
                },
                Some(&owner),
            )
            .await
            .unwrap();
        db.set_user_roles(&user.id, &[Role::Auditor.code().to_owned()], Some(&owner))
            .await
            .unwrap();
        db.set_user_active(&user.id, false, Some(&owner))
            .await
            .unwrap();
        db.set_user_active(&user.id, true, Some(&owner))
            .await
            .unwrap();
        db.change_user_password(&user.id, "another-password", Some(&owner))
            .await
            .unwrap();
        for action in [
            "USER_CREATED",
            "USER_ROLES_CHANGED",
            "USER_DEACTIVATED",
            "USER_ACTIVATED",
            "USER_PASSWORD_RESET",
        ] {
            let rows = db
                .audit_entries(
                    &AuditFilter {
                        action: Some(action.to_owned()),
                        entity_id: Some(user.id.clone()),
                        ..AuditFilter::default()
                    },
                    Some(&owner),
                )
                .await
                .unwrap();
            assert_eq!(rows.len(), 1, "{action} should write one audit row");
        }
    }
}
