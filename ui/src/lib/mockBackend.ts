import type {
  AppSettings,
  AppStatus,
  BiosOcStatus,
  DiagnosticReport,
  FanInfo,
  GameProfile,
  GpuOcConfig,
  GpuOcLimits,
  HardwareCapabilities,
  OcPendingState,
  OcStateSnapshot,
  PowerBoostMode,
  PowerPlanPreset,
  RgbState,
  SafetyAlert,
  TccConfig,
  TelemetrySnapshot,
  ThermalMode,
} from '../types/ipc';

const GPU_CORE_MIN = -300;
const GPU_CORE_MAX = 200;
const GPU_MEM_MIN = -500;
const GPU_MEM_MAX = 600;
const OC_TIMEOUT_SECS = 15;

const DEFAULT_UNLOCK_INSTRUCTIONS: string[] = [
  'Restart your laptop and press F2 repeatedly at the Dell logo to enter BIOS Setup.',
  'Navigate to Performance (or Advanced -> Performance Options on older G5/G15 BIOSes).',
  "Enable 'Overclocking Feature' (supported on HX CPUs with BIOS v1.2.1+).",
  "Optional: Configure 'TCC Activation Offset' (0-15°C; 10°C = 90°C cooler gaming cap).",
  "Keep 'Intel SpeedStep' and 'Intel Speed Shift Technology' Enabled for fast 1ms boost ramp in Valorant/CS2.",
  'Press F10 to Save & Exit.',
];

function clamp(v: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, v));
}

function defaultProfiles(): GameProfile[] {
  return [
    {
      id: 'valorant-competitive',
      name: 'Valorant Competitive',
      description:
        'G-Mode cooling, Aggressive CPU boost, 90°C TCC cap to prevent clock drops, optional +75 MHz GPU core',
      builtin: true,
      enabled: true,
      executables: ['VALORANT-Win64-Shipping.exe'],
      thermalMode: 'gMode',
      gMode: true,
      fullSpeedFans: false,
      tccOffsetC: 10,
      powerPlan: 'ultimatePerformance',
      cpuBoostMode: 'aggressive',
      gpuOc: { coreOffsetMhz: 75, memOffsetMhz: 0 },
      applyGpuOc: false,
      rgbOverride: {
        enabled: true,
        brightness: 90,
        effect: {
          type: 'static',
          zones: [
            { r: 255, g: 42, b: 75 },
            { r: 255, g: 42, b: 75 },
            { r: 0, g: 212, b: 255 },
            { r: 0, g: 212, b: 255 },
          ],
        },
        zoneConfig: {
          zoneIds: [8, 9, 10, 11],
          labels: ['Left', 'Center-Left', 'Center-Right', 'Numpad'],
          customRemapped: false,
        },
      },
    },
    {
      id: 'cs2-max-fps',
      name: 'CS2 Max FPS',
      description:
        'G-Mode cooling, Aggressive CPU boost, 95°C TCC cap, optional +100/+250 MHz Source 2 GPU OC',
      builtin: true,
      enabled: true,
      executables: ['cs2.exe'],
      thermalMode: 'gMode',
      gMode: true,
      fullSpeedFans: false,
      tccOffsetC: 5,
      powerPlan: 'ultimatePerformance',
      cpuBoostMode: 'aggressive',
      gpuOc: { coreOffsetMhz: 100, memOffsetMhz: 250 },
      applyGpuOc: false,
      rgbOverride: {
        enabled: true,
        brightness: 90,
        effect: {
          type: 'static',
          zones: [
            { r: 255, g: 176, b: 32 },
            { r: 255, g: 176, b: 32 },
            { r: 0, g: 212, b: 255 },
            { r: 0, g: 212, b: 255 },
          ],
        },
        zoneConfig: {
          zoneIds: [8, 9, 10, 11],
          labels: ['Left', 'Center-Left', 'Center-Right', 'Numpad'],
          customRemapped: false,
        },
      },
    },
    {
      id: 'balanced-daily',
      name: 'Balanced Daily',
      description:
        'Default everyday Dell USTT Balanced cooling, stock GPU clocks, Efficient Aggressive CPU boost',
      builtin: true,
      enabled: true,
      executables: [],
      thermalMode: 'balanced',
      gMode: false,
      fullSpeedFans: false,
      tccOffsetC: 0,
      powerPlan: 'balanced',
      cpuBoostMode: 'efficientAggressive',
      gpuOc: { coreOffsetMhz: 0, memOffsetMhz: 0 },
      applyGpuOc: false,
      rgbOverride: null,
    },
    {
      id: 'quiet-battery',
      name: 'Quiet / Battery',
      description:
        'Low-noise Quiet thermal mode, 85°C TCC cap, CPU boost disabled, dimmed lighting',
      builtin: true,
      enabled: true,
      executables: [],
      thermalMode: 'quiet',
      gMode: false,
      fullSpeedFans: false,
      tccOffsetC: 15,
      powerPlan: 'powerSaver',
      cpuBoostMode: 'disabled',
      gpuOc: { coreOffsetMhz: 0, memOffsetMhz: 0 },
      applyGpuOc: false,
      rgbOverride: {
        enabled: false,
        brightness: 0,
        effect: { type: 'off' },
        zoneConfig: {
          zoneIds: [8, 9, 10, 11],
          labels: ['Left', 'Center-Left', 'Center-Right', 'Numpad'],
          customRemapped: false,
        },
      },
    },
    {
      id: 'max-cooling',
      name: 'Max Cooling',
      description: 'Full-Speed 100% fans without G-Mode power boost, stock GPU clocks',
      builtin: true,
      enabled: true,
      executables: [],
      thermalMode: 'fullSpeed',
      gMode: false,
      fullSpeedFans: true,
      tccOffsetC: 10,
      powerPlan: 'highPerformance',
      cpuBoostMode: 'efficientAggressive',
      gpuOc: { coreOffsetMhz: 0, memOffsetMhz: 0 },
      applyGpuOc: false,
      rgbOverride: null,
    },
  ];
}

