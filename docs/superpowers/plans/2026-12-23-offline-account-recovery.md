# Offline Account Recovery Implementation Plan

> **For agentic workers:** Use the executing-plans skill to implement this plan task-by-task with verification checkpoints. Keep each task reviewable and preserve unrelated workspace changes.

**Goal:** Add zero-service-cost offline password recovery for shop users and tenant-scoped shop administration, plus signed, account-specific DzyBills support approvals for user creation and password reset.

**Architecture:** Put recovery state transitions and validation in `dzybills-storage`, with schema migrations and atomic SQLite transactions. Keep TOTP and support-approval signature handling in focused storage modules, protect Windows TOTP secrets with DPAPI, and implement a separate support CLI that never ships its signing secret to shops. Add Slint flows and callbacks in the existing desktop UI; each support operation is bound to an enrolled installation, pending challenge, account, and expiry.

**Tech Stack:** Rust 2024 / rust-version 1.85; SQLite and SQLx 0.8 migrations; existing Argon2 and Windows `windows-sys` 0.59 DPAPI; `totp-rs` 5.7.2 RFC 6238; Ed25519-Dalek 2.x; existing `qrcode` 0.15; Slint 1.9.2; Tokio; existing workspace test conventions.

**Spec:** `docs/superpowers/specs/2026-12-23-offline-account-recovery-design.md`

## Global Constraints

- Recovery must work fully offline and add no recurring service, SMS, or email cost.
- Never embed a DzyBills support signing secret or universal password in a shop installation.
- A reset changes a password only; it cannot activate an account, change roles, or cross tenant boundaries.
- TOTP secrets must be Windows-user protected; fail enrollment if protection is unavailable.
- Store backup codes only as Argon2 hashes; disclose generated values once.
- Recovery verifications, resets, enrollment, revocation, and support approvals must be auditable without logging secrets.
- Failed resets preserve the existing password and usable recovery credential. Consuming factors and changing password occur atomically.
- Keep existing database users, roles, password hashes, branch data, and unrelated in-progress desktop/mobile/bridge changes intact.
- Do not implement a bypass for the current legacy locked account; it has no enrolled factor and needs separately verified support recovery.
- No production signing public key is distributed until DzyBills has approved the signing-key custody, operator identity, rotation, and revocation process.

---

## File structure

- `crates/storage/migrations/0051_account_recovery.sql`: per-user TOTP enrollment, a monotonically increasing credential revision, recovery attempt limits, hashed backup codes, support enrollment, pending requests and consumed approvals.
- `crates/storage/src/recovery.rs`: enrollment, factor verification, reset, throttling, audit, support enrollment, request/approval consumption.
- `crates/storage/src/recovery_crypto.rs`: TOTP, randomness, backup-code hashing, Windows DPAPI wrapper, and approval verification primitives.
- `crates/storage/src/lib.rs`: exports and shared error/types only.
- `tools/recovery-support/`: standalone offline DzyBills operator CLI, its key handling, request parser, signing, and tests. Add it to workspace membership only after its isolated package tests pass.
- `apps/desktop/src/main.rs`: thin event callbacks and session updates.
- `apps/desktop/ui/main.slint`: account-security, forgot-password, enrollment, and approval-import views.
- `apps/desktop/src/ui_support.rs`: translation and recovery error presentation if required by existing patterns.
- `crates/storage/src/backup.rs`: invalidate enrollment and pending grants as specified on restore.
- `docs/offline-account-recovery.md`: operator setup, customer enrollment, recovery-file handling, backup implications, and explicit legacy-lockout limits.

## Task 1: Recovery cryptographic primitives

**Files:** Modify `crates/storage/Cargo.toml`, `Cargo.lock`; create `crates/storage/src/recovery_crypto.rs`; add module-private tests there.

