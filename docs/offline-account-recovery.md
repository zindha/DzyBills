# Offline account recovery

## Before you lose access

Sign in as the account you want to protect. In **Account security**, re-enter your password. Scan the QR code with an authenticator app such as Google Authenticator, or enter the manual setup key. Enter the current six-digit code to confirm setup within ten minutes. Keep the QR code and manual key private.

Save the five backup codes when they appear. Keep them somewhere secure outside DzyBills, separate from the computer and your authenticator. Each works once. If you lose the list, sign in and replace the codes using your password. Replacement invalidates the entire previous list. Disabling recovery removes both methods.

The authenticator secret is protected under the Windows profile that enrolled it. If you change Windows profiles, keep a backup code available and set up the authenticator again. Protect every shop administrator account separately.

## If you forget your password

Use **Forgot password** with your username, a current authenticator code or one unused backup code, and a new password entered twice. Sign in again after the reset. A recently accepted authenticator code cannot be used again. Check the clock on both devices if new codes fail. Repeated failures trigger a 15-minute cooldown that survives restarting the app. A shop-wide limit also applies.

**Plan to pair shop devices again after a recovery reset.** Companion access is recorded at shop level. Recovery revokes all current shop device pairings and unused pairing tokens. It preserves the account’s roles and cannot enable a disabled account.

If you never enrolled, ask another authorized shop administrator to reset your password. If everyone is locked out and there is no usable factor or pending authorized request, this upgrade cannot restore access. DzyBills must verify ownership through a separately approved process. Installing an update does not enroll an existing account.

## Signed support files

**Release status:** support approvals remain unavailable until an approved signed release includes trusted DzyBills verification keys. There is no shared password. The signing tool and private keys must stay on authorized support computers.

1. A signed-in shop administrator compares the installation identity and public-key fingerprint with the enrollment record supplied by DzyBills through a verified channel. Stop if either differs. Confirm enrollment with the administrator password.
2. The administrator exports a request for one account and one operation. Check the account, branch and roles for creation. For a reset, confirm the existing account. Export requires administrator access, so arrange assistance before losing the last administrator login.
3. Transfer the request privately, for example on controlled removable media. The operator independently verifies shop ownership, installation identity, requested operation and authorization against the enrollment record. A request file alone does not establish ownership.
4. The operator records their identity and signs the reviewed request with the approved protected key. Choose the shortest practical expiry within the request window, at most seven days. Return the approval privately. Never ask the shop for a password, setup key, authenticator code or backup code.
5. Import the approval at the originating installation. Check the shop, account, operation, expiry and key identity before entering a new password locally. Cancel if any detail differs. A successful operation consumes the approval. Request a new approval if the request expires or the account credentials change.
6. Reconcile the shop and operator audit records by request and approval IDs. Investigate unexpected approvals, operator identities or key IDs before further use. Remove temporary transfer copies according to the shop’s retention policy.

### Operator workstation

Use `dzybills-recovery-support` only on an authorized Windows workstation. Set `DZYBILLS_SUPPORT_DIR` to an existing absolute private directory for one operator. `keygen` creates `signing.dpapi` under that Windows identity. `show-public-key` prints the public record. Compare `desktop_public_key_hex` with the full colon-separated key shown by the shop and compare `key_id` separately. The `fingerprint` field is a SHA-256 digest, so it differs from the full key.

Use `inspect <request-file>` before authorizing any operation. After independent verification, `approve <request-file> --operator <id> --expires-in-hours <1..168> --out <new-file>` records issuance in `audit.jsonl` and writes the signed approval. The operator ID is a recorded label; workstation access and the custody procedure establish identity. `audit <log-file>` reads the local issuance records. A recorded issuance does not establish delivery or successful import.

## Restoring a backup

Before restoring, confirm an administrator knows the password that was valid **when the backup was made**. A supported restore retains the snapshot’s account passwords and business data. Recovery factors, backup codes, support enrollment and pending approvals are invalidated. Sign in again, enroll each authenticator, save fresh codes and register the new installation identity with support. Discard old requests and approvals. Use the app’s restore workflow; manually replacing database files bypasses restore processing.

## Windows release checklist

- Approve ownership verification, operator identity checks, individual key custody, audit retention, emergency revocation and rotation procedures. Record sign-off before distributing any production trust keys.
- Restrict the signing workstation and key files to authorized operators. Keep signing tools, signing keys, development fixtures and test trust settings out of shop packages. Verify the installer signature and published verification-key fingerprints independently.
- Distribute replacement verification keys through signed updates. Reconcile installation enrollments, retire the old keys, and test refusal of revoked keys. Offline shops only learn about revocation after receiving the update. Track delivery to every enrolled shop.
- Verify upgrades and interrupted restores on disposable databases. Test Windows profile isolation, replay rejection, expiry, audit rollback and simultaneous attempts. Check staff and administrator flows in English and Tamil at 1180 and 1280 pixels. Record outstanding failures before release.
