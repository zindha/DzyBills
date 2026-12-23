# Offline DzyBills account recovery

## Scope

Provide **Forgot password** for shop administrators and staff in the Windows desktop app. Both can enroll an authenticator and generate one-time backup codes. Shop administrators retain their existing account-management permissions within their tenant. A separate offline DzyBills support tool can approve creation or password reset of a shop account at any enrolled installation. Recovery requires no server, SMS, email, subscription, or network connection.

Security questions are excluded: their answers are often discoverable and are unsuitable for authorizing a password reset. There is no shared DzyBills login or master password in shop installations.

## Self-service recovery

- In **Account security**, an active user re-enters their password, scans a QR code or uses a manual setup key, and confirms enrollment with a valid authenticator code. Store the TOTP secret using Windows user-bound protection. If protection is unavailable, fail enrollment without saving a plaintext secret. Explain that a restore under a different Windows profile may require a backup code and re-enrollment.
- Generate high-entropy, single-use backup codes, show them once, and store only their hashes. Replacing the set invalidates every prior code. Require password re-entry for factor changes and warn the user to keep the codes outside the app.
- **Forgot password** accepts a username and a recovery factor, then allows the user to set and confirm their new password. Use generic rejection messages and persistent throttling. Allow a small clock tolerance for TOTP and reject reuse of an accepted time step.
- Validate the factor, consume it, write the password hash, and record the reset atomically. Any intermediate verification state is short-lived and scoped to this account and attempt. Failed writes leave the existing password and recovery factor usable. Disabled accounts remain disabled. Reset revokes outstanding recovery grants and authenticated sessions, including any companion sessions tied to the account.

## DzyBills support approvals

1. During installation enrollment, a signed-in shop administrator opts in and registers the installation with DzyBills. The shop app trusts only designated DzyBills public verification keys. Support maintains enrollment records and verifies ownership through its operating procedure before approving requests.
2. The shop exports a recovery request file for the specific account and operation. The request carries the tenant and installation identity, a locally recorded random challenge, and the exact target. A create request also binds username, branch, and role. A reset request binds the existing account ID and current credential revision. Files carry no passwords, recovery factors, or pharmacy records.
3. An individually authorized DzyBills operator opens a separate, access-controlled offline tool and signs the approval with their protected key. The signed payload includes a format version, key ID, operation, target, challenge, and expiry. Signing keys stay outside customer installations. The tool records the issuing operator and request ID. Establish a key-rotation and offline revocation process before distributing production keys; revocation updates reach shops through signed updates.
4. The shop imports the approval locally. The app verifies the signature, expiry, enrollment, and exact match to a pending request. It displays the intended account and operation before prompting for the new password. Consume the approval and request in the same transaction as the create or reset and audit entry. A file cannot authorize any other account, role, operation, or installation. A reset cannot reactivate accounts, change roles, or elevate privileges.

Support files can be transferred by removable media. They are temporary authorization credentials and must be handled privately. There is no remote access to shop data and no mechanism for support to read users’ passwords.

## Existing installations and backups

Migrate existing databases without changing users, roles, shop records, or password hashes. An existing signed-in administrator can enroll the installation for support. An already-locked installation with neither an enrolled factor nor verified support enrollment cannot be unlocked automatically by this upgrade. Establishing ownership and restoring access for such legacy installations requires a separately approved process. Shipping a bypass for legacy installations is outside this design.

Restoring a backup can roll back local state. Supported restores must invalidate pending support requests and require regeneration of backup codes and re-enrollment of authenticator factors. Keep expiry windows short; offline installations cannot learn about key revocation until they receive an update. A party with full control of the Windows user account or database files is outside the app-level recovery trust boundary.

## Verification

- Confirm successful recovery with an authenticator and a backup code and rejection of invalid, expired, and reused factors, including simultaneous attempts.
- Verify that modified, expired, replayed, or mismatched approvals and unknown or revoked keys cannot create or reset users. Verify successful creation and reset with valid approvals, including a shop administrator reset.
- Verify that disabled accounts stay disabled, shop administrators remain tenant-scoped, resets revoke affected sessions, and rollback preserves the prior state.
- Verify that enrollment, reset, restore handling, and audit work with no network connection and that audit logs never include credentials or recovery secrets.
- Verify that database migration preserves existing data and that the English and Tamil desktop flows work for staff and administrators.
