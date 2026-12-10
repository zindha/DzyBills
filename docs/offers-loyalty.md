# Offers, free units, and loyalty

## Offer master

**Masters → Offers** lists the active branch's time-bound schemes. An offer is:

| Field | Meaning |
|---|---|
| Name | Staff-facing scheme name |
| Medicine | One branch medicine, or **All medicines** |
| Kind | **Percent off** or **Buy X get Y** |
| Percent | 0.01–100 percent, stored as basis points |
| Buy / free units | Positive whole units; free units are granted per complete buy group |
| Valid from / to | Inclusive ISO dates |
| Active | Disabled offers are kept but never applied |

Storage is `offers` in migration `0017_offers_loyalty.sql`. Creating or updating
requires **Administer**; listing requires **ViewReports**. The form and table
are the native screen 18.

## Automatic line application

Billing and checkout call the same `sale_line_data` path, so a quote and the
saved bill use the same scheme. For each line:

1. Load active offers matching the medicine or **All medicines** on the branch
   business date.
2. Estimate each offer's value from the paid quantity and the weighted MRP of
   available batches.
3. Choose the highest-value offer; ties keep the newest offer.
4. A percent offer raises the line discount to the offer percent but never
   lowers a cashier-entered discount.
5. A buy-get offer grants `(paid units / buy units) * free units` free units.
   A cashier-entered discount remains in force.

Free units are dispensed from stock first-expiry-first-out together with the paid
units. The bill line's `units` is the total dispensed and `free_units` is the
free portion. Totals, GST, and the invoice amount are computed on
`units - free_units` only. Free goods therefore reduce stock without adding
revenue or GST. Returns use the paid quantity, so free goods cannot be refunded
as cash or credit.

The scheme name is snapshotted on the bill line and on the receipt. Offers are
not retroactive: editing or disabling an offer affects later quotes only.

## Loyalty

- A customer earns **1 point per complete ₹100 of the final payable**, after
  loyalty redemption.
- One point redeems for **₹1**.
- Redemption is post-tax: it reduces the payable total but does not change the
  taxable value or CGST/SGST already computed for the tax invoice.
- Points live in `loyalty_entries` as signed movements. The balance is derived by
  summing them; it is never cached.
- A credit bill posts the **post-redemption** payable to the customer ledger. A
  fully redeemed credit bill writes no customer ledger entry because the ledger
  amount must be positive.
- Billing shows the selected customer's points and a compact redemption field.
  **Use** clamps the request to the balance and the amount payable. Saving a
  blank field means zero redemption.
- `loyalty_points_earned` is stored on the invoice and added to the customer
  balance in the same transaction as the invoice.

Customer selection is optional for cash/UPI/card and mandatory for **Credit**.
The same search is used for credit and loyalty.

## Receipts and sync

The receipt prints `Loyalty -₹X` and `Points -R redeemed +E earned` before
`TOTAL`, so taxable value, GST, round-off, loyalty, and payable reconcile.
`Receipt` carries `loyalty_discount`, `loyalty_points_redeemed`, and
`loyalty_points_earned`.

The cloud payload includes `free_units` on each line, `discount_bp`, and the
invoice loyalty fields. Cloud validation recomputes each line with
`tax_inclusive_line_with_discount` on paid units, returns zero totals for a
free-only batch row, verifies header GST on the pre-loyalty total, and checks
`total_paise + loyalty_discount_paise == grand_total`. Cloud SQLite/PostgreSQL
schemas store the loyalty columns and per-line `free_units`.

![Offers and schemes screen](ui/phase10-offers.png)

The selected-customer loyalty-points panel in Billing is not captured yet; it remains in Phase 10 follow-up.

## Verification boundary

Storage tests cover percent application, buy-get stock deduction, loyalty
earn/redeem, insufficient points, free-only batch rows, free units excluded from
returnable quantity, and a fully redeemed zero-payable credit bill. Cloud tests cover a discounted buy-get invoice with
loyalty and a free-only second batch. No native screenshot of screen 18 or the
loyalty panel was captured in this change; the desktop was compiled and its
existing tests passed.

## API

```rust
let offer_id = db.create_offer(&draft, actor).await?;
db.update_offer(&offer_id, &draft, actor).await?;
let offers = db.offers(actor).await?;

let quote = db.quote_invoice(&draft).await?;
let balance = db.customer_loyalty_points(&customer_id, actor).await?;
let completed = db
    .create_invoice_with_loyalty(&draft, points_to_redeem, actor)
    .await?;
```