**Interfaces:**
- `generate_totp_secret() -> Result<Vec<u8>, RecoveryError>` returns random RFC-compatible secret bytes.
- `totp_for_secret(secret: &[u8], username: &str) -> Result<Totp, RecoveryError>` uses SHA-1, six digits, 30-second steps, and one adjacent time step of tolerance.
- `verify_totp(secret: &[u8], code: &str, now: u64, last_step: Option<u64>) -> Result<u64, RecoveryError>` accepts only a numeric code of the expected length and returns a strictly newer matched step.
- `protect_secret` / `unprotect_secret` use Windows DPAPI with current-user scope and UI disabled; non-Windows builds return an explicit unsupported error.
- `hash_backup_code` and `verify_backup_code` use the existing Argon2 facility and random salts.
- `verify_support_signature(public_key: &[u8; 32], payload: &[u8], signature: &[u8; 64]) -> Result<(), RecoveryError>` uses Ed25519 verification.

- [x] Add TOTP current-window, prior-window, future-window, malformed-code, replayed-step, and malformed-secret tests.
- [x] Add backup-code correct, incorrect, normalization, and independently salted hash tests.
- [x] Add DPAPI protect/unprotect round-trip and wrong-user-protection failure tests gated to Windows; verify non-Windows returns unsupported.
- [x] Add valid, modified-payload, modified-signature, and wrong-key Ed25519 verification tests.
- [x] Run `cargo test --locked --offline -p dzybills-storage recovery_crypto`; confirm new tests fail before implementation.
- [x] Implement minimal primitives and rerun the focused test command, then `cargo fmt --check`.

## Task 2: Schema and atomic storage operations

**Files:** Create migration `0051_account_recovery.sql`; create `crates/storage/src/recovery.rs`; modify `crates/storage/src/lib.rs`; add storage tests in `recovery.rs` or `recovery_tests.rs`.

**Interfaces:**
- `begin_recovery_enrollment(user_id, password) -> Result<RecoveryEnrollment, StorageError>` creates a pending protected TOTP secret and one-time backup-code set only after password re-authentication.
- `confirm_recovery_enrollment(user_id, code) -> Result<Vec<String>, StorageError>` enables enrollment only after a valid code and returns backup codes once.
- `replace_backup_codes(user_id, password) -> Result<Vec<String>, StorageError>` rotates the set after re-authentication.
- `recover_password(username, credential, new_password) -> Result<(), StorageError>` verifies and consumes TOTP or one backup code, updates the hash, revokes grants, and audits in one transaction.
- `disable_recovery(user_id, password) -> Result<(), StorageError>` re-authenticates and revokes all factors.

- [x] Write migration compatibility tests against a pre-0051 database containing an existing owner, role, and business record; assert all remain unchanged and recovery defaults disabled.
- [x] Add tests for enrollment confirmation, invalid factor, one-use backup codes, replacing codes, password minimum, and disabled-account refusal.
- [x] Add concurrency test proving two simultaneous uses of one TOTP step or backup code yield exactly one success.
- [x] Add rollback test proving a failed reset transaction retains old password and recovery factor.
- [x] Add generic error and persistent throttling tests for unknown username, wrong TOTP, wrong backup code, and repeated attempts. Persist counters by normalized username and installation, even when that username does not exist, so restart does not reset limits and error copy stays indistinguishable.
- [x] Assert audit payloads and database rows contain no raw password, TOTP code, TOTP secret, or backup code.
- [x] Run focused storage tests and migration tests before implementing operations; verify red, implement, verify green.

## Task 3: Signed support approval protocol and shop enrollment

**Files:** Modify migration `0051_account_recovery.sql` and `crates/storage/src/recovery.rs`; extend `recovery_crypto.rs`; add protocol fixtures under `crates/storage/tests/fixtures/recovery/` containing only public test keys.

**Interfaces:**
- `enroll_support(public_key_id, public_key, administrator_id) -> Result<(), StorageError>` records opt-in under an active tenant administrator.
- `create_support_request(target, operation) -> Result<RecoveryRequestFile, StorageError>` generates a 256-bit random challenge, binds tenant/installation and target, persists a short expiry, and returns a versioned canonical JSON request.
- `inspect_support_approval(bytes) -> Result<ApprovalSummary, StorageError>` verifies encoding/signature/key, expiry, exact pending challenge, operation, user and installation; no state is consumed.
- `apply_support_approval(approval_id, new_password or user draft) -> Result<(), StorageError>` repeats verification and atomically consumes the approval/request, creates or resets exactly the bound account, and audits operator/key IDs.
- Signed payload format is versioned JSON with fixed canonical serialization, a unique approval ID, key ID, issued/expiry timestamps, operation, installation ID, tenant ID, challenge, and exact user/account/branch/role binding.

