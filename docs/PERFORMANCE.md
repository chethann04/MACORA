# MACORA Performance & Resource Budget

Target hardware baseline:
- **CPU:** Intel Core Ultra 5 125H (14C / 18T)
- **RAM:** 8 GB total (**7.43 GB usable**; only **0.52 GB free** observed during reconnaissance!) — extremely tight budget alongside browser/IDE/Windows 11
- **GPU:** `Intel(R) Graphics` (driver `32.0.101.5542`, shared system memory!)
- **Display:** `\\.\DISPLAY1` (`BOE0C74`), **1920x1080 @ 60 Hz**, **125% DPI** (`AppliedDPI=120`), logical bounds `1536x864`, working area `1536x816` (48 logical / 60 physical px taskbar)
- **OS:** Windows 11 Home Single Language 26H2 (`10.0.26300.10253`, x64)

> **Critical laptop constraint:** Because Intel integrated graphics uses **shared system RAM**, every extra swapchain, texture atlas, blur pass, or `wgpu`/Skia GPU heap directly steals from the 7.43 GB usable RAM pool.

---

## 1. Memory Budget (Target: < 150 MB Idle Core)

| Component | Target Working Set (RSS) | Hard Alert Threshold | Notes |
| :--- | ---: | ---: | :--- |
| Module A: `macora-shell` / `macora-core` base runtime + config + logging | 8–15 MB | 25 MB | No `tokio` multi-thread pool, no embedded browser/JS |
| Shared D3D11 / D2D / DWrite / DComp device + atlas | 12–30 MB | 50 MB | **One** shared device across Dock + Menu Bar; bounded LRU icon cache (<= 20 MB) |
| Module B: Floating Dock surface & state | 5–12 MB | 20 MB | Oversized transparent envelope at 1920 px width (~1920 x 140 x 4 B ≈ 1.1 MB per buffer, or sized strictly to active dock width + headroom) |
| Module C: Top Menu Bar surface & state | 3–8 MB | 15 MB | ~1920 x 32 x 4 B ≈ 0.25 MB per buffer |
| Module F: Control Center audio / power / network watchers | 2–5 MB | 10 MB | Event-driven handles only |
| Modules D/J: Launchpad & Spotlight metadata index (lazy) | 5–15 MB | 25 MB | Loaded on first open or low-priority warm-up; icons paged/evicted |
| Module G: Mission Control (`DwmRegisterThumbnail`) | 0 MB idle / 10–25 MB open | 40 MB open | All `HTHUMBNAIL` handles unregistered on close |
| Module H: Notification Center listener (optional feature) | 3–8 MB | 15 MB | Disabled by default if unpackaged |
| Module I: Desktop Widgets (optional) | 0 MB disabled / 4–10 MB enabled | 20 MB | Event-driven, zero polling |
| **Total Always-Resident Core (Idle)** | **~35–75 MB typical** | **< 150 MB target** | Leaves > 7.2 GB for OS & user apps |
| **Tier 2 Companion (`macora-ui-app`: Settings / Module E Finder, on demand)** | **0 MB closed** / 30–90 MB open | 120 MB open | Separate process; OS reclaims 100% of RAM on close |

---

## 2. CPU, GPU, and Battery Targets

| State | CPU Usage Target | GPU Usage Target | Timer / Loop Behavior |
| :--- | ---: | ---: | :--- |
| **Idle (desktop resting)** | **< 0.5%** (target ~0.0–0.1%) | **~0%** | Pure blocking `GetMessageW` — **no polling loops, no idle repaint timer** |
| **Clock tick (Menu Bar)** | Negligible spike | Negligible | Single timer aligned to the **next minute boundary** (or 1 s only if user enables seconds) |
| **Dock hover magnification** | < 5% (1 thread) | < 10% iGPU | Frame-paced animation loop active **only while animating**; stops automatically when spring converges (`|delta| < 0.01 px`) |
| **Battery / Power Saver** | < 2% during interaction | Minimal | Disables continuous spring bounce, disables live acrylic blur fallback if DWM drops it, caps/simplifies transitions |
| **Fullscreen app active** | ~0% | 0% | Suspends non-essential visual updates and yields topmost z-order |

---

## 3. Event-Driven Architecture Principles

1. **Zero busy polling:**
   - **Windows/focus changes:** `SetWinEventHook` + `WM_DISPLAYCHANGE` + `WM_DPICHANGED`.
   - **Battery/power:** `WM_POWERBROADCAST` (`PBT_APMPOWERSTATUSCHANGE`).
   - **Volume/mute:** `IAudioEndpointVolumeCallback`.
   - **Network:** `WlanRegisterNotification` / WinRT `NetworkStatusChanged`.
   - **Launcher index:** Read-only directory watcher (`ReadDirectoryChangesW`) or refresh on menu open (throttled), never tight periodic filesystem scans.