export interface DemoSimulationControls {
  setOnAcPower: (onAc: boolean) => void;
  setAwccConflict: (active: boolean) => void;
  setDirtyShutdown: (recovered: boolean) => void;
  setBiosOcStatus: (status: BiosOcStatus) => void;
  setSimulatedGame: (exe: string | null) => void;
}

class MockBackendSimulator {
  private tick = 0;
  private activeMode: ThermalMode = 'balanced';
  private gModeActive = false;
  private fullSpeedActive = false;
  private cpuFanBoost = 45;
  private gpuFanBoost = 45;
  private tccOffsetC = 5;
  private biosOcStatus: BiosOcStatus = 'enabled';
  private confirmedGpuOc: GpuOcConfig = { coreOffsetMhz: 0, memOffsetMhz: 0 };
  private activeGpuOc: GpuOcConfig = { coreOffsetMhz: 0, memOffsetMhz: 0 };
  private pendingOc: {
    target: GpuOcConfig;
    previous: GpuOcConfig;
    expiresAtMs: number;
  } | null = null;
  private powerPlan: PowerPlanPreset = 'balanced';
  private cpuBoostMode: PowerBoostMode = 'efficientAggressive';
  private onAcPower = true;
  private awccConflictActive = false;
  private dirtyShutdownRecovered = false;
  private activeProfileId: string | null = 'balanced-daily';
  private detectedGame: string | null = null;
  private alerts: SafetyAlert[] = [];

  private rgbState: RgbState = {
    enabled: true,
    brightness: 85,
    effect: {
      type: 'static',
      zones: [
        { r: 0, g: 212, b: 255 },
        { r: 0, g: 212, b: 255 },
        { r: 0, g: 212, b: 255 },
        { r: 0, g: 212, b: 255 },
      ],
    },
    zoneConfig: {
      zoneIds: [8, 9, 10, 11],
      labels: ['Left', 'Center-Left', 'Center-Right', 'Numpad'],
      customRemapped: false,
    },
  };

  private profiles: GameProfile[] = defaultProfiles();

  private settings: AppSettings = {
    startWithWindows: false,
    minimizeToTrayOnClose: true,
    destroyWebviewOnTray: true,
    applyOcOnStartup: false,
    autoSwitchGameProfiles: true,
    pauseNvapiOnBattery: true,
    registerGKeyHotkey: true,
    thermalGuardGpuC: 87,
    thermalGuardCpuC: 98,
    thermalGuardDurationSecs: 10,
    pollIntervalActiveMs: 1000,
    pollIntervalTrayMs: 4000,
  };

