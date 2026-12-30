# G-Command — System Architecture & Implementation Blueprint

> **Project**: **G-Command** (`g-command`) — Lightweight, zero-bloat, Riot Vanguard–safe Alienware Command Center (AWCC) alternative for Dell G-Series gaming laptops (G3, G5, G7, G15, G16).  
> **Target OS**: Windows 10 (21H2+) & Windows 11 (x64)  
> **Hardware Protocol Source of Truth**: [`docs/HARDWARE_SPEC.md`](./HARDWARE_SPEC.md) (authoritative reference for exact ACPI-WMI command codes, USB HID VID/PID/report packets, and NVAPI IDs).

---

## 1. Development Environment Audit & Build Matrix

### 1.1 Linux VM Toolchain Inventory (Verified Live)

| Tool / Component | Status on VM | Version / Details |
|---|---|---|
| Host OS | Ready | Ubuntu 24.04 (`Linux x86_64`), 4 vCPU, 15 GiB RAM |
| `rustc` / `cargo` | Installed | `1.100.0` (`/opt/cargo/bin`, writable by `antigravity`) |
| `rustup` | Installed | `1.29.3` (`/opt/rustup`, writable by `antigravity`) |
| Installed Rust targets | Linux only | `x86_64-unknown-linux-gnu` (`x86_64-pc-windows-gnu` & `x86_64-pc-windows-msvc` available via `rustup target add`) |
| `node` / `npm` / `pnpm` | Installed | Node `v22.23.5`, npm `12.2.2`, pnpm `12.21.0`, yarn `12.22.2` |
| `gcc` / `g++` / `clang` | Installed | GCC `13.3.0`, Clang `18.1.3`, CMake `3.28.3`, pkg-config `1.8.1` |
| `dotnet` | Installed | .NET SDK `8.0.134` & `10.0.115` |
| `python3` | Installed | Python `3.12.16` |
| `gh` (GitHub CLI) | Authenticated | `2.103.3` — logged in as `dioxide-bot` (`https`, `GH_TOKEN`) |
| `x86_64-w64-mingw32-gcc` | Not installed | Available in apt (`mingw-w64` `11.0.1-3build1`, ~40 MB) |
| `libwebkit2gtk-4.1-dev` / `libgtk-3-dev` | Not installed | Available in apt; **not required** when cross-checking `src-tauri` for Windows |
| Package registries | Reachable | `index.crates.io`, `static.crates.io`, `static.rust-lang.org`, `registry.npmjs.org`, `github.com` |

### 1.2 One-Time Linux VM Setup for Cross-Checking Windows Code

Before Wave 2/3 integration verification, run once on the Linux VM:

```bash
rustup target add x86_64-pc-windows-gnu
sudo apt-get update && sudo apt-get install -y mingw-w64
```

Why `mingw-w64` + `x86_64-pc-windows-gnu` on Linux?
- Enables `cargo check --workspace --target x86_64-pc-windows-gnu` to typecheck **every single `#[cfg(windows)]` COM WMI, Win32 HID, NVAPI FFI, PowerPlan, and Toolhelp32 module** locally in seconds without waiting for GitHub Actions.
- Provides `x86_64-w64-mingw32-windres`, allowing `cargo check --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu` to verify the Tauri desktop shell and Windows resource/UAC manifest script directly on Linux without installing GTK/WebKit2GTK.
- Allows cross-compiling a working `g-command-cli.exe` locally if needed.

### 1.3 Local (Linux VM) vs. GitHub Actions (`windows-latest`) Verification Matrix

| Verification Stage | Linux VM (Inner Loop) | GitHub Actions (`windows-latest` MSVC) |
|---|---|---|
| Core domain, protocol encoders, RGB effects, OC safety, profile engine unit & integration tests | `cargo test --workspace` (runs in <15s) | `cargo test --workspace` |
| Static analysis & lints | `cargo clippy --workspace --all-targets -- -D warnings` | `cargo clippy --workspace --all-targets -- -D warnings` |
| Windows FFI / Win32 API compilation check | `cargo check --workspace --target x86_64-pc-windows-gnu` | Full native `x86_64-pc-windows-msvc` release build |
| Tauri desktop shell check | `cargo check --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu` | `tauri build` (`g-command.exe` + NSIS installer) |
| React + TypeScript + Tailwind UI | `npm ci && npm run typecheck && npm run test && npm run build` | `npm ci && npm run build` |
| Release artifacts | N/A (local verification only) | `G-Command-vX.Y.Z-win64-portable.zip`, `G-Command-vX.Y.Z-win64-setup.exe`, `SHA256SUMS.txt` |

---

## 2. Stack Evaluation & Recommendation

### 2.1 Candidate Comparison

