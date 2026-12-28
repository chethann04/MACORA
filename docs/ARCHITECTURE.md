# MACORA Architecture

Project MACORA is a native Rust, macOS-inspired desktop environment layer for **Windows 11 26H2** (target hardware baseline: HP laptop, Intel Core Ultra 5 125H 14C/18T, 8 GB RAM / 7.43 GB usable, Intel integrated graphics, 1920x1080, x64).

> **Design rule:** MACORA runs **on top of** `explorer.exe` as a user-mode companion shell layer. It never replaces, terminates, or patches Windows Explorer, DWM, or system binaries.

---

## 1. High-Level Rendering Decision

### Verdict: Hybrid Architecture (Native Win32 + Direct2D/DirectComposition for Shell Chrome; Optional Lazy Slint for Secondary Apps)

For an 8 GB RAM laptop with Intel integrated graphics, MACORA splits its UI stack strictly along **lifetime and shell-integration boundaries**:

| Tier | Components | Technology | Lifetime | Rationale |
| :--- | :--- | :--- | :--- | :--- |
| **Tier 1: Always-Resident Shell Chrome** | Floating Dock, Top Menu Bar, Quick Control Center popover, Spotlight overlay, Mission Control / Window Switcher overlay | **Native Win32 + Direct2D + DirectWrite + DirectComposition (+ DWM)** via `windows` crate | Persistent (idle target < 150 MB combined) | Exact control over `WS_EX_NOREDIRECTIONBITMAP`, `WS_EX_NOACTIVATE`, `WS_EX_TOOLWINDOW`, `WM_NCHITTEST` (`HTNOWHERE` click-through), `SHAppBarMessage`, unclipped hover magnification, and zero duplicate UI runtime |
| **Tier 2: On-Demand Companion UI** | Settings & Preferences, Finder-style File Browser, Launchpad grid, Widget configurator | **Slint** *(evaluated per-module; MVP may use pure Win32+D2D to avoid extra build dependencies)* | Spawned on demand, **exited/destroyed on close** | Rich declarative forms/lists without inflating always-resident shell RAM or GPU allocations |

> **Pragmatic MVP note:** Until the Floating Dock + Top Menu Bar prototype passes RAM, DPI, and input testing on the target laptop, **do not** pull Slint into the core workspace dependency graph. Add `crates/macora-settings-ui` as a separate binary crate once Tier 1 is proven.

---

## 2. Slint vs. Native Win32 + Direct2D/DirectComposition Comparison

