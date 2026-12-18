# P1-15 Backup & Restore Polish Implementation Plan

**Spec:** `docs/backup-restore.md` § Limits. Design approved by user 2026-12-17. Goal: include phone evidence images in backups (encrypted when encryption is on), make restored paths valid on another machine, and add a native restore-source picker. Out of scope: PostgreSQL cloud backend, generated exports/catalogue files.

## Stage 1 — phone evidence in backups

- [x] `create_backup_with_settings` copies strict-shaped evidence (`mobile/bills/<uuid>/page-N.jpg`, ≤750 KB, regular files) to `mobile-evidence/<uuid>/page-N.jpg`; encrypted backups write `page-N.jpg.enc` with the backup key and leave no plaintext `.jpg`; manifest `evidence_files` (serde default).
- [x] Off-site copy includes the `mobile-evidence` folder.
- [x] Storage helper `retarget_mobile_evidence_paths(staged_db, evidence_root)` rewrites `mobile_bill_pages.image_path` rows to the current machine's root, tolerates old schemas without the table, and checkpoints WAL before closing.

## Stage 2 — restore staging, apply and rollback

- [x] `resolve_restore_input`: accepts folder, db file or `backup.json` (resolves its folder); empty rejected.
- [x] `stage_restore`: validates `mobile-evidence` strictly (upload-id dirs, `page-N.jpg`/`.jpg.enc`), decrypts when needed into `restore/mobile-evidence`, rejects unknown/oversized files, records `evidence_files` in marker; backups without evidence stage with zero images.
- [x] `apply_staged_restore`: retargets staged DB paths when evidence is present; moves live DB aside; swaps evidence (`mobile/bills` → `mobile/bills.pre-restore-<ts>`, staged evidence → `mobile/bills`); rolls back both DB and evidence on any rename failure; pre-restore evidence retained.

## Stage 3 — native picker

- [x] Windows `GetOpenFileNameW` via windows-sys feature `Win32_UI_Controls_Dialogs` (no new crate); filters for `dzybills.sqlite`, `dzybills.sqlite.enc`, `backup.json`; selecting `backup.json` fills its folder. `<cfg(not(windows))>` returns a clear message.
- [x] Slint: `Browse...` button next to the restore entry, `backup-browse` callback, updated backup/restore card copy; desktop handler guarded by administrator permission.

## Tests & gates

- [x] Storage: retarget rewrites rows, leaves no `-wal`, tolerates old schemas.
- [x] Desktop: backup+restore carries evidence (set-aside old evidence retained, manifest/staged counts); encrypted backup leaves only `.jpg.enc` and decrypts on staging; `backup.json` resolution.
- [x] Full workspace + desktop gates, clippy core, fmt, docs (`docs/backup-restore.md`), `progress.md`, `graphify update`.
