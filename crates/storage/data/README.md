# Built-in medicine catalogue

`medicine_catalog.tsv.gz` is the starter catalogue seeded into a new DzyBills
database so a pharmacy can enter a purchase bill immediately, without creating
every medicine by hand first.

The file is tab-separated (not CSV) so no field needs quoting; the first line is
the header `name	mrp_paise	manufacturer	pack	composition`.

## Source

- Dataset: [junioralive/Indian-Medicine-Dataset](https://github.com/junioralive/Indian-Medicine-Dataset)
- Upstream licence: MIT (Copyright (c) 2024 JuniorAlive)
- Snapshot used: `DATA/indian_medicine_data.csv`, downloaded 2026-11-29
- Transform: keep active (`Is_discontinued = FALSE`) allopathic rows with a
  positive price, normalise whitespace, and de-duplicate on `(name, pack)`.
  Result: 244,579 rows, 5.32 MB gzip.

## Columns

| Column | Meaning |
| --- | --- |
| `name` | Brand/product name, including strength and form where the source has it |
| `mrp_paise` | Printed MRP in paise (source price × 100) |
| `manufacturer` | Manufacturer name |
| `pack` | Pack description, e.g. `strip of 10 tablets` |
| `composition` | Composition/strength text, semicolon-separated |

The catalogue is a **reference list**, not a regulatory master. It has no HSN,
GST rate, drug schedule, barcode or batch data. Those must be confirmed on the
medicine master or on the purchase line before a bill is posted.

## Important caveats

- The upstream repository is MIT-licensed, but the provenance of the underlying
  product data is not documented by its maintainer. Treat this as a development
  starter. Before commercial release, replace it with a licensed Indian drug
  database (for example CIMS or Medispan) or a verified source you have the
  right to redistribute.
- Prices are a point-in-time MRP snapshot and may be stale. The purchase bill's
  actual landed cost and MRP always win.
- No GST, HSN, schedule H/H1/X or barcode values are inferred. The UI must ask
  for them and mark them as unverified when they come from the starter row.
- The catalogue is read-only reference data. User edits belong to the tenant's
  `medicines` master.

## Seeding contract

- Seed only when the catalogue is empty (or when a newer bundled catalogue
  version is present), in one transaction per batch, streamed from the gzip so
  startup memory stays flat.
- Never overwrite a tenant's edited medicine or its GST/schedule values.
- The seed must be idempotent: running it twice must not duplicate rows.
