# Doctors and referral commission

Masters → **Doctors** (administrator) keeps the referring-doctor master and the
all-time referral commission ledger for the active branch.

## Master

A doctor stores name, optional council registration, specialty, mobile, referral
commission from 0% to 50%, and an active flag. Registration numbers are unique
inside a branch when present. Inactive doctors stay visible for history but are
not offered on Billing.

## Billing attribution

Billing's **Referral** picker lists active doctors. Selecting a master snapshots
that doctor's name and registration onto the invoice, replacing free-text doctor
details, so the printed receipt and prescription register match the master.

For an attributed bill with a non-zero rate:

- `basis = invoice taxable total` (after line/offer discounts, before loyalty)
- `commission = round(basis × rate_bp ÷ 10,000)` in paise
- one signed `doctor_commission_entries` row is written in the invoice
  transaction with kind `invoice`

Customer returns attributed to that invoice write a negative commission row on
the returned taxable amount, using the original rate, in the same transaction as
the return. Partial returns therefore reduce the balance proportionally.

## Phone sales

The Android sale screen searches active doctors and sends the selected
`doctor_id`. The bridge then uses the same invoice-with-doctor path as the
desktop, so phone bills snapshot the master and post commission identically.
Without a selection, the phone bill carries no referral commission.

## Payouts

The Doctors screen shows **Earned**, **Paid**, and **Outstanding** per doctor,
all time in the active branch. **Record payout** posts cash, bank, or UPI
payments with an optional reference and note, dated to the local business day.
Payouts may exceed the earned balance (an advance); it becomes a negative
outstanding amount.

![Doctors master and referral commission](ui/set7-doctors.png)

## Doctor-wise sales and GST

GST → Load report shows doctor-wise bills, taxable value, CGST, SGST, total and
council registration for the selected range. Unattributed bills are grouped as
**Walk-in / no doctor**; the GST export CSV includes the same section.

![Doctor-wise GST](ui/set10-doctor-gst.png)

## Boundaries

- Commission is calculated on taxable value, not MRP or collected amount.
- Payout dates follow the local business date; there is no back-dating control.
- Master/payout writes require Administer; reads are branch-posted with the
  current session.
- Verifying the loaded Referral choices is static: the Home “Start/Resume bill”
  route and sidebar Billing both call `load-doctors()`, but a collapsed Slint
  `Choice` does not expose its model through UI Automation.

Billing shows the active-doctor picker above the medicine search; the choice
starts at **No referral doctor**.

![Billing referral picker](ui/set7-billing-referral.png)