- [x] Write fixture-signed happy-path and tampering tests for each field, expiry, unknown key, operation mismatch, wrong user, wrong installation, duplicate approval ID, and replay.
- [x] Test create approval cannot change a different role, branch, username, or password target; test reset approval cannot reactivate or change roles.
- [x] Test multiple configured public keys and revoked key IDs fail closed.
- [ ] Test expired and consumed pending requests cannot be reused after reopen or backup restore.
- [x] Run focused protocol tests and confirm red before implementing validation/state transitions; rerun green.

## Task 4: Offline DzyBills support CLI

**Files:** Create `tools/recovery-support/Cargo.toml`, `tools/recovery-support/src/main.rs`, focused `lib.rs`/`protocol.rs`, and tests. Modify workspace `Cargo.toml` after isolated package tests pass.

**Interfaces:**
- Commands: `keygen`, `show-public-key`, `approve <request-file> --operator <id> --expires-in-hours <n> --out <approval-file>`, `inspect <request-file>`, and `audit <log-file>`.
- Key generation writes an Ed25519 secret with owner-only permissions and Windows DPAPI protection; it refuses overwrite. Public key export carries a key ID and fingerprint.
- Approval parses and validates the exact request, requires an operator identity, enforces a maximum seven-day expiry, signs canonical bytes, and writes only the approval file. It never prints private key bytes or secrets.
- CLI audit is append-only JSON-lines with operator, request/approval IDs, action, time, and key ID; no user password or secret material.

- [x] Add CLI parsing and end-to-end tests with temporary keys and signed fixtures, including overwrite refusal and corrupt-request rejection.
- [ ] Test an approval generated by the CLI is accepted by the storage protocol, and edits are rejected.
- [x] Test private key file permissions on supported platforms and refuse unsupported secure-key storage.
- [x] Run isolated tool tests, then add workspace membership and verify `cargo test --locked --offline -p dzybills-recovery-support`.

## Task 5: Desktop enrollment and account security

**Files:** Modify `apps/desktop/ui/main.slint`, `apps/desktop/src/main.rs`, and `apps/desktop/src/ui_support.rs` only where shared localization/errors need it.

**Interfaces:**
- Slint callbacks: `begin-recovery-enrollment(string)`, `confirm-recovery-enrollment(string)`, `replace-backup-codes(string)`, and `disable-account-recovery(string)`; callback arguments are password/code inputs and never written to status text.
- Main callback state uses the authenticated user ID and the existing Tokio runtime/database. After a successful reset, clear all desktop session state and require sign-in.
- Account security is available to every signed-in account. Factor changes require password re-entry; backup codes appear in a one-time confirmation panel with copy/save instructions and hide after acknowledgement/navigation.

- [x] Add UI state and callback declarations with a failing Slint compile/test check.
- [x] Add callbacks that call the Task 2 APIs and map errors to non-sensitive localized messages.
- [x] Add English and Tamil views for enrollment setup, code confirmation, backup codes, replacement, disable, and success/failure states.
- [x] Verify account security is available to staff and owner, secrets never appear in logs, and canceling enrollment leaves no active factor.
- [ ] Run desktop Slint build and existing desktop UI smoke tests.

## Task 6: Forgot-password flow

**Files:** Modify `apps/desktop/ui/main.slint` and `apps/desktop/src/main.rs`; add storage API only if Task 2 interfaces need a narrowly scoped recovery-attempt token.

**Interfaces:**
- UI flow: username → TOTP or backup code → new password → confirmation → completion.
- `recover-password(username, credential, password, confirmation)` rejects mismatched passwords in UI and calls `Database::recover_password`; UI uses the same generic message for unknown users and incorrect factors.

- [x] Add failing UI/state tests for factor selection, mismatched passwords, cancel, and generic rejection.
- [x] Add desktop callback ensuring recovery screen does not set authenticated session before recovery finishes.
- [x] On success clear cached user/role/bridge session state and return to sign-in; do not sign in automatically.
- [x] Run storage and desktop tests and verify rate limiting persists across application restart.