| Criterion | Slint (`winit` backend) | Native Win32 + D2D / DComp (+ DWM) | Impact on MACORA |
| :--- | :--- | :--- | :--- |
| **Always-resident RAM (8 GB target)** | **FemtoVG/wgpu:** ~45–120 MB (GL/Vulkan/DX12 context + shaders). **Skia:** ~35–85 MB. **Software:** ~15–35 MB (CPU-heavy on blur/anim). | **~15–45 MB total** for daemon + Dock + Menu Bar. Reuses resident OS DLLs (`d2d1`, `dcomp`, `dwrite`, `d3d11`). | Native keeps the core daemon comfortably under the 150 MB ceiling. |
| **Click-through transparent regions** | Requires `raw-window-handle` + manual `WS_EX_TRANSPARENT` (whole-window only) or subclassing `winit`'s `WndProc` to handle `WM_NCHITTEST`. | Native `WM_NCHITTEST` returns `HTNOWHERE` outside the rounded pill / magnified icons and `HTCLIENT` inside. | Critical for the Dock's transparent hover headroom and drop shadows. |
| **`WS_EX_TOOLWINDOW` / `WS_EX_NOACTIVATE` / `WS_EX_TOPMOST`** | Requires post-creation `SetWindowLongPtrW` patching after `winit` constructs the `HWND`; risk of style reset on resize/focus changes. | Passed directly to `CreateWindowExW` and maintained by MACORA's own `WndProc`. | Eliminates focus-stealing glitches when clicking dock icons or menu items. |
| **`SHAppBarMessage` integration** | `winit` has no native AppBar support; requires intercepting `ABN_POSCHANGED` and `ABN_FULLSCREENAPP` callbacks via subclassed `WndProc`. | Direct `WndProc` handling of AppBar callback message IDs and `SetWindowPos`. | Required for optional screen-space reservation and fullscreen yielding. |
| **Per-pixel alpha + DWM Acrylic/Mica** | `background: transparent` + `winit` conflicts with `DWMWA_SYSTEMBACKDROP_TYPE` on several backends; risk of black/opaque borders or software fallback. | `WS_EX_NOREDIRECTIONBITMAP` + DComp swapchain/surface gives true GPU per-pixel alpha. Rectangular bars can use `DWMWA_SYSTEMBACKDROP_TYPE` directly. | Avoids Windows 11 border artifacts and broken acrylic under swapchains. |
| **Hover magnification outside dock bounds** | Clipped to `Window` bounds unless the OS window is oversized, which breaks click-through unless custom `WM_NCHITTEST` is hacked in. | Oversized transparent DComp `HWND` envelope with exact geometric hit-testing against D2D icon rects. Zero clipping, click-through headroom. | Essential for authentic macOS-style dock magnification (1.0x -> 1.6x–1.8x). |
| **Per-Monitor DPI v2 (`WM_DPICHANGED`)** | Handled internally by `winit`, which can reorder DPI events against `SHAppBarMessage(ABM_SETPOS)` updates. | Direct `WM_DPICHANGED` handler recalculates logical DIPs -> physical px, updates AppBar rect first, then resizes DComp surface. | Prevents multi-monitor clipping and misaligned reservations. |
| **Build complexity (Windows)** | `femtovg` pulls OpenGL/ANGLE/wgpu; `skia` pulls heavy C++ build deps; software lacks GPU blur. | Pure `windows` crate + standard Windows SDK DLLs. No external GPU libraries or C++ GUI toolkits required. | Faster compiles and simpler packaging on Windows 11 x64. |
| **Developer speed for complex forms** | High (declarative `.slint` layouts, bindings, theming). | Low-to-moderate (manual layout & hit-testing in Rust). | Use Slint only for **on-demand** Settings / File Browser / Launchpad if desired. |

### Dock Backdrop Composition Options (Avoiding Rectangular Blur Artifacts)

`DWMWA_SYSTEMBACKDROP_TYPE` (`DWMSBT_TRANSIENTWINDOW` = Acrylic) applies to the **entire top-level `HWND` rectangle** (clipped only to `DWMWA_WINDOW_CORNER_PREFERENCE`). Because the Floating Dock's transparent `HWND` must be taller than the visible pill to allow unclipped icon magnification:

1. **Option 1 (Recommended for Prototype / Low Power):** Single `WS_EX_NOREDIRECTIONBITMAP` DirectComposition window. The dock pill renders with a translucent, noise-tinted D2D frosted surface, hairline inner highlight, and soft drop shadow. Zero rectangular artifact, 100% per-pixel alpha, lowest GPU power draw.
2. **Option 2 (Optional High-Visual Mode):** Two synchronized top-level `HWND`s:
   - *Backdrop `HWND`*: exact pill geometry, `DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW` + `DWMWCP_ROUND`, `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`.
   - *Foreground Icon `HWND`*: taller `WS_EX_NOREDIRECTIONBITMAP` DComp surface directly above it for icons, magnification, badges, tooltips, and bounce animations.
   - Tradeoff: Slightly more z-order/move synchronization complexity in exchange for native OS Acrylic blur behind the pill.
3. **Top Menu Bar:** Full-width rectangular surface anchored to the top monitor edge; a single `HWND` works cleanly with either `DWMWA_SYSTEMBACKDROP_TYPE` (`DWMWCP_DONOTROUND`) or a D2D translucent tint.

---

## 3. Planned Workspace Layout & Crate Boundaries

> *Note: `Cargo.toml` and `crates/` are NOT created yet. This layout will be scaffolded by implementation workers after `@env-scout` confirms the toolchain.*