| Priority Criterion | **Rust + Tauri v2 (React/TS/Tailwind)** *(Recommended)* | **Rust + `egui`/`eframe`** | **C# .NET 8 WPF** |
|---|---|---|---|
| **(a) Win32 WMI + USB HID + `nvapi64.dll` FFI** | **5/5** — Official `windows` crate (COM WMI, Win32 HID, PowrProf, Toolhelp32) + `libloading` for `nvapi64.dll`. Deterministic RAII `Drop` guards for OC revert. | **5/5** — Identical Rust hardware core. | **4/5** — Easy WMI (`System.Management`), viable P/Invoke, but GC non-deterministic finalization & harder raw C-struct FFI. |
| **(b) Gaming RAM/CPU Footprint (Valorant / CS2)** | **4.5/5** — **~8–15 MB RAM, <0.1% CPU, 0 WebView2 processes** while minimized to tray via **Ephemeral WebView Lifecycle** (destroying WebView2 on close-to-tray). ~110 MB only while UI window is open. | **5/5** — ~5–10 MB RAM in tray, ~30 MB when open, ~8 MB single `.exe`, zero WebView2 dependency. | **2.5/5** — 70–140 MB RAM even minimized, .NET GC pauses, 75+ MB self-contained binary or .NET Desktop Runtime requirement. |
| **(c) Linux VM Testing & Windows Cross-Check** | **4.5/5** — All 6 Rust crates test natively on Linux & cross-check cleanly for Windows; UI builds/tests natively on Linux via Node 22 + Vitest + Browser Mock mode; `src-tauri` cross-checks cleanly with `mingw-w64`. | **5/5** — Pure single Cargo workspace, no Node.js step, full cross-check on Linux. | **2/5** — Core logic tests on Linux, but WPF XAML cannot compile/verify reliably on Linux. |
| **(d) Modern Dark Gaming Control Center UI** | **5/5** — React + Tailwind CSS + SVG radial gauges + interactive Dell G-Series keyboard zone visualizer + crisp typography & smooth transitions. Looks commercial-grade. | **3.5/5** — Tactical and fast, but requires heavy custom `Painter` code to avoid looking like a developer debug panel. | **4/5** — Native Windows look, slow UI iteration without Visual Studio XAML Designer. |
| **(e) Zero-Friction GitHub Actions `.exe` Release** | **5/5** — Single portable `g-command.exe` (~7–10 MB, assets embedded) + `portable.zip` + NSIS installer built automatically on `windows-latest`. WebView2 is preinstalled on Windows 10/11. | **5/5** — Single portable `g-command.exe` + `.zip` built in ~2–3 min on `windows-latest`. | **4/5** — `dotnet publish` works on `windows-latest`, produces large output. |

### 2.2 Final Decision: **Rust Workspace + Tauri v2 (React 19 + TypeScript + Vite + Tailwind CSS)**

**Why this wins decisively**:
1. **Zero-Compromise Gaming Footprint via Ephemeral WebView Lifecycle**: Standard Electron/Tauri apps keep a hidden browser window burning 150–300 MB RAM while gaming. G-Command **destroys the `WebviewWindow` when closed/minimized to the system tray** (default setting). While playing Valorant or CS2, **zero `msedgewebview2.exe` processes exist** — only the native Rust daemon + Win32 tray icon stays resident (~8–15 MB RAM, <0.1% CPU). Clicking the tray icon recreates the dashboard window from embedded assets in ~250 ms.
2. **Commercial-Grade Gaming UI**: React + Tailwind + SVG gives us a razor-sharp dark obsidian/cyan gaming dashboard (radial CPU/GPU thermal & fan RPM gauges, interactive 4-zone/per-key Dell G-Series keyboard visualizer, 1-click G-Mode / Full-Speed Fan hero switches, Valorant/CS2 auto-profile cards, safe OC sliders with guardrails) that is also previewable and testable in a regular browser via a built-in Mock IPC fallback.
3. **100% Pure-Rust Hardware Core**: Every hardware subsystem (WMI, HID RGB, NVAPI OC, Power Plans, Process Watcher, CLI) lives in standalone Cargo workspace crates with zero UI dependencies — fully unit-testable on Linux and reusable by both `g-command.exe` and `g-command-cli.exe`.
4. **Maximum Parallelism for Swarm Workers**: Clean crate + `ui/` + `src-tauri/` separation allows 4+ workers to build concurrently with zero overlapping files.

---

## 3. High-Level Architecture & Data Flow

