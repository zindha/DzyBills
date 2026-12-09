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
tested shape. Reconciliation is recomputed from the chosen file; the app does not
download GSTR-2B/2A from GSTN or persist a statement archive.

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

## Boundaries

- Inter-state IGST and B2CL are supported; no export/SEZ or bill-to/ship-to.
- E-way bill JSON captures Part A and Part B; portal submission, cancel and Part B
  update go through a GSP/middleware adapter, not direct NIC.
- GSTR-3B ITC covers captured purchase invoices. GSTR-2B/2A reconciliation is
  file-import only; there is no GSTN download, GSTR-2B statement archive, ITC
  reversal, or the 3.2/4B tables.
- GSTR-1 JSON is validated against a pinned third-party schema mirror; GSTN
  portal/offline-utility acceptance is still not tested.
- GSTR-9 is a working annual summary. GSTR-9C is a working reconciliation: the
  GST screen accepts audited turnover/CGST/SGST/IGST/ITC figures per financial
  year, compares them with local GSTR-9 totals, and exports JSON/CSV with
  differences. It is not a portal-schema GSTR-9C and does not reconcile audited
  P&L expenses or other income. E-way and IRP submission
  use GSP/middleware adapters; direct NIC/IRP encryption/certification and
  submission retry are not implemented. E-way cancel/Part B update and e-invoice
  cancel are implemented against that adapter.
- Period is derived from the date range's first month after validating that the
  range stays in one month.
