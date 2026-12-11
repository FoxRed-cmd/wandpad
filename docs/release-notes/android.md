## Wandpad 0.1.2 for Android

This release rebuilds the connect screen around Host cards, adds editable saved
connections and makes the Session exist only while the app is visible.

- **Cards and names.** Saved Hosts appear as cards with state, address,
  last-seen and capability chips. A new Host is named `wandpad <last IP octet>`
  by default and can be renamed. Editing its host or port keeps the same
  Pairing, pinned identity and Keystore secret.
- **No background Session.** There is no foreground service or notification
  anymore. Backgrounding or closing the app ends the Session; reopening
  reconnects. Pressing Disconnect at the Host no longer makes the phone
  reconnect automatically.
- **Key feedback.** Keys grow, tint and vibrate while held and show a tooltip
  with their label. Hold-to-repeat still works.
- **Card layouts.** Pad and Keyboard controls are grouped into cards in both
  orientations, without scrolling, and the landscape F1–F12 block fits fully.
- **QR fix.** Scanning a QR code no longer loses the pairing request during the
  Activity restart.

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
