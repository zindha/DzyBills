# Findings

- `crates/storage/src/billing.rs` already calls the same `sale_line_data` FEFO allocator in quote and create paths, so quote detail fields can be derived from its allocations.
- `batches` stores cost and MRP; medicine rows store schedule and GST; there is no stored sales rate separate from MRP, so sales rate is the allocated MRP/unit price.
- `InvoiceRecord` currently exposes taxable/CGST/SGST/round-off/total but no gross or discount; invoice lines similarly store MRP as `unit_price_paise`.
- Returns currently recompute gross refund with `tax_inclusive_line`; they must read original line discount basis points and apply the discount to returned units.
- `require_permission` treats `None` as trusted system context. Search should use it with `Permission::Bill` and `Permission::ManageInventory` for explicit actors.
- `apps/desktop` is explicitly out of scope and will remain unedited; its worker can add the new draft field/call-site adaptations.
- `crates/cloud` calls the legacy tax helper and is explicitly out of scope for behavior changes.
