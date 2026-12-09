# Wholesale / distributor mode

A customer account can be **Retail** or **Wholesale**. Wholesale accounts can
carry a trade discount and an optional credit limit.

![Wholesale customer account](ui/set10-wholesale.png)

## Product PTR

A medicine can store a **pre-GST PTR** per dispensing unit. For a wholesale
customer the POS grosses it up by the product's GST slab into the tax-inclusive
pricing path, then applies the account trade discount and any offer. The invoice
line snapshots `price_source = 'ptr'`; the bill's MRP column still shows the
actual batch MRP, not the PTR.

![PTR and location fields](ui/set10-ptr.png)

## Pack and carton quantities

![Units, strips or boxes quantity](ui/set10-pack-qty.png)

Billing's quantity selector accepts **Units**, **Strips**, or **Boxes**. The POS
converts to dispensing units using the medicine's strip/box pack before the FEFO
quote, so stock and tax use the correct unit count.

## Trade discount

- Range: 0–50%, stored in basis points.
- Applied automatically to every line of a wholesale customer's bill, on top of
  the line/offer discount.
- Quote and checkout both use the same combined discount, so the on-screen
  total matches the saved invoice.
- GST is recomputed from the discounted taxable value; the invoice snapshots the
  channel (`retail`/`wholesale`) and the trade-discount rate.

## Credit limit

- Optional rupee limit per customer; blank means unlimited.
- Enforced only when a bill's payment mode is **Credit**.
- The check uses the current account outstanding plus the new bill payable.
- Exceeding the limit returns a billing error; the invoice is not saved.

## Minimum order

A wholesale account can require a minimum rupee bill. The check runs on the
goods value after trade discount and offers, **before loyalty redemption**; a
smaller bill is rejected without saving.

## Margin report

GST → Load report shows wholesale revenue (taxable ex-GST), landed cost of all
units sold including free units, and margin for the selected range.

## Customer master

Masters → Customers stores account type, trade discount and credit limit. The
table shows type and trade; Billing shows a wholesale badge with the trade rate.

## Boundaries

- PTR is stored per medicine, not per batch or supplier invoice.
- No carton-level price breaks beyond the strip/box quantity conversion.
- Minimum order applies to wholesale accounts; no per-product minimums.
- Margin uses taxable revenue and landed cost; no expense allocation or
  distributor-accounting statement.
- No separate wholesale invoice series or e-way bill; GST/e-invoice use the
  same invoice records and B2B snapshots.
- Credit limits apply to the account ledger, not to cash/UPI/card bills.