  private readonly gpuLimits: GpuOcLimits = {
    coreMinMhz: -250,
    coreMaxMhz: 200,
    memMinMhz: -500,
    memMaxMhz: 600,
    driverCoreMinMhz: -250,
    driverCoreMaxMhz: 250,
    driverMemMinMhz: -500,
    driverMemMaxMhz: 1000,
    voltageLocked: true,
  };

  private syncPendingTimer(): OcPendingState | null {
    if (!this.pendingOc) return null;
    const now = Date.now();
    const remMs = this.pendingOc.expiresAtMs - now;
    if (remMs <= 0) {
      // Auto-revert on timeout
      this.activeGpuOc = { ...this.pendingOc.previous };
      this.pendingOc = null;
      this.alerts = [
        {
          kind: 'ocRevertedTimeout',
          message: 'Unconfirmed GPU overclock timed out after 15s and was safely reverted.',
          timestampMs: now,
        },
        ...this.alerts.filter((a) => a.kind !== 'ocRevertedTimeout'),
      ];
      return null;
    }
    return {
      pending: true,
      target: { ...this.pendingOc.target },
      previous: { ...this.pendingOc.previous },
      remainingSecs: Math.ceil(remMs / 1000),
      timeoutSecs: OC_TIMEOUT_SECS,
    };
  }

  private buildCapabilities(): HardwareCapabilities {
    const runningServices = this.awccConflictActive
      ? ['AWCCService', 'DellTechHub']
      : [];
    const runningProcesses = this.awccConflictActive
      ? ['AWCC.Background.Server.exe', 'AlienFXSubAgent.exe']
      : [];

    return {
      isMock: true,
      deviceModel: 'Dell G15 5530',
      biosVersion: '1.18.0',
      thermal: {
        supported: true,
        tableKind: 'ustt',
        supportedModes: [
          'balanced',
          'balancedPerformance',
          'cool',
          'quiet',
          'fullSpeed',
          'batterySaver',
          'gMode',
          'custom',
        ],
        supportsGMode: true,
        supportsFullSpeed: true,
        supportsManualFanBoost: true,
        supportsTccOffset: true,
        tccMaxTempC: 100,
        tccMaxOffsetC: 15,
        supportsMemoryOc: true,
        fanCount: 2,
        sensorCount: 3,
      },
      rgb: {
        hardwareKind: 'alienFxV4',
        protocolName: 'AlienFX V4 (34-byte Output Report)',
        vid: 0x187c,
        pid: 0x0551,
        zoneCount: 4,
        supportsPerKey: false,
        supportsHardwareEffects: true,
        supportsFlashSave: true,
        skipWaitForBusy: true,
        defaultZoneIds: [8, 9, 10, 11],
      },
      gpu: {
        gpuName: 'NVIDIA GeForce RTX 4060 Laptop GPU',
        nvapiAvailable: true,
        supportsOc: true,
        limits: { ...this.gpuLimits },
      },
      biosOc: {
        status: this.biosOcStatus,
        tcc: {
          supported: true,
          maxTccC: 100,
          maxOffsetC: 15,
          currentOffsetC: this.tccOffsetC,
        },
        memoryOc: {
          supported: true,
          currentXmpProfile: 0,
        },
        dcimSysmanAvailable: false,
        unlockInstructions: [...DEFAULT_UNLOCK_INSTRUCTIONS],
      },
      awccConflicts: {
        hasConflict: this.awccConflictActive,
        runningServices,
        installedServices: [
          { name: 'AWCCService', installed: this.awccConflictActive, running: this.awccConflictActive },
          { name: 'DellTechHub', installed: this.awccConflictActive, running: this.awccConflictActive },
          { name: 'DellClientManagementService', installed: false, running: false },
        ],
        runningProcesses,
        summary: this.awccConflictActive
          ? 'Detected running Dell AWCC services (AWCCService, DellTechHub) which may overwrite fan curves and RGB lighting.'
          : 'No conflicting Dell AWCC services are currently running.',
      },
    };
  }

