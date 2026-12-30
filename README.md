# G-Command

**A lightweight, zero-bloat, Riot Vanguard & VAC–safe Alienware Command Center (AWCC) alternative for Dell G-Series gaming laptops.**

Built in Rust + Tauri v2 for Windows 10 (21H2+) and Windows 11 (x64), **G-Command** gives you direct hardware control over keyboard RGB lighting, G-Mode & Full-Speed fans, CPU TCC temperature caps, safe NVIDIA GPU overclocking, and automatic Valorant/CS2 game profiles — under a **strict <= 385 MB total RAM budget** (`~10–15 MB` in Gaming Tray Mode, `<150 MB` with the UI open, compared to Dell AWCC's `800 MB–1.5 GB`).

> **Supported Dell G-Series Models:** Dell G3 (`3590`, `3500`), G5 (`5590`, `5500`, `5505 SE`), G7 (`7590`, `7790`, `7500`, `7700`), G15 (`5510`, `5511`, `5515`, `5520`, `5525`, `5530`, `5535`), and G16 (`7620`, `7630`).

---

## Download

Grab the latest prebuilt Windows x64 binaries from **[GitHub Releases](https://github.com/dioxide-bot/g-command/releases)**:

| Package | Description |
|---|---|
| **Windows Installer (`*-setup.exe`)** | Standard NSIS setup wizard with Start Menu shortcut and clean uninstaller. |
| **Portable Zip (`G-Command-windows-x64-portable.zip`)** | No installation required — extract anywhere. Contains `g-command.exe`, `gcommand-cli.exe`, `README.md`, and `LICENSE`. |
| **CLI (`gcommand-cli.exe`)** | Standalone command-line controller and sanitized diagnostics exporter. |
| **Checksums (`SHA256SUMS.txt`)** | SHA-256 digests for verifying every download. |

### First Launch Notes (SmartScreen & UAC)
- **Windows SmartScreen:** Because G-Command is an independent open-source release without a paid EV code-signing certificate, Windows SmartScreen may display *"Windows protected your PC"* on first run. Click **More info → Run anyway** (you can verify the file hash against `SHA256SUMS.txt` with `certutil -hashfile <file> SHA256`).
- **Administrator Elevation (UAC):** Windows requires Administrator privileges to invoke thermal and fan methods in `root\WMI` (`AWCCWmiMethodFunction`). G-Command requests UAC elevation via its embedded manifest.
- **No Dell Hardware? Demo Mode:** Launch with `g-command.exe --mock` (or toggle Demo Mode on a non-Dell PC) to explore the full UI safely using a simulated Dell G15 hardware suite.

---

## Features

### 1. 4-Zone & Per-Key Keyboard RGB (AlienFX V4 + Darfon V5)
- **AlienFX API V4 (`VID 0x187C`, `PID 0x0550` / `0x0551`):** Native 34-byte USB HID control for 4-zone Dell G3 / G5 / G7 / G15 (`5510–5535`) keyboards, with automatic DMI model zone mapping (`[8, 9, 10, 11]` on G15 vs. `[0, 1, 2, 3]` on G5/G7) plus a zone probe/remap tool.
- **Darfon Per-Key API V5 (`VID 0x0D62`, `PID 0xCCBC`):** Native 64-byte HID Feature Report control for Dell G16 (`7620`/`7630`) per-key keyboards, with both per-key and virtualized 4-zone modes.
- **Effects & Efficiency:** Static, Breathing, Spectrum, Wave, and CPU/GPU Temperature-Reactive effects, with frame deduplication (`0%` CPU on static/off) and automatic pause on screen lock or sleep.
- **Single-Color Keyboards:** Gracefully detected as EC-controlled (`Fn+F5`) without errors.

### 2. One-Click G-Mode & Full-Speed Fans
- Direct ACPI-WMI control via `root\WMI` (`AWCCWmiMethodFunction`) on a dedicated, rate-limited COM MTA thread (`>= 250 ms` EC write cooldown).
- **Anti-Stuck G-Mode Exit Fix:** Leaving G-Mode on Dell G15/G16 BIOSes can trap fans at 100% if only one WMI method is called. G-Command cleanly resets **both** `GameShiftStatus` and `Thermal_Control` back to Balanced (`0xA0` USTT / `0x97` Legacy) before applying your next mode.
- Supports Balanced, Performance, Cool, Quiet, Full-Speed Fans (`0xA4`/`0x99` or Custom fan-boost fallback), G-Mode (`0xAB`), safe manual fan boost (hardware EC curves remain active; `0%` fan-off is never permitted), and physical `G` key (`Fn+F9` / `VK_F17`) sync.

### 3. BIOS Overclocking, TCC Offset & Safe NVIDIA GPU Overclocking
- **Live CPU TCC Activation Offset (`TccControl`):** Cap CPU max temperature (`0–15 °C` offset, e.g. `85–100 °C` on a `100 °C` TjMax chip) without rebooting or loading any MSR kernel driver.
- **BIOS Overclocking Feature Status & Advisor:** Detects BIOS OC / TCC / XMP capability and provides built-in `F2` BIOS unlock guidance on supported Dell G15/G16 HX SKUs.
- **Vanguard-Safe NVIDIA NVAPI GPU Overclocking (`nvapi64.dll`):**
  - Strictly clamped to laptop-safe bounds: **Core `[-300, +200] MHz`**, **Memory `[-500, +600] MHz`** (intersected with driver-reported limits). GPU voltage is **never** modified.
  - **15-Second "Keep Changes?" Rollback:** Unconfirmed clock changes automatically revert to your last confirmed baseline after 15 seconds.
  - **Dirty-Shutdown Crash Recovery:** Writes `%LOCALAPPDATA%\G-Command\oc_active.lock` before applying non-zero offsets. If a driver TDR, BSOD, or power loss occurs, G-Command skips startup OC on next boot, resets clocks to `0 / 0`, and alerts you.
  - **Thermal Emergency Guard:** If GPU `>= 87 °C` or CPU `>= 98 °C` is sustained for 10 seconds while OC is active, G-Command engages Full-Speed Fans and resets GPU clocks to stock.
  - **Optimus Battery Guard:** Pauses NVAPI polling on DC battery when no 3D game is running so your NVIDIA dGPU stays asleep in `D3cold` (`0 W`).
  - **One-Click Panic Reset:** Instantly restores `0 / 0` stock clocks; also auto-reverts on app exit, AC unplug, sleep, or shutdown.

### 4. Automatic Valorant & CS2 Profiles
- Built-in presets for **Valorant Competitive** (`VALORANT-Win64-Shipping.exe`), **CS2 Max FPS** (`cs2.exe`), **Balanced Daily**, **Quiet / Battery**, and **Max Cooling**, plus custom user profiles.
- **Launch & Exit Debounce:** 3-second launch debounce and 5-second exit debounce prevent fan/OC flapping during launcher handoffs or map reloads.
- **Clean Baseline Restore:** Automatically captures your pre-game thermal mode, G-Mode, TCC offset, power plan / CPU boost mode, RGB, and GPU OC, and restores everything cleanly when you close the game.

### 5. Strict Low-RAM Gaming Footprint (`<= 385 MB` Max Guarantee)
- **Gaming Tray Mode (`~10–15 MB` RAM, `<0.1%` CPU):** Closing or minimizing G-Command to the system tray **destroys the WebView2 window completely**. While playing Valorant or CS2, **zero `msedgewebview2.exe` processes run** — only the native Rust background daemon and tray icon stay resident.
- **UI Open (`<150 MB` typical, `<= 385 MB` hard budget):** Capped Chromium JS heap (`--max-old-space-size=96`), bounded telemetry buffers (`<= 60` points), and Win32 working-set trimming keep total memory well under `385 MB` — a fraction of Dell AWCC's typical **`800 MB–1.5 GB`** footprint.

---

## Riot Vanguard & Valve VAC Safety

G-Command is engineered from the ground up to be **100% compatible with Riot Vanguard (`vgk.sys` / Valorant) and Valve Anti-Cheat (VAC / CS2)**:

| Mechanism | Used by G-Command? | Why It Matters |
|---|---|---|
| `WinRing0.sys` / `InpOutx64.sys` / `RTCore64.sys` / `RwDrv.sys` / custom kernel drivers | **NEVER** | Vulnerable BYOVD ring-0 drivers are actively blocked or flagged by Riot Vanguard. G-Command ships **zero kernel drivers**. |
| `OpenProcess` / `ReadProcessMemory` / `WriteProcessMemory` | **NEVER** | G-Command never opens handles to or inspects game processes. |
| DLL injection, `SetWindowsHookEx`, or DXGI/Vulkan overlays | **NEVER** | Zero in-game hooks, overlays, or input interception. |
| `root\WMI` (`AWCCWmiMethodFunction`) | **Yes** (Microsoft inbox `wmiacpi.sys`) | Standard signed Windows ACPI-WMI interface. |
| `hid.dll` / `setupapi.dll` | **Yes** (Microsoft inbox `hidclass.sys`) | Standard signed Windows USB HID interface for keyboard RGB. |
| `nvapi64.dll` (loaded strictly via `LOAD_LIBRARY_SEARCH_SYSTEM32`) | **Yes** (Signed NVIDIA WHQL driver) | Official NVIDIA driver interface for GPU telemetry & P-States 2.0 clock offsets. |
| `PowrProf.dll` & `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)` | **Yes** (Standard Win32 OS APIs) | Read-only process basename list for game profile detection & Windows Power Plan switching. |

Every pull request and commit is checked by an automated **Riot Vanguard & Valve VAC Static Safety Gate** in [`.github/workflows/ci.yml`](.github/workflows/ci.yml) that fails CI if any forbidden driver or process-hooking API appears in production Rust code.

---

## Enabling BIOS Overclocking on Dell G-Series (`F2`)

Most Dell G-Series laptops with Intel H-series or AMD Ryzen H/HS CPUs have CPU multiplier overclocking locked in silicon/firmware, while select **Intel 13th/14th Gen HX models** (such as **Dell G15 5530** and **Dell G16 7630** on **BIOS v1.2.1+**) expose the official BIOS **Overclocking Feature** alongside **TCC Activation Offset**:

1. Restart your Dell laptop and repeatedly press **`F2`** at the Dell logo to enter **BIOS Setup**.
2. Open **`Performance`** (or **`Advanced` → `Performance Options`** on older G5/G15 BIOSes):
   - Set **`Overclocking Feature`** to **Enabled** *(available on supported HX SKUs / BIOS 1.2.1+)*.
   - Optionally configure **`TCC Activation Offset`** (`0–15 °C`: `0` = `100 °C` max performance, `10` = `90 °C` cooler gaming, `15` = `85 °C` quietest). Note: G-Command can also adjust TCC offset live in Windows on BIOSes that expose `TccControl`.
   - Keep **`Intel SpeedStep`** and **`Intel Speed Shift Technology`** **Enabled** for fast P-state ramp-up in Valorant and CS2.
3. Press **`F10`** to **Save & Exit**.

---

## Avoiding Conflicts with Dell AWCC

Running Dell's **Alienware Command Center (AWCC)** at the same time as G-Command causes both apps to fight over ACPI-WMI thermal profiles, fan boosts, and USB HID keyboard colors.

G-Command performs a **read-only** check on startup for active Dell AWCC services and alerts you if any are running — it **never** uninstalls or disables Dell services without your explicit action:

- **AWCC 5.x:** `AWCCService`
- **AWCC 6.x:** `DellTechHub`, `DellClientManagementService` (and background agents `AWCC.Background.Server.exe`, `AlienFXSubAgent.exe`)

### Recommended Setup
- **Option A (Temporary / Reversible):** Stop the AWCC services in an elevated PowerShell before gaming, or use Services (`services.msc`) to set their Startup Type to **Manual**:
  ```powershell
  # AWCC 5.x
  Stop-Service -Name "AWCCService" -ErrorAction SilentlyContinue

  # AWCC 6.x
  Stop-Service -Name "DellClientManagementService", "DellTechHub" -ErrorAction SilentlyContinue
  ```
- **Option B (Clean Removal):** Uninstall *Alienware Command Center* and *Alienware OC Controls* from Windows **Settings → Apps → Installed apps** if you want G-Command as your sole controller.

---

## CLI & Diagnostics (`gcommand-cli`)

`gcommand-cli.exe` ships inside the portable zip and as a standalone release binary for scripting, hotkeys, and troubleshooting:

```powershell
# Inspect hardware capabilities & live telemetry
gcommand-cli status

# Switch thermal modes & fans
gcommand-cli mode g-mode
gcommand-cli mode balanced
gcommand-cli fan full-speed on
gcommand-cli fan full-speed off

# Keyboard RGB control
gcommand-cli rgb static #00e5ff
gcommand-cli rgb off

# GPU overclocking & instant stock reset
gcommand-cli oc reset

# Export a sanitized diagnostics JSON report for GitHub Issues
# (Automatically strips Windows usernames, hostnames, and Dell Service Tags)
gcommand-cli diag --out g-command-diagnostics.json
```

Add `--mock` to any command to run against the simulated hardware backend on non-Dell machines.

---

## Building from Source

### Prerequisites
- **Rust** (stable toolchain, 2021 edition)
- **Node.js 22+** and `npm`
- **Windows 10/11 x64** with MSVC Build Tools (for native desktop builds) or **Linux** with `mingw-w64` (for tests and Windows cross-checking)

### Build on Windows (MSVC)
```powershell
# 1. Build the React + TypeScript + Tailwind UI
cd ui
npm ci
npm run typecheck
npm run build
cd ..

# 2. Run all Rust unit & integration tests
cargo test --workspace

# 3. Build the CLI
cargo build --release -p gcommand-cli

# 4. Build the Tauri v2 desktop app & NSIS installer
npx @tauri-apps/cli@2 build --bundles nsis
```

### Verify & Cross-Check on Linux
```bash
# One-time Windows cross-check toolchain setup
rustup target add x86_64-pc-windows-gnu
sudo apt-get update && sudo apt-get install -y mingw-w64

# Rust formatting, lints, tests, and Windows FFI cross-check
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check --workspace --target x86_64-pc-windows-gnu

# Frontend typecheck & build
cd ui && npm ci && npm run typecheck && npm run build
```

---

## License

Released under the [MIT License](LICENSE).
