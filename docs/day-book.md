# Day book, expenses, and cash reconciliation

## Day book

The **Ledger** screen loads one branch business day. The day-book table merges
these signed financial events:

| Source | Sign | Cash effect |
|---|---:|---|
| Completed invoice | positive | Only `cash` tenders enter the drawer |
| Customer return / credit note | negative | Only returns against a cash invoice reduce the drawer |
| Expense | negative | Only `cash` expenses enter the drawer |
| Supplier payment | negative | Only `cash` supplier payments enter the drawer |
| Purchase bill | negative | Shown for the day; treated as credit, not drawer cash |
| Customer account payment | positive | Shown as **Account**; excluded from the drawer until a payment mode is captured |

Sales show the invoice number, customer and tender. Returns show the credit-note
number and the original invoice tender. Expenses show category, mode and note.
Purchase bills and supplier payments show the supplier. Rows are newest first.

## Expenses

Categories: rent, salary, utilities, transport, supplies, maintenance, other.
Modes: cash, bank, UPI. Amounts are positive integer paise and notes are optional
(max 200 characters). Recording or deleting an expense requires **Bill**
permission and is audited. Expenses are locked after the day is signed off.

## Cash reconciliation

For the selected day:

```text
expected cash = opening cash
              + cash sales
              - cash refunds from cash invoices
              - cash expenses
              - cash supplier payments
```

The operator enters the opening float and counted drawer. The screen shows
expected, counted and variance. Saving the count requires **Bill** and is audited;
saving again before sign-off updates the same day.

Before the first save, expected cash is derived live. Saving freezes the cash
sales, refunds, expenses, supplier payments, expected and variance components in
`daily_cash_reconciliations`. A later sale, return or expense therefore appears in
the day book but does not rewrite the saved variance that was compared with the
counted drawer. Saving again captures a new snapshot. Migration
`0020_cash_reconciliation_snapshot.sql` added the frozen columns; older rows with
null snapshots derive live values until saved again.

Account receipts are intentionally excluded because the customer-payment API does
not capture a tender mode. Treating them as cash would create a false variance.
Returns against UPI/card/credit invoices also do not reduce the cash drawer.

## Sign-off

The existing pharmacist sign-off remains separate (**SignLedger** permission).
Once a day is signed off, the storage layer rejects new expenses, expense deletion
and drawer-count updates for that date. The UI also disables those actions.

## UI and API

The day book, expense entry and cash reconciliation are part of **Ledger**
(screen 3), below the daily totals. The day book, expenses and cash reconciliation share the
Ledger screen; see the [native Ledger capture](ui/phase10-ledger.png).

```rust
let entries = database.day_book(date, actor).await?;
database.create_expense(&draft, actor).await?;
database.delete_expense(&expense_id, actor).await?;
let reconciliation = database.cash_reconciliation(date, actor).await?;
database
    .save_cash_reconciliation(date, opening, counted, note, actor)
    .await?;
```

## Verification

Storage tests cover a cash sale plus expense, expected cash and variance, a
customer account receipt and a credit-invoice return that must not change the
drawer, and expense rejection after sign-off. The workspace suite reports
**366 passed**; the desktop suite reports **57 passed**.
