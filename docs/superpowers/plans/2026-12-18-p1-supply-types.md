# P1-17 Exports/SEZ + Bill-to/Ship-to GST Implementation Plan

**Spec:** `docs/gst-returns.md` boundaries + approved design 2026-12-18. Goal: GST supply classification (exports, SEZ) with zero-rated/IGST treatment, B2B bill-to/ship-to snapshots, and GSTR-1/3B/e-invoice/e-way support. Out of scope: port/shipping-bill details, export credit-note section, mobile/bridge supply types.

## Stages

- [x] Domain `supply.rs`: `SupplyType` (Regular, ExportWithIgst, ExportUnderLut, SezWithIgst, SezUnderLut), `SupplyDetails::resolve`, `ResolvedSupply`, `GstSplit`; billing error variants; `tax_inclusive_line_with_split` (zero-rated uses the discounted price as taxable value).
- [x] Storage migration 0050: invoice `supply_type`, `ship_to_gstin/name/address/state`; quote/create supply wrappers; returns split-aware; sync payload + live apply + cloud optional validation.
- [x] Domain GST returns: `Gstr1Invoice` supply/ship-to fields; `exp` WPAY/WOPAY; SEZ `inv_typ: S`; GSTR-3B 3.1(b) zero-rated fields; e-invoice `SupTyp`/`ShipDtls`; e-way `subSupplyType`/`subSupplyDesc`.
- [x] Storage statutory: GSTR-1 query + HSN B2B classification; GSTR-3B zero-rated grouping and regular-only 3.2 split; `einvoice_data` supply/ship-to snapshot.
- [x] Desktop: Supply selector + ship-to entries in the billing customer card; quote/create use supply methods; clear/reset fields; card height adjusted.
- [x] Tests: domain supply rules + GSTR-1 exp/SEZ schema validation + e-invoice/e-way; storage export/ship-to invoice snapshot, return, GSTR-1/3B, e-invoice and sync payload.
- [x] Docs, progress, graph update.