  getStatus(): AppStatus {
    const pendingOc = this.syncPendingTimer();
    const simulatedRamMb = this.settings.destroyWebviewOnTray ? 12 : 94;
    return {
      version: '0.1.0',
      isMock: true,
      elevatedAdmin: true,
      vanguardSafe: true,
      dirtyShutdownRecovered: this.dirtyShutdownRecovered,
      activeProfileId: this.activeProfileId,
      detectedGame: this.detectedGame,
      pendingOc,
      activeAlerts: this.alerts.slice(0, 10),
      capabilities: this.buildCapabilities(),
      appMemoryMb: simulatedRamMb,
      maxMemoryBudgetMb: 385,
    };
  }

  getTelemetry(): TelemetrySnapshot {
    this.syncPendingTimer();
    this.tick += 1;

    const phase = (this.tick % 16) / 16;
    const wave = Math.sin(phase * Math.PI * 2);
    const rpmRipple = Math.round(wave * 42);

    let baseCpuC = 70;
    let baseGpuC = 64;
    let baseCpuPct = 52;
    let baseGpuPct = 54;
    let baseGpuW = 84;
    let baseCoreMhz = 2280;
    let baseGpuUtil = 62;

    if (this.gModeActive || this.activeMode === 'gMode') {
      baseCpuC = 76;
      baseGpuC = 68;
      baseCpuPct = 98;
      baseGpuPct = 100;
      baseGpuW = 115;
      baseCoreMhz = 2490;
      baseGpuUtil = 94;
    } else if (this.fullSpeedActive || this.activeMode === 'fullSpeed') {
      baseCpuC = 66;
      baseGpuC = 59;
      baseCpuPct = 100;
      baseGpuPct = 100;
      baseGpuW = 92;
      baseCoreMhz = 2340;
      baseGpuUtil = 78;
    } else if (this.activeMode === 'balancedPerformance') {
      baseCpuC = 78;
      baseGpuC = 71;
      baseCpuPct = 72;
      baseGpuPct = 74;
      baseGpuW = 102;
      baseCoreMhz = 2415;
      baseGpuUtil = 84;
    } else if (this.activeMode === 'cool') {
      baseCpuC = 64;
      baseGpuC = 60;
      baseCpuPct = 68;
      baseGpuPct = 70;
      baseGpuW = 76;
      baseCoreMhz = 2205;
      baseGpuUtil = 55;
    } else if (this.activeMode === 'quiet') {
      baseCpuC = 73;
      baseGpuC = 67;
      baseCpuPct = 32;
      baseGpuPct = 34;
      baseGpuW = 58;
      baseCoreMhz = 1980;
      baseGpuUtil = 40;
    } else if (this.activeMode === 'batterySaver') {
      baseCpuC = 54;
      baseGpuC = 48;
      baseCpuPct = 24;
      baseGpuPct = 24;
      baseGpuW = 35;
      baseCoreMhz = 1650;
      baseGpuUtil = 18;
    } else if (this.activeMode === 'custom') {
      const avgBoost = (this.cpuFanBoost + this.gpuFanBoost) / 2;
      const delta = (avgBoost - 50) * 0.22;
      baseCpuC = clamp(73 - delta, 52, 91);
      baseGpuC = clamp(66 - delta, 48, 86);
      baseCpuPct = Math.max(20, this.cpuFanBoost);
      baseGpuPct = Math.max(20, this.gpuFanBoost);
      baseGpuW = 88;
      baseCoreMhz = 2310;
      baseGpuUtil = 68;
    }

    if (this.detectedGame) {
      baseCpuC += 4;
      baseGpuC += 4;
      baseGpuUtil = Math.min(99, baseGpuUtil + 16);
    }

    const coreOc = this.activeGpuOc.coreOffsetMhz;
    const memOc = this.activeGpuOc.memOffsetMhz;
    const ocTempDelta = Math.max(0, coreOc) * 0.025 + Math.max(0, memOc) * 0.006;
    const ocPowerDelta = Math.max(0, coreOc) * 0.05 + Math.max(0, memOc) * 0.012;

    const tccCap = 100 - this.tccOffsetC;
    const cpuTempC = Number(clamp(Math.min(baseCpuC + wave * 1.4, tccCap), 38, 100).toFixed(1));
    const dgpuSleeping = !this.onAcPower && this.settings.pauseNvapiOnBattery && !this.detectedGame;

    const gpuTempC = dgpuSleeping
      ? null
      : Number(clamp(baseGpuC + ocTempDelta + wave * 1.1, 35, 94).toFixed(1));
    const ambientTempC = Number(clamp(37 + (cpuTempC - 60) * 0.14, 32, 54).toFixed(1));

    const calcRpm = (minRpm: number, maxRpm: number, pct: number) =>
      clamp(Math.round(minRpm + ((maxRpm - minRpm) * pct) / 100 + rpmRipple), minRpm, maxRpm + 150);

    const cpuFanRpm = calcRpm(1800, 5200, baseCpuPct);
    const gpuFanRpm = calcRpm(1800, 5400, baseGpuPct);

    const fans: FanInfo[] = [
      {
        id: 0x32,
        name: 'CPU Fan',
        role: 'cpu',
        rpm: cpuFanRpm,
        percent: baseCpuPct,
        minRpm: 1800,
        maxRpm: 5200,
        boostPercent: this.activeMode === 'custom' ? this.cpuFanBoost : baseCpuPct,
        sensorIds: [0x01],
      },
      {
        id: 0x33,
        name: 'GPU Fan',
        role: 'gpu',
        rpm: gpuFanRpm,
        percent: baseGpuPct,
        minRpm: 1800,
        maxRpm: 5400,
        boostPercent: this.activeMode === 'custom' ? this.gpuFanBoost : baseGpuPct,
        sensorIds: [0x06],
      },
    ];

    return {
      timestampMs: Date.now(),
      cpuTempC,
      gpuTempC,
      ambientTempC,
      cpuFanRpm,
      gpuFanRpm,
      cpuFanPercent: baseCpuPct,
      gpuFanPercent: baseGpuPct,
      fans,
      activeMode: this.activeMode,
      gModeActive: this.gModeActive,
      fullSpeedActive: this.fullSpeedActive,
      tccOffsetC: this.tccOffsetC,
      gpuCoreClockMhz: dgpuSleeping ? null : Math.max(600, baseCoreMhz + coreOc),
      gpuMemClockMhz: dgpuSleeping ? null : Math.max(4000, 8000 + memOc),
      gpuUtilizationPercent: dgpuSleeping ? null : clamp(Math.round(baseGpuUtil + wave * 3), 0, 100),
      gpuPowerWatts: dgpuSleeping ? null : Number(clamp(baseGpuW + ocPowerDelta + wave * 2.2, 15, 140).toFixed(1)),
      gpuCoreOffsetMhz: coreOc,
      gpuMemOffsetMhz: memOc,
      dgpuSleeping,
      onAcPower: this.onAcPower,
      activeProfileId: this.activeProfileId,
      detectedGame: this.detectedGame,
    };
  }

