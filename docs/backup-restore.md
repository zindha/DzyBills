# Backup and restore

## Backup

**Admin → Backup** (screen 19) is available to administrators. **Back up now**
creates:

```text
%LOCALAPPDATA%\DzyBills\backups\<timestamp>\dzybills.sqlite
%LOCALAPPDATA%\DzyBills\backups\<timestamp>\backup.json
```

The database file is a `VACUUM INTO` snapshot, so it includes committed WAL
changes without stopping the running app. `backup.json` records the creation
time, schema version, pharmacy/branch names and invoice/customer/medicine counts.

The snapshot is the local business database only. Phone bill evidence images,
downloaded catalogue files, receipts, registers, labels and exports are **not**
included; keep any needed files separately. Backups are plain files and are not
encrypted or uploaded anywhere.

## Restore

Paste a backup folder (containing `dzybills.sqlite`) or a database file into the
**Backup folder or database file** field and choose **Validate and stage
restore**. The desktop:

1. Opens the file read-only and runs `PRAGMA integrity_check`.
2. Requires the core `tenants`, `branches`, `medicines`, `invoices` and `users`
   tables.
3. Rejects a backup whose schema version is newer than the running app.
4. Rejects the live `dzybills.sqlite` path and any source with a `-wal`/`-shm`
   sidecar; use **Back up now** so the snapshot contains every committed
   transaction.
5. Copies the validated database to `<data root>\restore\dzybills.sqlite` and
   writes `restore.json`.

Nothing in the live database changes during staging. A staged restore is applied
at the next app start, before the database is opened:

- The live database and any `-wal`/`-shm` sidecars are renamed to
  `dzybills.sqlite.pre-restore-<timestamp>` (the sidecars keep their suffixes).
- The staged database is renamed into place.
- On a rename failure, the live database and every moved sidecar are restored.
- Normal startup migrations then upgrade an older schema.

**Restart now** starts a new desktop process and exits the current one. **Cancel
restore** removes the staged file and marker without touching the live database.
The pre-restore database is retained as a rollback copy.

## Limits

- Backups are manual; there is no schedule, retention policy, encryption, or
  off-site copy.
- The phone evidence folder and generated output files are not included.
- The restore path is typed manually; there is no native file picker.
- A staged restore is applied only on a clean restart. If startup cannot apply it,
  the live database remains and the marker stays visible on the Backup screen.
- Restoring a backup made on another machine with different absolute paths does
  not bring phone evidence images with it.

## API

```rust
database.backup_to(&target).await?;
let inspection = dzybills_storage::inspect_backup(&target).await?;
```

`inspect_backup` returns schema version, optional tenant/branch names, and row
counts. Desktop staging and startup application live in `apps/desktop/src/backup.rs`.

## Verification

Storage tests cover a readable snapshot and rejection of a non-database file. A
desktop test creates a source database, snapshots it, stages it over a different
live database, applies it, and verifies the restored pharmacy identity. Another
rejects the live database path and a source with a `-wal` sidecar. The workspace
suite reports **360 passed**; the desktop suite reports **57 passed**.
