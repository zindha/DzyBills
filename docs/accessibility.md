# Accessibility

DzyBills targets keyboard-first pharmacy counters and Android phones with
TalkBack. This page records what the UI exposes and what has not been verified
on real assistive hardware.

## Desktop

- **Keyboard path:** F2 focuses medicine search, F3 quantity, F4 payment, and
  F8/F10 saves the bill. Enter adds a medicine or activates the focused action;
  Up/Down moves through suggestions and table rows; Escape closes the suggestion
  list. Tab/Shift+Tab retain native order.
- **Visible focus:** buttons, entries, choice controls, billing rows and grid
  rows draw a two-pixel high-contrast focus outline. The payment selector keeps
  the focus indicator around the whole group.
- **Screen-reader roles:** action buttons expose a button role, label, enabled
  state, selected-state description and a default action. Navigation buttons
  expose their label and “Current screen” when selected. Text inputs retain
  Slint's native text-input accessibility (selection, clipboard, password and
  value editing). The payment selector exposes its four labeled mode buttons.
- **Billing grid:** the selected medicine row exposes a button role with
  “Select <medicine>”; suggestion rows expose “Add <medicine>” and
  “Select <medicine>”. Batch, expiry, purchase rate, sales rate, MRP, discount
  and schedule values remain readable text.
- **Tables:** selectable dense rows expose a list-item role and activate with
  Space or Enter. Column headers and cell values remain text; a screen reader
  may read cells individually rather than announcing a full table row.
- **Contrast:** ink is `#0f172a` on `#ffffff`/`#f6f8fb`; muted text is
  `#64748b`; accent text is `#0f766e`; warning/error text uses dedicated dark
  tones on tinted surfaces. Disabled text is intentionally low contrast because
  the action is unavailable.
- **Language:** the shell, headings and primary actions switch between English
  and Tamil. Invoice numbers, medicine data and validation messages remain
  English so they are not mistranslated.

## Android companion

- Standard Material 3 buttons, text fields, navigation items and dialogs carry
  their own TalkBack semantics. Every screen and major section title is marked
  as a heading, so TalkBack users can jump by heading.
- Busy, error and notice panels use polite live regions. Bill thumbnails carry
  “Bill page N thumbnail”; navigation icons are decorative because their
  labels are visible and already announced.
- Primary actions have at least 52–56 dp height; the quantity controls use
  56×52 dp minimums. Text fields use visible labels and supporting text.
- The app uses the system font scale. Long content is inside the single vertical
  scroll container.
- Pending offline writes expose the write label and a labeled **Discard**
  action. Background retry does not change the visual queue.

## Verification boundaries

- No automated WCAG, NVDA, Narrator or TalkBack audit is claimed.
- Native screenshots and Windows UI Automation verify control bounds, labels,
  foreground identity and process stability, not spoken screen-reader output.
- Tamil speech depends on the installed system voice; the app does not bundle a
  Tamil TTS engine.
- The dense desktop tables are optimized for keyboard and sighted scanning. A
  future table-role implementation may improve full-row announcement.
- Physical touch targets and one-handed reach were not measured on a device.

## Checks

```powershell
cargo fmt --all -- --check
cargo check -p dzybills-desktop --offline -j1
cd apps/mobile
$env:JAVA_HOME = 'C:\Program Files\Eclipse Adoptium\jdk-17.0.19.10-hotspot'
.\gradlew.bat :app:testDebugUnitTest :app:assembleDebug --no-daemon
```

Use Narrator on Windows and TalkBack on Android for a manual pass. Test F2/F3/F4,
Enter/Space, Tab/Shift+Tab, Escape, heading navigation, live announcements and
the 200% system text scale.
