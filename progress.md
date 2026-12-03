# Progress log

## 2026-12-03
- Resumed the billing-core plan. Code for phases 1-4 is present and passing
  (`tax_inclusive_line_with_discount`, FEFO quote details, `discount_bp` /
  `discount_paise` persistence, net-aware returns, `search_medicines`,
  migration `0015_line_discounts.sql`, `docs/pos-billing.md`).
- `cargo fmt --all -- --check` clean.
- `cargo test --workspace --offline`: 310 passed, 0 failed, exit 0. The build
  used `CARGO_TARGET_DIR=F:\dzybills-verify-target` because the in-tree `target/`
  build died with OS error 112 (no space on `D:`); `D:` later recovered ~11 GB.
- clippy `-D warnings` exit 0 for domain+storage, cloud, and bridge;
  `cargo build -p dzybills-desktop` exit 0.
- `graphify update .` exit 0: 5,687 nodes / 9,913 edges / 493 communities.
- All plan phases complete; no code changes were needed in this session.

## 2026-11-30
- Loaded Rust coding, TDD, planning, brainstorming, and graphify guidance.
- Read domain/storage billing, inventory, printing, returns, access, migrations, cloud materialization, and call-site references.
- Created the persistent implementation plan and findings.
- Next: add red tests before production changes.

## 2026-11-30
- Loaded Rust coding, TDD, planning, brainstorming, and graphify guidance.
- Read domain/storage billing, inventory, printing, returns, access, migrations, cloud materialization, and call-site references.
- Created the persistent implementation plan and findings.
- Next: add red tests before production changes.