  setThermalMode(mode: ThermalMode): TelemetrySnapshot {
    this.activeMode = mode;
    this.gModeActive = mode === 'gMode';
    this.fullSpeedActive = mode === 'fullSpeed';
    return this.getTelemetry();
  }

  setGMode(enabled: boolean): TelemetrySnapshot {
    this.gModeActive = enabled;
    if (enabled) {
      this.activeMode = 'gMode';
      this.fullSpeedActive = false;
    } else if (this.activeMode === 'gMode') {
      this.activeMode = 'balanced';
    }
    return this.getTelemetry();
  }

  setFanBoost(fanId: number, boostPercent: number): TelemetrySnapshot {
    const clamped = clamp(Math.round(boostPercent), 0, 100);
    this.activeMode = 'custom';
    this.gModeActive = false;
    this.fullSpeedActive = false;
    if (fanId === 0x33 || fanId === 1) {
      this.gpuFanBoost = clamped;
    } else {
      this.cpuFanBoost = clamped;
    }
    return this.getTelemetry();
  }

  getRgbState(): RgbState {
    return structuredClone(this.rgbState);
  }

  applyRgb(state: RgbState): RgbState {
    this.rgbState = structuredClone({
      ...state,
      brightness: clamp(Math.round(state.brightness), 0, 100),
    });
    return this.getRgbState();
  }

  identifyRgbZones(_zoneIds?: [number, number, number, number]): void {
    // Hardware test pulse acknowledged in mock simulator
  }

  getOcState(): OcStateSnapshot {
    const pendingOc = this.syncPendingTimer();
    const caps = this.buildCapabilities();
    const dgpuSleeping = !this.onAcPower && this.settings.pauseNvapiOnBattery && !this.detectedGame;
    return {
      gpu: caps.gpu,
      currentGpuOc: { ...this.activeGpuOc },
      pendingOc,
      biosOc: caps.biosOc,
      activePowerPlan: this.powerPlan,
      activeCpuBoost: this.cpuBoostMode,
      dgpuSleeping,
      onAcPower: this.onAcPower,
    };
  }

