# Dell G-Series Hardware Protocol Specification (`G-Command`)

> **Status:** Verified against authoritative open-source implementations and Linux kernel documentation.  
> **Scope:** Dell G-Series laptops (`G3 3590/3500`, `G5 5590/5500/5505 SE`, `G7 7590/7790/7500/7700`, `G15 5510/5511/5515/5520/5525/5530/5535`, `G16 7620/7630`) running Windows 10/11 x64.  
> **Anti-Cheat Guarantee:** 100% ring-3 user-mode using Microsoft-signed inbox drivers (`wmiacpi.sys`, `hidclass.sys`) and NVIDIA-signed `nvapi64.dll`. **Zero custom or vulnerable kernel drivers (`WinRing0.sys`, `InpOutx64.sys`, `RTCore64.sys`, `alienfan-low.sys`)** — fully compatible with **Riot Vanguard (`vgk.sys`, Valorant)** and **VAC (`cs2.exe`)**.

---

## Primary Verified References

| Source | Repository / Document | Verified Components |
|---|---|---|
| Linux Kernel WMAX Driver | [`torvalds/linux` — `drivers/platform/x86/dell/alienware-wmi-wmax.c`](https://github.com/torvalds/linux/blob/master/drivers/platform/x86/dell/alienware-wmi-wmax.c) & [`Documentation/wmi/devices/alienware-wmi.rst`](https://github.com/torvalds/linux/blob/master/Documentation/wmi/devices/alienware-wmi.rst) | AWCC WMI method IDs, `arg2` byte layout, thermal profile codes, sensor/fan enumeration, G-Mode quirks |
| AlienFX Tools (WMI v2 & HID) | [`T-Troll/alienfx-tools`](https://github.com/T-Troll/alienfx-tools) (`alienfan-SDK_v2/`, `AlienRGB-SDK/`, `alienrgb-gui/Mappings/devices.csv`, `Common/Common.cpp`) | Windows COM WMI execution, `TccControl`, `MemoryOCControl`, AlienFX HID V2–V8 byte protocols, Darfon V5 protocol, USB VID/PID tables, AWCC service names |
| TCC-G15 & Modern Rewrite | [`AlexIII/tcc-g15`](https://github.com/AlexIII/tcc-g15) (`WMI-AWCC-doc.md`, `AWCCWmiWrapper.py`) & [`taike-ark/tcc-g15-modern`](https://github.com/taike-ark/tcc-g15-modern) | Dell G15 MOF schema, USTT Balanced (`0xA0`) fallback, real-hardware G15 sensor/fan quirks, `VK_F17` G-Key |
| NVIDIA NVAPI Overclocking | [`Demion/nvapioc`](https://github.com/Demion/nvapioc/blob/master/Source/main.cpp), [`LibreHardwareMonitor`](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/blob/master/LibreHardwareMonitorLib/Interop/NvApi.cs), [`falahati/NvAPIWrapper`](https://github.com/falahati/NvAPIWrapper/blob/master/NvAPIWrapper/Native/Helpers/FunctionId.cs) | `nvapi64.dll` dynamic `nvapi_QueryInterface` hex IDs, `NV_GPU_PERF_PSTATES20_INFO` v2 struct layout, telemetry structs |

---

## 1. Dell AWCC ACPI-WMI Protocol (`root\WMI`)

### 1.1 WMI Connection, Class & Method Invocation

- **Namespace:** `root\WMI`
- **Class:** `AWCCWmiMethodFunction` (exposed by ACPI device `WMAX`, GUID `A70591CE-A997-11DA-B012-B622A1EF5492`, via Microsoft's built-in `wmiacpi.sys` driver).
- **Instance Path:** Enumerate instances of `AWCCWmiMethodFunction` (there is typically 1 instance, e.g., `ACPI\PNP0C14\..._0`) and retrieve its `__Path` property. **Important:** Methods MUST be invoked on the instance path via `IWbemServices::ExecMethod(instancePath, methodName, 0, NULL, inParams, &outParams, NULL)` — NOT as static class calls.
- **Privilege Requirement:** Administrator elevation (`requireAdministrator` / UAC) is required by Windows to invoke write/read methods in `root\WMI`.
- **COM Initialization:** `CoInitializeEx(nullptr, COINIT_MULTITHREADED)` + `CoInitializeSecurity(..., RPC_C_AUTHN_LEVEL_NONE, RPC_C_IMP_LEVEL_IMPERSONATE, ...)`.
- **Unified Method Signature:**
  ```cpp
  void <MethodName>([in] uint32 arg2, [out] uint32 argr);
  ```
  *(Input parameter name is literally `arg2` (`VT_I4` / `uint32`); return value is in output parameter `argr` (`uint32`), NOT the COM HRESULT.)*

#### 32-bit `arg2` Little-Endian Packing

All standard AWCC methods pack up to 4 bytes into the `uint32 arg2` argument:

```text
Bit:    31       24 23       16 15        8 7         0
       +-----------+-----------+-----------+-----------+
arg2:  |  Byte 3   |  Byte 2   |  Byte 1   |  Byte 0   |
       | (arg3/0)  |  (arg2)   |  (arg1)   | (op code) |
       +-----------+-----------+-----------+-----------+
```

```c
uint32_t pack_arg2(uint8_t op, uint8_t arg1, uint8_t arg2, uint8_t arg3) {
    return ((uint32_t)arg3 << 24)
         | ((uint32_t)arg2 << 16)
         | ((uint32_t)arg1 << 8)
         |  (uint32_t)op;
}
```
*Example:* Activating USTT Balanced (`0xA0`) with operation `0x01` passes `arg2 = (0xA0 << 8) | 0x01 = 0x0000A001`.

#### Standard Return Values (`argr`)

| `argr` Value | Meaning |
|---|---|
| `0x00000000` | Success (for `Thermal_Control` write operations and `SetXMP`) |
| `0xFFFFFFFF` (`-1` signed) | Failure / unsupported operation / invalid ID / end of enumeration |
| `0xFFFFFFFE` (`-2` signed) | Alternate firmware failure code (verified in Linux `alienware-wmi-wmax.c`) |
| Positive `uint32` | Requested sensor/fan/profile/status data |

---

### 1.2 Complete Verified WMI Method Table (`AWCCWmiMethodFunction`)

| Method Name | `WmiMethodId` (Dec / Hex) | Status | Description |
|---|---|---|---|
| `GetThermalInfo2` | `16` / `0x10` | Verified (Desktop fallback) | Legacy desktop thermal info (Aurora R6/R7, A51 R2); not primary on G-Series laptops |
| `SetThermalControl2` | `17` / `0x11` | Verified (Desktop fallback) | Legacy desktop thermal control |
| `GetFanSensors` | `19` / `0x13` | **Verified (Primary)** | Maps fan IDs to associated temperature sensor IDs |
| `Thermal_Information` | `20` / `0x14` | **Verified (Primary)** | System description, resource enumeration, temps, fan RPMs, boost, active profile |
| `Thermal_Control` | `21` / `0x15` | **Verified (Primary)** | Activate thermal profile (`0x01`), set manual fan boost (`0x02`) |
| `MemoryOCControl` | `23` / `0x17` | **Verified (Partial)** | XMP profile read (`0x02`) / set (`0x03`) on BIOSes supporting XMP |
| `TccControl` | `30` / `0x1E` | **Verified (Optional)** | CPU TCC Activation Offset (`maxTCC`, `maxOffset`, get/set offset) — check method presence first! |
| `GameShiftStatus` | `37` / `0x25` | **Verified (G-Series)** | G-Mode / Game Shift toggle (`0x01`) and status read (`0x02`) |
| `Return_OverclockingReport` | `13` / `0x0D` | Undocumented (OEM) | BIOS OC status report — **do not assume fixed payload; probe read-only or avoid** |
| `Set_OCUIBIOSControl` | `14` / `0x0E` | Undocumented (OEM) | BIOS OC UI control — **do not call** |
| `Clear_OCFailSafeFlag` | `15` / `0x0F` | Undocumented (OEM) | Clears BIOS OC watchdog failure flag — **do not call** |
| `BIOSOCControl` | `22` / `0x16` | Undocumented (OEM) | Proprietary BIOS OC parameters — **do not call blindly** |
| `SetSWOCStatus` | `24` / `0x18` | Undocumented (OEM) | Software OC status flag — **do not call blindly** |
| `OCDefaultValue` | `25` / `0x19` | Undocumented (OEM) | Factory OC defaults — **do not call blindly** |
| `SystemInformation` | `26` / `0x1A` | Undocumented (OEM) | Hardware/system metadata |
| `PowerInformation` | `28` / `0x1C` | Undocumented (OEM) | Power adapter / rail metadata |
| `FWUpdateGPIOtoggle` | `32` / `0x20` | Verified (**Dangerous**) | Controls STM32 RGB MCU DFU (pin 0) & NRST (pin 1) GPIO — **NEVER call in normal operation** |
| `ReadTotalofGPIOs` | `33` / `0x21` | Verified | Returns MCU GPIO count (requires dummy `uint32` arg) |
| `ReadGPIOpPinStatus` | `34` / `0x22` | Verified (**Firmware Bug**) | Reading pin status flips the pin on some BIOSes — **NEVER call** |
| `ReadChassisColor` | `35` / `0x23` | Verified | Returns internal chassis color ID |

---

### 1.3 Detailed Operation Reference

#### A. `Thermal_Information` (`WmiMethodId = 0x14`)

| Op (`Byte 0`) | `Byte 1` | `Byte 2` | `arg2` Formula | Return (`argr`) Parsing |
|---|---|---|---|---|
| `0x02` | `0` | `0` | `0x00000002` | **System Description bitfield:**<br>- `Byte 0` (`argr & 0xFF`): `fan_count`<br>- `Byte 1` (`(argr >> 8) & 0xFF`): `temp_sensor_count`<br>- `Byte 2` (`(argr >> 16) & 0xFF`): `unknown_res_count`<br>- `Byte 3` (`(argr >> 24) & 0xFF`): `thermal_profile_count` |
| `0x03` | `index` | `0` | `(index << 8) \| 0x03` | **Resource ID at `index`:** Resources are ordered `[Fans ...][Sensors ...][Unknown ...][Profiles ...]`. Lower byte (`argr & 0xFF`) is the ID; sensor IDs also set bit 8 (`0x100`, e.g., `0x101` -> sensor `0x01`, `0x106` -> sensor `0x06`). Returns `0xFFFFFFFF` past end. |
| `0x04` | `sensorId` | `0` | `(sensorId << 8) \| 0x04` | **Temperature in °C** (`uint32`). **CRITICAL QUIRK:** Reject values `== 0` or `> 150` as invalid/unavailable! Some G15 BIOSes return `0` for GPU sensor `0x06` (Optimus D3cold or unexposed) or bogus values up to `5000°C`. |
| `0x05` | `fanId` | `0` | `(fanId << 8) \| 0x05` | **Current Fan Speed in RPM** (`uint32`). |
| `0x06` | `fanId` | `0` | `(fanId << 8) \| 0x06` | **Fan Speed Percentage** (`0–100`). *Not implemented on all models* (returns `0xFFFFFFFF`); fallback to `(currentRPM * 100) / maxRPM`. |
| `0x08` | `fanId` | `0` | `(fanId << 8) \| 0x08` | **Fan Minimum RPM** (`uint32`). |
| `0x09` | `fanId` | `0` | `(fanId << 8) \| 0x09` | **Fan Maximum RPM** (`uint32`). (Note: during G-Mode/overboost, actual RPM may slightly exceed reported `maxRPM` — dynamically track observed peak.) |
| `0x0A` | `0` | `0` | `0x0000000A` | **Default Balanced Thermal Profile ID** (e.g., `0xA0` on USTT, `0x97` on Legacy). |
| `0x0B` | `0` | `0` | `0x0000000B` | **Current Active Thermal Profile ID** (`0x00`, `0x96–0x99`, `0xA0–0xA5`, or `0xAB`). |
| `0x0C` | `fanId` | `0` | `(fanId << 8) \| 0x0C` | **Current Fan Boost Value** (`0–100` normal scale, up to `255` raw overboost). |

#### B. `GetFanSensors` (`WmiMethodId = 0x13`)

| Op (`Byte 0`) | `Byte 1` | `Byte 2` | `arg2` Formula | Return (`argr`) Parsing |
|---|---|---|---|---|
| `0x01` | `fanId` | `0` | `(fanId << 8) \| 0x01` | Number of temperature sensors associated with `fanId`. |
| `0x02` | `fanId` | `sensorIdx` | `(sensorIdx << 16) \| (fanId << 8) \| 0x02` | Associated temperature sensor ID (`argr & 0xFF`). Index `0..count-1`. Used to identify whether a fan cools CPU (`0x01`) or GPU (`0x06`). |

#### C. `Thermal_Control` (`WmiMethodId = 0x15`)

| Op (`Byte 0`) | `Byte 1` | `Byte 2` | `arg2` Formula | Return (`argr`) |
|---|---|---|---|---|
| `0x01` | `profileId` | `0` | `(profileId << 8) \| 0x01` | `0` on success. Activates the specified thermal profile (`0x00`, `0x96–0x99`, `0xA0–0xA5`, `0xAB`). |
| `0x02` | `fanId` | `boost` | `(boost << 16) \| (fanId << 8) \| 0x02` | `0` on success. Sets fan speed boost/offset (`0–100` standard; up to `0xFF` / `255` raw overboost on some G15 BIOSes where `120 ≈ 1300 RPM` and `255 ≈ 4900 RPM`). **Requires `Custom` profile (`0x00`) to prevent BIOS from immediately overwriting the value.** |

#### D. `GameShiftStatus` (`WmiMethodId = 0x25`)

| Op (`Byte 0`) | `Byte 1` | `Byte 2` | `arg2` Formula | Return (`argr`) |
|---|---|---|---|---|
| `0x01` | `desiredState` (`0`/`1`) | `0` | `(desiredState << 8) \| 0x01` | Toggles/sets Game Shift power state. **CRITICAL FIRMWARE QUIRK:** Some Dell G-Series BIOSes treat `0x01` as a pure *toggle* (ignoring `Byte 1`), while others read `Byte 1` as `0`/`1`. **ALWAYS read `0x02` first** and invoke `0x01` ONLY when `currentStatus != desiredState`! |
| `0x02` | `0` | `0` | `0x00000002` | Current Game Shift status: `0` = Off, `1` = On (non-zero). |

#### E. `TccControl` (`WmiMethodId = 0x1E`, Optional — Check Method Existence)

| Op (`Byte 0`) | `Byte 1` | `arg2` Formula | Return (`argr`) |
|---|---|---|---|
| `0x01` | `0` | `0x00000001` | `maxTCC` — CPU TjMax in °C (typically `100`). |
| `0x02` | `0` | `0x00000002` | `maxOffset` — Maximum allowed TCC Activation Offset in °C (typically `15`, allowing caps from `85°C` to `100°C`). |
| `0x03` | `0` | `0x00000003` | `currentOffset` — Active offset in °C. Effective CPU temp cap = `maxTCC - currentOffset`. |
| `0x04` | `offset` | `(offset << 8) \| 0x04` | Sets TCC Activation Offset (`0 <= offset <= maxOffset`). `offset = 0` disables cap (`100°C` stock). |

#### F. `MemoryOCControl` (`WmiMethodId = 0x17`, Optional)

| Op (`Byte 0`) | `Byte 1` | `arg2` Formula | Return (`argr`) |
|---|---|---|---|
| `0x02` | `0` | `0x00000002` | Current memory XMP profile index (`0` = disabled/default, `1`/`2` = XMP1/XMP2). |
| `0x03` | `profile` | `(profile << 8) \| 0x03` | `0` on success. Sets XMP profile (often requires reboot; unsupported on third-party RAM per Dell). |

---

### 1.4 Known IDs: Fans, Sensors & Thermal Profiles

#### Fan IDs (`0x31–0x63`) & Temperature Sensor IDs (`0x01–0x30`)

| Resource | ID (Hex / Dec) | Meaning |
|---|---|---|
| Sensor | `0x01` (`1`) | CPU Internal Thermistor |
| Sensor | `0x03` (`3`) | Front / Motherboard Thermistor |
| Sensor | `0x06` (`6`) | GPU Internal Thermistor *(often `0` on G15 — prefer NVAPI!)* |
| Fan | `0x32` (`50`) | CPU Fan 1 *(primary on Dell G15/G16)* |
| Fan | `0x33` (`51`) | GPU Fan 1 *(primary on Dell G15/G16)* |
| Fan | `0x3B` (`59`) | CPU Fan 2 *(quad-fan models)* |
| Fan | `0x3C` (`60`) | GPU Fan 2 *(quad-fan models)* |

**Discovery Algorithm (Recommended — combines Linux `alienware-wmi-wmax.c` + `tcc-g15` fallback):**
1. Call `Thermal_Information(0x02)` -> unpack `fan_count`, `temp_count`, `unk_count`, `profile_count`.
2. Call `Thermal_Information((i << 8) | 0x03)` for `i = 0 .. (fan_count + temp_count + unk_count + profile_count - 1)`:
   - Indices `0 .. fan_count - 1`: Fan IDs (`argr & 0xFF`).
   - Indices `fan_count .. fan_count + temp_count - 1`: Sensor IDs (`argr & 0xFF`; note bit 8 `0x100` may be set in raw `argr`).
   - Indices `fan_count + temp_count + unk_count .. end`: Supported Thermal Profile IDs (`argr & 0xFF`). Stop early on `0xFFFFFFFF`/`0xFFFFFFFE` (some BIOSes over-report `profile_count`).
3. For each Fan ID, call `GetFanSensors((fanId << 8) | 0x01)` and `GetFanSensors((j << 16) | (fanId << 8) | 0x02)` to associate CPU (`0x01`) vs GPU (`0x06`) role.
4. **Fallback:** If `Thermal_Information(0x02)` fails or returns `0` fans, scan `fanId` `0x31..0x63` with `GetFanSensors((fanId << 8) | 0x01) > 0`.

#### Thermal Profile Codes (Legacy vs USTT vs Special)

A laptop supports **either** the **USTT (`0xA0–0xA5`)** table (all modern Dell G15/G16) **or** the **Legacy (`0x96–0x99`)** table (older G3/G5/G7) — never both. `Custom (0x00)` is always supported.

| Profile Name | Table | ID (Hex) | ID (Dec) | `Thermal_Control` `arg2` | Notes |
|---|---|---|---|---|---|
| **Custom (Manual Fan)** | Special | `0x00` | `0` | `0x00000001` | Unlocks manual `SetFanBoost` (`op 0x02`). |
| **G-Mode** | Special | `0xAB` | `171` | `0x0000AB01` | Dell G-Series max cooling + raised PL1/PL2 & GPU TGP. May not appear in `0x03` list — probe via `GameShiftStatus` presence! |
| Quiet | Legacy | `0x96` | `150` | `0x00009601` | Older G3/G5/G7 |
| Balanced | Legacy | `0x97` | `151` | `0x00009701` | Older G3/G5/G7 |
| Balanced Performance | Legacy | `0x98` | `152` | `0x00009801` | Older G3/G5/G7 |
| Performance / Full Speed | Legacy | `0x99` | `153` | `0x00009901` | Older G3/G5/G7 |
| **Balanced** | USTT | `0xA0` | `160` | `0x0000A001` | Modern G15/G16 default |
| **Balanced Performance** | USTT | `0xA1` | `161` | `0x0000A101` | Modern G15/G16 |
| **Cool** | USTT | `0xA2` | `162` | `0x0000A201` | Lower skin temp / higher fan floor |
| **Quiet** | USTT | `0xA3` | `163` | `0x0000A301` | Low fan noise / reduced power |
| **Full Speed / Performance** | USTT | `0xA4` | `164` | `0x0000A401` | 100% fans *without* G-Mode power boost (where enumerated) |
| **Battery Saver / Low Power** | USTT | `0xA5` | `165` | `0x0000A501` | Minimum power draw on DC |

---

### 1.5 Safe G-Mode, Full Speed & Manual Fan State Machine

#### 1. Enabling G-Mode (`enable_gmode()`)
1. Check `GameShiftStatus(0x02)` -> `gs`.
2. Call `Thermal_Control(0x0000AB01)` (activate profile `0xAB`).
3. If `gs == 0`, call `GameShiftStatus(0x00000101)` (op `0x01`, state `1`).
4. Verify with `Thermal_Information(0x0B) == 0xAB` or `GameShiftStatus(0x02) == 1`.
   - *Note:* On Dell G15 5515/5525, `GameShiftStatus(0x02)` can lag or disagree with `Thermal_Information(0x0B)`; treat G-Mode as active if `profile == 0xAB || gs > 0`.

#### 2. Disabling G-Mode (`disable_gmode(targetProfile)`)
**CRITICAL QUIRK** (verified in `T-Troll/alienfx-tools` `MonHelper.cpp` & Linux `alienware-wmi-wmax.c`): Leaving G-Mode requires updating **both** `GameShiftStatus` and `Thermal_Control`, otherwise fans remain locked at 100% or power state remains stuck!
1. Check `GameShiftStatus(0x02)` -> `gs`.
2. If `gs != 0`, call `GameShiftStatus(0x00000001)` (op `0x01`, state `0`).
3. Explicitly switch thermal profile to Balanced (`0xA0` for USTT or `0x97` for Legacy) via `Thermal_Control((balancedId << 8) | 0x01)`.
4. If `targetProfile != balancedId`, then call `Thermal_Control((targetProfile << 8) | 0x01)`.
5. If switching to `Custom (0x00)`, reset fan boosts to `0` (`Thermal_Control((0 << 16) | (fanId << 8) | 0x02)`) before applying custom curve.

#### 3. Enabling Full Speed Fans (Without G-Mode)
- **Preferred:** If `0xA4` (USTT) or `0x99` (Legacy) was enumerated by `Thermal_Information(0x03)`, disable G-Mode (if active) and call `Thermal_Control((fullSpeedId << 8) | 0x01)`.
- **Fallback (models where `0xA4`/`0x99` is absent):** Disable G-Mode, activate `Custom (0x00)` via `Thermal_Control(0x00000001)`, and set every fan's boost to `100` (or calibrated `maxBoost`, up to `255` raw on G15 EC) via `Thermal_Control((boost << 16) | (fanId << 8) | 0x02)`.
- **Safety Cleanup:** On normal app exit, OS shutdown (`WM_ENDSESSION`), or unhandled crash recovery, ALWAYS restore Balanced (`0xA0`/`0x97`) and reset boosts to `0` so the laptop never gets stranded at `0%` or `100%` fans.

#### 4. Physical G-Key (`Fn+F9` / Dedicated `G` Key)
- On Dell G15/G16, pressing the physical `G` key emits Windows virtual key **`VK_F17` (`0x80`)** (and on some BIOSes also toggles firmware Game Shift directly via EC `_Q14`).
- Register a global hotkey (`RegisterHotKey` for `VK_F17`) **only when AWCC is stopped**, and debounce/poll `Thermal_Information(0x0B)` + `GameShiftStatus(0x02)` to stay in sync if BIOS toggled it first.

---

### 1.6 Detecting & Avoiding Conflicts with Dell AWCC Services

Running `G-Command` alongside Dell's Alienware Command Center causes race conditions: AWCC continuously overwrites `Thermal_Control` profiles, fan boosts, and USB HID keyboard colors every few seconds.

#### Known Dell AWCC Services & Processes (Verified from `Common/Common.cpp` & Dell Docs)

| AWCC Generation | Windows Service Names (SCM) | Background Processes |
|---|---|---|
| **AWCC 5.x** | `AWCCService` | `AWCC.exe`, `AWCC.Background.Server.exe` |
| **AWCC 6.x** | `DellTechHub`, `DellClientManagementService` | `AWCC.exe`, `AWCC.Background.Server.exe`, `AlienFXSubAgent.exe`, `AWCC.SCSubAgent.exe`, `AWCC.UCSubAgent.exe` |

#### Detection & Safe Handling Strategy
1. **Read-Only Detection (Always Run on Startup):** Query SCM (`OpenSCManagerW(NULL, NULL, SC_MANAGER_CONNECT)` -> `OpenServiceW(scm, name, SERVICE_QUERY_STATUS)` -> `QueryServiceStatus`) for `AWCCService`, `DellTechHub`, and `DellClientManagementService`, plus check running processes for `AWCC.Background.Server.exe` and `AlienFXSubAgent.exe`.
2. **Warn User Clearly:** If any AWCC service is `SERVICE_RUNNING`, display a non-blocking banner warning that AWCC will override fan curves and RGB lighting, with a one-click **"Pause AWCC Services"** button (never silently uninstall or delete Dell services!).
3. **Optional Pause/Restore:** When the user opts in (and app is elevated), stop `AWCCService` (if present), or `DellClientManagementService` + `DellTechHub` via `ControlService(..., SERVICE_CONTROL_STOP, ...)`. Never alter `StartType` to `DISABLED` without explicit user consent, and offer to restart them on uninstall/opt-out.

---

## 2. Dell G-Series Keyboard RGB Lighting (USB HID Protocols)

Dell G-Series laptops use **two distinct USB HID controller families** (plus non-RGB single-color EC backlights on base models). **Do NOT use WMI for keyboard RGB on Dell G-Series** — WMI `Set24BitsLEDColor` only exists on legacy Alienware desktops/older laptops.

### 2.1 Verified USB VID / PID & Protocol Matrix

| Hardware Controller | USB VID | Known Dell G-Series / Alienware PIDs | HID Caps Detection | Protocol | Typical Models |
|---|---|---|---|---|---|
| **Alienware AW-ELC (STM32 MCU)** | `0x187C` (`6268`) | **`0x0550`** (`1360`), **`0x0551`** (`1361`) | `OutputReportByteLength == 34` | **AlienFX API V4** (34-byte Output Report) | **4-Zone RGB:** Dell G3 3500, G5 5500, G5 SE 5505, G7 7590, G15 5510/5511/5515/5520/5525 (`0x0550`), G15 5530/5535 (`0x0551`) |
| **Darfon Per-Key RGB Keyboard** | `0x0D62` (`3426`) | **`0xCCBC`** (`52412`) [G16 7630]; also `0x0A1C`, `0x1A1C`, `0x2A1C`, `0x3740`, `0xAAB0`, `0xAAB1`, `0xBAB0`, `0xCABC`, `0xD2B0`, `0xD2B1`, `0xDABC` | `Usage == 0x00CC`, `OutputReportByteLength == 0`, `FeatureReportByteLength == 64` | **AlienFX API V5** (64-byte Feature Report) | **Per-Key RGB:** Dell G16 7620/7630 (`0xCCBC`), Alienware m15/m16/m17/m18/x15/x17 |
| Legacy AlienFX V2/V3 | `0x187C` | `0x0526`, `0x0527`, `0x0528` (etc.) | `OutputReportByteLength == 9` (V2) or `12` (V3) | **API V2 / V3** | Older Alienware 13/15/17 R2–R3 |
| Alienware Monitors (V6) | `0x187C` / `0x0424` | `0x100B` (exclude `0x0424:0x274C`) | `OutputReportByteLength == 65` | **API V6** (65-byte `WriteFile`) | AW3420DW / AW3423DW monitors |
| Primax Mice (V7) | `0x0461` | `0x4EC0` (AW610M) | `OutputReportByteLength == 65` | **API V7** (65-byte `WriteFile`+`ReadFile`) | Alienware gaming mice |
| Chicony Keyboards (V8) | `0x04F2` | `0x1830`, `0x1968` (AW410K/510K) | `OutputReportByteLength == 65` | **API V8** (65-byte Feature/`WriteFile`) | External Alienware keyboards |
| *Single-Color Backlight (No HID)* | *None* | *None* | *No matching HID interface* | *EC-controlled (`Fn+F5`)* | Base Dell G15/G3/G5 white/orange single-color keyboards — **detect absence gracefully!** |

#### Critical 4-Zone Light ID Mapping Caveat (API V4 `0x187C:0x0550` / `0x0551`)

Verified from `T-Troll/alienfx-tools/alienrgb-gui/Mappings/devices.csv`, **zone indices are NOT identical across all Dell G-Series models**:
- **Dell G5 5500 & G7 7590 (`0x187C:0x0550`):**
  - Zone 1 (KB Left) = `0x00` (`0`)
  - Zone 2 (KB Center-Left / Middle) = `0x01` (`1`)
  - Zone 3 (KB Center-Right / Right) = `0x02` (`2`)
  - Zone 4 (KB Numpad) = `0x03` (`3`)
  - *(G5 5500 also has 12 front lightbar LEDs at IDs `0x04..0x0F`)*
- **Dell G15 5515 (and G15 5510/5511/5520/5525/5530/5535 4-zone, `0x187C:0x0550` / `0x0551`):**
  - Zone 1 (KB Left) = `0x08` (`8`)
  - Zone 2 (KB Left-Mid) = `0x09` (`9`)
  - Zone 3 (KB Right-Mid) = `0x0A` (`10`)
  - Zone 4 (KB Right / Numpad) = `0x0B` (`11`)
- **Implementation Requirement:** Match DMI `Win32_ComputerSystem.Model` (e.g., `"Dell G15"` -> default zones `[8, 9, 10, 11]`; `"G5 5500"` / `"G7 7590"` -> default zones `[0, 1, 2, 3]`), AND provide a built-in **"Zone Probe / Test"** button in settings so users on any regional variant can verify or remap their 4 zone IDs (`0..15`).

---

### 2.2 HID Device Enumeration (Windows `SetupAPI` + `hid.dll`)

1. Enumerate active HID device interfaces via `SetupDiGetClassDevs(&GUID_DEVINTERFACE_HID, NULL, NULL, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE)`.
2. Open with `CreateFile(devicePath, GENERIC_WRITE | GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, FILE_FLAG_SEQUENTIAL_SCAN, NULL)`.
3. Query `HidD_GetAttributes` (`VendorID`, `ProductID`) and `HidD_GetPreparsedData` -> `HidP_GetCaps`:
   - **API V4:** `VendorID == 0x187C && caps.OutputReportByteLength == 34`.
   - **API V5 (Darfon):** `VendorID == 0x0D62 && caps.Usage == 0x00CC && caps.OutputReportByteLength == 0 && caps.FeatureReportByteLength == 64`.
   - **API V6:** `(VendorID == 0x187C || (VendorID == 0x0424 && ProductID != 0x274C)) && caps.OutputReportByteLength == 65`.
   - **API V7:** `VendorID == 0x0461 && caps.OutputReportByteLength == 65`.
   - **API V8:** `VendorID == 0x04F2 && caps.OutputReportByteLength == 65`.
4. Remember: Windows `HidD_SetOutputReport`, `HidD_SetFeature`, and `WriteFile` **always include Byte 0 = Report ID** in the buffer length!
   - API V4 buffer = **34 bytes** (`buffer[0] = 0x00` Report ID + 33-byte payload `buffer[1..33]`).
   - API V5 buffer = **64 bytes** (`buffer[0] = 0xCC` Report ID + 63-byte payload `buffer[1..63]`).

---

### 2.3 AlienFX API V4 Byte-Level Protocol (`VID 0x187C`, 34-Byte Output Report)

- **Transport:** `HidD_SetOutputReport(handle, buf, 34)` for writes; `HidD_GetInputReport(handle, buf, 34)` for status reads.
- **Buffer Initialization:** Zero-fill all 34 bytes (`memset(buf, 0x00, 34)`), set `buf[0] = 0x00` (Report ID), `buf[1] = 0x03` (V4 protocol preamble).

#### V4 Status Polling (`GetDeviceStatus`)
Call `HidD_GetInputReport(handle, buf, 34)` and inspect **`buf[2]`**:

| `buf[2]` (Dec / Hex) | Constant | Meaning |
|---|---|---|
| `33` / `0x21` | `ALIENRGB_V4_READY` | Ready for commands |
| `34` / `0x22` | `ALIENRGB_V4_BUSY` | Controller busy — sleep `20 ms` and retry |
| `35` / `0x23` | `ALIENRGB_V4_WAITCOLOR` | Awaiting color payload |
| `36` / `0x24` | `ALIENRGB_V4_WAITUPDATE` | Awaiting commit/play |
| `38` / `0x26` | `ALIENRGB_V4_WASON` | Was already on |

> **PID `0x0551` Quirk (G15 5530/5535):** `0x0551` does NOT reliably assert `BUSY` (`34`). Skip `WaitForBusy()` when `PID == 0x0551` and use a short `10–20 ms` pacing delay instead (verified in `AlienRGB_SDK.cpp`).

#### V4 Command Packets (34 bytes, unused trailing bytes = `0x00`)

1. **Control / Begin / Commit (`COMMV4_control`, cmd `0x21`)**
   ```text
   Byte:  [0]   [1]   [2]   [3]   [4]      [5]   [6]   [7..33]
   Val:   0x00  0x03  0x21  0x00  <type>   <idH> <idL> 0x00...
   ```
   - `<type>`:
     - `0x01` = Start new animation/frame
     - `0x02` = Finish & Save to flash
     - `0x03` = Finish & Play (commit volatile update)
     - `0x04` = Remove existing slot
     - `0x05` = Play saved slot
     - `0x06` = Set default slot
     - `0x07` = Set startup slot
   - `<idH>, <idL>`: `0xFF, 0xFF` for live volatile updates; `0x00, 0x61` for user default saved slot.
   - **Standard Reset/Prepare Sequence:**
     1. Wait until `buf[2] != 34` (Ready).
     2. Send `00 03 21 00 04 FF FF 00...` (Remove live buffer).
     3. Send `00 03 21 00 01 FF FF 00...` (Start new live buffer).
   - **Standard Commit/Play Sequence:**
     1. Send `00 03 21 00 03 FF FF 00...` (Finish & Play).

2. **Set Static Color on 1–26 Zones (`COMMV4_setOneColor`, cmd `0x27`) — Fast Path**
   ```text
   Byte:  [0]   [1]   [2]   [3]   [4]   [5]   [6]   [7]     [8..33]
   Val:   0x00  0x03  0x27  <R>   <G>   <B>   0x00  <count> <zoneId_0> <zoneId_1> ...
   ```
   - `<count>`: Number of zone IDs in bytes `8 .. 8+count-1` (max `26` per packet).
   - *Example (Set all 4 G15 zones `8,9,10,11` to Cyan `#00E5FF`):*
     1. Reset: `00 03 21 00 04 FF FF ...` then `00 03 21 00 01 FF FF ...`
     2. Color: `00 03 27 00 E5 FF 00 04 08 09 0A 0B 00...`
     3. Commit: `00 03 21 00 03 FF FF ...`
   - *Per-zone static colors (4 different colors on 4 zones):* Send Reset once, send 4 separate `0x27` packets (each with `count = 1` and its zone ID + RGB), then send Commit once!

3. **Set Hardware Effects / Animations (`COMMV4_colorSel` `0x23` + `COMMV4_colorSet` `0x24`)**
   - **Step 1 — Select Zone (`0x23`):**
     ```text
     Byte:  [0]   [1]   [2]   [3]     [4]   [5]     [6..33]
     Val:   0x00  0x03  0x23  <loop>  0x00  <count> <zoneId_0> ...
     ```
     - `<loop>`: `0x01` = continuous loop, `0x00` = play once.
     - `<count>`: Number of zones (typically `0x01` when setting per-zone animations).
   - **Step 2 — Define Action Phases (`0x24`):**
     Up to **3 action phases** (8 bytes each) fit per packet at byte offsets `3`, `11`, `19` (or `27` truncated; `AlienRGB_SDK` packs at `bPos = 3, 11, 19, 27` -> wait: `3 + 8*3 = 27`, `27+8 = 35 > 34`! So **strictly max 3 phases per packet** at offsets `3..10`, `11..18`, `19..26`!):
     ```text
     Byte:     [0]   [1]   [2]   [3..10]       [11..18]      [19..26]      [27..33]
     Val:      0x00  0x03  0x24  <Phase 0>     <Phase 1>     <Phase 2>     0x00...
     ```
     Each 8-byte `<Phase>` block:
     ```text
     Offset:   +0           +1        +2        +3    +4        +5   +6   +7
     Field:    <actType>    <time>    <opCode>  0x00  <tempo>   <R>  <G>  <B>
     ```
     | Effect | `<actType>` (`+0`) | `<opCode>` (`+2`) | `<tempo>` (`+4`) | Notes |
     |---|---|---|---|---|
     | Static Color | `0x00` | `0xD0` | `0xFA` (steady) | Single phase with `R,G,B` |
     | Pulse | `0x01` | `0xDC` | `1..255` (speed) | Single or multi-phase pulse |
     | Morph | `0x02` | `0xCF` | `1..255` (speed) | 2+ phases (`Color1` -> `Color2`) |
     | Breathing | `0x02` | `0xDC` | `1..255` (speed) | Phase 0 = `Color1`, Phase 1 = `0,0,0` (black) |
     | Spectrum | `0x02` | `0x82` | `1..255` (speed) | Hardware rainbow color cycle |
     | Rainbow | `0x02` | `0xAC` | `1..255` (speed) | Hardware rainbow effect |
     - `<time>` (`+1`): Duration the phase holds (`0x00..0xFF`, e.g., `0x07` default).
   - **Step 3 — Commit (`0x21` type `0x03`)**.
   - **Wave Effect across 4 Zones:** Either send `Spectrum (0x82)` with staggered initial RGB phases per zone, OR run a lightweight 20–30 FPS software timer calling `Reset -> 4x setOneColor (0x27) -> Commit` (note: check `GetDeviceStatus` / pace at `>= 33 ms` to avoid flooding the STM32 MCU).

4. **Set Brightness / Turn Off (`COMMV4_turnOn`, cmd `0x26`)**
   ```text
   Byte:  [0]   [1]   [2]   [3]           [4]   [5]     [6..33]
   Val:   0x00  0x03  0x26  <dimming>     0x00  <count> <zoneId_0> <zoneId_1> ...
   ```
   - **CRITICAL — INVERTED BRIGHTNESS SCALE:** `<dimming> = 100 - brightnessPercent` (`0x64 - bright`, where `bright` is `0..100`):
     - `0x00` (`0`) = **100% Full Brightness**
     - `0x32` (`50`) = **50% Brightness**
     - `0x64` (`100`) = **0% / Lights OFF**
   - Max `28` zone IDs per packet (`bytes 6..33`). Does NOT require Reset/Commit wrapper.

5. **Save Current Lighting to MCU Flash (Survives Reboot)**
   1. Send `00 03 21 00 04 00 61 00...` (Remove slot `0x0061`).
   2. Send `00 03 21 00 01 00 61 00...` (Start slot `0x0061`).
   3. Send `0x23` + `0x24` (`SetV4Action`) for each zone.
   4. Send `00 03 21 00 02 00 61 00...` (Finish & Save slot `0x0061`).
   5. Send `00 03 21 00 06 00 61 00...` (Set `0x0061` as Default).

---

### 2.4 Darfon Per-Key RGB Protocol — AlienFX API V5 (`VID 0x0D62`, 64-Byte Feature Report)

Used on **Dell G16 7620 / 7630 (`PID 0xCCBC`)** and Alienware per-key keyboards.

- **Transport:** `HidD_SetFeature(handle, buf, 64)` for writes; `HidD_GetFeature(handle, buf, 64)` for status reads.
- **Buffer Initialization:** Zero-fill 64 bytes, **`buf[0] = 0xCC`** (Report ID).

| Operation | Packet Bytes (`buf[0..63]`, remaining bytes `0x00`) | Notes |
|---|---|---|
| **Reset / Begin** | `CC 94 00 ...` | Must be called before color/brightness/effect writes; follow with Status read |
| **Status Read** | Write `CC 93 00 ...`, then `HidD_GetFeature` | `buf[2] == 0x80` (`WAITUPDATE`), `0x8C` (`STARTCOMMAND`), `0xCC` (`INCOMMAND`) |
| **Set Key Colors** | `CC 8C 02 00 [keyId+1, R, G, B] × N` (at offsets `4, 8, 12, ..., 60`) | Up to **15 keys per packet**! Note: key index on the wire is **`lightId + 1`** (1-based!). Repeat packets for all keys (e.g., 90–104 keys -> 6–7 packets). |
| **End Color Block (Loop)** | `CC 8C 13 00 ...` | Must follow the `8C 02` color packet(s) |
| **Commit / Update** | `CC 8B 01 FF 00 ...` | Applies buffered frame to LEDs |
| **Set Brightness** | Reset (`CC 94`), then `CC 83 38 9C <bright> 00 ...` | `<bright>` = `0x00` (Off) to `0xFF` (100% Max) — **NOT inverted!** |
| **Hardware Effects** | Reset (`CC 94`), then:<br>`CC 80 <effType> <tempo> 00 00 01 01 01 <colorCnt-1> <R1> <G1> <B1> <R2> <G2> <B2> 00...`<br>then Commit (`CC 8B 01 FF`) | `<effType>`: `0x01` (with `tempo=0xFE`) = Reset/Clear effect (back to per-key static), `0x02` = Breathing, `0x03` = Single-color Wave, `0x04` = Dual-color Wave, `0x08` = Pulse, `0x09` = Mix Pulse (2-color), `0x0A` = Knight Rider, `0x0B` = Laser. `<colorCnt-1>`: `0` for 1 color, `1` for 2 colors. |

> **Per-Key 4-Zone Virtualization for Darfon Keyboards:** On Dell G16 7630 (`0x0D62:0xCCBC`), the keyboard exposes individual key IDs (`0..135` in `devices.csv`, 16 columns × 6 rows). To expose a unified 4-Zone UI alongside Per-Key mode, partition the 16 columns into 4 spatial zones (Cols `0–3`, `4–7`, `8–11`, `12–15`) and batch-send all keys via `CC 8C 02` + `CC 8C 13` + `CC 8B 01 FF`!

---

### 2.5 Summary of Other AlienFX Versions (Reference / Peripheral Support)

- **API V2 (9-byte Output, Report ID `0x02`, 4-bit color) & V3 (12-byte Output, Report ID `0x02`, 8-bit color):** Legacy `0x187C` devices. Commands: `0x07 0x04` Reset, `0x03` Color (24-bit light bitmask at bytes `4..6`), `0x04` Loop, `0x05` Update, `0x06` Status (`0x10` Ready / `0x11` Busy), `0x1C <0..100> 0x01` Dim.
- **API V6 (65-byte `WriteFile`, Report ID `0x00`, `0xFF`-padded):** Monitors (`0x187C`/`0x0424`). Prefix `0x92 0x37`, XOR checksum byte, brightness `0..0x64`.
- **API V7 (65-byte `WriteFile`+`ReadFile`, Report ID `0x00`):** Primax mice (`0x0461`). Prefix `0x40 0x10 0x0C 0x00 0x01`, commit `0x40 0x60 0x07 0x00 0xC0 0x4E 0x00 0x01`.
- **API V8 (65-byte Feature/`WriteFile`, Report ID `0x01`):** Chicony external keyboards (`0x04F2`). `0x0E 0x01` color blocks (4 keys/packet, 15 bytes/key), `0x17 <0..10>` brightness, `0x05 0x01 0x51` global effects.

---

## 3. BIOS Overclocking, NVIDIA NVAPI & Competitive Game Performance (Valorant & CS2 Safe)

### 3.1 Anti-Cheat Compliance Matrix (Riot Vanguard & Valve Anti-Cheat)

**Hard Architectural Rule:** `G-Command` MUST NOT ship, load, extract, or depend on any third-party or unsigned kernel driver!

| Component / API | Driver Layer | Riot Vanguard (`vgk.sys`) | VAC (`cs2.exe`) | Policy |
|---|---|---|---|---|
| `WinRing0.sys` / `WinRing0x64.sys` / `InpOutx64.sys` / `RTCore64.sys` / `alienfan-low.sys` | Arbitrary Ring-0 MSR/IO/PhysMem | **BLOCKED / FLAG RISK** (Vanguard actively blocks vulnerable BYOVD drivers at boot/runtime) | Risky | **STRICTLY FORBIDDEN** |
| DLL Injection / DXGI / Vulkan Overlay Hooks | In-process game hook | **BLOCKED / BAN RISK** | **VAC TRUST / BAN RISK** | **STRICTLY FORBIDDEN** |
| `OpenProcess(PROCESS_VM_READ \| WRITE)` on game PIDs | Cross-process memory access | **BLOCKED / FLAG RISK** | **FLAG RISK** | **STRICTLY FORBIDDEN** |
| `root\WMI` (`AWCCWmiMethodFunction`) | Microsoft inbox `wmiacpi.sys` | **100% SAFE** | **100% SAFE** | **USE** |
| `hid.dll` / `setupapi.dll` USB HID | Microsoft inbox `hidclass.sys` | **100% SAFE** | **100% SAFE** | **USE** |
| `nvapi64.dll` (from `System32`) | Signed NVIDIA `nvlddmkm.sys` | **100% SAFE** | **100% SAFE** | **USE** |
| `PowrProf.dll` (Windows Power Plans) | Microsoft Windows Kernel | **100% SAFE** | **100% SAFE** | **USE** |
| `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)` / WMI `Win32_ProcessStartTrace` | Standard OS process list (read-only metadata) | **100% SAFE** | **100% SAFE** | **USE** |

---

### 3.2 Dell BIOS Overclocking Feature & WMI Capabilities

#### Hardware & Firmware Reality on Dell G-Series
1. **CPU Multiplier / Voltage Overclocking:**
   - Most Dell G-Series laptops ship with locked Intel H-series (e.g., i5-11400H, i7-12700H, i7-13650H) or AMD Ryzen H/HS processors where Intel XTU / BIOS multiplier OC is fused off in silicon or locked by Intel Undervolt Protection / Plundervolt BIOS lock.
   - Select HX models (e.g., **Dell G15 5530 / G16 7630** with Intel 13th/14th Gen HX CPUs and **BIOS v1.2.1+**, which explicitly added *"support for the CPU Overclocking feature"*) expose **BIOS `Overclocking Feature`**.
2. **Checking BIOS OC / TCC Status (Without Kernel Drivers):**
   - **Primary (`root\WMI:AWCCWmiMethodFunction`):**
     - Check if `TccControl` (`0x1E`) method exists via `GetMethod(L"TccControl")` -> if present, read `maxTCC` (`0x01`), `maxOffset` (`0x02`), and `currentOffset` (`0x03`). This works live in Windows without rebooting!
     - Check if `MemoryOCControl` (`0x17`) method exists -> read current XMP via `0x02`.
     - Check if `GameShiftStatus` (`0x25`) method exists -> G-Mode dynamically increases CPU PL1/PL2 sustained wattage + NVIDIA Dynamic Boost GPU TGP directly through the EC/BIOS!
   - **Optional (`root\dcim\sysman` — Dell Command | Monitor):**
     - *Caveat:* `root\dcim\sysman` (`DCIM_BIOSEnumeration` / `DCIM_BIOSService`) is **NOT installed by default** on consumer Dell G-Series laptops (it requires enterprise *Dell Command | Monitor*).
     - Probe `root\dcim\sysman` opportunistically; if present, query `DCIM_BIOSEnumeration` for attributes matching `Overclock`, `TccActivationOffset`, or `ThermalManagement` (read-only status badge). If absent (expected on >95% of consumer machines), fail silently and show BIOS guidance.
3. **In-App BIOS Unlock Instructions (When CPU OC / TCC is Locked):**
   - Display concise user instructions in the Overclocking tab:
     1. Restart laptop and press **`F2`** repeatedly at the Dell logo to enter BIOS Setup.
     2. Navigate to **`Performance`** (or **`Advanced` -> `Performance Options`** on older G5/G15 BIOSes):
        - Enable **`Overclocking Feature`** (available on supported HX SKUs / BIOS 1.2.1+).
        - Optionally set **`TCC Activation Offset`** (`0–15°C`, where `0` = `100°C` max performance, `10` = `90°C` cooler gaming, `15` = `85°C` quietest).
        - Keep **`Intel SpeedStep`** and **`Intel Speed Shift Technology`** **Enabled** (required for fast 1ms P-state ramp in Valorant/CS2).
     3. Press **`F10`** to Save & Exit.

---

### 3.3 NVIDIA NVAPI (`nvapi64.dll`) — Dynamic Loading, GPU Overclocking & Telemetry

Using NVIDIA's official signed `nvapi64.dll` directly provides both **accurate GPU telemetry** (solving the Dell G15 AWCC sensor `0x06 == 0` bug) and **safe, Vanguard-compatible GPU Core & Memory Clock Offset overclocking**!

#### Dynamic Loading (Security Best Practice)
```c
// Load ONLY from System32 to prevent DLL hijacking
HMODULE hNvApi = LoadLibraryExW(L"nvapi64.dll", NULL, LOAD_LIBRARY_SEARCH_SYSTEM32);
typedef void* (__cdecl *NvAPI_QueryInterface_t)(uint32_t id);
NvAPI_QueryInterface_t query = (NvAPI_QueryInterface_t)GetProcAddress(hNvApi, "nvapi_QueryInterface");
```

#### Verified `nvapi_QueryInterface` Function IDs

| Function Name | Interface ID (Hex) | Purpose |
|---|---|---|
| `NvAPI_Initialize` | `0x0150E828` | Initialize NVAPI (must call first; returns `0` = `NVAPI_OK`) |
| `NvAPI_Unload` | `0xD22BDD7E` | Clean shutdown |
| `NvAPI_EnumPhysicalGPUs` | `0xE5AC921F` | Enumerate up to 64 `NvPhysicalGpuHandle` pointers + count |
| `NvAPI_GPU_GetFullName` | `0xCEEE8E9F` | GPU model name (64-byte ASCII buffer, e.g. `"NVIDIA GeForce RTX 4060 Laptop GPU"`) |
| `NvAPI_GPU_GetThermalSettings` | `0xE3640A56` | Real GPU die temperature (`°C`) — **primary GPU temp source on Dell G-Series** |
| `NvAPI_GPU_GetAllClockFrequencies` | `0xDCB616C3` | Live Graphics (`domain 0`) & Memory (`domain 4`) clocks in kHz |
| `NvAPI_GPU_GetDynamicPstatesInfoEx` | `0x60DED2ED` | Live GPU utilization `%` (`utilizations[0]` = GPU Core, `[1]` = FrameBuffer) |
| `NvAPI_GPU_ClientPowerTopologyGetStatus` | `0xEDCF624E` | Live GPU power draw (mW / % of TDP) |
| `NvAPI_GPU_GetPstates20` | `0x6FF81213` | Read current clock offsets + driver-enforced `[min, max]` safe bounds in kHz |
| `NvAPI_GPU_SetPstates20` | `0x0F4DAE6B` | Apply GPU Core (`domain 0`) and Memory (`domain 4`) clock offsets in kHz |

#### Verified C Struct Layouts (`#pragma pack(push, 8)`)

```c
#define MAKE_NVAPI_VERSION(type, ver) ((uint32_t)(sizeof(type) | ((ver) << 16)))

// --- P-States 2.0 (Core & Memory Clock Offsets) ---
typedef struct {
    int32_t value;              // Offset in kHz (e.g. +100 MHz = +100000)
    struct {
        int32_t min;            // Driver minimum allowed delta (kHz)
        int32_t max;            // Driver maximum allowed delta (kHz)
    } valueRange;
} NV_GPU_PERF_PSTATES20_PARAM_DELTA;

typedef struct {
    uint32_t domainId;          // 0 = Voltage domain
    uint32_t editable : 1;
    uint32_t reserved : 31;
    uint32_t voltageUV;
    NV_GPU_PERF_PSTATES20_PARAM_DELTA voltageDeltaUV;
} NV_GPU_PSTATE20_BASE_VOLTAGE_ENTRY;

typedef struct {
    uint32_t domainId;          // 0 = Graphics (Core), 4 = Memory
    uint32_t typeId;            // 0 = Single / Boost clock delta
    uint32_t editable : 1;
    uint32_t reserved : 31;
    NV_GPU_PERF_PSTATES20_PARAM_DELTA frequencyDeltaKHz;
    union {
        struct { uint32_t frequencyKHz; } single;
        struct {
            uint32_t minFrequencyKHz;
            uint32_t maxFrequencyKHz;
            uint32_t domainId;
            uint32_t minVoltageUV;
            uint32_t maxVoltageUV;
        } range;
    } data;
} NV_GPU_PSTATE20_CLOCK_ENTRY;

typedef struct {
    uint32_t version;           // MAKE_NVAPI_VERSION(NV_GPU_PERF_PSTATES20_INFO, 2)
    uint32_t editable : 1;
    uint32_t reserved : 31;
    uint32_t numPStates;        // Set to 1 when writing
    uint32_t numClocks;         // Set to 1 (single) or 2 (core + mem)
    uint32_t numBaseVoltages;   // MUST BE 0 (never touch laptop GPU voltage!)
    struct {
        uint32_t pStateId;      // 0 = P0 (maximum performance 3D state)
        uint32_t editable : 1;
        uint32_t reserved : 31;
        NV_GPU_PSTATE20_CLOCK_ENTRY clocks[8];
        NV_GPU_PSTATE20_BASE_VOLTAGE_ENTRY baseVoltages[4];
    } pStates[16];
    struct {
        uint32_t numVoltages;   // MUST BE 0
        NV_GPU_PSTATE20_BASE_VOLTAGE_ENTRY voltages[4];
    } overVoltage;
} NV_GPU_PERF_PSTATES20_INFO;
```

```c
// --- Telemetry Structs ---
// Thermal Settings: version = MAKE_NVAPI_VERSION(NV_GPU_THERMAL_SETTINGS, 2)
typedef struct {
    uint32_t controller;
    int32_t  defaultMinTemp;
    int32_t  defaultMaxTemp;
    int32_t  currentTemp;       // °C
    uint32_t target;            // 1 = GPU Core, 15 = All (pass sensorIndex = 15)
} NV_GPU_THERMAL_SENSOR;

typedef struct {
    uint32_t version;
    uint32_t count;
    NV_GPU_THERMAL_SENSOR sensor[3];
} NV_GPU_THERMAL_SETTINGS;

// Clock Frequencies: version = MAKE_NVAPI_VERSION(NV_GPU_CLOCK_FREQUENCIES, 2)
typedef struct {
    uint32_t bIsPresent : 1;
    uint32_t reserved   : 31;
    uint32_t frequency;         // kHz
} NV_GPU_CLOCK_DOMAIN;

typedef struct {
    uint32_t version;
    uint32_t ClockType : 2;     // 0 = Current, 1 = Base, 2 = Boost
    uint32_t reserved  : 30;
    NV_GPU_CLOCK_DOMAIN domain[32]; // [0] = Graphics, [4] = Memory
} NV_GPU_CLOCK_FREQUENCIES;
```

#### GPU Overclocking Safety Rules (Mandatory)
1. **Query Limits First:** Call `NvAPI_GPU_GetPstates20` (`version = MAKE_NVAPI_VERSION(..., 2)`) and read `valueRange.min` / `valueRange.max` for P-State `0` (`pStateId = 0`), `domainId = 0` (Core) and `domainId = 4` (Memory).
2. **Hard App-Level Safety Clamping (Laptop-Safe Bounds):**
   - **Core Clock Offset:** Clamp to `max(driverMin, -200 MHz)` .. `min(driverMax, +200 MHz)` (recommended competitive gaming preset: `+75` to `+125 MHz`, i.e., `+75000` to `+125000` kHz).
   - **Memory Clock Offset:** Clamp to `max(driverMin, -500 MHz)` .. `min(driverMax, +500 MHz)` (recommended competitive preset: `+200` to `+350 MHz`). *Note: On modern RTX 30/40/50 laptops, NVAPI memory delta is in kHz of memory clock; test increments of `+50 MHz`.*
   - **Voltage:** `numBaseVoltages = 0`, `overVoltage.numVoltages = 0`. **NEVER modify GPU voltage offsets on laptops.**
3. **Instant Stock Reset (`0` kHz):**
   - Provide a 1-click **"Reset GPU Clocks to Stock"** button sending `0` kHz to both `domainId = 0` and `domainId = 4` on `pStateId = 0`.
   - Automatically reset offsets to `0` kHz on: (a) app exit, (b) AC unplugged (switching to DC battery), (c) thermal emergency (`GPU >= 87°C` sustained), and (d) leaving a game profile.
   - **Do NOT auto-apply overclock at Windows boot** unless the user explicitly enables *"Apply saved OC on startup"* AND passed a stability check (prevents crash loops).
4. **Optimus Battery Guard (Critical for Dell G15/G16):**
   - Calling `NvAPI_GPU_GetThermalSettings` / `GetAllClockFrequencies` repeatedly while on **battery (DC)** can wake the NVIDIA dGPU out of `D3cold` (`0W`) into `D0` (`15–18W` drain!).
   - When on DC power (`GetSystemPowerStatus().ACLineStatus == 0`) and no 3D game is active, pause NVAPI polling (or check DXGI/Optimus active state first) and display `"dGPU Sleeping (D3cold)"`.

---

### 3.4 Windows Power Plans, CPU Boost Mode & Game Profile Auto-Switching

#### Verified Windows Power Scheme & Setting GUIDs (`PowrProf.dll`)

| Name | GUID | Notes |
|---|---|---|
| Balanced | `{381b4222-f694-41f0-9685-ff5bb260df2e}` | Default on Windows 10/11 Modern Standby (`S0ix`) |
| High Performance | `{8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c}` | May be hidden on `S0ix` laptops — check before switching |
| Power Saver | `{a1841308-3541-4fab-bc81-f71556f20b4a}` | Battery mode |
| Ultimate Performance | `{e9a42b02-d5df-448d-aa00-03f14749eb61}` | Duplicate via `PowerDuplicateScheme` if desired |
| **Processor Settings Subgroup** (`GUID_PROCESSOR_SETTINGS_SUBGROUP`) | `{54533251-82be-4824-96c1-47b60b740d00}` | Works on ALL laptops including `S0ix` Modern Standby! |
| **CPU Boost Mode** (`PERFBOOSTMODE`) | `{be337238-0d82-4146-a960-4f3749d470c7}` | Directly writable via `PowerWriteACValueIndex` / `PowerWriteDCValueIndex` + `PowerSetActiveScheme` |

**`PERFBOOSTMODE` Values (Verified in `alienfan-cli.cpp` & Microsoft PowerCfg):**
- `0` = Disabled *(coolest / quietest — ideal for battery)*
- `1` = Enabled
- `2` = Aggressive *(maximum single-core burst for Valorant/CS2)*
- `3` = Efficient Enabled
- `4` = Efficient Aggressive *(best thermal/FPS balance on hot gaming laptops)*

> **Modern Standby (`S0ix`) Note:** Dell G15 5520/5530 and G16 7620/7630 use Windows Modern Standby (`S0ix`), where Windows hides High/Ultimate Performance plans and relies on the single `Balanced` plan + Windows Power Mode overlay (`PowerSetActiveOverlayScheme`) + `PERFBOOSTMODE`. Therefore, **modifying `PERFBOOSTMODE` on the active scheme + toggling AWCC WMI Thermal Profile/G-Mode** is the universal method that works across every Dell G-Series generation!

#### Competitive Game Auto-Switching (`VALORANT-Win64-Shipping.exe` & `cs2.exe`)

- **Target Executables (Default Built-in Presets):**
  - **Valorant:** `VALORANT-Win64-Shipping.exe` *(CPU-bound; benefits heavily from G-Mode + Aggressive CPU Boost + TCC cap `90–95°C` to prevent thermal clock drops + mild GPU Core `+75 MHz`)*
  - **Counter-Strike 2:** `cs2.exe` *(CPU + GPU heavy on Source 2; benefits from G-Mode + Aggressive CPU Boost + GPU Core `+100 MHz` / Mem `+250 MHz`)*
- **Anti-Cheat-Safe Detection Method:**
  - Poll `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)` + `Process32FirstW`/`Process32NextW` every `2000 ms` (case-insensitive match on `szExeFile`), **OR** subscribe to WMI `Win32_ProcessStartTrace` / `Win32_ProcessStopTrace`.
  - **NEVER** call `OpenProcess` on `VALORANT-Win64-Shipping.exe`, `vgc.exe`, or `cs2.exe`! Matching `PROCESSENTRY32W.szExeFile` requires zero handles to the game process and is 100% invisible to anti-cheat.
- **Profile Lifecycle:**
  1. **On Game Launch:** Snapshot current user state (thermal profile, G-Mode, GPU clocks, CPU boost, RGB preset), then apply the game profile (e.g., G-Mode ON, CPU Boost `2` Aggressive, optional NVAPI OC, competitive static RGB).
  2. **On Game Exit (with 5-second debounce for Valorant client/match transitions):** Automatically restore the exact pre-game snapshot (G-Mode OFF -> Balanced, GPU clocks -> `0` kHz stock, previous RGB & CPU boost).
