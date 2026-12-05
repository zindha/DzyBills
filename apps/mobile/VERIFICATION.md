# Android companion verification — 2026-11-29

## Phone sales update — 2026-12-05

The sale screen now builds a local cart, requests a desktop quote, selects a
payment mode/customer/loyalty, and posts an idempotent phone sale. It renders the
desktop receipt text. New JVM coverage verifies the quote, create and customer
search routes and JSON.

- `:app:testDebugUnitTest`: **39 tests, 0 failures, 0 errors, 0 skipped**.
- `:app:lintDebug`: **0 errors, 11 warnings**.
- `:app:assembleDebug`: BUILD SUCCESSFUL, exit 0.
- APK: 21,946,930 bytes (20.93 MiB), SHA-256
  `2447334890CFDF660E74E65787D6E15A0E5D55CC49CD15A7BFCDFB99D0BD29EE`.
- Limit: no physical phone or emulator was attached. The checkout layout, camera
  scanner, real LAN sale and receipt display were not runtime-tested; only JVM
  protocol tests and a compile/APK build are claimed.


Built on Windows using the included Gradle 8.11.1 wrapper, JDK 17, Android SDK/build tools 35, AGP 8.7.3 and Kotlin 2.0.0.

## Debug APK

Command run from this project: `gradlew.bat :app:assembleDebug --stacktrace`.

Result: **BUILD SUCCESSFUL**, exit 0. APK:

```text
D:\Projects\DzyBills\apps\mobile\app\build\outputs\apk\debug\app-debug.apk
21,946,930 bytes (20.93 MiB)
SHA-256: 5C4D6890716F09F1640A888758F962E381BACD38ABB9B0214F17D6AB50498B1E
```

Android `apksigner verify --verbose` passed (APK Signature Scheme v2, one debug signer). `aapt dump badging` confirmed package `com.dzybills.companion`, version `0.1.0`, min API 26, target API 35, and `arm64-v8a` / `armeabi-v7a`. The merged APK requests Internet, network state and AndroidX's private receiver permission; it does not request camera/storage access.

The APK includes bundled Latin OCR and both ARM native libraries. Removing unused preview tooling and emulator binaries and compressing native libraries reduced the first debug build from 54,721,461 bytes to the size above. Add `-PincludeEmulatorAbis=true` when building for a later x86 emulator.

## JVM tests

Command run: `gradlew.bat :app:testDebugUnitTest --stacktrace`.

Result: **36 tests, 0 failures, 0 errors, 0 skipped** across four suites:

- PairingTest: 10 — encoded QR/manual URLs, version/scheme checks, missing/duplicate parameters, credentials/path/query/fragment/port rejection, IPv6 and token validation.
- ProtocolTest: 11 — pair/lookup/sale/stock/bill bodies, paise and expiry validation, optional hints, 401/413 and other JSON/non-JSON errors.
- OcrAndScanTest: 5 — whitespace/CRLF normalization, preserved Tamil/punctuation, duplicate/new barcode quantities, leading zeros and quantity bounds.
- ApiClientTest: 10 — real HTTP to a local MockWebServer, exact routes/auth, pairing identity, search encoding, lookup flags, sale/stock, upload byte progress/status, 401, 413, redirect refusal and mutation replay prevention.

The mutation replay test was observed failing before the fix: OkHttp replayed a sale request on `503 Retry-After: 0`. Marking write bodies one-shot prevented that follow-up; the full suite then passed.

Reports: `app/build/reports/tests/testDebugUnitTest/index.html` and XML files under `app/build/test-results/testDebugUnitTest/`. Build and test logs remain locally as ignored `.log` files.

## Final combined check

After the Android 8.0/8.1 theme and backup-rule fixes, the final source was checked together with:

```text
gradlew.bat :app:assembleDebug --stacktrace :app:testDebugUnitTest :app:lintDebug
BUILD SUCCESSFUL in 30s
53 actionable tasks: 25 executed, 28 up-to-date
```

Exit 0. JVM XML reports again confirm **36 tests / 0 failures / 0 errors / 0 skipped**. Android lint reports **0 errors, 11 warnings**: three deliberate synchronous preference commits for credential/acceptance cleanup, seven available dependency upgrades beyond the selected cached versions, and one target SDK 35 compatibility notice. Lint HTML: `app/build/reports/lint-results-debug.html`. Camera/scanner/visual behavior is still not claimed as tested.

The required `graphify update .` completed after source changes. It reported existing missing SQL grammar and empty JSON-node extraction warnings; these do not affect the Android build.

## Runtime limits

`adb devices -l` returned no attached devices. Camera capture/intents, Google scanner/module availability, actual ML Kit recognition, visual/accessibility behavior and real LAN bill uploads were **not runtime-tested**. The APK build and JVM contract/logic were tested. A desktop bridge conforming to [the v1 contract](../../docs/mobile-companion.md) is still required; the app contains no simulated desktop.

The default camera scanner is Google's code-scanner UI. Continuous sale scanning reopens it after each match; cancel it to review/send. Imported barcode photos use the explicitly requested Play-services ML Kit barcode API. Latin OCR cannot reliably read Tamil handwriting; purchase drafts require desktop review.
