# MACORA

A lightweight, native **Rust** macOS-inspired desktop environment layer for **Windows 11 26H2** (x64), engineered for constrained laptop hardware (target baseline: Intel Core Ultra 5 125H, 8 GB RAM / 7.43 GB usable, Intel integrated graphics, 1920x1080).

> **Project status:** Architecture & planning phase. No `Cargo.toml` or `crates/` source code exists yet. Local reconnaissance (`@env-scout`) confirmed `rustc 1.100.1` is ready, but **MSVC Build Tools (`link.exe`) and the Windows SDK must be installed** before compilation/linking can proceed (see [docs/BUILD.md](docs/BUILD.md)).

---

## Safety Guarantees

- **Explorer stays alive:** MACORA runs strictly as a standard user-mode companion layer. It never terminates, replaces, or injects into `explorer.exe`.
- **No forced system hacks:** Never permanently hides the Windows taskbar by default, never modifies system shell registry keys, and never requires UAC elevation.
- **User-permitted startup only:** Auto-start (`HKCU\...\Run`) is strictly opt-in.
- **Always recoverable:** Independent tray icon + emergency exit hotkey + graceful shutdown cleaning up AppBars, DWM thumbnails, and hooks.
- **No telemetry:** Zero outbound network calls by default.

---

## Architecture Summary

MACORA uses a **hybrid rendering architecture** optimized for an 8 GB RAM laptop with shared-memory Intel integrated graphics:

- **Tier 1 — Always-Resident Shell Chrome** (Floating Dock, Top Menu Bar, Control Center popover, Spotlight, Mission Control): **Native Win32 + Direct2D + DirectWrite + DirectComposition (+ DWM)** via the `windows` crate. Delivers true per-pixel alpha (`WS_EX_NOREDIRECTIONBITMAP`), exact click-through hit-testing (`WM_NCHITTEST` -> `HTNOWHERE`), unclipped hover magnification, `WS_EX_NOACTIVATE`/`WS_EX_TOOLWINDOW`, clean `SHAppBarMessage` integration, and an idle RAM target **well under 150 MB** (typical ~35–75 MB).
- **Tier 2 — On-Demand Companion UI** (Settings, Finder-like File Browser, Launchpad): Separate lazy-launched process (candidate: **Slint** or Win32+D2D) destroyed on close so idle memory returns to baseline.

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the full Slint vs. Native comparison, crate boundaries, IPC design, and crash recovery model.

---

## Module Status

| ID | Module | Tier | Status |
| :--- | :--- | :--- | :--- |
| **A** | MACORA Desktop Core (config, theme, logging, lifecycle, tray, hotkeys) | Core Daemon | Scaffolding (Milestone 1) |
| **B** | Floating Dock (magnification, pins, running apps, tooltips) | Tier 1 (Native D2D/DComp) | Scaffolding (Milestone 1) |
| **C** | Top Menu Bar (active app name, clock, status, optional AppBar) | Tier 1 (Native D2D/DComp) | Scaffolding (Milestone 1) |
| **D** | Launchpad (`AppsFolder` + `.lnk` application grid) | Tier 1/2 | Planned (Milestone 3) |
| **E** | Finder-Inspired File Manager (`SHGetKnownFolderPath`) | Tier 2 (On-demand) | Planned (Milestone 4) |
| **F** | Control Center (battery, volume, brightness, Wi-Fi/BT) | Tier 1 | Planned (Milestone 2) |
| **G** | Mission Control (window switcher / `DwmRegisterThumbnail`) | Tier 1 | Planned (Milestone 3) |
| **H** | Notification Center (WinRT `UserNotificationListener`, opt-in/packaged) | Tier 1 (Optional feature) | Planned (Backlog) |
| **I** | Desktop Widgets (lightweight overlay cards, opt-in) | Tier 1/2 | Planned (Backlog) |
| **J** | Spotlight-Inspired Search (`RegisterHotKey`, fuzzy search) | Tier 1 | Planned (Milestone 3) |
| **—** | Settings Application (section 6; preferences, startup `HKCU\...\Run` opt-in) | Tier 2 (On-demand) | Planned (Milestone 2–4) |

---

## Documentation

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — Rendering decision (Slint vs. Native Win32/D2D/DComp), workspace layout, event bus/IPC, crash recovery, candidate crates, and Milestone 1 prototype scope.
- [docs/WINDOWS_INTEGRATION.md](docs/WINDOWS_INTEGRATION.md) — Module-by-module documented Windows 11 APIs, permissions/UAC caveats, 26H2 notes, honest feature gaps, and safety rules.
- [docs/PERFORMANCE.md](docs/PERFORMANCE.md) — 8 GB RAM budget breakdown, event-driven model, battery/reduced-motion modes, and Windows measurement plan.
- [docs/BUILD.md](docs/BUILD.md) — Prerequisites, verified `@env-scout` findings (missing MSVC Build Tools / Windows SDK blocker + exact winget commands), cargo commands, and verification checklist.

---

## License

TBD (MIT OR Apache-2.0 recommended to match the Rust ecosystem).
