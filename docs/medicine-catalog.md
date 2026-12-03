# Built-in medicine catalogue

The bundled catalogue is global, read-only reference data for selecting products
while entering purchases. It is separate from the tenant and branch `medicines`
master. Opening or migrating a database never starts the seed automatically;
the desktop starts it once after login or onboarding establishes an actor.

## Provenance and licence caveat

The bundled `crates/storage/data/medicine_catalog.tsv.gz` was derived from
[`junioralive/Indian-Medicine-Dataset`](https://github.com/junioralive/Indian-Medicine-Dataset),
using `DATA/indian_medicine_data.csv` downloaded on November 29, 2026. The upstream
repository declares MIT, copyright 2024 JuniorAlive. Its maintainer does not
document the provenance or redistribution rights of the underlying product data.
Treat the bundle as a development starter; confirm redistribution rights or
replace it with a licensed, verified source before commercial release. This is
not a regulatory or clinical master. See the [asset notes](../crates/storage/data/README.md).

The snapshot contains 244,579 active allopathic `(name, pack)` products with
positive prices. Its preparation normalizes whitespace, removes discontinued
rows and duplicates, and sanitizes tabs/newlines in fields. The gzip TSV has
exactly five columns: `name`, `mrp_paise`, `manufacturer`, `pack`, `composition`.
Prices are a snapshot in integer paise, not current quotations or landed costs.

## Schema

Migration `0012_medicine_catalog.sql` creates `medicine_catalog` with an integer
primary key and the following fields:

| Field | Meaning |
| --- | --- |
| `name` | Original product/brand name, including source strength/form |
| `normalized_name` | Trimmed, lowercase name used by name search |
| `mrp_paise` | Positive source pack MRP in integer paise |
| `manufacturer` | Manufacturer label from the source |
| `pack` | Free-text pack description, not verified unit conversion |
| `composition` | Source ingredient/strength text |
| `catalog_version` | Bundle version that first introduced this row |

`UNIQUE(name, pack, catalog_version)` supports safe retries. Name and composition
have case-insensitive search indexes. There are no tenant/branch foreign keys,
and catalogue rows are never synchronized as tenant medicines.

## Seeding and versioning

`CATALOG_VERSION` is currently `1`. The storage crate embeds the compressed asset
with `include_bytes!`; it requires no runtime download or external data file.
`seed_medicine_catalog(pool)` and the corresponding `Database` method return a
`SeedReport { inserted, skipped, version }`.

The completed bundle version is stored in `app_settings` under
`medicine_catalog_version`. A recorded version at least as new as the bundle
short-circuits without decompressing it: `inserted` is zero, `skipped` is the
number of stored catalogue rows, and `version` is the recorded version. For an
actual import, `skipped` counts source rows already present by exact `(name, pack)`.

Newer bundles add missing `(name, pack)` rows without updating or deleting
existing rows, including locally amended reference rows. Their `catalog_version`
records when they first arrived. This intentionally preserves previous MRP and
composition values; it is not an automatic price-update feed. Tenant medicines,
GST/HSN/schedule edits, batches, stock, and sync/audit records are never changed.

Each batch commits separately. The completed version marker is written only
after successful decompression, validation, and the final batch. Cancellation,
a malformed row, a damaged gzip, or a database failure leaves earlier committed
batches available but does not mark that version complete. Rerunning resumes by
skipping existing rows. Concurrent seed calls remain safe through database
transactions and uniqueness checks; only one seed task should normally be run
by the caller. The stored completion version never moves backwards.

`catalog_status(pool)` and `Database::catalog_status()` return
`CatalogStatus { total, version, seeded }`. `version` is the optional completed
version; `seeded` means the bundled version or a newer version completed. `total`
includes committed partial batches, so a nonzero count does not by itself imply
completion.

## Memory and startup design

The importer streams `GzDecoder` through `BufRead`. It retains at most one batch
of 1,000 parsed products and a reusable line buffer; it never collects the whole
uncompressed asset. Decompression/parsing runs on Tokio's blocking pool in bounded
batches, and database writes are asynchronous transactions. The embedded gzip is
the only whole-catalogue input resident in the executable.

The caller owns the trigger. Start a background task after the shell becomes
responsive, show progress/error/retry state, and await its task at shutdown as
appropriate. Do not synchronously block the UI thread on seeding or call it from
`Database::connect`. `seed_medicine_catalog_with_progress` is available both as a
pool helper and a `Database` method; it calls a short synchronous callback after
each committed batch and after completion (also on the version-skip path).
The callback receives cumulative `SeedReport` values; intermediate `version`
identifies the import, not a durable completion marker. Use `catalog_status` to
check completion. Keep the callback fast and marshal UI updates onto the UI
thread. Dropping the seed future stops after any in-flight bounded parsing work;
it does not launch a detached whole-catalogue import.

For an explicit command-line import with elapsed seed time (the database path is
required), use the storage example:

```powershell
cargo run -p dzybills-storage --example seed_catalog --offline -- "C:\path\to\catalog.sqlite"
```

## Search and access

The public pool helpers and matching `Database` methods are:

```rust,ignore
seed_medicine_catalog(pool)
seed_medicine_catalog_with_progress(pool, on_progress)
catalog_status(pool)
search_medicine_catalog(pool, query, limit, actor_user_id)
get_catalog_medicine(pool, id, actor_user_id)
```

Search and lookup require `Purchase` **or** `ManageInventory` via the existing
storage access layer. Unknown/inactive actors and roles lacking both capabilities
receive `StorageError::Forbidden`, even for an empty query or missing ID.
As with existing storage operations, `None` is a trusted internal/system context;
interactive callers must pass the signed-in actor ID. There is no public
permission-free search helper. Seed and status are installation tasks available
before onboarding; neither mutates tenant data.

Search trims the query, returns nothing for an empty query or zero limit, and
caps results at 50. Name-prefix matches come first, followed by substring matches
in name, composition, or manufacturer, ordered deterministically by normalized
name and ID. Search treats `%`, `_`, and `\` literally, not as wildcard syntax.
Name matching uses Rust lowercase normalization; composition/manufacturer
matching follows SQLite's built-in case-insensitive `LIKE` (ASCII case folding).
The index serves name-prefix lookups; arbitrary substring matching necessarily
scans candidates. This is not fuzzy search, tokenized search, or an FTS index.

`CatalogMedicine` exposes `id`, `name`, `mrp_paise`, `manufacturer`, `pack`, and
`composition`. Lookup returns `Option<CatalogMedicine>`; a missing ID is `None`.
Selecting a catalogue result does not create a tenant medicine or receive stock.

## Purchase UI confirmation requirements

The desktop **Purchasing → Purchase bill** tab uses this reference data. Once a
signed-in user or onboarding actor exists, the desktop checks `catalog_status` on
its owned worker. If the catalogue is not seeded, it automatically starts
`seed_medicine_catalog_with_progress` once for that desktop process, without
blocking the UI or waiting for Purchasing to open. Existing seeded catalogues do
no import work. Progress reports cumulative rows and batches plus inserted/skipped
counts. The shell status and detailed Purchasing panel report loading, readiness,
or errors; **Load catalogue** remains a manual retry. Partial batches remain
resumable. Worker progress/results reach the Slint event loop through
`upgrade_in_event_loop`; owned workers are joined at desktop shutdown. Starting the
worker is a desktop lifecycle behavior; opening or migrating a database alone
still does not seed it.

Search is debounced by 300 ms and runs on a worker with the signed-in actor.
Results are bounded to 25 and show all five reference fields. Query revisions
discard stale responses. Selection checks the active branch master: only a unique
exact name/manufacturer match links automatically. Otherwise the inline panel
allows explicit selection of an existing master or **Create medicine**. The latter
prefills name, composition, and manufacturer, shows reference pack and MRP, and
uses the existing `create_medicine` API only after operator confirmation.

New-master GST **12%**, HSN **3004**, schedule **None / General**, and pack conversion
**1 × 1** are visibly marked **confirm**. They are defaults, not classifications
supplied by the bundle. Dosage form must be entered; pack text is never parsed into
a conversion. An explicit confirmation checkbox is required before saving. The
catalogue MRP in paise becomes an editable rupee MRP default for the receipt line;
it is not saved as a medicine-master price. Cancel line declines creation and
cancels the pending product. A created master persists even if the later bill is
cleared. Existing tenant masters are never overwritten by selection.

This is unverified starter/reference data. Before posting a purchase, confirm:

- GST rate and HSN classification: **not supplied** by this catalogue.
- Drug schedule (general/H/H1/X) and required dispensing/prescription rules:
  **not supplied**; never infer a general/OTC schedule from a missing value.
- Barcode, dosage form, units per strip/box, and pack/unit conversion: verify
  against the product and tenant medicine master, not the free-text pack alone.
- Batch number, expiry, invoice quantities, discounts, landed cost and actual MRP:
  read from the supplier bill/pack. The source MRP is per described pack, not
  necessarily per dispensing unit, and may be stale.
- Brand, strength, composition and manufacturer: verify the selected product.

Only explicit user-confirmed values should flow into existing tenant medicine
and purchasing APIs; selecting reference data must not overwrite an existing
tenant medicine.
