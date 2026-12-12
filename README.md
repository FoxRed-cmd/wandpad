<p align="center">
  <b>Read in:</b>
  <b>English</b> ·
  <a href="README.ru.md">Русский</a>
</p>

<div align="center">
  <img src="packaging/linux/wandpad.svg" width="112" alt="Wandpad icon">
  <h1>Wandpad</h1>
  <p>
    <strong>Your phone as a wireless Pad, keyboard and media remote.</strong><br>
    A native Android Client for a Windows or Linux Host, on the local network.<br>
    No cloud, no account, no telemetry.
  </p>

  [![Release](https://img.shields.io/github/v/release/FoxRed-cmd/wandpad?style=flat-square&label=release&color=3584e4)](https://github.com/FoxRed-cmd/wandpad/releases/latest)
  [![License](https://img.shields.io/badge/license-MIT-3584e4?style=flat-square)](LICENSE-MIT)
  [![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20Android-3584e4?style=flat-square)](#quick-start)
  [![Privacy](https://img.shields.io/badge/privacy-LAN--only-2ea043?style=flat-square)](#security)
</div>

<p align="center">
  <img src="docs/assets/win-ui.png" width="49%" alt="Wandpad Host window on Windows">
  <img src="docs/assets/linux-ui.png" width="49%" alt="Wandpad Host window on Linux">
</p>
<p align="center"><sub>Native WinUI 3 and GTK4/libadwaita Host windows</sub></p>

<p align="center">
  <img src="docs/assets/android-hosts.png" width="32%" alt="Wandpad Client Hosts screen">
  <img src="docs/assets/android-pad.png" width="32%" alt="Wandpad Client Pad">
  <img src="docs/assets/android-keyboard.png" width="32%" alt="Wandpad Client keyboard">
</p>
<p align="center"><sub>Hosts, Pad and keyboard in the Android Client</sub></p>

---

**Quick start:** [Windows](#windows) · [Linux](#linux) · [Android](#android) · [Build from source](#build-from-source)

## What it is

Wandpad turns an Android phone into a Pad, keyboard and media remote for one
computer. Pair once by scanning a QR code in the Host window; the Client
reconnects on its own afterwards. Traffic stays on the LAN over pinned TLS 1.3.

- **Pad** — pointer, click, scroll, drag and inertia.
- **Keyboard** — EN/RU layouts, modifier lock, function and navigation keys, and
  a Text field that sends a whole Unicode string, including mixed scripts and
  emoji.
- **Media** — play/pause, next/previous and volume.
- **Consent** — a Pairing or Takeover only happens after the person at the Host
  window allows it.
- **Native Host windows** — WinUI 3 on Windows and GTK4/libadwaita on Linux.
  The GTK window builds against the Ubuntu 22.04 baseline (GTK 4.6,
  libadwaita 1.1).

## Quick start

### Windows

Download `Wandpad-<version>-setup.exe` from the latest release and run it. It
installs per user under `%LOCALAPPDATA%\Programs\Wandpad`, needs no administrator
rights and adds a Start Menu shortcut. Accept the firewall prompt on first
launch. Builds are unsigned, so SmartScreen needs **More info → Run anyway**.

### Linux

Download the `.deb`, `.rpm`, Arch package or tarball from the latest release.
The packages install `wandpad` (the Host core) and `wandpad-window` (the GTK
window). Then grant the Wayland input permission once and log out and back in:

```sh
wandpad setup
```

If a host firewall is enabled (ufw, firewalld), also allow the Host port
**17321/tcp** (or the port in `config.toml`), or the phone cannot reach the
Host and no pairing prompt appears. Switch off the firewall for the LAN or add
the rule; `wandpad setup` prints the exact command when it detects one. An
explicit `--advertise 192.168.3.33` (or `advertise = "…"` in `config.toml`)
overrides the discovered QR address.

On X11 the Host types text natively. On Wayland it uses the XWayland clipboard
bridge on GNOME/KDE (no focus blinking, no portal dialog), data-control on
wlroots, and `wl-clipboard` as a fallback. Details: [docs/linux.md](docs/linux.md)
and [docs/wayland.md](docs/wayland.md).

### Android

Download `app-release.apk` from the latest release and install it on Android
8.0 or newer. Google Play Services are not needed. Allow **Install unknown
apps** for the browser or file manager you use.

Open **Pair** in the Host window, scan the QR code and approve the request on
the Host. Without a camera, enter the Host address and the 6-digit code by hand
and compare the fingerprint at both ends. Updates are manual: the app only
links to the release page and never installs an APK by itself.

## Build from source

The repository has three build units: the Rust Host core, the GTK window as a
nested Cargo workspace, and the Android Gradle project. The Windows window is a
separate .NET project.

Prerequisites are small but differ per target: Rust is installed by the pinned
`rust-toolchain.toml`; GTK 4.6 / libadwaita 1.1 development packages are needed
only for the Linux window; the .NET SDK 10 is needed only for the Windows
window. For Android, install JDK 21 and Android SDK platform 36 with
build-tools 36.0.0, then either set `ANDROID_HOME` or write the ignored
`client/local.properties` with `sdk.dir=/path/to/android-sdk`.

```sh
# Host core (Linux and Windows)
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Linux Host window (GTK 4.6 / libadwaita 1.1 dev packages required)
cd linux/window
cargo test --workspace --locked
cargo build --release --locked

# Windows Host window (.NET SDK 10)
dotnet build windows/ui/Wandpad.HostWindow/Wandpad.HostWindow.csproj -warnaserror

# Android Client (JDK 21, Android SDK 36)
cd client
./gradlew test lint assembleDebug
```

The Android unit tests read the shared fixtures from `protocol/fixtures`; Gradle
passes their path automatically. No global Gradle install is needed.

### Release builds

- **Windows:** `release-windows.yml` builds the core, publishes the self-contained
  WinUI window and creates `Wandpad-<version>-setup.exe` with NSIS. The installer
  is unsigned.
- **Linux:** `release-linux.yml` builds on Ubuntu 22.04 so the packages keep the
  GTK 4.6 / libadwaita 1.1 / glibc 2.35 baseline. It produces `.deb`, `.rpm` and
  a tarball. The AUR recipes live in `packaging/aur/`.
- **Android:** `release-android.yml` builds and signs the APK with the repository
  secrets. It checks `minSdk` 26 and `targetSdk` 36 before attaching it.

The version is kept in `Cargo.toml`, `linux/window/Cargo.toml` and
`client/gradle.properties`. A release tag `vX.Y.Z` must match all three;
`packaging/linux/check-versions.sh` also checks the AUR recipes and package
metadata.

## Security

- Pairing and every later Session use TLS 1.3 with a pinned Host certificate.
- The Host only accepts a Pairing or Takeover after an explicit **Allow** in its
  window. Nothing is approved by merely connecting.
- There is no cloud service, account, analytics SDK or telemetry. The Host
  listens on the LAN; nothing is sent to a third party.
- The Client stores its pairing secrets in Android's private app storage. The
  Host stores its identity and saved Pairings owner-only.

## Documentation

- [Protocol and behaviour](docs/spec.md)
- [Architecture decisions](docs/adr/)
- [Linux install and permissions](docs/linux.md)
- [Wayland input and text](docs/wayland.md)
- [Windows install and packaging](docs/windows.md)
- [Manual Linux window matrix](docs/manual-linux-window.md)
- [Glossary](GLOSSARY.md)

## License

MIT. See [LICENSE-MIT](LICENSE-MIT).
