mod common;

use dzybills_cloud::{CloudError, CloudStore};
use dzybills_domain::DeviceCredentials;

fn credentials() -> DeviceCredentials {
    DeviceCredentials {
        device_id: "device-a".into(),
        secret: "synthetic-test-secret-32-bytes-long".into(),
        scope: common::scope(),
    }
}

#[tokio::test]
async fn opaque_auth_succeeds_hashes_credentials_and_expires_at_the_boundary() {
    let store = CloudStore::in_memory().await.unwrap();
    let credentials = credentials();
    store.provision_device(&credentials).await.unwrap();
    let token = store.issue_token(&credentials, 100).await.unwrap();
    assert_eq!(token.expires_in, 3600);
    assert_ne!(token.access_token, credentials.secret);
    let authenticated = store.authenticate(&token.access_token, 3699).await.unwrap();
    assert_eq!(authenticated, common::scope());
    store
        .push(&authenticated, &[common::invoice()], 3699)
        .await
        .unwrap();
    assert!(matches!(
        store.authenticate(&token.access_token, 3700).await,
        Err(CloudError::Unauthorized)
    ));
    let hash: Vec<u8> = sqlx::query_scalar("SELECT secret_hash FROM cloud_devices")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_ne!(hash, credentials.secret.as_bytes());
    let hash: Vec<u8> = sqlx::query_scalar("SELECT token_hash FROM cloud_sessions")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_ne!(hash, token.access_token.as_bytes());
}

#[tokio::test]
async fn auth_rejects_unknown_wrong_secret_scope_and_revoked_devices() {
    let store = CloudStore::in_memory().await.unwrap();
    let good = credentials();
    store.provision_device(&good).await.unwrap();
    let mut bad = good.clone();
    bad.secret = "wrong".into();
    assert!(matches!(
        store.issue_token(&bad, 100).await,
        Err(CloudError::Unauthorized)
    ));
    bad = good.clone();
    bad.device_id = "unknown".into();
    assert!(matches!(
        store.issue_token(&bad, 100).await,
        Err(CloudError::Unauthorized)
    ));
    for field in 0..3 {
        bad = good.clone();
        match field {
            0 => bad.scope.tenant_id = "other".into(),
            1 => bad.scope.branch_id = "other".into(),
            _ => bad.scope.terminal_id = "other".into(),
        }
        assert!(matches!(
            store.issue_token(&bad, 100).await,
            Err(CloudError::Forbidden)
        ));
    }
    assert!(matches!(
        store.authenticate("unrecognized", 100).await,
        Err(CloudError::Unauthorized)
    ));
    let token = store.issue_token(&good, 100).await.unwrap();
    sqlx::query("UPDATE cloud_devices SET is_active = 0")
        .execute(store.pool())
        .await
        .unwrap();
    assert!(matches!(
        store.authenticate(&token.access_token, 101).await,
        Err(CloudError::Unauthorized)
    ));
    assert!(matches!(
        store.issue_token(&good, 101).await,
        Err(CloudError::Unauthorized)
    ));
}

#[tokio::test]
async fn changing_device_scope_invalidates_existing_sessions() {
    let store = CloudStore::in_memory().await.unwrap();
    store.provision_device(&credentials()).await.unwrap();
    let token = store.issue_token(&credentials(), 100).await.unwrap();
    sqlx::query("UPDATE cloud_devices SET branch_id = 'changed'")
        .execute(store.pool())
        .await
        .unwrap();
    assert!(matches!(
        store.authenticate(&token.access_token, 101).await,
        Err(CloudError::Unauthorized)
    ));
}
