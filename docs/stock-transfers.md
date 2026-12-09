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
   a branch-local master is created from the snapshot (rack/bin copied; barcodes
   are not). Each lot is topped into the destination batch, an `mrp_history`
   `transfer_in` row is written, and a `transfer_in` movement is posted.
3. **Cancel** (source branch, before receipt): source lots are restored and
   `transfer_cancel` movements are posted.

Transfer numbers are per source branch and fiscal year (`TR/<FY>/<seq>`). The
Transfers screen lists the 100 newest incoming and outgoing transfers for the
active branch, with batch-level detail.

![Incoming and outgoing transfers](ui/set8-transfers.png)

![Transfer detail with batch lots](ui/set8-transfer-detail.png)

When two masters share a name and strength, Medicine choices add the
manufacturer and then an occurrence suffix (`#2`), so the selected label resolves
to one inventory row.

## Boundaries

- All-or-nothing receive; no partial receiving or short-shipment adjustment.
- No barcode copy to a destination medicine; barcodes remain branch-local.
- No transfer valuation/GST document, no e-way bill, and no in-transit stock
  report across branches.
- Expired lots cannot be sent (FEFO excludes them) and cannot be received if
  they expire while in transit; the source may cancel them back.
- Reception creates a missing destination master; it does not merge differently
  named batches or reconcile MRP differences beyond writing history.
