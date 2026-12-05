# DzyBills Companion for Android

Camera and phone-sales companion for a pharmacy desktop: pair over trusted Wi-Fi, build and post a sale from the phone, scan stock barcodes, and upload purchase-bill photos plus on-device Latin OCR for desktop review. The app has no cloud backend and does not post purchase stock automatically.

Android 8.0+ (API 26), Google Play services, JDK 17 and Android SDK 35 are required. The camera scanner may need an initial Google module download. Bill OCR is bundled and works offline.

The default APK supports both 32-bit and 64-bit ARM phones and compresses the native OCR libraries. For an x86/x86_64 emulator build, append `-PincludeEmulatorAbis=true` to the Gradle command. Release builds also shrink code and resources. Compose preview/debug tooling is omitted.

```powershell
$env:JAVA_HOME = 'C:\Program Files\Eclipse Adoptium\jdk-17.0.19.10-hotspot'
$env:ANDROID_HOME = 'C:\Android\android-sdk'
.\gradlew.bat :app:assembleDebug --stacktrace
.\gradlew.bat :app:testDebugUnitTest
```

macOS/Linux: `./gradlew :app:assembleDebug --stacktrace` and `./gradlew :app:testDebugUnitTest` with JDK 17. Configure the SDK using `ANDROID_HOME` or an untracked `local.properties`.

APK: `app/build/outputs/apk/debug/app-debug.apk`. JVM results: `app/build/reports/tests/testDebugUnitTest/index.html`.

Read [the desktop API, pairing, privacy and OCR contract](../../docs/mobile-companion.md). The desktop bridge and pending purchase review must exist before real uploads work. The app never substitutes a simulated success.

Project layout:

- `core/`: JVM-only URI validation, models, serializers, HTTP client and scan/OCR rules.
- `data/`: Android Keystore, private bill drafts, image downscaling and ML Kit OCR.
- `ui/`: Compose Pair, Home, Sale, Stock, Bill and Settings screens.
- `CompanionViewModel.kt`: explicit user operations and error/progress state.
- `MainActivity.kt`: system capture/pickers, Google scanner UI and photo barcode recognition.

No device/emulator was attached during development. Camera, scanner/ML Kit, visual layout and real LAN uploads require device validation; JVM contract tests and APK builds are tracked in [VERIFICATION.md](VERIFICATION.md).
