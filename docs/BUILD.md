# MACORA Build & Development Guide

> **Status:** Updated with verified `@env-scout` reconnaissance findings (2026-12-28). **Build blocker detected:** MSVC Build Tools (`link.exe`), CRT libraries, and Windows SDK are not yet installed.

---

## 1. Prerequisites

| Requirement | Target | Verified Local Status (`@env-scout`) |
| :--- | :--- | :--- |
| OS | Windows 11 26H2 (x64) | **Installed:** Windows 11 Home Single Language, `10.0.26300.10253` (`26H2`, 64-bit) |
| Rust toolchain | `stable-x86_64-pc-windows-msvc` (`rustc` >= 1.85 for `windows`; >= 1.95 if Slint is later added) | **Installed:** `rustc 1.100.1` (`2026-11-25`), `cargo 1.100.1` (`2026-11-05`), `rustup 1.29.3`; `clippy` & `rustfmt` installed |
| C/C++ Linker & MSVC Build Tools | Visual Studio Build Tools (`VCTools` workload: `link.exe`, CRT libs) | **MISSING (Blocker):** `rustc` smoke-link fails with `error: linker 'link.exe' not found` |
| Windows SDK | Windows 11 SDK (`10.0.22621+`, recommended `10.0.26100+`) | **MISSING (Blocker):** No `Windows Kits` install or registry keys found |
| Free disk space | >= 5–10 GB free recommended for `target/` | **OK:** `C:` **197.73 GB** free / 361.13 GB; `D:` **36.27 GB** free / 114.59 GB |
| Network / crates.io | Required for initial `cargo fetch` | **Online:** `index.crates.io` & `static.crates.io` returned HTTP 200 |
| Optional: WiX Toolset | Only for later MSI installer packaging | Not installed (`WiXToolset.WiXToolset` `3.14.1.8722` available in winget) |
| Optional: LLVM / `lld-link` | Not required with MSVC Build Tools | Not installed (`LLVM.LLVM` `23.1.7` available in winget) |

> **Power Warning:** During reconnaissance the laptop battery was **discharging at 15% (~7 min estimated runtime)** on the `High performance` power plan. **Plug into AC power** before installing Build Tools or running Cargo builds.

### Installing Missing MSVC Build Tools + Windows SDK (Required Before Building)

Run manually in an elevated PowerShell terminal (MACORA never installs system toolchains automatically). `winget v1.30.320` is available:

```powershell
# Recommended: VS 2022 Build Tools (17.14.47) with VCTools workload + Windows SDK
winget install --id Microsoft.VisualStudio.2022.BuildTools --override "--wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"

# Alternative newer package listed in winget: Microsoft.VisualStudio.BuildTools (18.13.2)
# Optional explicit Windows 11 SDK packages in winget:
#   Microsoft.WindowsSDK.10.0.26100 (10.0.26100.7705)
#   Microsoft.WindowsSDK.10.0.28000 (10.0.28000.3231)
#   Microsoft.WindowsSDK.10.0.22621 (10.0.22621.2428)
```

After installation, open a new terminal and verify `rustc` can compile and link a tiny `fn main() {}` binary.

---

## 2. Verified Environment Reconnaissance Summary

- **Rust / Cargo:** `stable-x86_64-pc-windows-msvc` active; targets installed: `x86_64-pc-windows-msvc` (+ 3 Android targets). `CARGO_HOME`/`RUSTUP_HOME` unset (effective `C:\Users\cheth\.cargo`, no `config.toml`, 144 cached `.crate` files).
- **Notable cached crates:** `serde-1.0.230`, `serde_json-1.0.157`, `tracing-0.1.45`, `tracing-subscriber-0.3.24`, `tokio-1.54.2`, `windows-link-0.2.1`, `windows-sys-0.61.2`. *(No `windows` or `slint` crate cached yet.)*
- **Linker false positives ruled out:**
  - `C:\Program Files\Git\usr\bin\link.exe` is GNU coreutils `link`, **not** the MSVC linker.
  - Android NDK `28.2.13676358` and `30.0.16248370` `ld.lld.exe` lack MSVC CRT / Win32 import libs.
