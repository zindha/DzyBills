# Receipt print customization

## Desktop flow

Open **Admin → Print settings** in the sidebar (screen 16). **ViewReports** is
required to read the settings; the screen remains read only for those users who
lack **Administer**. **Save settings** validates and writes through
`set_print_settings` with the signed-in actor and reports success or a named
error. **Reload** discards unsaved form edits and loads the persisted values.

The form exposes pharmacy name, multiline address, GSTIN, multiline footer/terms,
five visibility switches, 32/42/58-character width, 1–3 requested copies,
auto-print, and a **Delivery** card for text-file, Windows-printer, or
network-printer output. Blank identity fields retain the receipt's values. Text
lengths, whole-number copies and supported widths use the domain validation
limits. Invalid edits clear the live preview and cannot be saved.

The adjacent **Live receipt preview** uses `render_receipt_with_options` on an
explicitly marked synthetic sample. “Sample patient”, “Sample prescriber”,
“SAMPLE GSTIN” and “SAMPLE / NOT A SALE” are demonstration labels, not stored
customer information. Every edit refreshes the renderer output. The three widths
change actual line wrapping, and the visibility switches and footer alter that
same output. The page uses the shell scroll, including for long sample terms.

Native fixture views: [1280×900 settings](ui/print-settings-1280x900.png) and
[1180×820 settings](ui/print-settings-1180x820.png). These captures predate the
**Delivery** card but still show the identity, visibility, width, copies and
preview controls. The live form shows a labelled sample, and its widths can
differ from the last saved value until **Save settings**.

## Label languages

Print settings also select the label command language and size:

- **SVG** keeps the existing Code 39 label file opened through the OS print
  dialog.
- **TSPL** emits TSPL2 `SIZE`/`GAP`/`TEXT`/`BARCODE`/`PRINT` commands.
- **ZPL** emits ZPL II `^XA`/`^PW`/`^LL`/`^BCN` commands.

Label width and height are validated between 20 and 120 mm. With **Text file**
delivery, TSPL/ZPL commands are written as `.tspl`/`.zpl` files under `labels`
and opened for inspection. With Windows or network delivery they are sent as raw
bytes using the configured queue/host, copies and timeout. SVG labels always use
the file/open path. Physical label printer output has not been hardware-tested.

## Paper and document media

Print settings supports four media:

- **Thermal** — ESC/POS receipt or text file; 32/42/58-character widths.
- **Dot matrix** — fixed-column text at 80 or 132 columns, sent as raw text to
  the selected Windows/network printer or written as a `.txt` file.
- **A4** / **A3** — a printable HTML invoice opened in the default browser for
  the operating-system print dialog. The document includes the shop logo when a
  PNG/JPG path is configured, plus invoice, customer, batch, quantity, rate, GST
  and total sections. Paper size is set with CSS `@page`.

The shop logo path is stored in print settings and embedded as a local `file://`
image for HTML documents. It is not printed on ESC/POS or dot-matrix output.
Receipt/detail visibility switches apply to all media; A4/A3 bypass the raw
printer delivery setting because the browser owns the print dialog.

## Delivery, ESC/POS, and auto-print

**Delivery** selects one of three destinations:

- **Text file** preserves the earlier behavior: one `.txt` under
  `%LOCALAPPDATA%\DzyBills\receipts`, opened in Notepad, with printer and copies
  chosen in the print dialog.
- **Windows printer** submits raw ESC/POS bytes to a named Windows spooler queue.
  A blank queue name resolves the current Windows default printer.
- **Network printer** sends raw ESC/POS bytes over TCP to a host and port,
  normally port `9100`.

The raw modes initialize the printer, select PC437, print the same wrapped text
as the preview, bold the `TOTAL` line, feed, optionally kick the cash drawer, and
optionally cut the ticket. The configured `copies` value is submitted as real
copies in one job. **Test receipt** sends the sample receipt through the current
form values without saving them; **Test label** sends a matching TSPL/ZPL label
through the same destination. Common thermal printers have no rupee or Tamil
font, so `₹` is transliterated to `Rs.` and unsupported glyphs become `?`; the
text preview remains Unicode.

