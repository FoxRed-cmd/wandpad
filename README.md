# Wandpad

Turn an Android phone into a wireless touchpad, keyboard and media remote for a computer on the local network.

Host runs on Windows and Linux; Client is a native Android app. Pair once by scanning a QR from the Host window, then reconnect automatically. Control stays on the LAN: no cloud, no account, no telemetry.

**Status:** early v1. The Host has a plaintext WebSocket Session and X11, Windows and Wayland/uinput input backends; the Client has the Pad and foreground-service shell. TLS, Pairing, the full text path and the paired-Client UI arrive in later slices.

The full design is in [docs/spec.md](docs/spec.md), vocabulary in [GLOSSARY.md](GLOSSARY.md), decisions in [docs/adr/](docs/adr/). On Linux Wayland, run [`wandpad setup`](docs/wayland.md) once, then log out and back in.

Platform support: Windows 10/11; Linux Wayland (GNOME, KDE, wlroots) and X11; Android 8.0+. Wayland permissions and the manual check matrix are in [docs/wayland.md](docs/wayland.md).

## Repository layout

```
host/        Rust crate: the Host
client/      Android Gradle project: the Client
protocol/    shared JSON fixtures used by both sides' tests
docs/        spec, ADRs and agent notes
```

## Prerequisites

- [rustup](https://rustup.rs). The pinned toolchain in `rust-toolchain.toml` is installed automatically on the first `cargo` command.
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

## Install on Linux

Release artifacts are a `.deb` (Ubuntu/Debian), `.rpm` (Fedora), AUR package
(Arch) and an AppImage. Every package installs the Host binary, icons, desktop
entry and a systemd user unit; then run the one-time permission setup and log
out and back in:

```sh
sudo apt install ./wandpad_<version>-1_amd64.deb   # or dnf / AUR / AppImage
wandpad setup
```

`wandpad setup` creates the dedicated `uinput` group, installs the udev rule
for `/dev/uinput` and loads the module through one `pkexec` prompt. Packages do
not ship the udev rule, so uninstalling cannot leave a stale one. Install
commands, portal/clipboard notes and uninstall/rollback are in
[docs/linux.md](docs/linux.md).

## Build and test the Client

```sh
cd client
./gradlew assembleDebug
./gradlew test
./gradlew lint
```

The unit tests read the shared fixtures from `protocol/fixtures`; Gradle passes their location to the tests, so no extra setup is needed.

## CI

`.github/workflows/ci.yml` runs on every push to `main` and every pull request:

- Host: `cargo fmt --check`, clippy with warnings denied and tests, on Linux and Windows.
- Client: `assembleDebug`, unit tests and lint with JDK 21.

## License

MIT.
