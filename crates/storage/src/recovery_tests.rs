use super::{Database, MIGRATOR, StorageError, tests::valid_draft};

#[tokio::test]
async fn recovery_migration_preserves_owner_role_and_business_record() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    for migration in MIGRATOR.iter().filter(|m| m.version < 51) {
        sqlx::raw_sql(&migration.sql).execute(&pool).await.unwrap();
    }
    let db = Database {
        pool,
        pinned_context: None,
    };
    let owner = db.onboard(&valid_draft()).await.unwrap();
    let before: String = sqlx::query_scalar("SELECT password_hash FROM users")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let migration = MIGRATOR
        .iter()
        .find(|m| m.version == 51)
        .expect("missing recovery migration");
    sqlx::raw_sql(&migration.sql)
        .execute(db.pool())
        .await
        .unwrap();
    let user = db.authenticate("owner", OLD).await.unwrap();
    assert_eq!(user.user_id, owner.primary_user_id);
    assert_eq!(user.role_codes, ["OWNER"]);
    assert_eq!(
        db.installation().await.unwrap().unwrap(),
        owner.installation
    );
    let after: (String, i64, i64) = sqlx::query_as(
        "SELECT password_hash, credential_revision, (SELECT count(*) FROM recovery_factors) FROM users",
    ).fetch_one(db.pool()).await.unwrap();
    assert_eq!(after, (before, 0, 0));
    rejected(db.recover_password("owner", CODE, NEW).await);
    db.authenticate("owner", OLD).await.unwrap();
    let support = MIGRATOR
        .iter()
        .find(|m| m.version == 52)
        .expect("missing support migration");
    sqlx::raw_sql(&support.sql)
        .execute(db.pool())
        .await
        .unwrap();
    assert_eq!(db.authenticate("owner", OLD).await.unwrap(), user);
    assert_eq!(
        db.installation().await.unwrap().unwrap(),
        owner.installation
    );
}

const OLD: &str = "correct-horse";
const NEW: &str = "replaced-horse";
const CODE: &str = "1-ABCDEF1234567890ABCDEF1234567890";

async fn fixture() -> (tempfile::TempDir, Database, String) {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::connect(dir.path().join("test.sqlite"))
        .await
        .unwrap();
    let id = db.onboard(&valid_draft()).await.unwrap().primary_user_id;
    // Simulate an unreadable Windows profile. Backup recovery must still work.
    sqlx::query(
        "INSERT INTO recovery_factors(user_id, protected_secret, last_step) VALUES (?, X'01', 0)",
    )
    .bind(&id)
    .execute(db.pool())
    .await
    .unwrap();
    sqlx::query("INSERT INTO recovery_backup_codes(user_id,slot,code_hash) VALUES (?,1,?)")
        .bind(&id)
        .bind(super::recovery_crypto::hash_backup_code(CODE).unwrap())
        .execute(db.pool())
        .await
        .unwrap();
    (dir, db, id)
}

async fn count(db: &Database, query: &str) -> i64 {
    sqlx::query_scalar(query)
        .fetch_one(db.pool())
        .await
        .unwrap()
}

fn rejected<T>(result: Result<T, StorageError>) {
    assert!(matches!(result, Err(StorageError::RecoveryRejected)));
}

#[tokio::test]
async fn reset_rolls_back_on_audit_failure_then_consumes_once() {
    let (_dir, db, id) = fixture().await;
    sqlx::raw_sql("INSERT INTO mobile_devices(id,tenant_id,branch_id,terminal_id,name,token_hash,expires_at,created_at)
        SELECT 'phone',b.tenant_id,b.id,t.id,'phone','hash',9999999999,1 FROM branches b JOIN terminals t ON t.branch_id=b.id;
        CREATE TRIGGER fail_reset BEFORE INSERT ON audit_logs BEGIN SELECT RAISE(ABORT,'failed audit'); END;")
        .execute(db.pool()).await.unwrap();
    assert!(matches!(
        db.recover_password("owner", CODE, NEW).await,
        Err(StorageError::Database(_))
    ));
    db.authenticate("owner", OLD).await.unwrap();
    assert_eq!(count(&db, "SELECT credential_revision FROM users").await, 0);
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM mobile_devices WHERE revoked_at IS NULL"
        )
        .await,
        1
    );
    sqlx::query("DROP TRIGGER fail_reset")
        .execute(db.pool())
        .await
        .unwrap();
    assert!(db.recover_password("owner", CODE, "short").await.is_err());
    db.set_user_active(&id, false, None).await.unwrap();
    rejected(db.recover_password("owner", CODE, NEW).await);
    assert_eq!(count(&db, "SELECT is_active FROM users").await, 0);
    db.set_user_active(&id, true, None).await.unwrap();
    let rev = count(&db, "SELECT credential_revision FROM users").await;
    db.recover_password(" OWNER ", CODE, NEW).await.unwrap();
    rejected(db.recover_password("owner", CODE, OLD).await);
    assert_eq!(
        db.authenticate("owner", NEW).await.unwrap().role_codes,
        ["OWNER"]
    );
    assert_eq!(
        count(&db, "SELECT credential_revision FROM users").await,
        rev + 1
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM mobile_devices WHERE revoked_at IS NULL"
        )
        .await,
        0
    );
    db.change_user_password(&id, OLD, None).await.unwrap();
    assert_eq!(
        count(&db, "SELECT credential_revision FROM users").await,
        rev + 2
    );
}