```mermaid
flowchart TD
    subgraph UI["Frontend (ui/ - React + TS + Tailwind)"]
        DASH["Dashboard / Lighting / OC / Profiles / Diagnostics"]
        BRIDGE["Typed IPC Bridge (Tauri invoke/listen + Browser Mock)"]
    end

    subgraph TAURI["Desktop Shell (src-tauri/ - Tauri v2)"]
        CMD["Tauri Commands (commands.rs)"]
        TRAY["Win32 System Tray + Ephemeral WebView Manager (tray.rs)"]
        DAEMON["Background Daemon: 1Hz Telemetry | 30Hz RGB | 0.5Hz Game Watcher"]
        STATE["AppState (Arc<RwLock> + Safety Panic Hook)"]
    end

    subgraph CORE["Domain & Contracts (crates/gcommand-core/)"]
        TRAITS["Traits: ThermalController, RgbController, GpuOverclockController, PowerController, ProcessWatcher"]
        SAFETY["Safety Bounds, Clamps, Dirty-Shutdown Lock, Config Store"]
        MOCK["MockHardwareSuite (Linux Tests + Non-Dell Demo Mode)"]
    end

    subgraph HW["Hardware Backends (Pure Protocol + #[cfg(windows)] FFI)"]
        WMI["gcommand-wmi\nDedicated MTA COM Thread\nroot\\WMI AWCCWmiMethodFunction"]
        RGB["gcommand-rgb\nAlienFX v4-v8 / Darfon Packets\nEffects Engine + Win32 HID"]
        OC["gcommand-oc\nDynamic nvapi64.dll (System32)\nPowrProf + BIOS OC Advisor"]
        PROF["gcommand-profiles\nToolhelp32 Read-Only Watcher\nValorant / CS2 Auto-Profiles"]
    end

    CLI["gcommand-cli\nHeadless CLI + Sanitized Diagnostics JSON Exporter"]

    DASH --> BRIDGE
    BRIDGE <--> CMD
    TRAY --> STATE
    CMD --> STATE
    DAEMON --> STATE
    STATE --> TRAITS
    CLI --> TRAITS
    TRAITS --> MOCK
    TRAITS --> WMI
    TRAITS --> RGB
    TRAITS --> OC
    TRAITS --> PROF
```

### Key Architectural Invariants

1. **Dedicated COM MTA Thread for Dell WMI (`gcommand-wmi`)**:
   - Tauri's main UI thread initializes COM as STA (`COINIT_APARTMENTTHREADED`). Calling `IWbemServices` from random Tokio worker threads causes `RPC_E_CHANGED_MODE` (`0x80010106`) or hangs.
   - `gcommand-wmi` spawns a single dedicated OS thread (`"gcommand-wmi-com"`) initialized with `CoInitializeEx(COINIT_MULTITHREADED)` and processes requests over a bounded channel.
   - This also naturally **serializes all ACPI-WMI EC calls** with a configurable cooldown (250 ms minimum between write commands) so the Dell Embedded Controller is never flooded.
2. **Transport-Trait Isolation for 100% Linux Testability**:
   - Every hardware crate separates **pure-Rust protocol/logic** (packet encoding, `arg2`/`argr` bit-packing, RGB frame math, OC clamping, profile transitions) from a tiny **mockable transport trait** (`WmiTransport`, `HidTransport`, `NvapiBackend`, `ProcessSnapshotProvider`) whose real `#[cfg(windows)]` implementation is thin and strictly typed.
3. **Graceful Partial-Capability Degradation**:
   - Laptops vary widely (single-color vs. 4-zone vs. per-key RGB; NVIDIA vs. AMD dGPU; BIOS with/without G-Mode or TCC offset).
   - Each controller exposes a `capabilities()` snapshot; unsupported features render as clearly explained read-only/unavailable states rather than errors.
   - Launching with `--mock` (or clicking **"Demo Mode"** on a non-Dell PC) swaps in `MockHardwareSuite` seamlessly.
4. **Zero-Polling Idle Efficiency**:
   - Telemetry polls at `1 Hz` when the UI window is open, dropping to `0.25 Hz` (every 4s) when minimized to tray (sufficient for thermal safety guard).
   - RGB animation loop runs at `30 Hz` **only** when an animated effect (Breathe/Spectrum/Wave/TempReactive) is active; Static/Off consumes `0%` CPU.
   - Process watcher polls at `0.5 Hz` (every 2s) using lightweight `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)`.

---

## 4. Repository Layout & Parallel Worker Ownership Map

> **Zero-Collision Rule**: Every directory/file below has **exactly one owner**. Workers MUST NOT edit files outside their assigned paths. Cross-crate changes happen strictly through the traits/types defined in `crates/gcommand-core/` (Wave 1).

