# WinUI 3 in C# for the Windows Host window; GTK4/libadwaita for Linux

"Native" here means the platform's own controls, not a look-alike: the goal is
that a Windows user sees the same title bar, dark mode, accent colour, Segoe UI
Variable, Mica, IME, high-DPI behaviour, animations and accessibility tree as in
any other Windows 11 application. That rules out a custom-drawn toolkit with a
Fluent theme. WinUI 3 is the Windows App SDK's UI layer and has no Rust
projection, so the frontend is written in one of its two official languages;
C# was chosen over C++/WinRT because the window is small (four pages and a
handful of dialogs) and iteration speed outweighs the smaller binary. The app
stays unpackaged and per-user: the Windows App SDK and .NET are published
self-contained in the install's `window\` folder beside `wandpad.exe`, so the
installer needs no administrator rights, no prerequisites and no network.
Windows 10 1809+ stays supported; only Windows 11 22H2+ gets Mica, and Windows
10 gets a solid system-coloured background instead. The UX is redesigned with WinUI idioms rather than ported
1:1 — `NavigationView` for the four pages, `ContentDialog` for pairing and
takeover consent, `InfoBar` for full-text limitations, About in a dialog, and
only Revoke asks for confirmation because Disconnect is the kill switch. One
dialog lane serialises pairing consent, takeover consent, Revoke and About, so
a second request waits instead of stacking a modal in the same XamlRoot. UI
strings live in `.resw` with `x:Uid`; the core sends a machine-readable code
plus parameters for the user-facing notices it originates, and the window falls
back to the core's English text for codes it does not know, so adding a
translation later is a file, not a refactor. Linux gets GTK4/libadwaita as its
native frontend (ADR-0008), a separate `wandpad-window` process over the same
local channel (ADR-0006).

**Considered options**: C++/WinRT (smaller, no CLR, but COM by hand, Visual
Studio templates and a much slower loop); Slint or egui with a Fluent theme (one
language and one binary, but imitation controls, no Mica, no native IME or
UIA); framework-dependent deployment (a silent runtime install needs elevation,
which breaks the documented "no administrator rights" install and adds a
"runtime missing" failure); MSIX or packaged-with-external-location (conflicts
with the NSIS path and the AppUserModelID shortcut the toasts depend on).

**Consequences**: after #32 the window publish is **217.0 MB** installed (455
files) and the NSIS installer is **54.3 MB**, replacing the earlier 100–150 MB
estimate; WinUI 3 has no Native AOT and trimming is risky with XAML, so that
size stays. The installer keeps the publish in `window\` beside `wandpad.exe`:
the core looks for a flat `Wandpad.HostWindow.exe` first (a development
publish) and then `window\Wandpad.HostWindow.exe`, while the window looks for
`wandpad.exe` beside itself and then one directory up. CI gains a `dotnet
build` job, a Windows installer job and the release workflow a `dotnet publish`
step; the repo gains a second language, formatter and test suite; the Windows
Host window has no tray of its own — the tray and toasts stay in the Rust core.
