/**
 * Exact 1:1 TypeScript mirrors of `crates/gcommand-core/src/types.rs`
 * (every struct & enum uses `#[serde(rename_all = "camelCase")]`).
 */

export type ThermalTableKind = 'ustt' | 'legacy' | 'unknown';

export type ThermalMode =
  | 'balanced'
  | 'balancedPerformance'
  | 'cool'
  | 'quiet'
  | 'fullSpeed'
  | 'batterySaver'
  | 'gMode'
  | 'custom';

export type FanRole = 'cpu' | 'gpu' | 'chassis' | 'unknown';

export interface FanInfo {
  id: number;
  name: string;
  role: FanRole;
  rpm: number;
  percent: number;
  minRpm: number;
  maxRpm: number;
  boostPercent: number;
  sensorIds: number[];
}

export interface ThermalSensorInfo {
  id: number;
  name: string;
  tempC: number | null;
}

export interface ThermalCapabilities {
  supported: boolean;
  tableKind: ThermalTableKind;
  supportedModes: ThermalMode[];
  supportsGMode: boolean;
  supportsFullSpeed: boolean;
  supportsManualFanBoost: boolean;
  supportsTccOffset: boolean;
  tccMaxTempC: number | null;
  tccMaxOffsetC: number | null;
  supportsMemoryOc: boolean;
  fanCount: number;
  sensorCount: number;
}

export type RgbHardwareKind =
  | 'alienFxV4'
  | 'darfonV5'
  | 'alienFxLegacy'
  | 'singleColorEc'
  | 'none';

export interface RgbColor {
  r: number;
  g: number;
  b: number;
}

export interface RgbZoneConfig {
  zoneIds: [number, number, number, number];
  labels: [string, string, string, string];
  customRemapped: boolean;
}

export type RgbEffect =
  | { type: 'off' }
  | { type: 'static'; zones: RgbColor[] }
  | { type: 'breathing'; color: RgbColor; speed: number }
  | { type: 'pulse'; color: RgbColor; speed: number }
  | { type: 'morph'; colors: RgbColor[]; speed: number }
  | { type: 'spectrum'; speed: number }
  | { type: 'wave'; colors: RgbColor[]; speed: number }
  | { type: 'tempReactive'; low: RgbColor; mid: RgbColor; high: RgbColor };

export interface RgbState {
  enabled: boolean;
  brightness: number;
  effect: RgbEffect;
  zoneConfig: RgbZoneConfig;
}

export interface RgbDeviceCapabilities {
  hardwareKind: RgbHardwareKind;
  protocolName: string;
  vid: number | null;
  pid: number | null;
  zoneCount: number;
  supportsPerKey: boolean;
  supportsHardwareEffects: boolean;
  supportsFlashSave: boolean;
  skipWaitForBusy: boolean;
  defaultZoneIds: [number, number, number, number];
}

export interface GpuOcConfig {
  coreOffsetMhz: number;
  memOffsetMhz: number;
}

export type GpuOcTarget = GpuOcConfig;

export interface GpuOcLimits {
  coreMinMhz: number;
  coreMaxMhz: number;
  memMinMhz: number;
  memMaxMhz: number;
  driverCoreMinMhz: number | null;
  driverCoreMaxMhz: number | null;
  driverMemMinMhz: number | null;
  driverMemMaxMhz: number | null;
  voltageLocked: boolean;
}

export interface GpuCapabilities {
  gpuName: string | null;
  nvapiAvailable: boolean;
  supportsOc: boolean;
  limits: GpuOcLimits;
}

export interface GpuMetrics {
  gpuTempC: number | null;
  coreClockMhz: number | null;
  memClockMhz: number | null;
  coreUtilizationPercent: number | null;
  memUtilizationPercent: number | null;
  powerDrawWatts: number | null;
  coreOffsetMhz: number;
  memOffsetMhz: number;
  sleepingD3cold: boolean;
}

export type BiosOcStatus = 'enabled' | 'lockedInBios' | 'unsupported' | 'unknown';

export interface TccConfig {
  supported: boolean;
  maxTccC: number;
  maxOffsetC: number;
  currentOffsetC: number;
}

export interface MemoryOcStatus {
  supported: boolean;
  currentXmpProfile: number;
}

export interface BiosOcReport {
  status: BiosOcStatus;
  tcc: TccConfig;
  memoryOc: MemoryOcStatus;
  dcimSysmanAvailable: boolean;
  unlockInstructions: string[];
}

export type PowerBoostMode =
  | 'disabled'
  | 'enabled'
  | 'aggressive'
  | 'efficientEnabled'
  | 'efficientAggressive';

export type PowerPlanPreset =
  | 'powerSaver'
  | 'balanced'
  | 'highPerformance'
  | 'ultimatePerformance';

export interface OcPendingState {
  pending: boolean;
  target: GpuOcConfig;
  previous: GpuOcConfig;
  remainingSecs: number;
  timeoutSecs: number;
}

