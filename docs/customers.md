# Customers and credit (udhaar) accounts

## Scope of this slice

This slice adds the customer master, the credit account that pharmacy counters in
Tamil Nadu call **udhaar**, the Masters screen that operates them, and the
billing-side picker that posts a credit sale to an account. Set 1 is complete.

## Billing a credit sale

On the Billing payment card, choosing **Credit** reveals a customer search:

1. Type a name, mobile number, or nothing to list every account (up to eight).
2. Each choice reads `Name · mobile · owes ₹X`.
3. **Save · F8** posts the invoice and the ledger entry together.

The desktop refuses a credit bill without a selected account with *"Search and
select a credit customer before saving this bill."* Storage stays permissive for
that combination so older callers and fixtures keep their behavior — a credit
invoice with no `customer_id` simply leaves no balance.

After the sale the picker clears and the Masters → Customers list is refreshed,
so the new balance is visible immediately.

## Desktop screen

**Masters → Customers** (`screen == 17`) is visible to roles with the `Bill`
permission, because the counter staff who take credit sales are the people who
maintain these accounts.

| Region | Content |
|---|---|
| Table | Name, phone, outstanding balance, status. Selecting a row loads it into the form and targets the payment card. |
| Edit card | Name (required), mobile, address, GSTIN. **Save customer** creates when nothing is selected and updates the selected account otherwise. **Clear form** resets the selection and inputs. |
| Payment card | Shows "‹name› owes ‹amount›", takes an amount in rupees and an optional note, and is disabled until a customer is selected. |

Money is formatted from persisted paise with `money_text`; the payment amount is
parsed by `Money::parse_rupees`, so `250` and `250.50` are exact and anything
malformed is rejected before storage is called.

The list is refreshed at startup and after every save or payment. A missing
phone shows as `—` rather than a blank cell.

## Data model

Migration `0016_customers.sql` adds:

| Table | Purpose |
|---|---|
| `customers` | Branch-scoped customer master: name, 10-digit mobile, optional address and GSTIN, active flag. Phone is unique per branch; an empty phone is stored as `''` so walk-in accounts stay distinguishable. |
| `customer_ledger_entries` | One row per account movement. `kind` is `credit_purchase` (adds to the balance) or `payment` (reduces it). A `credit_purchase` row must carry `invoice_id`; a `payment` must not. |
| `invoices.customer_id` | Links a bill to the customer that carries its balance. Nullable, so every pre-existing invoice and every walk-in sale keeps working. |

The running balance is **derived**, never stored:

```sql
SUM(CASE WHEN kind = 'credit_purchase' THEN  amount_paise
         ELSE                            -amount_paise END)
```

That keeps partial statements consistent when a payment is recorded between two
credit sales, and means no reconciliation job is needed. The alternative —
a stored `outstanding_paise` column — would drift on any missed update.

## Rules

- **Credit sales post in the same transaction as the invoice.** `create_invoice`
  inserts the invoice, then — only when `payment_mode` is `credit` **and** the
  draft carries a `customer_id` — writes the ledger row. A failed ledger write
  rolls back the invoice, so no bill can exist with a missing account entry.
- **Bills without a customer id keep the old behavior.** Credit-mode invoices
  created before this migration, or by a caller that does not pass a customer,
  simply leave no balance. This is deliberate: making `customer_id` mandatory for
  credit bills would have broken every existing caller and test at once.
- **Payments are permission gated.** `record_customer_payment` requires the
  `Bill` permission for an explicit actor; a trusted system caller passes `None`.
- **Amounts are integer paise.** Payments are rejected at zero or below, so a
  zero-rupee entry can never pad the history.

## API surface (storage)

| Method | Purpose |
|---|---|
| `create_customer(&CustomerDraft) -> String` | Create; validates name, phone, GSTIN, lengths. |
| `update_customer(&str, &CustomerDraft)` | Rename, re-phone, deactivate. |
| `customers(include_inactive)` | List for a Masters table. |
| `customer(&str)` | One record, `None` when absent from this branch. |
| `search_customers(query, limit)` | Name/phone substring, capped at 100. |
| `record_customer_payment(&str, Money, note, actor)` | Append a payment row. |
| `customer_statement(&str) -> CustomerStatement` | Balance + newest 100 entries + total count. |
| `customer_statement_page(&str, u32) -> CustomerStatement` | One 100-entry page with `page`, `page_size` and `has_more`. |
| `customer_outstandings(include_zero)` | Every customer's balance, newest activity first. |

`InvoiceDraft::for_customer(id)` sets the customer on a bill without adding a
constructor argument to existing call sites.

## Validation

`CustomerDraft::validate` enforces:

- name is 1–200 characters after trimming;
- phone is empty **or** a 10-digit number starting 6–9 (Indian mobile);
- address is at most 200 characters;
- GSTIN is 15 alphanumeric characters when supplied.

## Tests

Ten domain tests (`crates/domain/src/customers.rs`) cover validation, ledger
kind round-tripping, sign direction, labels, and phone de-duplication. Eight
storage tests (`crates/storage/src/customers.rs`) cover create/update,
deactivation filtering, search by name and phone, credit-invoice posting,
payment reduction, rejection of zero payments, unknown-customer statements, and
the guarantee that a cash invoice creates no ledger entry.

![Billing credit and customer selection](ui/phase10-billing-credit.png)

![Customers screen with account statement](ui/phase10-customers.png)

## Known limits

- Credit returns post a distinct `credit_return` ledger entry and allocate the
  invoice's loyalty redemption proportionally. Udhaar reduces without appearing
  as an account payment in the day book. All returns with a customer restore
  redeemed points and reverse earned points proportionally.
- Opening balances can be recorded once per customer for shops migrating from
  Localwell or ShopAid. The Customers screen shows the 0–30, 31–60 and 61+ day
  ageing of the unpaid balance; payments settle the oldest debts first.
- Statements page in 100-entry blocks in the customer screen; there is no
  free-text search or date filter inside the statement.
