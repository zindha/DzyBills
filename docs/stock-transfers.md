# Stock transfers, rack/bin, and MRP history

## Rack and bin

A medicine master stores an optional rack (up to 40 characters) and bin (up to
20 characters). The Inventory table shows **Rack · Bin**, the new-medicine form
accepts both, and the Receive panel has a **Save location** action for existing
medicines.

## MRP history

Every receipt into a batch writes an immutable `mrp_history` row with the MRP,
batch, source (`receipt`, `purchase`, or `transfer_in`), reference, and actor.
The Receive panel shows the six newest observations for the selected medicine.
Re-receiving the same batch at a changed MRP therefore leaves both prices
visible; old rows are never rewritten.

![Inventory rack/bin column and initial selection](ui/set8-inventory-initial.png)

![Inventory rack/bin selection and MRP history](ui/set8-inventory-mrp-history.png)

## Inter-branch transfers

Masters are branch-scoped, so a transfer snapshots the sending medicine master
and each batch lot onto the transfer.

1. **Send** (inventory permission): choose a destination branch and one or more
   medicines with units. Stock is allocated FEFO, source lots are reduced, and
   `transfer_out` movements are posted immediately. The transfer stays
   **In transit**.
2. **Receive** (destination branch, inventory permission): each line finds a
   destination medicine by name, strength, dosage form, HSN, and manufacturer. If none exists,
   a branch-local master is created from the snapshot, rack/bin and source
   barcodes are copied, and existing destination masters receive any missing
   barcodes. Each lot is topped into the destination batch, an `mrp_history`
   `transfer_in` row is written, and a `transfer_in` movement is posted.
3. **Partial receive**: the destination can enter received units per line in
   display order (comma-separated). Omitted lines receive zero; the header stays
   **In transit** with received/remaining units visible until every line is
   complete. An empty quantity list receives all remaining units.
4. **Cancel** (source branch, while in transit): only the unreceived remainder
   is restored to the source lots and `transfer_cancel` movements are posted.
   Units already received stay at the destination; the transfer becomes
   cancelled.

Transfer numbers are per source branch and fiscal year (`TR/<FY>/<seq>`). The
Transfers screen lists the 100 newest incoming and outgoing transfers for the
active branch, with batch-level detail, cost/MRP/GST valuation and an e-way
threshold indicator. **Export document** writes a working stock-transfer/e-way
Part-A JSON document with GSTINs, lines, unit cost/MRP, GST rates and valuation.

![Incoming and outgoing transfers](ui/set8-transfers.png)

![Transfer detail with batch lots](ui/set8-transfer-detail.png)

When two masters share a name and strength, Medicine choices add the
manufacturer and then an occurrence suffix (`#2`), so the selected label resolves
to one inventory row.

## Boundaries

- The transfer document is a working JSON draft, not a NIC e-way submission.
- **Export in-transit** writes a tenant-wide CSV of open transfers using the
  remaining units, cost, GST and MRP; partially received transfers value only
  their unreceived remainder.
- Not a NIC e-way portal submission; that remains GSP/external.
- Expired lots cannot be sent (FEFO excludes them) and cannot be received if
  they expire while in transit; the source may cancel them back.
- Reception creates a missing destination master; it does not merge differently
  named batches or reconcile MRP differences beyond writing history.
