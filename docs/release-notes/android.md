## Wandpad 0.1.3 for Android

This release makes touch feedback immediate, keeps pressed keys perfectly
still, and fixes two pairing annoyances.

- **Instant key preview.** A pressed key shows its preview in the control
  surface itself instead of opening a popup window on the touch frame, so the
  bubble appears as soon as the cap darkens. Icon-only caps keep their icon.
- **No moving keys.** Pressing darkens the cap and nothing else: caps and Pad
  arrows no longer grow, so neighbouring keys cannot shift under a fast tap.
- **The right label after a layout switch.** After EN/RU (or RU/EN) the preview
  shows the label of the key that was pressed, not the one from the previous
  layout.
- **Fast tab switching.** The Keyboard is built on its first use and then kept
  ready; after that, Pad ↔ Keyboard is an instant placement change. The first
  Keyboard build itself is also cheaper.
- **Manual pairing stays alive.** The certificate probe is replaced by a fresh
  pinned connection after fingerprint confirmation, so the Host's short auth
  deadline no longer expires while a person compares fingerprints.
- **Stable code field.** The pairing code field keeps raw digits and draws the
  `123 456` grouping, so the cursor no longer jumps and backspace does not
  leave stray spaces.
- **Concentric corners.** Controls inside a card use corner radii that follow
  the card, and the text field, locale chips and modifier caps match.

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
