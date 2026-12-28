# Windows 11 26H2 Integration & API Guide

This document maps every planned MACORA module (A–J) to **documented Windows 11 APIs**, highlights **permissions/UAC/packaging requirements**, documents **Windows 11 26H2 caveats**, and defines strict **safety prohibitions**.

> **Target OS:** Windows 11 Home Single Language **26H2** (`10.0.26300.10253`, 64-bit). Target hardware: `Intel(R) Graphics` (driver `32.0.101.5542`), `BOE0C74` 1920x1080 @ 60 Hz at **125% DPI (`AppliedDPI=120`)**, logical `1536x864`, working area `1536x816` (48 logical / 60 physical px taskbar), `Realtek RTL8852BE` Wi-Fi 6 & `Realtek Wireless Bluetooth Adapter`.  
> **Guiding Rule:** Prefer documented Win32/COM/WinRT APIs. Any optional undocumented behavior must be isolated behind a disabled-by-default flag with a clean fallback.

---

## 1. Safety Rules (What MACORA Must NEVER Do)

1. **Never kill, suspend, inject into, or replace `explorer.exe`.** MACORA is a standard user-mode overlay/companion process.
2. **Never permanently hide or delete the Windows taskbar by default.** If a user wants the native taskbar hidden, guide them to Windows Settings (*Auto-hide the taskbar*), or offer an explicit, reversible, opt-in toggle that restores state on exit/crash.
3. **Never write forced registry hacks** (e.g., disabling Windows animations globally, altering `Winlogon\Shell`, disabling UAC/Defender, modifying system theme keys without consent).
4. **Never require Administrator / UAC elevation** for normal operation. All shell features must run under a standard user token.
5. **Never auto-enable startup without explicit user permission.** Startup registration uses `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` only when toggled on by the user in Settings (and cleanly removed when toggled off).
6. **Never use legacy global `WH_KEYBOARD_LL` / `WH_MOUSE_LL` hooks** when `RegisterHotKey` or window-scoped input suffices (low-level hooks hurt battery, latency, and trigger AV heuristics).
7. **Never use `SetWindowCompositionAttribute` as the primary backdrop API** — it is undocumented, deprecated in spirit, and unreliable with DirectComposition swapchains on Windows 11.
8. **Never use `DwmEnableBlurBehindWindow` / `DWM_BLURBEHIND` for full-window blur** — obsolete since Windows 8; non-functional for modern frosted glass.

---

## 2. Shared Shell Chrome & Windowing APIs