## Task 7: Support enrollment, request export and approval import

**Files:** Modify `apps/desktop/ui/main.slint`, `apps/desktop/src/main.rs`, `crates/storage/src/recovery.rs`; add a small file-dialog helper following existing desktop Windows dialog patterns.

**Interfaces:**
- Shop administrator enrolls the installed tenant using a support public key already shipped in an approved signed app release; UI displays key fingerprint and installation identity before opt-in.
- Request export is tenant-admin only; request file is a save-dialog output with operation and target binding.
- Approval import first calls `inspect_support_approval`, displays exact shop, account, operation, expiry and key ID, then obtains a new password and calls `apply_support_approval`.
- User creation approval carries exact username, display name, branch ID and role codes. Reject any mismatch between approval and submitted data.

- [x] Add tests for support enrollment permission, duplicate enrollment, exact request binding, and wrong-key refusal.
- [ ] Add UI automation for request export/import, review-before-apply, cancel without consuming approval, and replay rejection.
- [x] Keep current legacy locked-account recovery out of automatic self-service. Document that DzyBills must first verify ownership and approve a specific signed reset request through its separately governed legacy process; do not add a local bypass or special-case username.
- [x] Test that a support reset does not activate the user or alter role assignments, and that support-approved create assigns only the bound roles.

## Task 8: Backup/restore semantics, docs, and release gate

**Files:** Modify `crates/storage/src/backup.rs` and tests; create `docs/offline-account-recovery.md`; add Windows release-gate checklist for public keys and CLI distribution.

- [x] Test restoring a backup clears recovery enrollment, pending requests, consumed-approval state, and TOTP secrets while preserving users, tenant, and password hashes; require re-enrollment and backup-code regeneration after restore.
- [ ] Add migration test for existing DB backup/restore and interrupted restore rollback.
- [x] Document enrollment, authenticator setup, one-time backup storage, support request transfer, support key fingerprint verification, approval expiry, key rotation/revocation, audit review, and the unsupported legacy-lockout boundary.
- [x] Document that offline revocation only takes effect after signed key-list updates reach a shop; production deployment blocks until operator identity/key custody and distribution are approved.
- [x] Run `cargo fmt --check`, focused recovery tests, `cargo test --locked --offline -p dzybills-storage`, `cargo test --locked --offline -p dzybills-recovery-support`, and the constrained Windows desktop build.
- [ ] Run UI automation in English and Tamil at 1180px and 1280px, covering enrollment, both self-recovery factors, support approval create/reset, invalid/replayed approval, and existing sign-in.
- [x] Run `graphify update .`, `git diff --check`, and review the final diff to confirm no unrelated edits or generated secrets were included.

## Plan self-review

- All spec areas are mapped: local TOTP and backup codes (Tasks 1, 2, 5, 6), atomic throttled recovery and audit (Task 2), support enrollment/request/signature/one-use create and reset (Tasks 3, 4, 7), restore and migration handling (Tasks 2, 8), user/session revocation (Tasks 2, 6), English/Tamil desktop verification and operational docs (Tasks 5–8).
- Production key custody, rotation, revocation distribution, and legacy installation ownership verification are release prerequisites, not bypassed by application defaults.
- Interfaces use the same operation names consistently between storage, UI, and support CLI. Protocol payloads are versioned and exact-target-bound.

## Verification record

Windows debug build and the full test suites passed on 2026-12-24: storage 258 tests (247 unit + 5 remote + 3 support fixture tests, 1 ignored DPAPI cross-profile case), desktop 74 tests (69 unit including restore/backup plus account-security, forgot-password, and support-recovery integration tests), and the operator CLI 4 tests. `cargo fmt --check` on the three changed packages and `git diff --check` are clean. One additional Windows profile isolation test needs a second account. Login, factor selection, cancellation and the unavailable support screen were exercised at 1180 and 1280 pixels in English and Tamil. Enrollment smoke tests used disposable profiles.

Open checks include a physical authenticator scan, a full signed-file round trip through native dialogs and an interrupted restore drill. Storage protocol tests use fixture keys; the production trust list remains empty. Use the release checklist in `docs/offline-account-recovery.md`.