  applyGpuOc(config: GpuOcConfig): OcPendingState {
    const clamped: GpuOcConfig = {
      coreOffsetMhz: clamp(Math.round(config.coreOffsetMhz), Math.max(GPU_CORE_MIN, this.gpuLimits.coreMinMhz), Math.min(GPU_CORE_MAX, this.gpuLimits.coreMaxMhz)),
      memOffsetMhz: clamp(Math.round(config.memOffsetMhz), Math.max(GPU_MEM_MIN, this.gpuLimits.memMinMhz), Math.min(GPU_MEM_MAX, this.gpuLimits.memMaxMhz)),
    };
    const previous = { ...this.confirmedGpuOc };

    if (clamped.coreOffsetMhz === 0 && clamped.memOffsetMhz === 0) {
      this.activeGpuOc = { coreOffsetMhz: 0, memOffsetMhz: 0 };
      this.confirmedGpuOc = { coreOffsetMhz: 0, memOffsetMhz: 0 };
      this.pendingOc = null;
      return {
        pending: false,
        target: clamped,
        previous,
        remainingSecs: 0,
        timeoutSecs: OC_TIMEOUT_SECS,
      };
    }

    this.activeGpuOc = clamped;
    this.pendingOc = {
      target: clamped,
      previous,
      expiresAtMs: Date.now() + OC_TIMEOUT_SECS * 1000,
    };

    return {
      pending: true,
      target: { ...clamped },
      previous,
      remainingSecs: OC_TIMEOUT_SECS,
      timeoutSecs: OC_TIMEOUT_SECS,
    };
  }

  confirmGpuOc(): GpuOcConfig {
    const pending = this.syncPendingTimer();
    if (pending && this.pendingOc) {
      this.confirmedGpuOc = { ...this.pendingOc.target };
      this.activeGpuOc = { ...this.pendingOc.target };
      this.pendingOc = null;
    }
    return { ...this.confirmedGpuOc };
  }

  resetGpuOc(): GpuOcConfig {
    this.pendingOc = null;
    this.confirmedGpuOc = { coreOffsetMhz: 0, memOffsetMhz: 0 };
    this.activeGpuOc = { coreOffsetMhz: 0, memOffsetMhz: 0 };
    return { ...this.confirmedGpuOc };
  }

  setTccOffset(offsetC: number): TccConfig {
    this.tccOffsetC = clamp(Math.round(offsetC), 0, 15);
    return {
      supported: true,
      maxTccC: 100,
      maxOffsetC: 15,
      currentOffsetC: this.tccOffsetC,
    };
  }

  setPowerBoost(mode: PowerBoostMode): PowerBoostMode {
    this.cpuBoostMode = mode;
    return this.cpuBoostMode;
  }

  listProfiles(): GameProfile[] {
    return structuredClone(this.profiles);
  }

  saveProfile(profile: GameProfile): GameProfile[] {
    const sanitized: GameProfile = {
      ...structuredClone(profile),
      gpuOc: {
        coreOffsetMhz: clamp(profile.gpuOc.coreOffsetMhz, GPU_CORE_MIN, GPU_CORE_MAX),
        memOffsetMhz: clamp(profile.gpuOc.memOffsetMhz, GPU_MEM_MIN, GPU_MEM_MAX),
      },
      tccOffsetC: profile.tccOffsetC !== null ? clamp(profile.tccOffsetC, 0, 15) : null,
    };
    const idx = this.profiles.findIndex((p) => p.id === sanitized.id);
    if (idx >= 0) {
      sanitized.builtin = this.profiles[idx].builtin;
      this.profiles[idx] = sanitized;
    } else {
      sanitized.builtin = false;
      this.profiles.push(sanitized);
    }
    return this.listProfiles();
  }

  deleteProfile(id: string): GameProfile[] {
    const existing = this.profiles.find((p) => p.id === id);
    if (existing && !existing.builtin) {
      this.profiles = this.profiles.filter((p) => p.id !== id);
      if (this.activeProfileId === id) {
        this.activeProfileId = 'balanced-daily';
      }
    }
    return this.listProfiles();
  }