```text
/home/antigravity/g-command/
├── Cargo.toml                        # Workspace manifest (default-members = ["crates/*"])
├── LICENSE                           # MIT License
├── README.md                         # User docs, SmartScreen/UAC/AWCC coexistence guide
├── docs/
│   ├── ARCHITECTURE.md               # [Wave 0] env-architect (this document)
│   └── HARDWARE_SPEC.md              # [Wave 0] hw-researcher (verified protocols)
├── crates/
│   ├── gcommand-core/                # [Wave 1] core-worker
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── error.rs              # GCommandError (thiserror), serializable ErrorPayload
│   │       ├── types.rs              # All shared domain & IPC structs (camelCase serde)
│   │       ├── safety.rs             # Hard OC clamps, thermal limits, AWCC service list, dirty-lock helper
│   │       ├── traits.rs             # Hardware abstraction traits + HardwareCapabilities
│   │       ├── config.rs             # Versioned JSON config & profile persistence (%APPDATA%\G-Command)
│   │       └── mock.rs               # Deterministic MockHardwareSuite (tests + Demo Mode)
│   ├── gcommand-wmi/                 # [Wave 2] wmi-worker
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs                # Public builder & feature detection
│   │       ├── protocol.rs           # Pure Rust AWCC arg2 encoding & argr parsing (per HARDWARE_SPEC.md)
│   │       ├── awcc_detect.rs        # Read-only Windows SCM check for AWCCService / Dell services
│   │       ├── transport.rs          # WmiTransport trait + #[cfg(windows)] dedicated COM MTA thread impl
│   │       └── controller.rs         # DellWmiThermalController implementing ThermalController
│   ├── gcommand-rgb/                 # [Wave 2] rgb-worker
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs                # Auto-discovery & controller factory
│   │       ├── devices.rs            # Verified Dell/Alienware/Darfon VID/PID/UsagePage registry
│   │       ├── packets.rs            # Pure Rust AlienFX v4-v8 & Darfon 4-zone packet builders
│   │       ├── effects.rs            # Pure Rust animation engine (Static, Breathe, Spectrum, Wave, TempReactive)
│   │       ├── transport.rs          # HidTransport trait + #[cfg(windows)] Win32 HID Feature/Output impl
│   │       └── controller.rs         # KeyboardRgbController implementing RgbController
│   ├── gcommand-oc/                  # [Wave 2] oc-worker
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs                # Public builders & safety re-exports
│   │       ├── guard.rs              # Pure Rust clamp validator, 15s confirm watchdog, dirty-shutdown lock
│   │       ├── nvapi_ffi.rs          # #[repr(C)] NVAPI structs, interface IDs, LOAD_LIBRARY_SEARCH_SYSTEM32 loader
│   │       ├── nvapi.rs              # NvapiGpuController implementing GpuOverclockController
│   │       ├── power_plan.rs         # Windows Power Plan (PowrProf) + CPU boost attribute helper
│   │       └── bios_oc.rs            # BIOS Overclocking Feature check & G-Mode/TCC coordination advisor
│   ├── gcommand-profiles/            # [Wave 2] profiles-worker
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── presets.rs            # Built-in Valorant, CS2, Balanced, Silent, Max-Cooling profiles
│   │       ├── watcher.rs            # ProcessSnapshotProvider trait + #[cfg(windows)] Toolhelp32 impl
│   │       └── engine.rs             # ProfileOrchestrator (debounce, priority, auto-apply & exit-revert)
│   └── gcommand-cli/                 # [Wave 3] cli-worker
│       ├── Cargo.toml
│       └── src/
│           ├── main.rs               # clap CLI (status, mode, fan, gmode, rgb, oc, profile, diag, --mock)
│           └── diagnostics.rs        # Sanitized hardware/WMI/HID/NVAPI/AWCC JSON report exporter
├── src-tauri/                        # [Wave 3] tauri-worker
│   ├── Cargo.toml                    # Tauri v2 app crate (excluded from workspace default-members)
│   ├── tauri.conf.json               # Bundle config (portable exe + NSIS), custom frameless window
│   ├── build.rs                      # tauri_build + Windows UAC manifest resource embedding
│   ├── app.manifest                  # requireAdministrator + PerMonitorV2 DPI + Win10/11 compat GUIDs
│   ├── capabilities/
│   │   └── default.json              # Tauri v2 minimal ACL capability grants
│   ├── icons/                        # Application icon set (.ico, 32x32, 128x128, icon.png)
│   └── src/
│       ├── main.rs                   # #![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
│       ├── lib.rs                    # Single-instance guard, panic hook OC reset, Tauri Builder
│       ├── state.rs                  # Thread-safe AppState + HardwareSuite orchestration
│       ├── commands.rs               # #[tauri::command] IPC endpoints
│       ├── daemon.rs                 # Telemetry poller, RGB frame ticker, game watcher, thermal guard
│       ├── tray.rs                   # Win32 system tray menu + ephemeral WebView destroy/recreate
│       └── autostart.rs              # Windows Task Scheduler elevated logon task helper
├── ui/                               # [Wave 3] ui-worker
│   ├── package.json
│   ├── tsconfig.json
│   ├── vite.config.ts
│   ├── tailwind.config.ts
│   ├── index.html
│   └── src/
│       ├── main.tsx
│       ├── App.tsx                   # App shell, sidebar navigation, status strip, banners
│       ├── types/
│       │   └── ipc.ts                # Exact TS types mirroring gcommand-core serde JSON
│       ├── lib/
│       │   └── bridge.ts             # Tauri invoke/listen + standalone browser Mock fallback
│       ├── components/
│       │   ├── TitleBar.tsx          # Custom dark frameless titlebar (Minimize to Tray, Close)
│       │   ├── ThermalGauge.tsx      # SVG arc gauges (CPU/GPU temp, Fan RPM, sparkline)
│       │   ├── KeyboardVisualizer.tsx# Interactive 4-zone & per-key Dell G-Series RGB preview
│       │   ├── SafetyBanner.tsx      # AWCC conflict alert, Dirty-OC recovery alert, Demo/Vanguard badges
│       │   └── OcConfirmModal.tsx    # 15-second confirm countdown modal for GPU OC changes
│       └── pages/
│           ├── DashboardPage.tsx     # Hero G-Mode & Full-Speed Fan toggles + thermal modes + live gauges
│           ├── LightingPage.tsx      # Zone/per-key color pickers, effects, brightness/speed, presets
│           ├── OverclockPage.tsx     # Safe GPU Core/Mem OC sliders, BIOS OC status, instant Panic Reset
│           ├── ProfilesPage.tsx      # Valorant / CS2 auto-switch game profiles + Power Plan selector
│           └── DiagnosticsPage.tsx   # Hardware capability inspector, 1-click JSON export, settings
└── .github/
    └── workflows/                    # [Wave 3] ci-worker
        ├── ci.yml                    # Linux test/clippy/cross-check + UI check + Windows MSVC build
        └── release.yml               # Tag/manual release: portable .zip + NSIS .exe + SHA256SUMS.txt
```

