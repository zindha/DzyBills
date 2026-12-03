# Mobile bridge verification — 2026-11-29

Working directory: `D:\Projects\DzyBills`. All Cargo work was offline, used one
build job and BelowNormal process priority, and reused
`C:\Users\ZK Tech\AppData\Local\Temp\opencode\DzyBills-catalog-target` with
`CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`, and
`CARGO_PROFILE_TEST_DEBUG=0`. An unrelated zapfast build was already running;
the parent explicitly authorized proceeding with these resource limits.

## Focused results

- `cargo check -p dzybills-bridge --all-targets --offline -j1`: exit 0, 50.58s.
- `cargo test -p dzybills-bridge --offline -j1`: exit 0, **28 passed, 0 failed,
  0 ignored** (3 unit tests + 25 loopback integration tests; zero doctests).
  Rebuild 10.93s; integration execution 1.51s.
- `cargo clippy -p dzybills-bridge --all-targets --offline -j1 -- -D warnings`:
  exit 0, 4.31s after fixing four style findings.
- All 14 SQLite migrations also applied in an independent in-memory SQL check;
  all six mobile tables carry tenant/branch/terminal columns and
  `PRAGMA foreign_key_check` returned no violations.
- Direct `rustfmt --check --edition 2024` over all bridge sources/tests and the
  changed storage modules: exit 0.

The first `cargo fmt --all -- --check` attempt returned exit 1 for another
worker's in-progress `apps/desktop/src/ui_support.rs`; no desktop file was edited
by the bridge worker. `cargo check --workspace --offline -j1` then passed in
2m01s, with only desktop Mobile-screen WIP unused-function warnings. The parent
designated the later combined run after both workers finish as authoritative for
workspace/desktop results, because desktop sources were being edited concurrently.

## Requested seven-gate snapshot

All commands ran from the workspace root, offline where applicable, with `-j1`
for build/check/test/clippy. Each gate was actually executed; UI failures were
preserved and no desktop source was changed by the bridge worker.

| Command | Exit/result |
| --- | --- |
| `cargo fmt --all -- --check` | 1; desktop worker's `ui_support.rs` was mid-format |
| `cargo check --workspace --offline -j1` | 0; 2m01s, desktop WIP unused-helper warnings |
| `cargo test --workspace --offline -j1` | 101; desktop test binary could not compile its unfinished functions, so no workspace test count is claimed |
| `cargo clippy -p dzybills-domain -p dzybills-storage --all-targets --offline -j1 -- -D warnings` | 0; 20.70s |
| `cargo clippy -p dzybills-cloud --all-targets --offline -j1 -- -D warnings` | 0; 4.90s |
| `cargo clippy -p dzybills-bridge --all-targets --offline -j1 -- -D warnings` | 0; 7.38s |
| `cargo build -p dzybills-desktop --offline -j1` | 101; the same unfinished desktop functions |

The desktop compile errors in that snapshot were `E0425` for `install_mobile`
at `apps/desktop/src/main.rs:101` and `prepare_bill_addition` at line 563.
The parent explicitly categorized these as the separate Mobile-screen worker's
WIP and retained the final combined gates for after both workers finish.

At the end of these gates C: had **3.64 GiB** free, D: **21.84 GiB**; there was
no switch/rebuild onto D: and no cache or user-data deletion. Logs are under
`C:\Users\ZK Tech\AppData\Local\Temp\opencode\DzyBills-bridge-*.log`,
specifically `fmt`, `workspace-check`, `workspace-tests`, `domain-storage-clippy`,
`cloud-clippy`, `bridge-clippy`, and `desktop-build`.

## Bridge worker's files

- Workspace membership and generated dependency lock: `Cargo.toml`, `Cargo.lock`.
- New crate: `crates/bridge/Cargo.toml`; `src/{lib,auth,http,routes,bills,parser}.rs`;
  `tests/bridge.rs`; `tests/fixtures/purchase_ocr.txt`.
- Storage: `crates/storage/migrations/0014_mobile_bridge.sql`,
  `crates/storage/src/mobile.rs`, small `lib.rs` exports/pool/scope/open helpers,
  and `catalog.rs` constructor adjustments for the optional pinned scope.