```text
MACORA/
├── Cargo.toml                  # Workspace manifest, shared dependency versions, release profiles
├── docs/                       # Architecture, Windows API, performance, and build docs
├── assets/                     # Default theme TOML, vector icons (SVG/path data), app manifest
└── crates/
    ├── macora-config/          # TOML config loader/saver (%APPDATA%\MACORA\config.toml, atomic writes, corruption backup)
    ├── macora-windows/         # Safe-ish wrappers over `windows` crate (HWND, D2D/DComp, DWM, AppBar, DPI, power, audio, shell, hotkeys, tray)
    ├── macora-core/            # Module A shared core: theme tokens, animation/easing math, events, lifecycle traits, panic/logging
    ├── macora-dock/            # Module B: Tier 1 Floating Dock (layout, magnification physics, hit-testing, pinning, running apps)
    ├── macora-menubar/         # Module C: Tier 1 Top Menu Bar (bar chrome, clock, status indicators, quick menu)
    ├── macora-shell/           # Core daemon binary: supervisor, tray icon, global hotkeys, config watcher, module orchestration
    ├── macora-launcher/        # Modules D/J (planned): Launchpad & Spotlight (AppsFolder + .lnk index, fuzzy search)
    ├── macora-wm/              # Module G (planned): Mission Control (EnumWindows, cloaking filter, DwmRegisterThumbnail)
    ├── macora-notify/          # Module H (planned, feature-gated): Notification Center (WinRT UserNotificationListener)
    ├── macora-widgets/         # Module I (planned, optional): Desktop Widgets
    └── macora-ui-app/          # Tier 2 (planned, later milestone): On-demand Settings (section 6) / Module E Finder-Inspired File Manager
```

### Crate Dependency Graph

```mermaid
flowchart TD
    Config["macora-config<br/>(TOML config, atomic I/O)"]
    Core["macora-core<br/>(Module A: theme, anim, events, logging)"]
    Win["macora-windows<br/>(D2D/DComp, DWM, AppBar, Shell, Audio, Power)"]
    Dock["macora-dock<br/>(Module B)"]
    MenuBar["macora-menubar<br/>(Module C / F)"]
    Launcher["macora-launcher<br/>(Modules D / J, planned)"]
    WM["macora-wm<br/>(Module G, planned)"]
    Notify["macora-notify<br/>(Module H, optional)"]
    Shell["macora-shell<br/>(daemon binary & supervisor)"]
    UIApp["macora-ui-app<br/>(Settings s6 / Module E Finder, on-demand)"]

    Core --> Config
    Win --> Config
    Dock --> Config
    Dock --> Core
    Dock --> Win
    MenuBar --> Config
    MenuBar --> Core
    MenuBar --> Win
    Launcher --> Core
    Launcher --> Win
    WM --> Core
    WM --> Win
    Notify --> Core
    Notify --> Win
    Shell --> Config
    Shell --> Core
    Shell --> Win
    Shell --> Dock
    Shell --> MenuBar
    Shell -. planned .-> Launcher
    Shell -. planned .-> WM
    Shell -. optional .-> Notify
    UIApp --> Config
    UIApp --> Core
    UIApp -. Named Pipe IPC .-> Shell
```

---

## 4. Event Bus, Threading Model, and IPC

### Single-Process Core vs. Multi-Process Companions
- **Core (`macora-shell.exe`)**: Hosts Dock, Menu Bar, tray icon, hotkeys, and lightweight window/system event listeners in **one process** to share a single `ID3D11Device` / `ID2D1Device` / `IDCompositionDevice` (saves ~15–25 MB per extra surface and keeps GPU context count at 1).
- **On-Demand Companions (`macora-ui-app.exe`)**: Spawned when the user opens Settings or the Finder-like browser, terminated when closed so idle RAM returns to baseline.

### Threading & Event Dispatch
Prefer a **message-driven Win32 UI thread** plus **bounded worker threads** (avoid pulling in a heavy `tokio` multi-thread runtime in MVP):