  activateProfile(id: string): TelemetrySnapshot {
    const profile = this.profiles.find((p) => p.id === id);
    if (!profile) {
      return this.getTelemetry();
    }
    this.activeProfileId = profile.id;
    this.activeMode = profile.thermalMode;
    this.gModeActive = profile.gMode || profile.thermalMode === 'gMode';
    this.fullSpeedActive = profile.fullSpeedFans || profile.thermalMode === 'fullSpeed';
    if (profile.tccOffsetC !== null) {
      this.tccOffsetC = clamp(profile.tccOffsetC, 0, 15);
    }
    this.powerPlan = profile.powerPlan;
    this.cpuBoostMode = profile.cpuBoostMode;
    if (profile.applyGpuOc && this.onAcPower) {
      this.confirmedGpuOc = { ...profile.gpuOc };
      this.activeGpuOc = { ...profile.gpuOc };
      this.pendingOc = null;
    } else if (!profile.applyGpuOc) {
      this.confirmedGpuOc = { coreOffsetMhz: 0, memOffsetMhz: 0 };
      this.activeGpuOc = { coreOffsetMhz: 0, memOffsetMhz: 0 };
      this.pendingOc = null;
    }
    if (profile.rgbOverride) {
      this.rgbState = structuredClone(profile.rgbOverride);
    }
    return this.getTelemetry();
  }

  exportDiagnostics(): DiagnosticReport {
    return {
      schemaVersion: 1,
      appVersion: '0.1.0',
      generatedAtMs: Date.now(),
      osInfo: 'Windows 11 x64 (Browser Demo Simulator)',
      capabilities: this.buildCapabilities(),
      telemetry: this.getTelemetry(),
      rgbState: this.getRgbState(),
      activePowerPlan: this.powerPlan,
      activeCpuBoost: this.cpuBoostMode,
      notes: [
        'Running in Browser Demo Simulator mode (Dell G15 5530 + RTX 4060).',
        'PII sanitization verified: Windows username, hostname, and Dell Service Tag are stripped.',
        'Anti-cheat compliance: 100% ring-3 user-mode (wmiacpi.sys, hidclass.sys, nvapi64.dll, PowrProf.dll).',
      ],
      sanitized: true,
    };
  }

  getSettings(): AppSettings {
    return { ...this.settings };
  }

  saveSettings(settings: AppSettings): AppSettings {
    this.settings = {
      ...settings,
      thermalGuardGpuC: clamp(settings.thermalGuardGpuC, 75, 92),
      thermalGuardCpuC: clamp(settings.thermalGuardCpuC, 85, 102),
      thermalGuardDurationSecs: clamp(settings.thermalGuardDurationSecs, 3, 60),
    };
    return this.getSettings();
  }

  // --- Interactive Browser Demo Controls ---
  readonly demoControls: DemoSimulationControls = {
    setOnAcPower: (onAc: boolean) => {
      this.onAcPower = onAc;
      if (!onAc && (this.activeGpuOc.coreOffsetMhz !== 0 || this.activeGpuOc.memOffsetMhz !== 0)) {
        this.resetGpuOc();
        this.alerts = [
          {
            kind: 'batteryOcReset',
            message: 'Switched to DC battery power — GPU overclock automatically reverted to 0 MHz stock.',
            timestampMs: Date.now(),
          },
          ...this.alerts.filter((a) => a.kind !== 'batteryOcReset'),
        ];
      }
    },
    setAwccConflict: (active: boolean) => {
      this.awccConflictActive = active;
    },
    setDirtyShutdown: (recovered: boolean) => {
      this.dirtyShutdownRecovered = recovered;
      if (recovered) {
        this.resetGpuOc();
      }
    },
    setBiosOcStatus: (status: BiosOcStatus) => {
      this.biosOcStatus = status;
    },
    setSimulatedGame: (exe: string | null) => {
      this.detectedGame = exe;
      if (exe && this.settings.autoSwitchGameProfiles) {
        const match = this.profiles.find(
          (p) => p.enabled && p.executables.some((e) => e.toLowerCase() === exe.toLowerCase()),
        );
        if (match) {
          this.activateProfile(match.id);
        }
      } else if (!exe && this.settings.autoSwitchGameProfiles) {
        this.activateProfile('balanced-daily');
      }
    },
  };
}

export const mockBackend = new MockBackendSimulator();
