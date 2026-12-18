# Backup and restore

## Backup

**Admin → Backup** (screen 19) is available to administrators. **Back up now**
creates a `VACUUM INTO` snapshot, so it includes committed WAL changes without
stopping the running app. The snapshot and the phone bill evidence images are included. A plain backup is:

```text
%LOCALAPPDATA%\DzyBills\backups\<timestamp>\dzybills.sqlite
%LOCALAPPDATA%\DzyBills\backups\<timestamp>\backup.json
%LOCALAPPDATA%\DzyBills\backups\<timestamp>\mobile-evidence\<upload_id>\page-N.jpg
```

With encryption enabled the database is `dzybills.sqlite.enc` (chunked
AES-256-GCM), and every evidence image is encrypted the same way as
`page-N.jpg.enc`; no plaintext snapshot or image remains in the backup. The
off-site copy includes the same database, manifest and evidence files.
`backup.json` records the creation time, schema version, pharmacy/branch names,
row counts, encryption flag and `evidence_files` count. Only strict-shaped
evidence files (lowercase upload-id folder, `page-1` to `page-5` JPEGs up to
750 KB) are copied; anything else under the evidence folder is skipped.

**Schedule and retention.** Choose Manual, Daily or Weekly, a retention count
(1–365) and optionally an off-site folder (OneDrive/NAS/mounted drive). Daily and
weekly backups run when the desktop starts; retention prunes older backup
folders locally and in the off-site folder. Off-site copy is a folder copy, not
a network protocol.

**Encryption key.** The local key is protected by Windows DPAPI for the signed-in
account. Before encrypted backups can be enabled, **Export key** must be used to
write a portable recovery file; store that file offline, separately from the
backups. **Import key** restores it after a machine or Windows-profile loss.
Without the recovery file, encrypted off-site backups cannot be decrypted. The
key file is never copied automatically to the off-site folder.

The snapshot covers the local business database and the phone bill evidence
images. Downloaded catalogue files, receipts, registers, labels and exports are
**not** included; keep any needed files separately.

## Restore

Choose **Browse...** to open the Windows file picker (filters for
`dzybills.sqlite`, `dzybills.sqlite.enc` and `backup.json`) or paste a backup
folder, `backup.json` or database file into the **Backup folder or database
file** field, then choose **Validate and stage restore**. The desktop:

1. Opens the file read-only and runs `PRAGMA integrity_check`.
2. Requires the core `tenants`, `branches`, `medicines`, `invoices` and `users`
   tables.
3. Rejects a backup whose schema version is newer than the running app.
4. Rejects the live `dzybills.sqlite` path and any source with a `-wal`/`-shm`
   sidecar; use **Back up now** so the snapshot contains every committed
   transaction.
5. Decrypts an encrypted backup with the local/recovered key, then copies the
   validated database to `<data root>\restore\dzybills.sqlite` and writes
   `restore.json`.
6. When the backup folder has `mobile-evidence`, validates those files strictly
   (upload-id folders, `page-N.jpg` or encrypted `page-N.jpg.enc`), decrypts
   them when needed into `restore\mobile-evidence\...`, rejects out-of-shape or
   oversized files, and records the image count in `restore.json`. Backups made
   before evidence was included still stage fine with zero images.

Nothing in the live database or live evidence changes during staging. A staged
restore is applied at the next app start, before the database is opened:

- The staged database's `mobile_bill_pages.image_path` values are rewritten to
  this computer's `<data root>\mobile\bills\<upload_id>\page-N.jpg` paths, so a
  restore on another machine still finds its images.
- The live database and any `-wal`/`-shm` sidecars are renamed to
  `dzybills.sqlite.pre-restore-<timestamp>` (the sidecars keep their suffixes).
- If the backup had evidence, the live `mobile\bills` folder is renamed to
  `mobile\bills.pre-restore-<timestamp>` and the staged evidence folder is moved
  into place.
- The staged database is renamed into place.
- On a rename failure, the live database, every moved sidecar and the previous
  evidence folder are restored.
- Normal startup migrations then upgrade an older schema.

**Restart now** starts a new desktop process and exits the current one. **Cancel
restore** removes the staged file and marker without touching the live database.
The pre-restore database is retained as a rollback copy.

## Limits

- Off-site copy requires the operator to store the exported recovery key
  separately; losing both the Windows profile and the recovery key makes
  encrypted backups unrecoverable.
- PostgreSQL materialization is not implemented; the cloud reference service
  remains SQLite-only.
- Generated exports, receipts, registers, labels and downloaded catalogue files
  are not included; keep those separately if needed.
- Only strict-shaped phone evidence files are backed up; stray files under the
  evidence folder are ignored by backup and rejected by restore staging.
- A staged restore is applied only on a clean restart. If startup cannot apply it,
  the live database and evidence remain and the marker stays visible on the Backup screen.
- Backups created before evidence inclusion carry no images; restoring one
  leaves the current phone evidence folder untouched.
- `apply_staged_restore` rewrites image paths in the staged database only when
  the backup carries evidence; older backups keep their stored paths.

## API

```rust
database.backup_to(&target).await?;
let inspection = dzybills_storage::inspect_backup(&target).await?;
```

`inspect_backup` returns schema version, optional tenant/branch names, and row
counts. Desktop staging and startup application live in `apps/desktop/src/backup.rs`.

## Verification

Storage tests cover a readable snapshot, rejection of a non-database file, and
`retarget_mobile_evidence_paths` rewriting staged page paths (leaving no WAL and
tolerating older schemas). Desktop tests create a source database, snapshot it,
stage it over a different live database, apply it, and verify the restored
pharmacy identity; they also reject the live database path and a source with a
`-wal` sidecar, carry phone evidence through backup/stage/apply (old evidence
retained as `bills.pre-restore-*`), keep encrypted evidence encrypted with no
plaintext `.jpg`, and resolve `backup.json` to its folder. The workspace suite
reports **534 passed**; the desktop suite reports **67 passed**.