### Parallel Execution Waves

| Wave | Workers (Run Concurrently) | Exclusive Ownership | Completion Gate |
|---|---|---|---|
| **Wave 0** | `hw-researcher`, `env-architect` | `docs/HARDWARE_SPEC.md`, `docs/ARCHITECTURE.md` | Both spec docs finalized |
| **Wave 1** | `core-worker` | Root `Cargo.toml`, `crates/gcommand-core/` | `cargo test -p gcommand-core` passes |
| **Wave 2** | `wmi-worker`, `rgb-worker`, `oc-worker`, `profiles-worker` | Each owns strictly `crates/gcommand-<name>/` | `cargo test --workspace` + `cargo check --workspace --target x86_64-pc-windows-gnu` pass |
| **Wave 3** | `cli-worker`, `tauri-worker`, `ui-worker`, `ci-worker` | `crates/gcommand-cli/`, `src-tauri/`, `ui/`, `.github/workflows/` + `README.md` + `LICENSE` | All unit tests, `ui` build/tests, Windows cross-check of `src-tauri` pass |
| **Wave 4** | Integrator / Coordinator | Final `Cargo.lock` verification, end-to-end smoke test, GitHub push & CI green verification | `ci.yml` passes on `windows-latest` & downloadable `.exe`/`.zip` verified |

---

## 5. Core Domain Types, Hardware Traits & IPC Contract

All shared types live in `crates/gcommand-core/src/types.rs` with `#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]` and `#[serde(rename_all = "camelCase")]` so Rust and TypeScript (`ui/src/types/ipc.ts`) share a 1:1 JSON schema.

### 5.1 Key Domain Types (`gcommand-core`)

```rust
pub enum ThermalMode {
    Balanced,
    Performance,
    Cool,
    Quiet,
    FullSpeed,
    GMode,
    Manual,
}

pub struct TelemetrySnapshot {
    pub timestamp_ms: u64,
    pub cpu_temp_c: Option<f32>,
    pub gpu_temp_c: Option<f32>,
    pub cpu_fan_rpm: Option<u32>,
    pub gpu_fan_rpm: Option<u32>,
    pub cpu_fan_percent: Option<u8>,
    pub gpu_fan_percent: Option<u8>,
    pub active_mode: ThermalMode,
    pub g_mode_active: bool,
    pub full_speed_active: bool,
    pub gpu_core_clock_mhz: Option<u32>,
    pub gpu_mem_clock_mhz: Option<u32>,
    pub gpu_core_offset_mhz: i32,
    pub gpu_mem_offset_mhz: i32,
    pub active_profile_id: Option<String>,
    pub detected_game: Option<String>,
}

pub struct RgbColor { pub r: u8, pub g: u8, pub b: u8 }

pub enum RgbEffect {
    Off,
    Static { zones: Vec<RgbColor> },            // 1 color (all) or 4 colors (zones 1-4)
    Breathing { color: RgbColor, speed: u8 },   // speed: 1..=10
    Spectrum { speed: u8 },
    Wave { colors: Vec<RgbColor>, speed: u8 },
    TempReactive { low: RgbColor, mid: RgbColor, high: RgbColor },
}

pub struct RgbState {
    pub enabled: bool,
    pub brightness: u8,                         // 0..=100
    pub effect: RgbEffect,
}

pub struct GpuOcTarget {
    pub core_offset_mhz: i32,                   // Clamped to [-300, +200]
    pub mem_offset_mhz: i32,                    // Clamped to [-500, +600]
}

pub enum PowerPlanPreset {
    Balanced,
    HighPerformance,
    UltimatePerformance,
}

pub struct GameProfile {
    pub id: String,
    pub name: String,
    pub executables: Vec<String>,               // e.g. ["VALORANT-Win64-Shipping.exe"]
    pub enabled: bool,
    pub thermal_mode: ThermalMode,
    pub full_speed_fans: bool,
    pub g_mode: bool,
    pub power_plan: PowerPlanPreset,
    pub gpu_oc: GpuOcTarget,
    pub rgb_override: Option<RgbState>,
}

pub struct HardwareCapabilities {
    pub is_mock: bool,
    pub device_model: String,
    pub bios_version: String,
    pub supports_wmi_thermal: bool,
    pub supports_g_mode: bool,
    pub supports_full_speed: bool,
    pub supports_manual_fan_boost: bool,
    pub supports_tcc_offset: bool,
    pub rgb_zone_count: u8,                     // 0 = none, 4 = 4-zone, 100+ = per-key
    pub rgb_protocol_name: String,
    pub gpu_name: Option<String>,
    pub supports_nvapi_oc: bool,
    pub bios_oc_feature_status: BiosOcStatus,   // Enabled | LockedInBios | Unsupported | Unknown
    pub conflicting_awcc_services: Vec<String>,
}
```