- Docs: `docs/mobile-bridge.md` and this verification report.
- Required generated graph update under `graphify-out/`.

No desktop main/UI, `docs/ui`, Android, or cloud behavior/source was edited by
the bridge worker. Desktop and workspace files may also contain concurrent work
by the separate UI worker; this directory has no Git history for a clean diff.

The initial integration run caught a real bug: the existing standalone
`StockReceipt` permits zero MRP. The bridge now validates Android's stricter
positive-MRP contract before calling stock receipt, while preserving the existing
storage and cloud behavior. The previously failing test passed in the 28-test run.

## Complete backend regression

After the concurrent desktop WIP prevented workspace tests from compiling, this
command verified every backend package together against the final bridge source:

```powershell
cargo test -p dzybills-domain -p dzybills-storage -p dzybills-cloud -p dzybills-bridge --offline -j1
```

Exit **0**, **239 passed, 0 failed, 0 ignored**, zero doctests:

- Bridge: **28** = 3 unit + 25 integration (integration execution 1.51s).
- Domain: **85** unit (0.01s).
- Storage: **109** = 104 unit (15.77s) + 5 remote integration (4.94s).
- Cloud: **17** = 3 auth + 5 HTTP + 9 store integration.

Compilation took 43.53s. Full output is in
`C:\Users\ZK Tech\AppData\Local\Temp\opencode\DzyBills-bridge-backend-tests.log`.
C: still had 3.29 GiB free at the end; no D: target rebuild was needed.

## New test names

Unit tests:

```text
bills::tests::upload_paths_accept_only_canonical_uuid_components
http::tests::public_peer_addresses_cannot_use_the_lan_bridge
parser::tests::labelled_fields_use_integer_paise_and_preserve_missing_values
```

Loopback/storage integration tests:

```text
mobile_migration_keeps_tenant_scope_on_every_row
health_is_public_and_all_operational_routes_require_bearer
pairing_is_single_use_hashed_at_rest_and_qr_is_android_compatible
expired_pairing_token_is_rejected_without_device_creation
simultaneous_pairing_allows_only_one_device
revoked_and_expired_device_credentials_are_rejected
device_tenant_branch_and_terminal_mismatches_are_rejected
desktop_branch_switch_disables_old_bridge_and_preserves_scope
actor_deactivation_and_role_changes_cannot_be_bypassed_by_device_token
search_uses_catalogue_composition_and_caps_results_with_literal_wildcards
scan_reports_found_unknown_and_missing_batch_truthfully
sale_scan_enqueues_a_cart_item_without_posting_and_desktop_consumes_once
sale_rejects_unknown_zero_quantity_and_unavailable_stock
stock_scan_receives_real_batches_movements_and_topups
invalid_stock_fields_return_422_and_quantity_overflow_returns_409
bill_upload_persists_images_ocr_drafts_and_review_status_without_posting
bill_rejects_page_count_size_base64_mime_and_corrupt_jpeg
five_jpeg_pages_with_empty_ocr_are_accepted_for_manual_review
bill_status_is_device_scoped_and_paths_cannot_traverse
request_limits_and_ambiguous_framing_return_json_errors
pairing_attempts_are_rate_limited_without_consuming_valid_token
missing_database_path_never_creates_a_business_database
storage_queues_require_actor_permission_and_terminal_scope
bill_database_failure_rolls_back_rows_and_removes_new_images
wrong_terminal_pairing_token_remains_unused_and_cannot_pair
```

## Runtime limits

Tests use real TCP loopback, temporary SQLite files and temporary image roots;
they do not use a phone, a live pharmacy DB or cloud services. Physical LAN and
Windows firewall behavior, phone scanning/ML Kit, and the separately implemented
desktop Mobile/review screens need combined/manual verification. HTTP remains
unencrypted. OCR parsing is conservative and never posts a purchase bill. See
[the bridge contract](mobile-bridge.md) for scope, limits and recovery details.

`graphify update .` completed with 5219 nodes, 8926 edges and 442 communities.
It reported missing `tree_sitter_sql` support for 16 SQL files and six JSON files
with no extracted nodes; those graph limitations do not affect SQLite execution.
The graph's source code was updated without an LLM/API call.
