# GST returns and e-invoice

## GSTR-1 working export

GST → **GSTR-1** writes a JSON and CSV pair under the local `exports` folder for
one return month. The export includes:

- B2B invoices grouped by recipient GSTIN with rate-wise CGST/SGST or IGST.
- B2C supplies grouped by place of supply, rate and INTRA/INTER (`b2cs`).
- Inter-state B2C invoices above ₹2.5 lakh in `b2cl`, with IGST items.
- Credit notes from customer returns (`cdnr` for B2B, `cdnur` for B2C),
  including IGST.

The JSON carries the published GSTR-1 portal fields: `version`, `gstin`, `fp`,
`gt`/`cur_gt`, B2B, `b2cs` with `sply_ty`, credit notes, and split
`hsn.hsn_b2b` / `hsn.hsn_b2c` rows. It is validated against a pinned third-party mirror of the GSTR-1 draft-07
portal schema (`crates/domain/tests/fixtures/gstr1_portal_schema.json`,
SHA-256 `34848899f1d816bf11d1373333b8404c3e0997c9df5894e1ec6e777c1c3602ad`).
This is not proof of GSTN acceptance; it has not been uploaded or run through
the GSTN offline utility.

The recipient GSTIN, place of supply, and local business invoice date are
snapshotted on the invoice at sale time. Multi-month date ranges are rejected;
select dates inside one return month. Billing sends a B2B recipient's GSTIN state
and an optional explicit place-of-supply state code to the invoice; an
inter-state place produces IGST instead of CGST/SGST.

![GST returns and e-invoice](ui/set9-einvoice.png)

## GSTR-3B working export

GST → **GSTR-3B** writes JSON and CSV with 3.1(a) outward taxable supplies and
CGST/SGST/IGST **net of customer credit notes**, plus 4A input-tax credit from
purchase bills: taxable value and input CGST/SGST or IGST. Invoice and
credit-note counts are included in a `dzybills` metadata block.

The export also carries the 3.2 split and the 4(B)/4(D) ITC tables. 3.1(a)
excludes export and SEZ supplies (see below), which are reported in 3.1(b)
zero-rated fields (`zero_rated_taxable`, `zero_rated_igst`); 3.2 covers regular
supplies only. 3.2
splits the net outward supplies (again net of customer credit notes) into
**inter-state** (IGST) and **intra-state** (CGST/SGST) rows, comparing each
invoice's snapshotted place of supply with the branch GSTIN's state code
(Tamil Nadu fallback `33`). 4(B) sums the month's ITC reversal register
(manual entries) plus rule-based reversals from the latest archived 2B
statement: invoices and amendments flagged ITC-unavailable or reverse-charge
that have not already been linked to a manual reversal. 4(D) is 4A minus
4(B) per tax head. JSON gains `sup_details.inter_sup`, `sup_details.intra_sup`,
`itc_elg.itc_rev` and `itc_elg.itc_net`; CSV gains matching rows. This remains
a working export, not a portal-schema GSTR-3B filing; cess is not reversed or
reported, and there is no tax-paid liability ledger or carry-forward.

## GSTR-9 working annual summary

GST → **GSTR-9** uses any date inside one financial year and exports the full
1 April–31 March period as a working JSON and CSV pair. The summary includes
gross outward taxable value, CGST/SGST and invoice value; customer credit notes;
net outward supplies; purchase ITC taxable value plus input CGST/SGST/IGST; and
rate-wise and month-wise annual rows. The JSON carries `gstin`, `fp` (March of
the FY end), `fy`, and `gstr9.outward`, `gstr9.credit_notes`,
`gstr9.net_outward`, `gstr9.itc`, `gstr9.rates` and `gstr9.months`.

This is a working annual reconciliation summary, not a GSTN schema-validated
GSTR-9 filing. GSTR-9C compares separately entered audited figures with these
GSTR-9 totals; it is not a portal-schema filing. There is no tax-paid/liability
ledger, prior-year carry-forward, or portal acceptance. Dates that cross
financial years are rejected.