export interface OcStateSnapshot {
  gpu: GpuCapabilities;
  currentGpuOc: GpuOcConfig;
  pendingOc: OcPendingState | null;
  biosOc: BiosOcReport;
  activePowerPlan: PowerPlanPreset;
  activeCpuBoost: PowerBoostMode;
  dgpuSleeping: boolean;
  onAcPower: boolean;
}

export interface TelemetrySnapshot {
  timestampMs: number;
  cpuTempC: number | null;
  gpuTempC: number | null;
  ambientTempC: number | null;
  cpuFanRpm: number | null;
  gpuFanRpm: number | null;
  cpuFanPercent: number | null;
  gpuFanPercent: number | null;
  fans: FanInfo[];
  activeMode: ThermalMode;
  gModeActive: boolean;
  fullSpeedActive: boolean;
  tccOffsetC: number | null;
  gpuCoreClockMhz: number | null;
  gpuMemClockMhz: number | null;
  gpuUtilizationPercent: number | null;
  gpuPowerWatts: number | null;
  gpuCoreOffsetMhz: number;
  gpuMemOffsetMhz: number;
  dgpuSleeping: boolean;
  onAcPower: boolean;
  activeProfileId: string | null;
  detectedGame: string | null;
}

export interface GameProfile {
  id: string;
  name: string;
  description: string;
  builtin: boolean;
  enabled: boolean;
  executables: string[];
  thermalMode: ThermalMode;
  gMode: boolean;
  fullSpeedFans: boolean;
  tccOffsetC: number | null;
  powerPlan: PowerPlanPreset;
  cpuBoostMode: PowerBoostMode;
  gpuOc: GpuOcConfig;
  applyGpuOc: boolean;
  rgbOverride: RgbState | null;
}

export interface AwccServiceStatus {
  name: string;
  installed: boolean;
  running: boolean;
}

export interface AwccConflictReport {
  hasConflict: boolean;
  runningServices: string[];
  installedServices: AwccServiceStatus[];
  runningProcesses: string[];
  summary: string;
}

export interface HardwareCapabilities {
  isMock: boolean;
  deviceModel: string;
  biosVersion: string;
  thermal: ThermalCapabilities;
  rgb: RgbDeviceCapabilities;
  gpu: GpuCapabilities;
  biosOc: BiosOcReport;
  awccConflicts: AwccConflictReport;
}

export type SafetyAlertKind =
  | 'dirtyShutdownReset'
  | 'thermalThrottleGuard'
  | 'ocRevertedTimeout'
  | 'awccConflict'
  | 'batteryOcReset';

export interface SafetyAlert {
  kind: SafetyAlertKind;
  message: string;
  timestampMs: number;
}

export interface DiagnosticReport {
  schemaVersion: number;
  appVersion: string;
  generatedAtMs: number;
  osInfo: string;
  capabilities: HardwareCapabilities;
  telemetry: TelemetrySnapshot;
  rgbState: RgbState;
  activePowerPlan: PowerPlanPreset;
  activeCpuBoost: PowerBoostMode;
  notes: string[];
  sanitized: boolean;
}

export interface AppSettings {
  startWithWindows: boolean;
  minimizeToTrayOnClose: boolean;
  destroyWebviewOnTray: boolean;
  applyOcOnStartup: boolean;
  autoSwitchGameProfiles: boolean;
  pauseNvapiOnBattery: boolean;
  registerGKeyHotkey: boolean;
  thermalGuardGpuC: number;
  thermalGuardCpuC: number;
  thermalGuardDurationSecs: number;
  pollIntervalActiveMs: number;
  pollIntervalTrayMs: number;
}

export interface AppStatus {
  version: string;
  isMock: boolean;
  elevatedAdmin: boolean;
  vanguardSafe: boolean;
  dirtyShutdownRecovered: boolean;
  activeProfileId: string | null;
  detectedGame: string | null;
  pendingOc: OcPendingState | null;
  activeAlerts: SafetyAlert[];
  capabilities: HardwareCapabilities;
  /** Live process working-set memory in MB (optional backend field; UI falls back gracefully). */
  appMemoryMb?: number;
  /** Hard total RAM budget ceiling in MB (default 385 MB). */
  maxMemoryBudgetMb?: number;
}

export interface ProfileSwitchedEvent {
  profileId: string;
  triggerProcess: string | null;
}

export function rgbToHex(c: RgbColor): string {
  const h = (n: number) => Math.max(0, Math.min(255, Math.round(n))).toString(16).padStart(2, '0');
  return `#${h(c.r)}${h(c.g)}${h(c.b)}`.toUpperCase();
}

export function hexToRgb(hex: string): RgbColor {
  const clean = hex.trim().replace(/^#/, '');
  if (!/^[0-9a-fA-F]{6}$/.test(clean)) {
    return { r: 0, g: 212, b: 255 };
  }
  return {
    r: parseInt(clean.slice(0, 2), 16),
    g: parseInt(clean.slice(2, 4), 16),
    b: parseInt(clean.slice(4, 6), 16),
  };
}
