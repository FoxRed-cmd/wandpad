# Releasing the Android Client

The APK is attached to the GitHub Release for a `vX.Y.Z` tag by
`.github/workflows/release-android.yml`. The Host and Client share one tag; #21
adds the Host artifacts to the same release.

## Release signing

Never commit a keystore or its passwords. The release build reads four values
from the environment, or from the same names as Gradle properties in
`~/.gradle/gradle.properties`:

| Environment variable | Gradle property | Meaning |
| --- | --- | --- |
| `WANDPAD_KEYSTORE_PATH` | `wandpad.keystore.path` | path to the `.jks` file |
| `WANDPAD_KEYSTORE_PASSWORD` | `wandpad.keystore.password` | store password |
| `WANDPAD_KEY_ALIAS` | `wandpad.key.alias` | key alias inside the store |
| `WANDPAD_KEY_PASSWORD` | `wandpad.key.password` | key password |

Without all four, `assembleRelease` still runs but produces an explicitly
unsigned `app-release-unsigned.apk`; `assembleDebug` is unaffected. The release
workflow refuses an unsigned artifact.

### One-time keystore creation

Run this somewhere outside the repository and keep the result backed up; losing
it means future APKs cannot update an installed one.

```sh
keytool -genkeypair -v \
  -keystore wandpad-release.jks \
  -alias wandpad \
  -keyalg RSA -keysize 4096 -validity 10000 \
  -dname "CN=Wandpad"
```

For GitHub Actions, store the file as base64 in the repository secrets:

```sh
base64 -w0 wandpad-release.jks
```

Required repository secrets (Settings → Secrets and variables → Actions):

- `WANDPAD_KEYSTORE_BASE64` — the base64 output above
- `WANDPAD_KEYSTORE_PASSWORD`
- `WANDPAD_KEY_ALIAS`
- `WANDPAD_KEY_PASSWORD`

### Local signed build

```sh
export WANDPAD_KEYSTORE_PATH="$HOME/wandpad-release.jks"
export WANDPAD_KEYSTORE_PASSWORD='…'
export WANDPAD_KEY_ALIAS=wandpad
export WANDPAD_KEY_PASSWORD='…'
cd client
./gradlew --no-daemon assembleRelease
```

Verify what was produced:

```sh
APK=client/app/build/outputs/apk/release/app-release.apk
"$ANDROID_HOME/build-tools/36.0.0/apksigner" verify --print-certs "$APK"
"$ANDROID_HOME/build-tools/36.0.0/aapt2" dump badging "$APK" |
  grep -E "package:|sdkVersion:|targetSdkVersion:"
```

## Cutting a release

1. Set the matching `versionName` (and bump `versionCode`) in
   `client/app/build.gradle.kts`.
2. Merge the change; confirm CI is green.
3. Tag the same commit on the integration branch and push the tag:

   ```sh
   git tag v0.1.0
   git push origin v0.1.0
   ```

4. The tag triggers `release-android.yml`, which builds, signature-checks and
   attaches `app-release.apk` to the GitHub Release with
   `docs/release-notes/android.md` as the body.
5. To rebuild an existing tag without moving it, run the workflow manually
   (`workflow_dispatch`) and pass the existing tag.

The app's in-process update check reads
`https://api.github.com/repos/FoxRed-cmd/wandpad/releases/latest`, compares
`tag_name` (without `v`) to `BuildConfig.VERSION_NAME` and only links to
`html_url`. It never downloads or installs anything.

## No Play Services

The Client depends on CameraX-free embedded ZXing for QR scanning, OkHttp for
the Session and update check, Conscrypt for TLS 1.3 on API 26–28, and AndroidX.
Audit after any dependency change:

```sh
cd client
./gradlew --no-daemon :app:dependencies --configuration releaseRuntimeClasspath |
  grep -Ei 'play-services|firebase|analytics|crashlytics' && echo 'FOUND' || echo 'clean'
```

Expected result: no matches. The QR stack resolves to
`com.journeyapps:zxing-android-embedded:4.3.0` → `com.google.zxing:core:3.4.1`;
there is no CameraX and no Play Services. The merged manifest also has no Play
Services provider; check the APK directly with:

```sh
"$ANDROID_HOME/build-tools/36.0.0/aapt2" dump xmltree --file AndroidManifest.xml \
  app/build/outputs/apk/release/app-release.apk |
  grep -Ei 'play-services|firebase|analytics|crashlytics'
```

Audited at the time of writing: zero matches in the `releaseRuntimeClasspath`
tree and in the merged manifest.

## Manual checks that CI cannot do

- Install the signed `app-release.apk` on a clean Android 8.0 device with no
  Google Play Services and launch it.
- Scan a Host QR code with the device camera over the LAN and pair.
- Complete a Session (Pad, keyboard, media) and reconnect after backgrounding.
- Confirm the update banner appears for a newer tag and only opens the release
  page; confirm it never starts a download or installer.
- Confirm the release install replaces an older signed build without uninstall.