## GSTR-2B / 2A purchase reconciliation

GST → **GSTR-2B / 2A purchase reconciliation** imports the supplier-statement
JSON downloaded from the GST portal. Leave the path blank to read
`%LOCALAPPDATA%\DzyBills\import\gstr2b.json`, or enter the downloaded file's
path. The parser accepts the `data` wrapper and direct `docdata` form, item-level
`itms`/`items` tax (`txval`, `camt`/`cgst`, `samt`/`sgst`, `iamt`/`igst`,
`csamt`/`cess`), document-level tax fallback, `idt`/`dt`, amendments (`b2ba`) and
supplier notes (`cdnr`/`cdnra`), whose `typ` distinguishes credit and debit
notes. Credit notes subtract from portal ITC totals; debit notes add. Reverse
charge (`rchrg`/`rev`) and ITC-blocked documents are retained for review.

The statement is matched to posted purchase bills by supplier GSTIN and invoice
number. Matching searches all branch bills, because a GSTR-2B month can include
prior-period invoices reported late; such rows are labelled **Booked outside
selected period**. The selected month is used only to decide which unmatched
purchase bills are **Missing in portal**. Other statuses are **Matched**,
**Mismatch** (taxable, CGST, SGST, IGST, invoice value or cess differ),
**Missing in books**, **Supplier GSTIN missing**, and **Credit note**/**Debit
note**. The summary shows counts and the number of rows needing ITC review; each
row shows its book and portal invoice value. **Export CSV** writes the
reconciliation, including book/portal taxable and tax totals per row, under the
local `exports` folder. Matching is exact after trimming and uppercasing GSTIN
and invoice number; there is no leading-zero probable match or ₹1 tolerance.
GSTR-2A document-level files are accepted, but real 2B files are the primary
tested shape. The app does not download GSTR-2B/2A from GSTN, but every
imported file is **archived**: the parsed statement is stored per branch and
return month with its SHA-256 fingerprint, and re-importing the same file is a
no-op. When several files exist for one month the newest import is the active
snapshot. **Load archived** re-runs reconciliation from the newest snapshot
without needing the original file; archive listing shows the file name and
document count.

**ITC reversal register.** The GST screen adds an **ITC reversal register
(GSTR-3B 4B)** panel for the selected month: choose a reason (Rule 37, Rule
42, Rule 43, Ineligible credit, Other), document label, optional note and
CGST/SGST/IGST amounts, then **Add reversal**; entries list with **Delete**.
Reconciliation rows whose ITC needs review and carry positive portal tax
(ITC-unavailable, reverse-charge, mismatched or missing-in-books invoices and
amendments) show a one-click **Add reversal** button that saves a linked entry
using the portal tax split with the Ineligible-credit reason; such linked
documents are excluded from the rule-based 4(B)(2) total so credit is never
reversed twice. Manual entries can be added or adjusted through the form;
nothing is posted until an operator adds an entry, and the register feeds the
GSTR-3B 4(B)/4(D) rows.

![GSTR-2B purchase reconciliation](ui/set10-gstr2b-reconciliation.png)

## E-invoice IRP submission

The offline INV-01 preview is separate from portal submission. Configure an
IRP/GSP endpoint and bearer token, then **Submit e-invoice to IRP** sends the
INV-01 JSON plus seller GSTIN/invoice number. The response may contain `Irn`,
`AckNo`, `AckDt` and `SignedQRCode`; these are stored in `irp_submissions`.
**Save signed QR** writes the returned payload as an SVG under the local
`exports` folder. The adapter does not perform direct IRP RSA/AES encryption or
IRP signing; those are delegated to the GSP. Offline deterministic IRN hashes
are previews, not IRP-issued numbers.

## E-way bill working draft

GST → **Generate e-way JSON** takes a completed invoice number and writes a
NIC-style payload under the local `exports` folder: `fromGstin`/`toGstin`
(`URP` for B2C), `docNo`/`docDate`, `totalValue`, `cgstValue`/`sgstValue`/
`igstValue`/`totInvValue`, `itemList` with HSN/quantity/taxable/rate fields, and
Part B `vehicleNo`/`transDistance`/`transporterId`/`transDocNo`/`transDocDate`.
The ₹50,000 threshold is enforced. Enter a vehicle number and distance to save
Part B against the bill and emit `draft:false`; transport document number and
date are optional but must be supplied together. Blank transport emits
`draft:true` with null transport fields. **Load saved Part B** reloads the stored
values. Transport data is stored locally in `eway_transports`.

**Portal submission** sends the generated NIC-style payload to a configured
GSP/middleware endpoint, not directly to NIC. Save an HTTPS endpoint (HTTP is
allowed only on loopback for tests) and a bearer token, then use **Submit e-way to
portal**. The request body is `{"gstin", "invoice_number", "eway"}` with
`Authorization: Bearer <token>` and `Gstin` headers. A successful response must
include an e-way bill number and may include bill date/validity; attempts and raw
responses are stored in `eway_submissions`. Direct NIC RSA/AES authentication and
payload encryption are deliberately delegated to the GSP. The token is stored in
the local SQLite settings; protect the database file and rotate the token.

**Cancel and Part B update** send GSP actions for a submitted bill. Cancel takes
a NIC reason code 1-4 and an optional remark; update reuses the saved Part B
vehicle/document values. Both actions require an existing submitted e-way bill,
record attempts in `eway_actions`, and replace nothing in `eway_submissions`.
There is no validity retry or direct NIC certification.

## E-invoice / IRN

For a completed B2B invoice, enter its number in the GST screen and generate an
INV-01-style JSON plus a 64-character IRN hash:
`sha256(seller GSTIN + fiscal year + "INV" + invoice number)`.

This is an offline preview. **Submit e-invoice to IRP** sends the generated
payload to the configured GSP/middleware adapter and stores the IRP number,
acknowledgement, and signed QR. **Cancel e-invoice** sends a CANCEL action with a
reason code 1-4 and optional remark; attempts are recorded in `irp_actions`.
Direct NIC IRP authentication, payload encryption, and CMS signing remain
delegated to the GSP.

## Portal retry queue

Failed e-way and e-invoice portal operations are queued for durable retry
(GST → E-way bill → **Portal retry queue**). Five operations are tracked:
e-way submit, e-way cancel, e-way Part B update, e-invoice submit and
e-invoice cancel. When an immediate call is rejected or the endpoint is
unreachable, the exact request payload is stored in `portal_retry_queue` and
scheduled with backoff: 1 minute, 5 minutes, 15 minutes, 1 hour, then every
6 hours. After **8** failed attempts the entry becomes **abandoned** with the
last portal error shown in the queue card.

The desktop retries due entries quietly every 5 minutes while signed in;
**Retry all now** resets pending and abandoned entries to attempt zero, sends
them immediately and reports attempted/submitted/failed/abandoned counts.
Retries re-read the current GSP/IRP configuration, verify the invoice still
exists locally, and replay the shared response handling: a successful e-way
submit updates `eway_submissions`, a successful cancel/Part B update adds a
new `eway_actions` row, a successful IRP submit updates `irp_submissions`, and
a successful IRP cancel adds a new `irp_actions` row. A successful manual
resubmission clears any pending queue entry for that invoice and operation.
Direct NIC/IRP encryption and signing remain delegated to the GSP.

## Exports, SEZ and bill-to/ship-to

Billing's **Supply** selector supports Regular, Export with IGST, Export under
LUT/bond, SEZ supply with IGST and SEZ supply under LUT/bond. Regular sales
keep intra/inter-state GST from the place of supply. Exports fix the place of
supply at `96` (outside India), clear the buyer GSTIN and reject Indian
ship-to details; Export with IGST charges IGST at the slab rate while Export
under LUT is zero-rated. SEZ supplies need the recipient GSTIN on the customer
and follow the SEZ state for place of supply; SEZ with IGST charges IGST and
SEZ under LUT is zero-rated. On zero-rated lines the full discounted price is
the taxable value with no GST back-calculation.

The ship-to GSTIN, name and address fields implement bill-to/ship-to for
Regular B2B and SEZ invoices: the customer (bill-to) must have a GSTIN, the
ship-to GSTIN must be 15 letters/digits, and the ship-to state (derived from its
GSTIN) becomes the expected place of supply. The invoice snapshots
`supply_type`, `place_of_supply`, `customer_gstin`, `ship_to_gstin`,
`ship_to_name`, `ship_to_address` and `ship_to_state`; credit notes compute
zero-rated returns without tax and the snapshot travels in the invoice sync
payload (older payloads default to `regular`).

**GSTR-1** renders exports under the `exp` section grouped by `exp_typ`
(`WPAY` for Export with IGST, `WOPAY` for LUT) and SEZ supplies in `b2b` with
`inv_typ` `S`; regular B2B ship-to keeps `ctin` = bill-to GSTIN and `pos` =
ship-to state. Exports and SEZ are excluded from `b2cs`/`b2cl`; credit notes
remain in `cdnr`/`cdnur` (there is no export credit-note section) and HSN
classifies export/SEZ rows as `hsn_b2b`. **GSTR-3B** excludes export and SEZ
invoices (and returns against them) from 3.1(a) and the 3.2 split, reporting
them in new `zero_rated_taxable`/`zero_rated_igst` fields (`sup_details.zero_rated`,
CSV row `3.1(b)`, net of zero-rated credit notes); `zero_rated_igst` carries
IGST paid on zero-rated exports/SEZ. **E-invoice** INV-01 uses `SupTyp`
`EXPWP`/`EXPWOP` for exports (buyer Gstin `URP`) and adds `ShipDtls` when
ship-to is present; the working e-way payload sets `subSupplyType` `3` with
`subSupplyDesc` `Export` (otherwise `1`/`Supply`). Port/shipping-bill details
remain out of scope.

## Boundaries

- Inter-state IGST and B2CL are supported. Exports (with IGST or under LUT) and
  SEZ supplies (with IGST or under LUT) and B2B bill-to/ship-to are supported on
  the desktop; the Android bridge/mobile stays Regular-only. Port/shipping-bill
  details and a separate export credit-note section are not implemented.
- E-way bill JSON captures Part A and Part B; portal submission, cancel and Part B
  update go through a GSP/middleware adapter, not direct NIC.
- GSTR-3B ITC covers captured purchase invoices. GSTR-2B/2A reconciliation is
  file-import only (no GSTN download); imports are archived per month and the
  ITC reversal register (CGST/SGST/IGST only, no cess) feeds 4(B)/4(D). 3.2
  splits outward supplies into inter-state and intra-state. There is no
  tax-paid liability ledger, ITC carry-forward/opening balance or portal
  submission.
- GSTR-1 JSON is validated against a pinned third-party schema mirror; GSTN
  portal/offline-utility acceptance is still not tested.
- GSTR-9 is a working annual summary. GSTR-9C is a working reconciliation: the
  GST screen accepts audited turnover/CGST/SGST/IGST/ITC figures per financial
  year, compares them with local GSTR-9 totals, and exports JSON/CSV with
  differences. It is not a portal-schema GSTR-9C and does not reconcile audited
  P&L expenses or other income. E-way and IRP submission
  use GSP/middleware adapters with a durable retry queue (backoff, attempt
  cap, manual retry); direct NIC/IRP encryption/certification remains
  delegated to the GSP. E-way cancel/Part B update and e-invoice cancel are
  implemented against that adapter.
- Period is derived from the date range's first month after validating that the
  range stays in one month.