### 5.2 Core Hardware Abstraction Traits (`crates/gcommand-core/src/traits.rs`)

```rust
pub trait ThermalController: Send + Sync {
    fn probe_capabilities(&self) -> Result<ThermalCapabilities, GCommandError>;
    fn read_telemetry(&self) -> Result<ThermalTelemetry, GCommandError>;
    fn set_thermal_mode(&self, mode: ThermalMode) -> Result<(), GCommandError>;
    fn set_g_mode(&self, enabled: bool) -> Result<(), GCommandError>;
    fn set_full_speed(&self, enabled: bool) -> Result<(), GCommandError>;
    fn set_fan_boost(&self, fan_index: u8, boost_percent: u8) -> Result<(), GCommandError>;
    fn set_tcc_offset(&self, offset_c: u8) -> Result<(), GCommandError>;
    fn detect_awcc_conflicts(&self) -> Vec<String>;
}

pub trait RgbController: Send + Sync {
    fn probe_device(&self) -> Result<RgbDeviceCapabilities, GCommandError>;
    fn apply_frame(&self, colors: &[RgbColor], brightness: u8) -> Result<(), GCommandError>;
    fn turn_off(&self) -> Result<(), GCommandError>;
}

pub trait GpuOverclockController: Send + Sync {
    fn probe_gpu(&self) -> Result<GpuCapabilities, GCommandError>;
    fn read_gpu_metrics(&self) -> Result<GpuMetrics, GCommandError>;
    fn apply_offsets(&self, target: GpuOcTarget) -> Result<GpuOcTarget, GCommandError>;
    fn reset_to_stock(&self) -> Result<(), GCommandError>;
}

pub trait SystemPowerController: Send + Sync {
    fn get_active_plan(&self) -> Result<PowerPlanPreset, GCommandError>;
    fn set_power_plan(&self, plan: PowerPlanPreset) -> Result<(), GCommandError>;
}
```

### 5.3 Tauri v2 IPC Contract (`src-tauri/src/commands.rs` <-> `ui/src/lib/bridge.ts`)

| Command (`invoke`) | Arguments | Return Type | Purpose |
|---|---|---|---|
| `get_capabilities` | none | `HardwareCapabilities` | Initial hardware probe, AWCC conflict list, Demo Mode status |
| `get_telemetry` | none | `TelemetrySnapshot` | Immediate snapshot on window mount |
| `set_thermal_mode` | `{ mode: ThermalMode }` | `TelemetrySnapshot` | Switch Balanced / Performance / Cool / Quiet / FullSpeed / GMode |
| `toggle_g_mode` | `{ enabled: boolean }` | `TelemetrySnapshot` | Dedicated 1-click G-Mode switch |
| `toggle_full_speed` | `{ enabled: boolean }` | `TelemetrySnapshot` | Dedicated 1-click Full-Speed Fans switch |
| `set_fan_boost` | `{ fanIndex: number, boostPercent: number }` | `()` | Safe upward fan boost override (clamped to OEM safe floor) |
| `get_rgb_state` | none | `RgbState` | Fetch current lighting config |
| `set_rgb_state` | `{ state: RgbState }` | `RgbState` | Apply static/effect lighting immediately & persist |
| `preview_gpu_oc` | `{ target: GpuOcTarget }` | `OcPendingState` | Apply clamped GPU OC & start 15-second confirm watchdog |
| `confirm_gpu_oc` | none | `GpuOcTarget` | Lock in pending GPU OC and cancel auto-revert timer |
| `reset_gpu_oc` | none | `GpuOcTarget` | Instant Panic Reset to `0 / 0` stock clocks |
| `set_power_plan` | `{ plan: PowerPlanPreset }` | `PowerPlanPreset` | Switch Windows Power Plan |
| `list_profiles` | none | `Vec<GameProfile>` | Get built-in (Valorant, CS2, etc.) + custom profiles |
| `upsert_profile` | `{ profile: GameProfile }` | `Vec<GameProfile>` | Create/update game profile |
| `delete_profile` | `{ id: string }` | `Vec<GameProfile>` | Delete custom profile |
| `activate_profile` | `{ id: string }` | `TelemetrySnapshot` | Manually apply profile |
| `get_settings` | none | `AppSettings` | Autostart, destroy-webview-on-tray, thermal guard thresholds |
| `update_settings` | `{ settings: AppSettings }` | `AppSettings` | Save settings & update Task Scheduler autostart if changed |
| `export_diagnostics` | none | `DiagnosticsReport` | Generate sanitized WMI/HID/NVAPI/AWCC JSON report + save file |