| Concern | Documented API | Notes & Windows 11 26H2 Caveats |
| :--- | :--- | :--- |
| **Window backdrop (Acrylic / Mica)** | `DwmSetWindowAttribute` with `DWMWA_SYSTEMBACKDROP_TYPE` (`38`): `DWMSBT_MAINWINDOW` (Mica), `DWMSBT_TRANSIENTWINDOW` (Acrylic), `DWMSBT_TABBEDWINDOW` (Mica Alt) | Official standard (Win11 22H2 / Build 22621+). **Caveats:** Avoid `DWMSBT_AUTO` (unpredictable heuristics). Fails back to solid color automatically under High Contrast, Transparency Effects off, or Battery Saver — handle `WM_THEMECHANGED` / `WM_DWMCOMPOSITIONCHANGED`. Do **not** combine with `WS_EX_LAYERED`. Applies to the entire top-level `HWND` rect, so use Option 1 (D2D frosted pill) or Option 2 (split backdrop `HWND`) for the Dock. |
| **Rounded corners** | `DwmSetWindowAttribute` with `DWMWA_WINDOW_CORNER_PREFERENCE` (`33`): `DWMWCP_ROUND`, `DWMWCP_ROUNDSMALL`, `DWMWCP_DONOTROUND` | Works cleanly on Windows 11 top-level windows. Use `DWMWCP_DONOTROUND` for the edge-to-edge Top Menu Bar. |
| **Legacy blur APIs (DO NOT RELY ON)** | `DWM_BLURBEHIND` / `DwmEnableBlurBehindWindow`; `SetWindowCompositionAttribute` | `DWM_BLURBEHIND` is Vista/Win7 Aero Glass era and ineffective for full-window blur on Win11. `SetWindowCompositionAttribute` (`ACCENT_ENABLE_ACRYLICBLURBEHIND`) is undocumented (`user32.dll`) and known to break/revert opaque with `WS_EX_NOREDIRECTIONBITMAP` DComp swapchains on modern Win11 builds. |
| **Per-pixel alpha surface** | `CreateWindowExW` with `WS_EX_NOREDIRECTIONBITMAP \| WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE \| WS_EX_TOPMOST`, plus `DCompositionCreateDevice` + `ID2D1DeviceContext` | **Caveat:** Never mix GDI painting with `WS_EX_NOREDIRECTIONBITMAP`. On Win11, test carefully for 1 px frame/shadow anomalies on `WS_POPUP` windows. |
| **Click-through hit-testing** | `WM_NCHITTEST` returning `HTNOWHERE` (pass-through) vs `HTCLIENT` (interactive) | Keeps the Dock's transparent hover headroom non-blocking to apps underneath. |
| **Optional screen reservation (Top Menu Bar)** | `SHAppBarMessage` (`ABM_NEW`, `ABM_SETPOS`, `ABM_QUERYPOS`, `ABM_REMOVE`, `ABN_POSCHANGED`, `ABN_FULLSCREENAPP`) | **Do NOT register on the same edge as the native Windows taskbar** (causes resize-fighting loops with `explorer.exe`). Reserve space **only** as an opt-in Top Menu Bar feature (`ABM_SETPOS` operates strictly in **physical screen pixels**, not DIPs). On multi-monitor setups, track `MonitorFromRect` / `GetMonitorInfoW` per display carefully. Always call `ABM_REMOVE` on shutdown. Note `ABM_SETAUTOHIDEBAR` is unreliable on secondary monitors across mismatched DPI edges on Win11. |
| **DPI & display topology** | Application manifest `dpiAwareness = PerMonitorV2`; handle `WM_DPICHANGED`, `WM_DISPLAYCHANGE` | On `WM_DPICHANGED`, recalculate physical bounds, update `SHAppBarMessage(ABM_SETPOS)` **before** resizing the window, then rebuild/resize DComp surfaces. |
| **Power & sleep transitions** | `WM_POWERBROADCAST` (`PBT_APMPOWERSTATUSCHANGE`, `PBT_APMRESUMEAUTOMATIC`, `PBT_POWERSETTINGCHANGE`) | Switch to battery-friendly animation policy on battery/Battery Saver; recover D3D11/DComp surfaces cleanly on wake. |
| **Global hotkeys** | `RegisterHotKey` / `UnregisterHotKey` | Documented, zero hook overhead. Handle failure (`ERROR_HOTKEY_ALREADY_REGISTERED`) gracefully when another app owns the shortcut (e.g., default PowerToys Run / Spotlight collision). |
| **MACORA tray icon** | `Shell_NotifyIconW` (`NIM_ADD`, `NIM_MODIFY`, `NIM_DELETE`, `TaskbarCreated` message) | Listen for registered `"TaskbarCreated"` message so MACORA restores its tray icon if `explorer.exe` restarts on its own. |

---

## 3. Module-by-Module API Mapping (A–J)