2. **Dirty-rect & on-demand composition:**
   - Redraw only the surface whose state changed (e.g., clock tick repaints only the Menu Bar, not the Dock).
   - Commit DComp (`IDCompositionDevice::Commit()`) **only** when a visual actually changed.
3. **Bounded caches:**
   - Extract icons at the exact display-DPI size needed (e.g., 64x64 or 128x128 max for magnified dock icons at 1080p 100–125%), never retain full 512x512 raw bitmaps for dozens of unused apps.
   - Store icons in an LRU cache capped by byte size (e.g., 16–20 MB) and evict on memory pressure or sleep resume.
4. **Release-mode compilation:**
   - Always benchmark using `--release` (debug builds distort RAM, animation smoothness, and CPU dramatically).
   - Planned workspace release profile: `opt-level = 3`, `lto = "thin"`, `codegen-units = 1`, `panic = "unwind"` (so `catch_unwind` module containment works — verify before flipping to `abort`), `strip = "symbols"` (keep a separate `.pdb` if crash diagnostics are needed).

---

## 4. Animation, Reduced-Motion, and Battery-Friendly Modes

Configurable in `%APPDATA%\MACORA\config.toml` and surfaced in the Menu Bar quick settings:

| Mode | Dock Magnification | App Bounce / Popover Fade | Blur / Backdrop | Target Frame Budget |
| :--- | :--- | :--- | :--- | :--- |
| **Standard (Plugged In)** | Smooth spring curve (1.0x -> 1.6x) | Enabled (120–220 ms eased) | D2D frosted tint or DWM Acrylic (if enabled by OS) | Display refresh rate (e.g., 60 Hz = 16.6 ms; 120 Hz = 8.3 ms) |
| **Battery-Friendly (Auto on DC / Battery Saver)** | Reduced magnification (1.0x -> 1.25x) or instant scale | Shortened / bounce disabled | Solid translucent tint (no blur shader overhead) | 30–60 Hz capped; shorter settle window |
| **Reduced Motion (Auto-respects Windows Accessibility)** | Instant highlight (no wave scaling) | Instant show/hide (0 ms) | Respects OS `Transparency effects` setting | Zero continuous animation ticks |

- Automatically check Windows' `SPI_GETCLIENTAREAANIMATION` (or `UISettings.AnimationsEnabled`) and system power status (`GetSystemPowerStatus::ACLineStatus` / `SystemStatusFlag` Battery Saver) at startup and on `WM_POWERBROADCAST` / `WM_SETTINGCHANGE`.

---

## 5. Measurement Plan (Actual Windows Tools)

Do not rely on estimates — verify Milestone 1 and every subsequent module on the target HP laptop using built-in Windows tools:

1. **Idle & Active Memory (Private Working Set + Commit):**
   - **Task Manager** (*Details* tab: `Memory (active private working set)` and `Commit size`).
   - **PowerShell:**
     ```powershell
     Get-Process macora-shell | Select-Object Name, Id,
       @{N='WS_MB';E={[math]::Round($_.WorkingSet64/1MB,2)}},
       @{N='Private_MB';E={[math]::Round($_.PrivateMemorySize64/1MB,2)}},
       @{N='CPU_s';E={[math]::Round($_.CPU,2)}},
       Handles, Threads
     ```
   - **RAMMap / VMMap** (Sysinternals, optional): inspect DirectX/DComp shared memory allocations vs. Rust heap.
2. **CPU & GPU Idle / Animation Load:**
   - **Task Manager** (*Performance* tab -> CPU & Intel Graphics GPU 3D/Copy engines) while idle for 60 s and while sweeping the cursor across the Dock for 15 s.
   - **Windows Performance Recorder / Analyzer (WPR / WPA)** (if Windows Performance Toolkit is installed) to capture ETW traces verifying 0 wakeups/sec at idle and < 8 ms frame render times during magnification.
3. **Power / Wakeup Cost:**
   - **Resource Monitor (`resmon.exe`)** -> verify zero disk/network activity at idle.
   - Optional: `powercfg /energy` or `powercfg /sleepstudy` after a 15-minute idle run on battery.
4. **Acceptance Gates for Milestone 1:**
   - Idle Private Working Set **< 80 MB** (hard ceiling **< 150 MB** with all core modules loaded).
   - Idle CPU **< 0.5%** averaged over 60 seconds after startup settle.
   - Idle GPU **~0%**; zero continuous frame commits when mouse is stationary.
   - No handle/memory growth > 5% after 100 hover sweeps, 20 popover toggles, and 5 `WM_DISPLAYCHANGE` / sleep-resume cycles.
   - **0** zombie `HTHUMBNAIL`, tray icon, or AppBar reservations left after exiting MACORA.
