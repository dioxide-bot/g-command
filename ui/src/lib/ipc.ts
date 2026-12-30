import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  AppSettings,
  AppStatus,
  DiagnosticReport,
  GameProfile,
  GpuOcConfig,
  OcPendingState,
  OcStateSnapshot,
  PowerBoostMode,
  ProfileSwitchedEvent,
  RgbState,
  SafetyAlert,
  TccConfig,
  TelemetrySnapshot,
  ThermalMode,
} from '../types/ipc';
import { mockBackend, type DemoSimulationControls } from './mockBackend';

declare global {
  interface Window {
    __TAURI_INTERNALS__?: Record<string, unknown>;
  }
}

/**
 * Detect whether the UI is running inside a live Tauri v2 desktop WebView
 * or standalone in a browser (Demo Mode).
 */
export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && typeof window.__TAURI_INTERNALS__ !== 'undefined';
}

/**
 * Exact list of all 21 Tauri IPC commands bridged by G-Command.
 */
export const TAURI_COMMANDS = [
  'get_status',
  'get_telemetry',
  'set_thermal_mode',
  'set_g_mode',
  'set_fan_boost',
  'get_rgb_state',
  'apply_rgb',
  'identify_rgb_zones',
  'get_oc_state',
  'apply_gpu_oc',
  'confirm_gpu_oc',
  'reset_gpu_oc',
  'set_tcc_offset',
  'set_power_boost',
  'list_profiles',
  'save_profile',
  'delete_profile',
  'activate_profile',
  'export_diagnostics',
  'get_settings',
  'save_settings',
] as const;

export type TauriCommandName = (typeof TAURI_COMMANDS)[number];

