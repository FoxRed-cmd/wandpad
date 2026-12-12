## Wandpad 0.1.4 for Android

This release fixes two pairing failures: scanning the QR code no longer loses
the waiting request when the scanner rotates the screen, and closing the app
while the Host asks for consent now clears that prompt instead of leaving it
stuck.

- **Scanning keeps the Pairing alive.** The QR scanner can force a different
  orientation. `MainActivity` now handles the configuration changes Compose can
  redraw instead of being recreated, so returning from the scanner no longer
  cancels the waiting request. The Host no longer stores a Pairing that the
  phone never receives.
- **Closing the app clears the Host prompt.** Ending a waiting Pairing now takes
  the socket and its HTTP client before clearing the field, so the close frame
  actually reaches the Host. Backgrounding or closing the app removes the
  pending Allow/Deny prompt immediately instead of leaving it until the offer
  expires.

Download `app-release.apk` below and install it on Android 8.0 or newer.

- **No Google Play Services needed.** No Play Store account, no Google apps, no
  telemetry and no analytics SDK.
- **Install:** allow **Install unknown apps** for the browser or file manager you
  use, then open the downloaded APK.
- **First run:** open **Pair** in the Host window, scan the QR code and approve the
  request at the Host. Without a camera, enter the Host address and 6-digit code
  manually and compare the fingerprint shown at both ends.
- **Updates are manual:** the app checks for a newer release and shows an
  **Open release** link. It never downloads or installs an APK by itself.

The APK is signed. CI verifies the signature with `apksigner` and fails unless
`minSdk` is 26 and `targetSdk` is 36 before attaching it here.