### Module A — MACORA Desktop Core
- **APIs:** `CreateWindowExW` (message-only / hidden coordinator window), `Shell_NotifyIconW` (tray icon + `TaskbarCreated` recovery), `RegisterHotKey` / `UnregisterHotKey` (emergency exit & global shortcuts), `GetSystemPowerStatus`, `SystemParametersInfoW` (`SPI_GETCLIENTAREAANIMATION`), `SetWinEventHook` (`EVENT_SYSTEM_FOREGROUND`, `EVENT_OBJECT_CREATE`, `EVENT_OBJECT_DESTROY`, `EVENT_OBJECT_NAMECHANGE`).
- **Config / Logs / Cache:** `%APPDATA%\MACORA\config.toml`, `%LOCALAPPDATA%\MACORA\logs\macora.log`, `%LOCALAPPDATA%\MACORA\cache\`.
- **Permissions:** Standard user. Zero telemetry or outbound network calls by default.

### Module B — Floating Dock
- **APIs:** `CreateWindowExW` (`WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST`), `D2D1`/`DWrite`/`DComp`, `EnumWindows`, `GetWindowThreadProcessId`, `DwmGetWindowAttribute(DWMWA_CLOAKED)`, `SetForegroundWindow` (with standard focus restrictions), `ShellExecuteExW`, `IShellItemImageFactory` / `SHGetFileInfoW` for app icons, `SetWinEventHook`.
- **Permissions:** Standard user.
- **Caveats:**
  - `SetForegroundWindow` is subject to Windows focus-stealing prevention; user-initiated click inside MACORA's dock grants foreground activation permission naturally, but programmatic background activation may flash the taskbar instead.
  - Filter out cloaked windows (`DWMWA_CLOAKED != 0`), tool windows (`WS_EX_TOOLWINDOW`), and owned popup dialogs (`GetWindow(hwnd, GW_OWNER)`), unless they carry `WS_EX_APPWINDOW`.

### Module C — Top Menu Bar
- **APIs:** `CreateWindowExW`, `DwmSetWindowAttribute` (`DWMWA_SYSTEMBACKDROP_TYPE`, `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_DONOTROUND`), optional `SHAppBarMessage` (top edge only), `GetForegroundWindow`, `GetWindowTextW`, `GetLocalTime`.
- **Permissions:** Standard user.
- **Honest Feature Gap:** Unlike macOS, Windows apps do **not** publish a unified global menu bar. Reading another app's Win32/UIA menu tree reliably across Win32, Electron, Chrome, UWP, and WinUI 3 is fragile and slow. **Milestone 1–2 shows active app name, icon, clock, status indicators, and MACORA's own global menu** (with optional experimental UI Automation menu mirroring deferred/flagged clearly as best-effort).

### Module D — Launchpad
- **APIs:**
  - Classic Start Menu `.lnk` folders via `SHGetKnownFolderPath` (`FOLDERID_Programs`, `FOLDERID_CommonPrograms`).
  - Virtual unified app list (Win32 + UWP/MSIX/AppX) via `SHGetKnownFolderIDList(&FOLDERID_AppsFolder, ...)` + `IShellFolder::EnumObjects` (`shell:AppsFolder` GUID `{4234d49b-0245-4df3-b780-3893943456e1}`).
  - Launch Win32 targets and `shell:AppsFolder\<AUMID>` via `ShellExecuteExW` (or `IApplicationActivationManager` for explicit AUMID activation).
- **Permissions:** Standard user.
- **Caveats:** Pure UWP/MSIX apps do not have `.lnk` files on disk; `FOLDERID_AppsFolder` is mandatory for complete coverage. Perform enumeration and icon extraction on a background thread and cache metadata/icons locally in `%LOCALAPPDATA%\MACORA\cache\`.

### Module E — Finder-Inspired File Manager
- **APIs:** `SHGetKnownFolderPath` (Desktop, Documents, Downloads, Pictures, Music, Videos, Profile), standard `std::fs` (non-blocking background thread), `SHGetFileInfoW` / `IShellItemImageFactory` (icons/thumbnails), `ShellExecuteExW` (open/properties/verbs), `IFileOperation` (safe Recycle Bin / copy / move with native undo/progress UI).
- **Permissions:** Standard user (respect ACL errors; never auto-elevate).
- **Caveat:** Launched as an on-demand companion process (`macora-ui-app.exe`), **never** intercepts/replaces `explorer.exe` file associations or Open/Save dialogs.

### Module F — Control Center
- **Battery:** `GetSystemPowerStatus` + `WM_POWERBROADCAST` (`PBT_APMPOWERSTATUSCHANGE`). Reliable, zero polling.
- **Volume / Mute:** Core Audio COM: `IMMDeviceEnumerator` -> `IMMDevice` -> `IAudioEndpointVolume` + `IAudioEndpointVolumeCallback` (event-driven volume/mute notifications).
- **Brightness:**
  - *Internal laptop panel (primary target — HP laptop):* WMI namespace `root\wmi`, classes `WmiMonitorBrightness` (read) and `WmiMonitorBrightnessMethods::WmiSetBrightness` (write). **Caveat:** Requires proper Intel graphics driver (not generic Microsoft Basic Display Driver) and vendor ACPI support; if unavailable or slow, degrade cleanly and show a disabled slider or link to Windows Display Settings.
  - *External monitors:* `Dxva2.dll` (`GetPhysicalMonitorsFromHMONITOR`, `GetMonitorBrightness`, `SetMonitorBrightness`) over DDC/CI. **Caveat:** External displays frequently disable DDC/CI or respond slowly (100–500 ms I2C); always execute off the UI thread.
- **Wi-Fi / Network:**
  - `wlanapi.dll` (`WlanOpenHandle`, `WlanEnumInterfaces`, `WlanQueryInterface`, `WlanRegisterNotification`) for signal strength/SSID on Wi-Fi adapters.
  - WinRT `Windows.Networking.Connectivity.NetworkInformation` (`GetInternetConnectionProfile`, `NetworkStatusChanged`) for general connectivity/metered state.
  - **Permissions caveat:** On Windows 11 24H2+/26H2, querying exact Wi-Fi SSID/BSSID via WLAN APIs may require the user's **Location Services** permission to be enabled in Windows Privacy Settings. Handle `ERROR_ACCESS_DENIED` gracefully by showing "Connected (Wi-Fi)" without SSID. *(Verify exact 26H2 privacy prompt behavior during implementation.)*
- **Bluetooth status (read-only/toggle link):** Documented WinRT `Windows.Devices.Radios.Radio` (to inspect radio state; requesting access may require user consent or fail in unpackaged contexts — fallback to launching `ms-settings:bluetooth`).
- **Third-party System Tray Icon Hosting:** **Honest Feature Gap.** Windows does not provide a documented API for a third-party app to steal/re-host other apps' `Shell_NotifyIconW` icons from `explorer.exe`'s tray. Keep the native Windows tray accessible; MACORA hosts only its own tray icon and quick-access status items.

### Module G — Mission Control
- **APIs:** `EnumWindows`, `GetWindowRect`, `DwmGetWindowAttribute` (`DWMWA_EXTENDED_FRAME_BOUNDS`, `DWMWA_CLOAKED`), `DwmRegisterThumbnail` / `DwmUpdateThumbnailProperties` / `DwmUnregisterThumbnail`, `ShowWindow`, `SetWindowPos`, `SetForegroundWindow`, plus documented `IVirtualDesktopManager` (`IsWindowOnCurrentVirtualDesktop`, `GetWindowDesktopId`, `MoveWindowToDesktop`) for optional Spaces filtering.
- **Permissions:** Standard user (cannot control elevated/UIPI-protected windows from a standard-integrity token — e.g., Task Manager running as Admin; handle `E_ACCESSDENIED` / silent failure gracefully).
- **DWM Thumbnail Caveats:**
  - Both source and destination must be **top-level `HWND`s**.
  - Destination must be owned by the calling process.
  - **Cloaked windows** (`DWM_CLOAKED_SHELL`, e.g., on inactive Virtual Desktops) and suspended **UWP apps** often produce **frozen or blank thumbnails**. Always check `DWMWA_CLOAKED` first and fall back to app icon + title card (or optional `PrintWindow(..., PW_RENDERFULLCONTENT)` / `Windows.Graphics.Capture` only when explicitly requested).
  - Unregister every `HTHUMBNAIL` handle immediately when the overlay closes to avoid GPU memory leaks.
- **Virtual Desktops / Spaces Caveat:** `IVirtualDesktopManager` **cannot** enumerate all desktops, read names/order, create/delete desktops, or switch the active desktop. **MACORA does NOT depend on undocumented `IVirtualDesktopManagerInternal` COM interfaces by default.** Desktop switching defers to Windows shortcuts (`Win+Ctrl+Left/Right` or `Win+Tab`).

### Module H — Notification Center
- **API:** WinRT `Windows.UI.Notifications.Management.UserNotificationListener` (`Current`, `RequestAccessAsync`, `GetNotificationsAsync`, `NotificationChanged`).
- **Permissions & Packaging Caveats (MAJOR):**
  1. Requires **explicit user consent** via `RequestAccessAsync()`, which **must be called from a UI thread**.
  2. Historically requires **package identity** (MSIX or **sparse package**) declaring the restricted `userNotificationListener` capability in `Package.appxmanifest`.
  3. Unpackaged standalone Win32 `.exe` builds will receive `UserNotificationListenerAccessStatus::Unspecified` or `Denied` without package identity.
  4. **Plan:** Keep `macora-notify` behind an **optional Cargo feature / runtime toggle**. In unpackaged dev builds, clearly display *"Notification mirroring requires packaged identity + Windows notification access"* instead of failing silently.

### Module I — Desktop Widgets
- **APIs:** `CreateWindowExW` (`WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`), `D2D1`/`DWrite`/`DComp`, `GetSystemPowerStatus`, `GetLocalTime`, z-order placement behind normal app windows (`HWND_BOTTOM`) with optional `Progman`/`WorkerW` integration caveats avoided in MVP.
- **Permissions:** Standard user.
- **Caveats:** Do not inject into `explorer.exe` or rely on undocumented `WorkerW` spawning tricks. Keep widgets opt-in, event-driven (minute-boundary clock ticks, power broadcasts), and strictly zero-polling while idle or when a fullscreen app covers the desktop.

### Module J — Spotlight-Inspired Search
- **APIs:** `RegisterHotKey` (configurable, avoiding `Win+S` system conflict), `SHGetKnownFolderPath` (Documents, Downloads, Desktop, etc.), `ShellExecuteExW`, optional Windows Search OLE DB (`Search.CollatorDSO`) or local bounded index (`rusqlite` FTS5 in a later milestone).
- **Permissions:** Standard user.
- **Caveats:** Never recursively crawl `C:\` on an 8 GB RAM laptop. Index only Start Menu apps + user-configured directories with strict ignore rules and low I/O priority.

---

## 6. Settings Application

- **Scope:** Standalone on-demand companion UI (`macora-ui-app.exe`) exposing preferences for Modules A–J, appearance (light/dark/auto, transparency, reduced motion), performance/battery modes, hotkeys, and restore-defaults.
- **Config Storage:** `%APPDATA%\MACORA\config.toml` (user-editable, schema-versioned with defaults for missing keys, atomic write + backup on corruption).
- **Logs & Cache:** `%LOCALAPPDATA%\MACORA\logs\` (rotated daily/size-capped) and `%LOCALAPPDATA%\MACORA\cache\`.
- **Auto-start (Opt-In Only):** `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `"MACORA"` pointing to the executable path. Written **only** after explicit user opt-in in Settings; removed cleanly when disabled.
- **No Telemetry:** MACORA makes zero outbound network calls by default.

---

## 7. Windows 11 26H2 Specific Notes to Verify

- **SDK/Target API Level:** No Windows SDK is installed yet (`@env-scout`); install Windows 11 SDK **`10.0.26100.7705`+** (or VS 2022 Build Tools `VCTools` recommended components) to provide import libs and WinRT metadata compatibility. `DWMWA_SYSTEMBACKDROP_TYPE` requires >= 10.0.22621.
- **Wi-Fi SSID Privacy Policy:** Verify on Build 26300 whether `WlanQueryInterface` returns `ERROR_ACCESS_DENIED` when Location Services are disabled.
- **Build-Specific `WS_EX_NOREDIRECTIONBITMAP` Borders:** Verify visually on the HP 1920x1080 panel (check scaling at 100%, 125%, 150%) for 1 px artifacts around rounded DComp pills.
- **Packaged Identity / Sparse Package:** Test if Notification Center mirroring (`UserNotificationListener`) is worth adding MSIX/sparse-package tooling in a later milestone.
