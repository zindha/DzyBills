# DzyBills Android companion implementation plan

**Goal:** deliver the first LAN camera companion without changing the Rust or desktop projects.

**Architecture:** a single Compose activity and ViewModel, a JVM-only protocol and validation layer, OkHttp for LAN requests, Android Keystore for the bearer token, Google code scanner for camera barcodes, ML Kit for photo barcodes and Latin OCR. Bill images live in private files, with sequential bounded image processing and persisted drafts.

**Spec:** the delegated request; `../../docs/mobile-companion.md` records the exact desktop contract.

**Constraints:** Android SDK 35, min API 26, Kotlin 2.0, Material 3 light theme, no CameraX, no Retrofit, no automatic replay of writes, no device/emulator available, all source changes confined to this project and the companion contract document.

- [x] Create wrapper/build configuration and JVM tests for pairing URI validation, JSON bodies, errors, OCR normalization, duplicate scans, and actual HTTP headers/routes.
- [x] Implement the protocol layer and verify its tests against explicit fixtures.
- [x] Add secure pairing persistence, network client, bounded JPEG processing and ML Kit OCR with private draft recovery.
- [x] Implement Pair/Home/Sale/Stock/Bill/Settings in Compose with validation, progress, retry, and 401 re-pair handling.
- [x] Build using `gradlew :app:assembleDebug --stacktrace`, run `gradlew :app:testDebugUnitTest`, inspect APK and test reports, and document all runtime limitations. Final combined assemble/test/lint passed; see `VERIFICATION.md`.

No Git repository is present in the workspace, so this work is delivered as committable files without creating commits.