**Billing → Print last bill** reloads settings using the signed-in actor and
uses the selected destination. With **Auto-print · print receipt after Save
bill** enabled, a successful sale by a user with Reports permission prints or
opens the receipt automatically. Saving a sale without Reports permission does
not attempt automatic output. A denied settings read is reported rather than
bypassed; the storage read requires **ViewReports**.

Text-file mode still does not submit a printer job; the operator chooses the
printer and copy count in Notepad. The success message names the actual
destination, and no physical output is claimed when the operating system
rejects the job.

**Verification boundary.** No physical thermal, dot-matrix, A4 or A3 printer was
attached. HTML documents are generated and opened, but physical page alignment
and logo scaling must be checked per printer. The
Windows spooler transport compiles and submits a `RAW` job but has not printed
on hardware. The network transport was exercised only against a loopback TCP
listener (two copies over one connection), not against a real printer. Network
connect and write timeouts are 2 seconds. `paper_width_chars` is a text wrap
width, not millimetres: 32 characters suits 58 mm paper and 42 suits 80 mm
paper. Verify alignment, cut, drawer pulse, and the printer's code page on the
actual device before relying on them at the counter.

Receipt customization is stored as JSON under the `app_settings` key
`print_settings`. The domain type is `PrintSettings` and the storage methods
are:

```rust
let settings = database.print_settings(actor_user_id).await?;
database.set_print_settings(&settings, actor_user_id).await?;
```

An explicit read actor needs `Permission::ViewReports`; an explicit write actor
needs `Permission::Administer`. `None` is the trusted local/system context.
Malformed, missing, or semantically invalid stored JSON is ignored and reads
return `PrintSettings::default()` without crashing or rewriting the raw value.

## Fields and defaults

| Field | Default and meaning |
|---|---|
| `pharmacy_name` | Empty: keep the name supplied by the `Receipt`; max 120 characters |
| `address` | Empty: keep the address supplied by the `Receipt`; max 240 characters |
| `gstin` | `None`: keep the receipt GSTIN; max 15 characters when supplied |
| `footer_terms` | `Thank you. Get well soon.`; max 500 characters |
| `show_gstin` | `true` |
| `show_doctor` | `true` |
| `show_patient` | `true` |
| `show_batch_expiry` | `true` |
| `show_gst_breakup` | `true`, showing taxable, CGST, and SGST |
| `paper_width_chars` | `42`; only `32`, `42`, and `58` are accepted |
| `copies` | `1`; only `1..=3` are accepted |
| `auto_print` | `false` |
| `output` | `text_file`; also `windows_printer` and `network_printer` |
| `printer_name` | Empty selects the Windows default printer; max 120 characters |
| `network_host` | Required for `network_printer`; max 253 characters |
| `network_port` | `9100`; required and non-zero for `network_printer` |
| `cut_paper` | `true` for raw ESC/POS output |
| `open_cash_drawer` | `false`; sends the ESC/POS drawer pulse |

`copies` and `auto_print` are print-behavior values. They are intentionally not
used to duplicate text in `render_receipt_with_options`. The compatibility
wrapper `render_receipt(&receipt)` uses these defaults and retains the existing
receipt fields. Older stored settings without the printer fields load with
`text_file`, port `9100`, cutting enabled, and no drawer pulse.

## Rendering

```rust
let text = dzybills_domain::render_receipt_with_options(&receipt, &settings);
```

The renderer applies the configured pharmacy identity, visibility switches,
GST breakup, batch/expiry line, footer, and character width. Long lines are
wrapped at the selected width, including long names and footer terms. Invalid
options passed directly to the renderer fall back to defaults; persistence
rejects them through `PrintSettings::validate()` instead.

The settings are local app settings, not invoice data. Existing receipts keep
their captured customer, doctor, GST, batch, expiry, and monetary values; print
customization changes presentation only.
