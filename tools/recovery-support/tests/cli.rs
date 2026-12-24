use std::{path::Path, process::Command};

fn run(dir: &Path, args: &[&str], success: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_dzybills-recovery-support"))
        .current_dir(dir)
        .env("DZYBILLS_SUPPORT_DIR", dir)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        success,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn parsing_fails_closed() {
    let d = tempfile::tempdir().unwrap();
    for args in [
        &[][..],
        &["keygen", "extra"],
        &["approve", "r"],
        &["audit"],
        &["inspect", "r", "extra"],
    ] {
        run(d.path(), args, false);
    }
}

#[cfg(not(windows))]
#[test]
fn no_unprotected_fallback() {
    let d = tempfile::tempdir().unwrap();
    run(d.path(), &["keygen"], false);
    assert_eq!(d.path().read_dir().unwrap().count(), 0);
}

#[cfg(windows)]
mod windows {
    use super::*;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use dzybills_storage::{
        recovery_crypto::{unprotect_secret, verify_support_signature},
        support::{ApprovalPayload, RecoveryRequestFile, SupportOperation},
    };
    use serde_json::Value;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    use uuid::Uuid;

    fn request(id: &str) -> RecoveryRequestFile {
        let now = i64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap();
        RecoveryRequestFile {
            version: 1,
            request_id: Uuid::new_v4().to_string(),
            tenant_id: Uuid::new_v4().to_string(),
            installation_id: "a".repeat(32),
            key_id: id.into(),
            challenge: STANDARD.encode([42; 32]),
            created_at: now,
            expires_at: now + 900,
            operation: SupportOperation::Reset {
                user_id: Uuid::new_v4().to_string(),
                username: "synthetic".into(),
                credential_revision: 3,
            },
        }
    }
    const APPROVE: [&str; 8] = [
        "approve",
        "request",
        "--operator",
        "op.test",
        "--expires-in-hours",
        "1",
        "--out",
        "approval",
    ];

    #[test]
    fn protected_key_cannot_be_overwritten_or_loaded_with_inherited_permissions() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let public = run(dir, &["keygen"], true);
        let path = dir.join("signing.dpapi");
        let encrypted = fs::read(&path).unwrap();
        let secret = unprotect_secret(&encrypted).unwrap();
        assert_eq!(secret.len(), 32);
        assert!(!public.contains(&STANDARD.encode(secret)));
        run(dir, &["keygen"], false);
        assert_eq!(encrypted, fs::read(&path).unwrap());
        assert_eq!(public, run(dir, &["show-public-key"], true));
        fs::remove_file(&path).unwrap();
        fs::write(path, encrypted).unwrap();
        run(dir, &["show-public-key"], false);
    }

    #[test]
    fn approvals_round_trip_through_storage_and_audit() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let key: Value = serde_json::from_str(&run(dir, &["keygen"], true)).unwrap();
        let public: [u8; 32] = STANDARD
            .decode(key["public_key"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(key["fingerprint"].as_str().unwrap().len(), 64);
        assert_eq!(
            key["desktop_public_key_hex"],
            public.map(|b| format!("{b:02X}")).join(":")
        );
        let mut r = request(key["key_id"].as_str().unwrap());
        for i in 0..2 {
            if i == 1 {
                r.request_id = Uuid::new_v4().to_string();
                r.operation = SupportOperation::Create {
                    username: "synthetic".into(),
                    display_name: "Test".into(),
                    branch_id: Uuid::new_v4().to_string(),
                    role_codes: vec!["CASHIER".into()],
                };
            }
            fs::write(dir.join("request"), r.canonical_bytes().unwrap()).unwrap();
            let review = run(dir, &["inspect", "request"], true);
            assert!(review.contains("synthetic"));
            assert!(!review.contains(&r.challenge));
            assert!(run(dir, &APPROVE, true).is_empty());
            let output = dir.join("approval");
            let bytes = fs::read(&output).unwrap();
            let file: Value = serde_json::from_slice(&bytes).unwrap();
            let mut p: ApprovalPayload = serde_json::from_value(file["payload"].clone()).unwrap();
            let sig: [u8; 64] = STANDARD
                .decode(file["signature"].as_str().unwrap())
                .unwrap()
                .try_into()
                .unwrap();
            assert!(p.request == r);
            assert_eq!(p.expires_at, r.expires_at);
            p.validate(p.issued_at).unwrap();
            assert_eq!(bytes, p.signed_bytes(&sig).unwrap());
            verify_support_signature(&public, &p.canonical_bytes().unwrap(), &sig).unwrap();
            p.operator_id.push('x');
            assert!(
                verify_support_signature(&public, &p.canonical_bytes().unwrap(), &sig).is_err()
            );
            run(dir, &APPROVE, false);
            assert_eq!(fs::read(&output).unwrap(), bytes);
            fs::remove_file(output).unwrap();
            let log = run(dir, &["audit", "audit.jsonl"], true);
            assert_eq!(log.lines().count(), i + 1);
            assert!(
                log.contains(&p.approval_id)
                    && log.contains(&r.request_id)
                    && log.contains("op.test")
            );
            assert!(!log.contains(&r.challenge) && !log.contains("synthetic"));
        }
    }

    #[test]
    fn rejects_corruption_wrong_key_invalid_options_and_unavailable_audit() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let key: Value = serde_json::from_str(&run(dir, &["keygen"], true)).unwrap();
        let path = dir.join("request");
        fs::write(&path, b"{}").unwrap();
        run(dir, &APPROVE, false);
        run(dir, &["inspect", "request"], false);
        fs::write(&path, request("wrong").canonical_bytes().unwrap()).unwrap();
        run(dir, &APPROVE, false);
        fs::write(
            &path,
            request(key["key_id"].as_str().unwrap())
                .canonical_bytes()
                .unwrap(),
        )
        .unwrap();
        for (index, value) in [
            (3, ""),
            (3, "bad id"),
            (5, "0"),
            (5, "169"),
            (5, "-1"),
            (4, "--operator"),
        ] {
            let mut args = APPROVE;
            args[index] = value;
            run(dir, &args, false);
        }
        fs::create_dir(dir.join("audit.jsonl")).unwrap();
        run(dir, &APPROVE, false);
        assert!(!dir.join("approval").exists());
    }
}
