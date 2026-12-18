# Counter POS Pass A recovery handoff

The supplied `posrefs/ref3.webp` reference was viewed. This session changed only
`theme.slint`, shell/Home/Billing and local components in `main.slint`, view
formatting/RSS in desktop `main.rs`, `docs/ui-design.md`, and README. Other dirty
storage, bridge, domain, mobile and desktop glue edits predated this work or were
made concurrently and were not reverted.

Implemented: #1f4e79 blue bars, #e8edf2 canvas, 28px controls/rows, square corners,
30px identity bar, flat module tabs, real Masters child tabs, 24px status bar,
table-first compact Home, seven-column POS billing grid, real rate/GST view
fields, schedule badges, 290px summary/payment panel, existing account/loyalty
and discount/lot details, F10/End save, session Hold and Cash Bill draft preview.
Windows working-set RSS was absent from the current checkout and restored using
the already-present windows-sys dependency and a three-second presentation timer.

All **172** original callback names in the captured baseline remain; one local
preview callback was added. The baseline is in
`C:\Users\ZK Tech\AppData\Local\Temp\opencode\dzybills-pos-dec11-baseline`.
No callback signatures were changed.

The workspace changed from the original brief's 16 screens/269 tests to 22
screens and a much larger suite across restarts. Existing real quote fields
(batch, expiry, purchase/sales rate, MRP, line discounts, offers) were retained in
the selected-line details instead of being invented or dropped.

Build attempts were guarded against concurrent Cargo/rustc work. One local build
reached Slint and found an extra closing brace after the sidebar replacement.
The current file has balanced braces. Another session's
`docs/ui/pos-runtime-build.stderr.txt` subsequently recorded a successful native
build (5m35s) of the shared source, with only the two documented unsafe-code
warnings from the new RSS measurement. Multiple independent builds/checks and a
`.planning/billing-core-completion/verify.ps1` runner then appeared concurrently.
This session stopped starting builds to honor the one-build requirement.

Prepared scripts (outside source scope):

- `C:\Users\ZK Tech\AppData\Local\Temp\opencode\capture-pos-dec11.ps1`
  creates a fresh isolated fixture, uses UIA and Win32 HWND/PID/foreground checks,
  captures Home/Billing at both requested sizes and a Cash Bill draft, and checks
  Hold/resume, Clear, Tamil, master tabs and F2/F3. It closes its process in finally.
- `C:\Users\ZK Tech\AppData\Local\Temp\opencode\verify-pos-dec11.ps1`
  runs the seven exact gates serially in the requested target/profile with -j1.
  It refuses to start while another Cargo/rustc build is active. Outputs are
  `docs/ui/pos-dec11-gates/`.

The capture script was run after loading it explicitly as UTF-8 (Windows
PowerShell `-File` otherwise interpreted the no-BOM source as ANSI). It created
fixture `D:\DzyBills-temp\pos-dec11-640a8b263d074ee4b12883a222f54568`, logged in,
and captured **`docs/ui/pos-home-1280.png` (1280x900)** and
**`docs/ui/pos-home-1180.png` (1180x820)**. Both were viewed and show the new
Home. The proof records the owning PID, exact foreground HWND, client size and
resident bytes (172,244,992 and 172,949,504 bytes); the live pill reads 171 MB
because it is sampled every three seconds. The capture then added the three
real quoted cart lines but stopped at `Missing Bill Summary`: the shared binary
was built at 10:04:21, before the final summary/payment/preview edit at 10:06:32.
Its old payment heading was still `Payment`. That binary is explicitly not final
Billing evidence. Native stderr was empty. Normal CloseMainWindow did not exit
within eight seconds, so the script killed its own app and recorded that cleanup.

All other existing pos-*.png files with older timestamps belong to earlier
passes. Neither a complete capture-script success nor any seven-gate success is
claimed. Field indices are in the script because native LineEdit names are blank
in Slint 1.9.2; the emitted `pos-dec11-billing-automation.txt` confirms the form
order. The final conditional customer/payment form should be rechecked after
rebuild.

Remaining: assign a single UI/build owner, compile after all edits settle, inspect
new native screenshots, resolve any layout/runtime issues, run all seven gates,
record exact current suite counts/RSS/screenshot paths, run `graphify update .`,
and replace this handoff with final evidence. D: free space fell from 3.75GB to
2.63GB during concurrent builds; no unrelated caches or user data were deleted.
No process started by this session remains running.

Tool limits: `openchamber_report` was not exposed by discovery (including a
namespace-filtered search). `rust_diagnostics` was not available either; the
user explicitly supplied Cargo gate commands remain the requested validation.