1. **UI / Shell Thread (STA COM)**:
   - Runs the primary `GetMessageW` / `PeekMessageW` loop (sleeps at 0% CPU when idle; switches to vsync/frame-paced ticks only while an animation is active).
   - Owns all `HWND`s, `WndProc` handlers, D2D/DComp device context, `RegisterHotKey`, `Shell_NotifyIconW`, and AppBar callbacks.
   - Receives wakeups from background threads via a lock-free channel (`std::sync::mpsc` / `crossbeam-channel` if needed) + `PostMessageW(hwnd, WM_APP_EVENT, ...)`.
2. **System Watcher Thread (MTA or STA as required by API)**:
   - Event-driven listeners (`SetWinEventHook` for window focus/title/show/hide, audio endpoint callbacks, power broadcast messages routed from UI thread).
   - Slow/blocking queries (Start Menu `.lnk` scan, `AppsFolder` enumeration, WMI brightness query, icon extraction) run off the UI thread and post immutable snapshot structs back.
3. **Optional Async Runtime (`tokio`)**:
   - **Deferred.** Only introduce `tokio` (single-threaded `current_thread` flavor) if future networking, WinRT async bridging, or Named Pipe multiplexing outgrows `std::thread` + channels.

### Local IPC (`macora-shell` <-> `macora-ui-app`)
- **Transport:** Windows Named Pipe (`\\.\pipe\macora-ipc-<user-sid-or-session>`), restricted to the current user's DACL (no TCP sockets, no firewall prompts).
- **Framing:** Length-prefixed JSON (`serde` + `serde_json`, or compact TOML/postcard later) carrying typed commands:
  - `GetConfig` / `ApplyConfigPatch` / `ReloadConfig`
  - `GetRuntimeMetrics` (RAM, active modules, battery mode)
  - `ToggleModule { id, enabled }`
  - `QuitShell` / `EnterSafeMode`

---

## 5. Module Lifecycle & Crash Recovery

Every module implements a uniform lifecycle inside `macora-shell`:

1. **States:** `Disabled` -> `Starting` -> `Running` -> `Degraded` -> `Stopped` (or `Faulted`).
2. **Safe Initialization:** Feature-gated modules (e.g., WMI brightness, `UserNotificationListener`, `IVirtualDesktopManager`) fail gracefully into `Degraded` with a clear log entry rather than crashing the shell.
3. **Panic Containment:**
   - Top-level module callbacks and worker threads wrap entry points in `std::panic::catch_unwind` so a bug in one popover or icon loader does not tear down the Dock or lose access to the tray exit menu.
   - **Guaranteed Recovery:** The tray icon (`Shell_NotifyIconW`) and an emergency exit hotkey (e.g., `Ctrl+Alt+Shift+Q` configurable via `RegisterHotKey`) always remain registered independently of Dock/Menu Bar state.
4. **Device Lost Handling:**
   - Handle `DXGI_ERROR_DEVICE_REMOVED` / `DXGI_ERROR_DEVICE_RESET` (common after Intel GPU driver updates or sleep/resume) by tearing down D2D/DComp resources and recreating the shared device once.
5. **Process Crash Guardrail:**
   - If `macora-shell.exe` itself crashes, **Windows `explorer.exe` and the native taskbar remain completely intact** (unless the user explicitly chose to auto-hide the Windows taskbar in Windows Settings).
   - Optional watchdog mode (Phase 2): auto-restart at most 3 times within 60 seconds; if it exceeds the threshold, stay stopped and show a toast/dialog to avoid restart loops.
6. **Clean Shutdown:**
   - Always unregister AppBars (`SHAppBarMessage(ABM_REMOVE)`), remove tray icon (`NIM_DELETE`), unhook `SetWinEventHook`, unregister hotkeys, and release `DwmUnregisterThumbnail` handles in `Drop` / `WM_DESTROY`.

---

## 6. Candidate Crate Dependencies

> **Verification status:** `serde-1.0.230`, `tracing-0.1.45`, and `tracing-subscriber-0.3.24` are confirmed cached in `C:\Users\cheth\.cargo`. Other versions below were reported by crates.io web search (note: `windows-sys-0.61.2` is cached locally, whereas web search returned `0.101.0` for `windows`/`windows-sys` — **verify exact current versions via `cargo search` before writing `Cargo.toml`**).