#[tokio::test]
async fn shared_reset_rejects_wrong_tenant_and_stale_revision() {
    let (_dir, db, id) = fixture().await;
    let tenant = db.installation().await.unwrap().unwrap().tenant_id;
    db.change_user_password(&id, NEW, None).await.unwrap();
    for (tenant, revision) in [("other", 1), (tenant.as_str(), 0)] {
        let mut tx = db.pool().begin().await.unwrap();
        rejected(super::recovery::reset_credentials(&mut tx, tenant, &id, revision, OLD, 1).await);
        tx.rollback().await.unwrap();
    }
    db.authenticate("owner", NEW).await.unwrap();
}

#[tokio::test]
async fn concurrent_backup_reset_has_one_winner() {
    let (dir, db, _) = fixture().await;
    let other = Database::connect_existing(dir.path().join("test.sqlite"))
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        db.recover_password("owner", CODE, NEW),
        other.recover_password("owner", CODE, NEW)
    );
    assert!(matches!(
        (a, b),
        (Ok(()), Err(StorageError::RecoveryRejected))
            | (Err(StorageError::RecoveryRejected), Ok(()))
    ));
    assert_eq!(count(&db, "SELECT credential_revision FROM users").await, 1);
}

#[tokio::test]
async fn generic_failures_persist_by_username_and_installation() {
    let (dir, db, _) = fixture().await;
    rejected(db.recover_password(" Missing ", CODE, NEW).await);
    rejected(db.recover_password("missing", "123456", NEW).await);
    rejected(
        db.recover_password("owner", "1-FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF", NEW)
            .await,
    );
    for _ in 0..4 {
        rejected(db.recover_password(" OWNER ", "123456", NEW).await);
    }
    db.pool().close().await;
    let db = Database::connect_existing(dir.path().join("test.sqlite"))
        .await
        .unwrap();
    assert_eq!(
        count(
            &db,
            "SELECT failures FROM recovery_attempts WHERE scope='user:missing'"
        )
        .await,
        2
    );
    assert_eq!(
        count(
            &db,
            "SELECT failures FROM recovery_attempts WHERE scope='installation'"
        )
        .await,
        7
    );
    rejected(db.recover_password("owner", CODE, NEW).await);
    sqlx::query("DELETE FROM recovery_attempts WHERE scope='user:owner'")
        .execute(db.pool())
        .await
        .unwrap();
    for n in 0..23 {
        rejected(
            db.recover_password(&format!("missing{n}"), "123456", NEW)
                .await,
        );
    }
    rejected(db.recover_password("owner", CODE, NEW).await);
    sqlx::query("UPDATE recovery_attempts SET last_failure=0")
        .execute(db.pool())
        .await
        .unwrap();
    db.recover_password("owner", CODE, NEW).await.unwrap();
}

#[tokio::test]
async fn factor_changes_require_password_and_revoke_old_codes() {
    let (_dir, db, id) = fixture().await;
    rejected(db.begin_recovery_enrollment(&id, NEW).await);
    rejected(db.replace_backup_codes(&id, NEW).await);
    rejected(db.disable_recovery(&id, NEW).await);
    let codes = db.replace_backup_codes(&id, OLD).await.unwrap();
    rejected(db.recover_password("owner", CODE, NEW).await);
    db.recover_password("owner", &codes[0], NEW).await.unwrap();
    db.disable_recovery(&id, NEW).await.unwrap();
    rejected(db.recover_password("owner", &codes[1], OLD).await);
    rejected(db.replace_backup_codes(&id, NEW).await);
    assert_eq!(
        count(&db, "SELECT count(*) FROM recovery_backup_codes").await,
        0
    );
}