**Push Events (`listen`)**:
- `telemetry://update` (`TelemetrySnapshot`) — emitted at `1 Hz` while WebView is open.
- `profile://switched` (`{ profileId: string, triggerProcess: Option<String> }`) — emitted on Valorant/CS2 launch or exit.
- `safety://alert` (`{ kind: "DirtyShutdownReset" | "ThermalThrottleGuard" | "OcRevertedTimeout" | "AwccConflict", message: string }`) — surfaced immediately in `SafetyBanner`.

---

## 6. Module Deep-Dives

### 6.1 `gcommand-wmi` — Dell AWCC ACPI-WMI Thermal & Fan Engine
- Implements all verified `root\WMI` / `AWCCWmiMethodFunction` commands documented in `docs/HARDWARE_SPEC.md`.
- **Safe Initialization**: Probes `AWCCWmiMethodFunction` existence first, enumerates supported thermal modes and fan sensor IDs dynamically rather than hardcoding a single model's fan count.
- **AWCC Conflict Detector (`awcc_detect.rs`)**: Queries Windows Service Control Manager (read-only) for `AWCCService`, `DellTechHub`, `AlienwareClientManagement`, and `SupportAssistAgent`. Never terminates services without explicit user consent.
- **Unit Testing on Linux**: Uses a recorded `MockWmiTransport` to validate every `arg2` command word, byte mask, temperature/RPM response decoding, and EC write-cooldown rate limiter.

### 6.2 `gcommand-rgb` — AlienFX & Darfon USB HID Lighting Engine
- Supports AlienFX USB HID protocols (v4–v8, VID `0x187c` and Dell G-Series Darfon VID `0x0d62` / other verified VIDs/PIDs from `docs/HARDWARE_SPEC.md`).
- **Strict Device Filtering**: Opens HID paths **only** when `(VID, PID, UsagePage)` all match the verified device registry — preventing accidental writes to non-RGB mice, headsets, or standard keyboard input interfaces.
- **Frame Deduplication & Power Efficiency**: Computes RGB frames in pure Rust (`effects.rs`), caches the last sent zone colors, and skips USB HID transfers when nothing changed. Automatically pauses animation when Windows locks or enters sleep.

### 6.3 `gcommand-oc` — Vanguard-Safe Overclock & Performance Engine
- **NVIDIA GPU OC (`nvapi_ffi.rs` / `nvapi.rs`)**:
  - Dynamically loads `nvapi64.dll` via `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)`.
  - Uses signed NVIDIA driver P-States 2.0 / clock offset APIs (exact interface IDs from `docs/HARDWARE_SPEC.md`).
  - Hard-clamped in `gcommand-core/src/safety.rs`: Core `[-300, +200] MHz`, Memory `[-500, +600] MHz`.
  - Records stock baseline on init, writes dirty-shutdown lockfile before applying non-zero offsets, and exposes a zero-latency `reset_to_stock()` panic method.
- **BIOS Overclocking Feature & TCC / G-Mode (`bios_oc.rs`)**:
  - Reads BIOS OC / TCC availability via WMI (`docs/HARDWARE_SPEC.md`) without attempting unsafe MSR/ring-0 writes.
  - When BIOS `Overclocking Feature` is locked (`LockedInBios`), renders clear step-by-step Dell F2 BIOS unlock instructions rather than failing silently.
- **Windows Power Plan (`power_plan.rs`)**:
  - Uses native `PowrProf.dll` (`PowerSetActiveScheme` / `PowerGetActiveScheme`) to toggle Balanced, High Performance, and Ultimate Performance (duplicating the hidden Ultimate Performance GUID if absent).

### 6.4 `gcommand-profiles` — Game Watcher & Auto-Profile Orchestrator
- Ships with curated, ready-to-use presets:
  - **Valorant Competitive** (`VALORANT-Win64-Shipping.exe`): Performance/G-Mode, High-Speed cooling, Ultimate Performance power plan, subtle red/cyan RGB optional, optional user-opted GPU OC.
  - **CS2 Competitive** (`cs2.exe`): Performance/G-Mode, High-Speed cooling, Ultimate Performance power plan.
  - **Balanced Daily** (default fallback when game exits).
  - **Quiet / Battery**: Quiet thermal mode, Balanced power plan, dimmed/off RGB, `0 / 0` GPU OC.
  - **Max Cooling**: Full-Speed Fans + G-Mode.
- **Debounce & Clean Revert**: Requires 2 consecutive sightings (4s) before switching to a game profile, and 3 consecutive misses (6s) after exit before restoring the prior non-game profile — preventing thrashing during game launcher handoffs (e.g., Riot Client -> `VALORANT-Win64-Shipping.exe`).

### 6.5 `gcommand-cli` — Headless CLI & Diagnostics Exporter
- Ships alongside `g-command.exe` in the portable zip.
- Supports scripting/hotkeys (`g-command-cli mode g-mode`, `g-command-cli fan full-speed on`, `g-command-cli rgb static #00e5ff`, `g-command-cli oc reset`).
- **`g-command-cli diag --out g-command-diagnostics.json`**: Captures motherboard/BIOS version, raw `AWCCWmiMethodFunction` capability probe results, matching USB HID descriptors (VID, PID, UsagePage, Usage, Feature/Output report byte lengths), NVIDIA GPU model & NVAPI status, and AWCC service states — **automatically stripping Windows usernames, hostnames, and Dell Service Tags/serial numbers** so users can safely share reports on GitHub Issues.

