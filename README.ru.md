<p align="center">
  <b>Читать на:</b>
  <a href="README.md">English</a> ·
  <b>Русский</b>
</p>

<div align="center">
  <img src="packaging/linux/wandpad.svg" width="112" alt="Иконка Wandpad">
  <h1>Wandpad</h1>
  <p>
    <strong>Телефон вместо беспроводного Pad, клавиатуры и медиапульта.</strong><br>
    Нативное Android-приложение для компьютера на Windows или Linux в локальной сети.<br>
    Без облака, аккаунта и телеметрии.
  </p>

  [![Релиз](https://img.shields.io/github/v/release/FoxRed-cmd/wandpad?style=flat-square&label=release&color=3584e4)](https://github.com/FoxRed-cmd/wandpad/releases/latest)
  [![Лицензия](https://img.shields.io/badge/license-MIT-3584e4?style=flat-square)](LICENSE-MIT)
  [![Платформы](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20Android-3584e4?style=flat-square)](#быстрый-старт)
  [![Приватность](https://img.shields.io/badge/privacy-LAN--only-2ea043?style=flat-square)](#безопасность)
</div>

<p align="center">
  <img src="docs/assets/win-ui.png" width="49%" alt="Окно Wandpad в Windows">
  <img src="docs/assets/linux-ui.png" width="49%" alt="Окно Wandpad в Linux">
</p>
<p align="center"><sub>Нативные окна Host: WinUI 3 и GTK4/libadwaita</sub></p>

<p align="center">
  <img src="docs/assets/android-hosts.png" width="32%" alt="Экран хостов в Android-клиенте">
  <img src="docs/assets/android-pad.png" width="32%" alt="Тачпад в Android-клиенте">
  <img src="docs/assets/android-keyboard.png" width="32%" alt="Клавиатура в Android-клиенте">
</p>
<p align="center"><sub>Хосты, Pad и клавиатура в Android-клиенте</sub></p>

---

**Быстрый старт:** [Windows](#windows) · [Linux](#linux) · [Android](#android) · [Сборка из исходников](#сборка-из-исходников)

## Что это

Wandpad превращает Android-телефон в Pad, клавиатуру и медиапульт для одного
компьютера. Сопряжение выполняется один раз по QR-коду в окне Host, дальше
клиент подключается сам. Трафик идёт только по локальной сети и защищён TLS 1.3
с закреплённым сертификатом.

- **Pad** – курсор, клики, прокрутка, перетаскивание и инерция.
- **Клавиатура** – раскладки EN/RU, фиксация модификаторов, функциональные и
  навигационные клавиши, а поле «Текст» отправляет целую Unicode-строку, в том
  числе смешанные алфавиты и эмодзи.
- **Медиа** – play/pause, следующий/предыдущий трек и громкость.
- **Согласие** – сопряжение или перехват сессии происходят только после
  подтверждения в окне Host.
- **Нативные окна Host** – WinUI 3 в Windows и GTK4/libadwaita в Linux. Окно GTK
  собирается под базовую версию Ubuntu 22.04 (GTK 4.6, libadwaita 1.1).

## Быстрый старт

### Windows

Скачайте `Wandpad-<version>-setup.exe` из последнего релиза и запустите. Установка
идёт в профиль пользователя, в `%LOCALAPPDATA%\Programs\Wandpad`, права
администратора не нужны. В меню «Пуск» появится ярлык. При первом запуске
разрешите приложению доступ в брандмауэре. Сборки не подписаны, поэтому
SmartScreen попросит **Подробнее → Выполнить в любом случае**.

### Linux

Скачайте `.deb`, `.rpm`, пакет для Arch или архив из последнего релиза. Пакеты
ставят два файла: `wandpad` (ядро Host) и `wandpad-window` (окно GTK). Затем один
раз разрешите ввод через Wayland и перезайдите в сессию:

```sh
wandpad setup
```

Если включён брандмауэр (ufw, firewalld), разрешите входящий TCP-порт Host
**17321**, иначе телефон не достучится до компьютера и запрос на подтверждение
не появится. `wandpad setup` печатает точную команду, если находит активный
брандмауэр. Явный `--advertise 192.168.3.33` (или `advertise = "…"` в
`config.toml`) переопределяет адрес, который попадёт в QR-код.

В X11 текст печатается напрямую. В Wayland на GNOME/KDE используется мост
XWayland-буфера (без мерцания фокуса и без запроса портала), на wlroots –
data-control, а `wl-clipboard` остаётся запасным путём. Подробности:
[docs/linux.md](docs/linux.md) и [docs/wayland.md](docs/wayland.md).

### Android

Скачайте `app-release.apk` из последнего релиза и установите на Android 8.0 или
новее. Google Play Services не нужны. Разрешите установку из браузера или
файлового менеджера, которым пользуетесь.

Откройте **Pair** в окне Host, отсканируйте QR-код и подтвердите запрос на
компьютере. Если камеры нет, введите адрес Host и 6-значный код вручную и
сверьте отпечаток на обоих экранах. Обновления ставятся вручную: приложение
только открывает страницу релиза и никогда не устанавливает APK само.

## Сборка из исходников

В репозитории три единицы сборки: ядро Host на Rust, окно GTK как вложенный
Cargo workspace и Android-проект на Gradle. Окно Windows – отдельный проект .NET.

Зависимости зависят от цели. Rust ставится сам по закреплённому
`rust-toolchain.toml`; dev-пакеты GTK 4.6 / libadwaita 1.1 нужны только для окна
Linux; .NET SDK 10 – только для окна Windows. Для Android поставьте JDK 21 и
Android SDK с платформой 36 и build-tools 36.0.0, затем задайте `ANDROID_HOME`
или создайте игнорируемый `client/local.properties` с
`sdk.dir=/path/to/android-sdk`.

```sh
# Ядро Host (Linux и Windows)
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Окно Host для Linux (нужны dev-пакеты GTK 4.6 / libadwaita 1.1)
cd linux/window
cargo test --workspace --locked
cargo build --release --locked

# Окно Host для Windows (.NET SDK 10)
dotnet build windows/ui/Wandpad.HostWindow/Wandpad.HostWindow.csproj -warnaserror

# Android-клиент (JDK 21, Android SDK 36)
cd client
./gradlew test lint assembleDebug
```

Юнит-тесты Android читают общие фикстуры из `protocol/fixtures`; Gradle передаёт
их путь сам. Глобально устанавливать Gradle не нужно.

### Релизные сборки

- **Windows:** `release-windows.yml` собирает ядро, публикует самодостаточное
  окно WinUI и создаёт `Wandpad-<version>-setup.exe` через NSIS. Установщик не
  подписан.
- **Linux:** `release-linux.yml` собирает на Ubuntu 22.04, чтобы сохранить
  базовые версии GTK 4.6 / libadwaita 1.1 / glibc 2.35. На выходе `.deb`, `.rpm`
  и tar.gz. Рецепты AUR лежат в `packaging/aur/`.
- **Android:** `release-android.yml` собирает и подписывает APK секретами
  репозитория. Перед публикацией проверяются `minSdk` 26 и `targetSdk` 36.

Версия хранится в `Cargo.toml`, `linux/window/Cargo.toml` и
`client/gradle.properties`. Тег релиза `vX.Y.Z` должен совпадать со всеми тремя;
`packaging/linux/check-versions.sh` дополнительно проверяет рецепты AUR и
метаданные пакетов.

## Безопасность

- Сопряжение и каждая следующая сессия идут по TLS 1.3 с закреплённым
  сертификатом Host.
- Host принимает сопряжение или перехват только после явного **Allow** в его
  окне. Простое подключение ничего не одобряет.
- Нет облачного сервиса, аккаунта, аналитики и телеметрии. Host слушает
  локальную сеть и ничего не отправляет третьим лицам.
- Клиент хранит секреты сопряжения в приватном хранилище Android. Host хранит
  свой идентификатор и сохранённые сопряжения с доступом только владельцу.

## Документация

- [Протокол и поведение](docs/spec.md)
- [Архитектурные решения](docs/adr/)
- [Установка и права в Linux](docs/linux.md)
- [Ввод и текст в Wayland](docs/wayland.md)
- [Установка и упаковка в Windows](docs/windows.md)
- [Ручная матрица проверки окна Linux](docs/manual-linux-window.md)
- [Глоссарий](GLOSSARY.md)

## Лицензия

MIT. См. [LICENSE-MIT](LICENSE-MIT).
