# Wandpad

Turn an Android phone into a wireless touchpad, keyboard and media remote for a computer on the local network.

Host runs on Windows and Linux; Client is a native Android app. Pair once by scanning a QR from the Host window, then reconnect automatically. Control stays on the LAN: no cloud, no account, no telemetry. The Host is a headless Rust core plus a separate window: WinUI 3 on Windows (ADR-0006, ADR-0007), GTK4/libadwaita on Linux (ADR-0008).

**Status:** early v1. The Host has a TLS 1.3 WebSocket Session with QR Pairing, saved Pairings, tray and autostart, plus X11, Windows and Wayland/uinput input backends; the Client has the Pad, keyboard, media, text and saved Hosts. Remaining v1 polish (full gesture set, RU/EN, release packaging) is landing in later slices.

The full design is in [docs/spec.md](docs/spec.md), vocabulary in [GLOSSARY.md](GLOSSARY.md), decisions in [docs/adr/](docs/adr/). On Linux Wayland, run [`wandpad setup`](docs/wayland.md) once, then log out and back in.

Platform support: Windows 10/11; Linux Wayland (GNOME, KDE, wlroots) and X11; Android 8.0+. Wayland permissions are in [docs/wayland.md](docs/wayland.md); the person-runnable window matrix is in [docs/manual-linux-window.md](docs/manual-linux-window.md).

## Windows

