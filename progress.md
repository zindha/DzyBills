# Progress log

## 2026-12-04
- Established a Git baseline (`9e4c805`) after finding the project had no
  repository at all; added `.gitattributes` (`* text=auto eol=lf`) because
  `core.autocrlf=true` would have rewritten every LF source on checkout.
- Verified the billing-core plan end to end: fmt clean, 328 workspace tests
  pass, clippy `-D warnings` clean for domain+storage/cloud/bridge,
  `build-desktop` exit 0.
- Set 1 (customers + udhaar ledger) backend landed in `bf6c67f`:
  migration 0016, domain customers module, storage CRUD/search/payment/statement,
  credit-invoice ledger posting inside the invoice transaction, docs.
  Tests: domain 96 → 106, storage 113 → 121.
- Self-inflicted incident: a PowerShell bulk edit read `main.rs` as ANSI and
  re-encoded its `₹`, `—`, `…`, `·` characters, breaking two desktop tests.
  Restored the file from the baseline commit and re-applied the two intended
  lines with the edit tool. Nothing else was affected.

## 2026-11-30
- Loaded Rust coding, TDD, planning, brainstorming, and graphify guidance.
- Read domain/storage billing, inventory, printing, returns, access, migrations, cloud materialization, and call-site references.
- Created the persistent implementation plan and findings.
- Next: add red tests before production changes.
