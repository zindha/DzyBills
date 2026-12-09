# Dashboard point-outs

## Desktop Home

Open **Home** after signing in, or select **Refresh** on Home. The desktop calls
`dashboard_summary(today, today, Some(signed_in_user))` once per refresh when the
user has **ViewReports**. It does not use the trusted system actor. Users without
Reports permission see a permission message and unavailable sales/stock values.

The four headline cards show today's net sales (GST included, before round-off),
completed bills, dispensing units sold, and the API's integer-paise average bill.
Compact totals below show discounts, CGST + SGST, sales returns with credit-note
count, and posted purchases with bill count. The payment row retains Cash, UPI,
Card and Credit, including real zero values; these are rounded bill payables, so
they can differ from the net-sales headline by invoice round-off.

**Top medicines** keeps the API's ranking and shows at most five names with units
and net amount. Recent bills retain the latest twelve saved branch invoices.
The **Stock & expiry** card shows current stock at landed cost and MRP, units on
hand, out-of-stock medicines, near-expiry units, and expired units separately.
No trend, reorder threshold or estimated chart is substituted for these values.
The existing TN compliance checklist still shows branch identity, recorded
licence/GSTIN, active pharmacists, scheduled register entries and ledger sign-off.
It is a record review aid, not a compliance certification.

The shell is the page's only scroll owner. Longer recent-bill lists and the
compliance checklist remain reachable by vertical scrolling; no nested table
scroll view or fixed wide viewport is used at 1180×820 or 1280×900.

Native fixture views: [1280×900 Home](ui/dashboard-home-1280x900.png) and
[1180×820 Home](ui/dashboard-home-1180x820.png). These images use an isolated
synthetic pharmacy database, never production customer records.

The storage API exposes a branch-scoped, permission-checked aggregate:

```rust
database
    .dashboard_summary(from, to, actor_user_id)
    .await?;
```

`from` and `to` are inclusive [`BusinessDate`] values. An explicit actor must
have `Permission::ViewReports`; `None` is the existing trusted local/system
context. The query always uses the active branch and the active tenant. It does
not accept a branch selector, so a caller cannot accidentally request another
branch through this API.

## Returned fields

`DashboardSummary` contains:

- `sales_net`: completed invoice net after line discounts and before invoice
  round-off; `taxable`, `cgst`, `sgst`, and `round_off` are the corresponding
  persisted invoice totals.
- `gross`: tax-inclusive sales before discounts; `discount_total` is the
  persisted discount amount.
- `bill_count`, `items_sold`, and `average_bill`. The average is integer-paise
  division of `sales_net / bill_count`, or zero when there are no bills.
- `payment_split`: real completed-bill totals for `cash`, `upi`, `card`, and
  `credit` (the rounded invoice payable amount for each mode).
- `returns_total` and `returns_count`: recorded sales-return credit notes in
  the date range.
- `purchases_total` and `purchases_count`: posted purchase bills whose stored
  supplier invoice date is in the range; total is the GST-inclusive grand total.
- `stock_units_on_hand`, `stock_value_at_cost`, and `stock_value_at_mrp`:
  current balances across every branch batch, including expired stock.
- `out_of_stock_medicine_count`, `near_expiry_units`, and `expired_units`.
- `top_medicines`: at most five medicines, ordered by net invoice-line amount,
  then units, then name. Amount is the stored tax-inclusive line amount after
  discounts and is not reduced by customer returns.

Sales, returns, and their line quantities use the local date of their Unix
timestamp. Purchase bills use `invoice_date`. Inventory and expiry values are
current state, not an historical stock valuation as of `to`.

## Expiry and out-of-stock semantics

Near-expiry counts on-hand units in batches expiring today through 30 days from
the current local date. Expired counts on-hand units in batches before today;
the two counters are intentionally separate. **Out of stock means an active
medicine whose aggregate on-hand quantity is zero. It is not a reorder or
low-stock threshold**, and `reorder_level_units` is not used by this query.

All monetary values remain integer-paise `Money` values. Empty branches return
real zero aggregates and an empty top-medicines list; no estimates or inferred
values are inserted.