export const ipc = {
  getStatus: async (): Promise<AppStatus> => {
    if (isTauriRuntime()) {
      return invoke<AppStatus>('get_status');
    }
    return mockBackend.getStatus();
  },

  getTelemetry: async (): Promise<TelemetrySnapshot> => {
    if (isTauriRuntime()) {
      return invoke<TelemetrySnapshot>('get_telemetry');
    }
    return mockBackend.getTelemetry();
  },

  setThermalMode: async (mode: ThermalMode): Promise<TelemetrySnapshot> => {
    if (isTauriRuntime()) {
      return invoke<TelemetrySnapshot>('set_thermal_mode', { mode });
    }
    return mockBackend.setThermalMode(mode);
  },

  setGMode: async (enabled: boolean): Promise<TelemetrySnapshot> => {
    if (isTauriRuntime()) {
      return invoke<TelemetrySnapshot>('set_g_mode', { enabled });
    }
    return mockBackend.setGMode(enabled);
  },

  setFanBoost: async (fanId: number, boostPercent: number): Promise<TelemetrySnapshot> => {
    if (isTauriRuntime()) {
      return invoke<TelemetrySnapshot>('set_fan_boost', { fanId, boostPercent });
    }
    return mockBackend.setFanBoost(fanId, boostPercent);
  },

  getRgbState: async (): Promise<RgbState> => {
    if (isTauriRuntime()) {
      return invoke<RgbState>('get_rgb_state');
    }
    return mockBackend.getRgbState();
  },

  applyRgb: async (state: RgbState): Promise<RgbState> => {
    if (isTauriRuntime()) {
      return invoke<RgbState>('apply_rgb', { state });
    }
    return mockBackend.applyRgb(state);
  },

  identifyRgbZones: async (zoneIds?: [number, number, number, number]): Promise<void> => {
    if (isTauriRuntime()) {
      return invoke<void>('identify_rgb_zones', { zoneIds: zoneIds ?? null });
    }
    mockBackend.identifyRgbZones(zoneIds);
  },

  getOcState: async (): Promise<OcStateSnapshot> => {
    if (isTauriRuntime()) {
      return invoke<OcStateSnapshot>('get_oc_state');
    }
    return mockBackend.getOcState();
  },

  applyGpuOc: async (config: GpuOcConfig): Promise<OcPendingState> => {
    if (isTauriRuntime()) {
      return invoke<OcPendingState>('apply_gpu_oc', { config });
    }
    return mockBackend.applyGpuOc(config);
  },

  confirmGpuOc: async (): Promise<GpuOcConfig> => {
    if (isTauriRuntime()) {
      return invoke<GpuOcConfig>('confirm_gpu_oc');
    }
    return mockBackend.confirmGpuOc();
  },

  resetGpuOc: async (): Promise<GpuOcConfig> => {
    if (isTauriRuntime()) {
      return invoke<GpuOcConfig>('reset_gpu_oc');
    }
    return mockBackend.resetGpuOc();
  },

  setTccOffset: async (offsetC: number): Promise<TccConfig> => {
    if (isTauriRuntime()) {
      return invoke<TccConfig>('set_tcc_offset', { offsetC });
    }
    return mockBackend.setTccOffset(offsetC);
  },

  setPowerBoost: async (mode: PowerBoostMode): Promise<PowerBoostMode> => {
    if (isTauriRuntime()) {
      return invoke<PowerBoostMode>('set_power_boost', { mode });
    }
    return mockBackend.setPowerBoost(mode);
  },

  listProfiles: async (): Promise<GameProfile[]> => {
    if (isTauriRuntime()) {
      return invoke<GameProfile[]>('list_profiles');
    }
    return mockBackend.listProfiles();
  },

  saveProfile: async (profile: GameProfile): Promise<GameProfile[]> => {
    if (isTauriRuntime()) {
      return invoke<GameProfile[]>('save_profile', { profile });
    }
    return mockBackend.saveProfile(profile);
  },

  deleteProfile: async (id: string): Promise<GameProfile[]> => {
    if (isTauriRuntime()) {
      return invoke<GameProfile[]>('delete_profile', { id });
    }
    return mockBackend.deleteProfile(id);
  },

  activateProfile: async (id: string): Promise<TelemetrySnapshot> => {
    if (isTauriRuntime()) {
      return invoke<TelemetrySnapshot>('activate_profile', { id });
    }
    return mockBackend.activateProfile(id);
  },

  exportDiagnostics: async (): Promise<DiagnosticReport> => {
    if (isTauriRuntime()) {
      return invoke<DiagnosticReport>('export_diagnostics');
    }
    return mockBackend.exportDiagnostics();
  },

  getSettings: async (): Promise<AppSettings> => {
    if (isTauriRuntime()) {
      return invoke<AppSettings>('get_settings');
    }
    return mockBackend.getSettings();
  },

  saveSettings: async (settings: AppSettings): Promise<AppSettings> => {
    if (isTauriRuntime()) {
      return invoke<AppSettings>('save_settings', { settings });
    }
    return mockBackend.saveSettings(settings);
  },

  /** Subscribe to live 1Hz Tauri push telemetry (no-op in browser mode where App polls). */
  onTelemetryUpdate: async (
    handler: (snapshot: TelemetrySnapshot) => void,
  ): Promise<UnlistenFn> => {
    if (!isTauriRuntime()) return () => {};
    return listen<TelemetrySnapshot>('telemetry://update', (e) => handler(e.payload));
  },

  onProfileSwitched: async (
    handler: (event: ProfileSwitchedEvent) => void,
  ): Promise<UnlistenFn> => {
    if (!isTauriRuntime()) return () => {};
    return listen<ProfileSwitchedEvent>('profile://switched', (e) => handler(e.payload));
  },

  onSafetyAlert: async (handler: (alert: SafetyAlert) => void): Promise<UnlistenFn> => {
    if (!isTauriRuntime()) return () => {};
    return listen<SafetyAlert>('safety://alert', (e) => handler(e.payload));
  },

  /** Access browser simulator sandbox toggles (only active in non-Tauri Browser Demo Mode). */
  demoControls: (): DemoSimulationControls | null => {
    return isTauriRuntime() ? null : mockBackend.demoControls;
  },
};
