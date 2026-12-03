# Receipt print customization

## Desktop flow

Open **Admin → Print settings** in the sidebar (screen 16). **ViewReports** is
required to read the settings; the screen remains read only for those users who
lack **Administer**. **Save settings** validates and writes through
`set_print_settings` with the signed-in actor and reports success or a named
error. **Reload** discards unsaved form edits and loads the persisted values.

The form exposes pharmacy name, multiline address, GSTIN, multiline footer/terms,
five visibility switches, 32/42/58-character width, 1–3 requested copies and
auto-print. Blank identity fields retain the receipt's values. Text lengths,
whole-number copies and supported widths use the domain validation limits.
Invalid edits clear the live preview and cannot be saved.

The adjacent **Live receipt preview** uses `render_receipt_with_options` on an
explicitly marked synthetic sample. “Sample patient”, “Sample prescriber”,
“SAMPLE GSTIN” and “SAMPLE / NOT A SALE” are demonstration labels, not stored
customer information. Every edit refreshes the renderer output. The three widths
change actual line wrapping, and the visibility switches and footer alter that
same output. The page uses the shell scroll, including for long sample terms.

Native fixture views: [1280×900 settings](ui/print-settings-1280x900.png) and
[1180×820 settings](ui/print-settings-1180x820.png). The live form shows a labelled
sample, and its widths can differ from the last saved value until **Save settings**.

## Text-file delivery and auto-print

**Billing → Print last bill** reloads settings using the signed-in actor, renders
the last saved bill, writes one `.txt` under
`%LOCALAPPDATA%\DzyBills\receipts`, and opens it in Notepad. Width, pharmacy identity,
visibility and footer are applied to that actual file. A denied settings read
is reported rather than bypassed; the storage read requires **ViewReports**.

With **Auto-print · open receipt after Save bill** enabled, a successful sale by
a user with Reports permission automatically creates and opens that text file.
The default `false` retains the existing explicit **Print last bill** action.
Saving a sale without Reports permission does not attempt automatic output.

This client does **not** submit a physical printer job or duplicate physical
copies. It writes and opens one receipt file. The saved `copies` value is reported
as a requested count in the output status; the operator chooses the printer and
copy count in Notepad's print dialog. The screen and success message state this
limit explicitly. No real printer or print-spooler integration is claimed.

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

`copies` and `auto_print` are print-behavior values. They are intentionally not
used to duplicate text in `render_receipt_with_options`. The compatibility
wrapper `render_receipt(&receipt)` uses these defaults and retains the existing
receipt fields.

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