| Crate | Version (verify on resolve) | Scope | Notes |
| :--- | :--- | :--- | :--- |
| `windows` | `0.101.0` *(unverified — check `cargo search windows` vs `0.6x` series)* | `macora-win32` | Official Microsoft bindings for Win32, COM, D2D, DComp, DWrite, DWM, Shell, Core Audio, WinRT. Enable **only** needed features to keep compile times and RAM low. |
| `serde` | `1.0.230` *(cached locally)* | `macora-core` | Config & IPC serialization (`derive` feature). |
| `serde_json` | `1.0.157` *(cached locally)* | `macora-core` | Lightweight IPC framing (`macora-shell` <-> `macora-ui-app`). |
| `toml` | `1.2.3+spec-1.1.0` *(verify; `0.8.x` fallback if API churn)* | `macora-core` | Human-editable config (`%APPDATA%\MACORA\config.toml`). |
| `tracing` | `0.1.45` *(cached locally)* | All crates | Structured diagnostic logging. |
| `tracing-subscriber` | `0.3.24` *(cached locally)* | `macora-shell`, `macora-ui-app` | File/stderr log formatting (`env-filter` feature). |
| `slint` / `slint-build` | `1.19.1` *(verify; MSRV 1.95.0+)* | **Optional / Deferred** (`macora-ui-app` only) | Not used in core shell daemon. Evaluate `renderer-software` vs `renderer-femtovg-wgpu` later. |
| `tokio` | `1.54.2` *(cached)* / `1.55.0` *(latest)* | **Optional / Deferred** | Omitted in MVP; add only if async I/O or WinRT bridging demands it. |
| `rusqlite` | `0.44.0` *(verify)* | **Optional / Deferred** (`macora-launcher`) | For persistent Spotlight/FTS search index in a later milestone; use bundled SQLite only when needed. |

*(Alternative note: `windows-sys` (`0.61.2` cached locally) exists for lighter C-style bindings, though `windows` is strongly preferred here because D2D/DComp/COM/WinRT interfaces benefit from ergonomic smart-pointer COM wrappers and `Result` error handling.)*

---

## 7. Prototype Scope (Milestone 1: Dock + Top Menu Bar)

To validate architecture, visuals, DPI handling, and the < 150 MB RAM target early, **Milestone 1** is intentionally narrow:

- **In scope:**
  - `macora-config`: TOML config loader/saver (`%APPDATA%\MACORA\config.toml`, atomic write, backup on corruption, defaults & restore).
  - `macora-core` (Module A): theme tokens (light/dark/reduced-motion/battery mode), animation/easing math, event/state types, module registry, panic/logging to `%LOCALAPPDATA%\MACORA\logs`.
  - `macora-windows`: Per-Monitor DPI v2 setup, shared D3D11/D2D/DWrite/DComp device manager, `WS_EX_NOREDIRECTIONBITMAP` window helper, `WM_NCHITTEST` hit-testing, `WM_DPICHANGED`/`WM_DISPLAYCHANGE`/`WM_POWERBROADCAST` helpers, tray icon + exit menu, emergency exit hotkey, `SHAppBarMessage` optional top-bar reservation.
  - `macora-dock` (Module B): Bottom-center floating dock pill (Option 1 D2D frosted glass), pinned + running apps via `EnumWindows`, magnification animation (vsync-paced, stops when idle), click-to-launch/focus, tooltips, unclipped hover envelope.
  - `macora-menubar` (Module C): Top edge full-width bar, active window title, clock, battery (`GetSystemPowerStatus`), volume indicator (`IAudioEndpointVolume`), quick settings menu (Reduced Motion, Reload Config, Exit).
- **Out of scope for Milestone 1 (Marked Planned):**
  - Control Center sliders (Module F: brightness/Wi-Fi/Bluetooth), Notification Center (Module H: `UserNotificationListener`), Launchpad grid (Module D), Spotlight palette (Module J), Mission Control thumbnails (Module G), Desktop Widgets (Module I), Finder-Inspired File Manager (Module E), Settings Application (section 6), installer/MSIX packaging.