#[cfg(windows)]
#[tokio::test]
async fn expired_or_invalidated_pending_enrollment_cannot_replace_active_factors() {
    let (_dir, db, id) = fixture().await;
    db.begin_recovery_enrollment(&id, OLD).await.unwrap();
    sqlx::query("UPDATE recovery_pending SET expires_at=0")
        .execute(db.pool())
        .await
        .unwrap();
    rejected(db.confirm_recovery_enrollment(&id, "123456").await);
    db.begin_recovery_enrollment(&id, OLD).await.unwrap();
    db.change_user_password(&id, NEW, None).await.unwrap();
    assert_eq!(count(&db, "SELECT count(*) FROM recovery_pending").await, 0);
    db.recover_password("owner", CODE, OLD).await.unwrap();
}

#[cfg(windows)]
#[tokio::test]
async fn enrollment_confirmation_cancellation_replay_and_secret_storage() {
    use super::recovery_crypto::{totp_for_secret, unprotect_secret};
    let (_dir, db, id) = fixture().await;
    db.begin_recovery_enrollment(&id, OLD).await.unwrap();
    db.cancel_recovery_enrollment(&id).await.unwrap();
    db.cancel_recovery_enrollment(&id).await.unwrap();
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM audit_logs WHERE event_type='recovery.cancelled'"
        )
        .await,
        1
    );
    assert_eq!(count(&db, "SELECT count(*) FROM recovery_pending").await, 0);
    assert_eq!(
        count(&db, "SELECT count(*) FROM recovery_backup_codes").await,
        1
    );
    let setup = db.begin_recovery_enrollment(&id, OLD).await.unwrap();
    rejected(db.confirm_recovery_enrollment(&id, "invalid").await);
    let blob: Vec<u8> = sqlx::query_scalar("SELECT protected_secret FROM recovery_pending")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let secret = unprotect_secret(&blob).unwrap();
    assert!(blob != secret);
    let totp = totp_for_secret(&secret, "owner").unwrap();
    assert!(setup.manual_key == totp.get_secret_base32());
    assert!(setup.otpauth_uri == totp.get_url());
    let now = u64::try_from(super::current_timestamp().unwrap()).unwrap();
    let code = totp.generate(now);
    let codes = db.confirm_recovery_enrollment(&id, &code).await.unwrap();
    rejected(db.confirm_recovery_enrollment(&id, &code).await);
    rejected(db.recover_password("owner", &code, NEW).await);
    rejected(db.recover_password("owner", CODE, NEW).await);
    db.begin_recovery_enrollment(&id, OLD).await.unwrap();
    db.recover_password("owner", &totp.generate(now + 30), NEW)
        .await
        .unwrap();
    assert_eq!(count(&db, "SELECT count(*) FROM recovery_pending").await, 0);
    let hashes: Vec<String> = sqlx::query_scalar("SELECT code_hash FROM recovery_backup_codes")
        .fetch_all(db.pool())
        .await
        .unwrap();
    assert_eq!(codes.len(), hashes.len());
    assert!(hashes.iter().all(|hash| hash.starts_with("$argon2")));
    let audit: Vec<String> = sqlx::query_scalar(
        "SELECT event_type || payload_json FROM audit_logs WHERE event_type LIKE 'recovery.%'",
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    assert!(audit.len() >= 8);
    for value in [OLD, NEW, &setup.manual_key, &code, &codes[0]] {
        assert!(audit.iter().all(|row| !row.contains(value)));
    }
}

#[tokio::test]
async fn first_setup_cannot_issue_codes_or_reset_before_confirmation() {
    let (_dir, db, id) = fixture().await;
    db.disable_recovery(&id, OLD).await.unwrap();
    let result = db.begin_recovery_enrollment(&id, OLD).await;
    #[cfg(windows)]
    {
        result.unwrap();
        assert_eq!(count(&db, "SELECT count(*) FROM recovery_pending").await, 1);
    }
    #[cfg(not(windows))]
    {
        assert!(matches!(result, Err(StorageError::RecoveryUnavailable)));
        assert_eq!(count(&db, "SELECT count(*) FROM recovery_pending").await, 0);
    }
    rejected(db.replace_backup_codes(&id, OLD).await);
    rejected(db.recover_password("owner", CODE, NEW).await);
    assert_eq!(count(&db, "SELECT count(*) FROM recovery_factors").await, 0);
    assert_eq!(
        count(&db, "SELECT count(*) FROM recovery_backup_codes").await,
        0
    );
    db.cancel_recovery_enrollment(&id).await.unwrap();
    db.authenticate("owner", OLD).await.unwrap();
}