- **Why `cargo check` is also blocked today:** Even though `windows`/`windows-sys` generate bindings from WinMD metadata without C headers, Cargo build scripts and proc-macros (such as `serde_derive`) must link host DLLs — which requires `link.exe` + CRT + Windows SDK import libs.
- **Hardware & Display:**
  - CPU: `Intel(R) Core(TM) Ultra 5 125H` (14C / 18T)
  - RAM: **7.43 GB usable** (**0.52 GB free** during reconnaissance — close background apps during Rust compiles!)
  - Display: single panel `\\.\DISPLAY1` (`BOE0C74`), `Intel(R) Graphics` (driver `32.0.101.5542`), **1920x1080 @ 60 Hz**, **125% DPI** (`AppliedDPI=120`), logical bounds **1536x864**, working area **1536x816** (48 logical / 60 physical px taskbar)
  - Connectivity: `Realtek RTL8852BE WiFi 6 802.11ax PCIe Adapter` (Up, 72.2 Mbps); `Realtek Wireless Bluetooth Adapter` (`USB\VID_0BDA&PID_B85C`)
- **Disk placement tip:** Keep Visual Studio Build Tools on `C:` (197.73 GB free). On `D:` (36.27 GB free), either monitor `target/` size closely or set `CARGO_TARGET_DIR` to a folder on `C:` if needed.

---

## 3. Cargo Workspace Commands (After Scaffolding)

> *Note: `Cargo.toml` and `crates/` are not created yet. These commands apply once Milestone 1 scaffolding lands.*

```powershell
# Check compilation without linking/running
cargo check --workspace

# Build debug (fast iteration; do NOT benchmark RAM/CPU on debug builds)
cargo build --workspace

# Build release (required for performance & RAM validation)
cargo build --release --workspace

# Run core shell daemon (Milestone 1: Dock + Top Menu Bar + tray icon)
cargo run --release -p macora-shell

# Run unit tests (platform-independent logic in macora-core, layout/hit-test math)
cargo test --workspace

# Static checks (when clippy/rustfmt components are installed)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets
```

### Optional Feature Flags (Planned)

```powershell
# Build with experimental WinRT notification mirroring (requires packaged identity for consent)
cargo build --release -p macora-shell --features notify

# Build on-demand secondary UI app (deferred milestone)
cargo build --release -p macora-ui-app
```

---

## 4. Safety & Dev-Loop Tips

- **Always run from a normal (non-admin) terminal.**
- **Emergency exit:** Right-click the MACORA tray icon -> *Exit*, or press the configured emergency exit hotkey (planned default: `Ctrl+Alt+Shift+Q`), or run:
  ```powershell
  Stop-Process -Name macora-shell -Force
  ```
  (Note: force-killing may leave a stale AppBar reservation until `explorer.exe` cleans it up or the tray refreshes — prefer graceful exit so `ABM_REMOVE` executes.)
- **Logs:** Planned path `%LOCALAPPDATA%\MACORA\logs\macora.log`.
- **Config:** Planned path `%APPDATA%\MACORA\config.toml`.
- **Disk hygiene:** On an 8 GB RAM / potentially tight-disk laptop, clean intermediate artifacts periodically with `cargo clean` or set `CARGO_TARGET_DIR` to a drive with ample space.

---

## 5. Verification of Crate Versions Before First Build

Crate versions documented in [ARCHITECTURE.md](ARCHITECTURE.md#6-candidate-crate-dependencies) were gathered via web search and have **not** yet been resolved locally. Before committing `Cargo.lock`, run:

```powershell
cargo search windows --limit 3
cargo search serde --limit 3
cargo search toml --limit 3
cargo search tracing --limit 3
cargo search tracing-subscriber --limit 3
```

Confirm exact `windows` feature names (as `windows-rs` occasionally reorganizes namespaces across major bumps) against the resolved crate docs.