Grab `Wandpad-<version>-setup.exe` from a GitHub Release and run it; it installs per-user under `%LOCALAPPDATA%\Programs\Wandpad` with no administrator rights and adds a Start Menu shortcut. The installer carries the Host core and the self-contained WinUI 3 window (in `window\`), so it needs no prerequisites and no download at install time; the window opens on first launch. Accept the standard Windows firewall prompt on first launch. Builds are unsigned, so SmartScreen needs **More info → Run anyway**, and controlling elevated windows needs the Host started as administrator. Install, uninstall, autostart, firewall, toast and installer-size details are in [docs/windows.md](docs/windows.md).

## Repository layout

```
host/          Rust crate: the headless Host core
linux/window/  nested Cargo workspace: the GTK4/libadwaita Host window
windows/ui/    C# WinUI 3 Host window, UI-free library and view-model tests
client/        Android Gradle project: the Client
protocol/      shared JSON fixtures (wire protocol and local channel) used by both sides
packaging/     NSIS installer; nfpm, AUR and package-removal scripts
docs/          spec, ADRs, platform notes, release notes and agent notes
```

The Linux window is a separate `wandpad-window` binary built from `linux/window`; the core workspace excludes it, so the core build never needs GTK. In a development build both binaries land side by side in `target/release/`; the packages and tarball install them side by side too (`/usr/bin/wandpad` and `/usr/bin/wandpad-window`).

## Prerequisites

- [rustup](https://rustup.rs). The pinned toolchain in `rust-toolchain.toml` is installed automatically on the first `cargo` command: Rust 1.100.1, with `rust-version = 1.89` as the minimum for both workspaces.
- `pkg-config` and the GTK 4.6 / libadwaita 1.1 development packages **only** to build the Linux Host window from source (Ubuntu 22.04: `sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev`). The core build and the Windows window need neither.
- .NET SDK 10 **only** to build or run the Windows Host window from source. The Rust core, its tests, the Linux build and the installed Windows app need no .NET SDK or Windows App SDK.
- JDK 21 (for example Temurin) for Gradle and the Android build.
- Android SDK with platform 36 and build-tools 36.0.0. Point `ANDROID_HOME` at it, or create the ignored `client/local.properties` with `sdk.dir=/path/to/android-sdk`.

No global Gradle install is needed: use the checked-in wrapper.

## Build and test the Host

Run from the repository root:

```sh
cargo run -p wandpad -- --version   # prints "wandpad 0.1.0"
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

This is the whole core: on Windows it builds `wandpad.exe` with the listener, tray and CLI and opens no window of its own; on Linux it is headless and leaves the window to the separate `wandpad-window` process. None of it needs the .NET SDK.

## Build and test the Linux Host window

The GTK4/libadwaita window is a nested Cargo workspace outside the core one, so the core build never needs GTK. It compiles against the Ubuntu 22.04 baseline — GTK 4.6 and libadwaita 1.1 — and uses only Adw 1.1 APIs (ADR-0008), so install the development packages and `pkg-config` first (Ubuntu 22.04: `sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev`):

```sh
cd linux/window
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --release --locked   # -> ../../target/release/wandpad-window
```

`--version` works without a display; `--self-test` opens and closes the real window under Xvfb. The release packages install both binaries.

## Build and test the Windows Host window

The WinUI 3 window is a separate .NET project outside the Cargo workspace:

```powershell
dotnet build windows/ui/Wandpad.HostWindow/Wandpad.HostWindow.csproj -warnaserror
dotnet test windows/ui/Wandpad.HostWindow.Core.Tests/Wandpad.HostWindow.Core.Tests.csproj -warnaserror
pwsh -File windows/ui/scripts/publish.ps1
pwsh -File windows/ui/scripts/run-published.ps1
```

The publish is unpackaged and self-contained, so it needs neither the .NET runtime nor the Windows App SDK installed. The installer build (`makensis`) and the packaging gate are in [docs/windows.md](docs/windows.md).

## Install on Linux

Release artifacts are a `.deb` (Ubuntu/Debian), `.rpm` (Fedora), a
`wandpad-$version-linux-x86_64.tar.gz`, and AUR `wandpad-git` / `wandpad`
recipes. There is no AppImage in this release: the tarball is the generic
fallback. The packages install both halves — `/usr/bin/wandpad` (core) and
`/usr/bin/wandpad-window` (GTK4/libadwaita) — plus the icons, the
`dev.wandpad.Host.desktop` entry and a systemd user unit. The tarball has the
same files but does not pull dependencies: it needs GTK4 4.6+ and libadwaita
1.1+ at runtime. Then run the one-time permission setup and log out and back
in:

```sh
sudo apt install ./wandpad_<version>-1_amd64.deb   # or dnf / AUR / tarball
wandpad setup
```

`wandpad setup` creates the dedicated `uinput` group, installs the udev rule
for `/dev/uinput` and loads the module through one `pkexec` prompt. It records
what it created; the package pre-remove hooks run `wandpad setup --remove`,
which removes that rule and only the memberships setup added. Install commands,
portal/clipboard notes and uninstall/rollback are in
[docs/linux.md](docs/linux.md).

## Build and test the Client

```sh
cd client
./gradlew assembleDebug
./gradlew test
./gradlew lint
```

The unit tests read the shared fixtures from `protocol/fixtures`; Gradle passes their location to the tests, so no extra setup is needed.

## Install the Android Client

Every [GitHub Release](https://github.com/FoxRed-cmd/wandpad/releases) carries a signed
`app-release.apk`.

1. On the phone, open the release page and download `app-release.apk`.
2. Allow installs from that source: Android 8.0+ asks once under **Install unknown
   apps**; enable it for the browser or file manager you use.
3. Open the downloaded file and install it. The Client needs Android 8.0 or newer.
   It does **not** need Google Play Services, a Play Store account or any Google
   app.
4. First run: open **Pair** in the Host window, scan the QR code, then approve the
   request at the Host. Without a camera, enter the Host address and the 6-digit
   code by hand and compare the fingerprint shown at both ends.

Updates are manual downloads. The app asks GitHub for the latest release and, when
it is newer, shows a non-blocking **Open release** link. The check is owned by the
application and a successful answer is cached for the process, so rotating or
reopening the Activity does not query GitHub again; failures are retried. The
banner can be dismissed for that version. The app never downloads or installs an
APK on its own. The Client contains no telemetry and no analytics SDK, and does
not depend on Google Play Services.

## CI

`.github/workflows/ci.yml` runs on every push to `main` and every pull request:

- Host: `cargo fmt --check`, clippy with warnings denied and tests, on Linux and Windows; no UI toolkit is needed.
- Linux Host window: on Ubuntu 22.04 with GTK 4.6/libadwaita 1.1 dev packages, `cargo fmt`, clippy, tests and a release build in `linux/window`, then a `--version` check without a display and a `--self-test` that presents the real window under Xvfb; the desktop entry identity is validated too.
- Windows Host window: `dotnet build -warnaserror` and the UI-free view-model tests.
- Windows installer: builds the core and the self-contained publish, runs `makensis`, and gates the artifact with `Test-Packaging.ps1` (including a 7-Zip listing of both executables and the .NET runtime).
- Client: `assembleDebug`, unit tests and lint with JDK 21, plus gates that fail
  on Play Services/Firebase/analytics/Crashlytics in the release runtime
  classpath or merged manifest.

`.github/workflows/release-windows.yml` builds the core, publishes the window
self-contained, builds and verifies the NSIS installer for a `v*` tag and
uploads `Wandpad-<version>-setup.exe` as a workflow artifact; it does not
create the GitHub Release. `docs/windows.md` describes the artifact, the
installed `window\` layout and the measured size.

`.github/workflows/release-linux.yml` builds on `ubuntu-22.04` with the GTK
4.6/libadwaita 1.1 baseline: it builds and smoke-tests the window, builds the
core, validates the desktop entry and systemd unit, produces the `.deb`, `.rpm`
and tarball, checks both binaries and the GTK dependencies, and installs each
package once. On a `v*` tag it attaches them to the GitHub Release.
`docs/linux.md` describes the install and uninstall paths.

`.github/workflows/release-android.yml` builds and signs the APK for a strict
`vMAJOR.MINOR.PATCH` tag (or a manual `workflow_dispatch` run), requires the tag
to match `wandpad.version`, asserts `minSdk` 26 / `targetSdk` 36, and attaches the
APK to the GitHub Release. The signing secrets are documented in
[docs/release-android.md](docs/release-android.md).

## License

MIT.