### 6.6 GitHub Actions CI/CD (`.github/workflows/`)
- **`ci.yml`** (runs on every push & PR):
  1. `linux-verify` (`ubuntu-latest`): `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, Vanguard static safety check (fails if forbidden driver/API symbols appear), `ui` `npm ci && npm run typecheck && npm run test && npm run build`.
  2. `windows-build` (`windows-latest`): Native MSVC `cargo test --workspace`, `cargo build --release -p gcommand-cli`, Tauri v2 release build (`g-command.exe`), packages `G-Command-dev-win64-portable.zip` and uploads as workflow artifact.
- **`release.yml`** (runs on `v*.*.*` tags or `workflow_dispatch`):
  1. Builds `g-command.exe`, NSIS installer `G-Command-v<ver>-win64-setup.exe`, and `g-command-cli.exe` on `windows-latest`.
  2. Bundles `G-Command-v<ver>-win64-portable.zip` (`g-command.exe`, `g-command-cli.exe`, `README.md`, `LICENSE`).
  3. Generates `SHA256SUMS.txt` for all release files.
  4. Publishes GitHub Release via `softprops/action-gh-release` with changelog notes and direct download links.

---

## 7. Risk & Safety Checklist (Mandatory Verification Gates)

Every PR / release MUST satisfy all items below:

- [ ] **100% Riot Vanguard & VAC Anti-Cheat Safe**:
  - Zero kernel drivers (NO `WinRing0.sys`, `InpOutx64.sys`, `RwDrv.sys`, or any BYOVD/MSR/raw-EC driver).
  - Zero `OpenProcess`, `ReadProcessMemory`, `WriteProcessMemory`, DLL injection, or overlay hooking into game processes (`CreateToolhelp32Snapshot` read-only enumeration only).
  - Only signed OS inbox interfaces (`root\WMI`, `hid.dll`, `PowrProf.dll`) and signed NVIDIA WHQL `nvapi64.dll`.
  - Enforced automatically by a static grep gate in `.github/workflows/ci.yml`.
- [ ] **Safe GPU Overclocking & Crash Recovery**:
  - Hard-coded bounds in `gcommand-core/src/safety.rs`: Core `[-300, +200] MHz`, Memory `[-500, +600] MHz`; no voltage overvolting.
  - 15-second "Keep Changes?" confirmation timer with automatic stock revert if unconfirmed.
  - Multi-layer auto-revert to `0 / 0`: clean app exit, tray Quit, Rust `Drop`/panic hook, Windows shutdown/sleep handler (`WM_QUERYENDSESSION` / `PBT_APMSUSPEND`).
  - Dirty-shutdown lockfile (`%LOCALAPPDATA%\G-Command\oc_active.lock`): on startup after a crash/BSOD, skips auto-applying OC, resets GPU to stock, and alerts the user.
- [ ] **Thermal & Embedded Controller Protection**:
  - Never allow `0%` fan speed / fan-off overrides; hardware EC thermal curves remain active.
  - Serialize all WMI calls on the dedicated MTA COM thread with >= 250 ms write cooldown.
  - Thermal Emergency Guard: if GPU >= 87 °C or CPU >= 98 °C sustained for 10s while OC is active, engage Full-Speed Fans and revert GPU OC to stock.
- [ ] **UAC Admin Elevation & Privilege Hygiene**:
  - Embed `app.manifest` with `requireAdministrator` so `AWCCWmiMethodFunction` writes succeed reliably.
  - Load `nvapi64.dll` exclusively with `LOAD_LIBRARY_SEARCH_SYSTEM32` (prevents DLL hijacking as Administrator).
  - Use dedicated WebView2 data directory (`%LOCALAPPDATA%\G-Command\WebView2`).
  - Implement autostart via Windows Task Scheduler (`HighestAvailable` logon task), NOT `HKCU\...\Run` (which Windows silently skips for elevated binaries).
  - Enforce single-instance mutex (`Global\GCommandSingleInstanceMutex`).
- [ ] **AWCC Service Conflict Detection**:
  - Probe `AWCCService` / `DellTechHub` read-only at startup and display a clear actionable banner if active.
  - Never kill, disable, or uninstall Dell services without explicit user action and confirmation.
- [ ] **USB HID Device Safety**:
  - Require exact match on verified `(VID, PID, UsagePage)` before opening/writing any HID report.
  - Pause RGB animation ticks during screen lock / sleep.
- [ ] **Zero Gaming Overhead Verified**:
  - Destroying the WebView2 window on close-to-tray leaves `0` `msedgewebview2.exe` processes and `< 15 MB` RAM / `< 0.1%` CPU during Valorant/CS2 gameplay.
- [ ] **Release Transparency**:
  - Publish `SHA256SUMS.txt` alongside portable `.zip` and NSIS `.exe`, and document Windows SmartScreen instructions clearly in `README.md`.
