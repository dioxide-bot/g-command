import React, { useCallback, useEffect, useState } from 'react';
import {
  Activity,
  BatteryCharging,
  Cpu,
  Fan,
  Flame,
  Gamepad2,
  Gauge,
  Keyboard,
  Moon,
  ShieldCheck,
  SlidersHorizontal,
  Thermometer,
  Wrench,
} from 'lucide-react';
import type {
  AppSettings,
  AppStatus,
  DiagnosticReport,
  GameProfile,
  GpuOcConfig,
  OcPendingState,
  OcStateSnapshot,
  PowerBoostMode,
  RgbState,
  TelemetrySnapshot,
  ThermalMode,
} from './types/ipc';
import { ipc, isTauriRuntime } from './lib/ipc';
import { CommandDeck, type TelemetryHistory } from './pages/CommandDeck';
import { KeyboardRgb } from './pages/KeyboardRgb';
import { OverclockBios } from './pages/OverclockBios';
import { GameProfiles } from './pages/GameProfiles';
import { DiagnosticsSettings } from './pages/DiagnosticsSettings';

type NavTab = 'command' | 'rgb' | 'overclock' | 'profiles' | 'diagnostics';

const NAV_ITEMS: { id: NavTab; label: string; icon: React.ComponentType<{ className?: string }> }[] = [
  { id: 'command', label: 'Command Deck', icon: Activity },
  { id: 'rgb', label: 'Keyboard RGB', icon: Keyboard },
  { id: 'overclock', label: 'Overclock & BIOS', icon: SlidersHorizontal },
  { id: 'profiles', label: 'Game Profiles', icon: Gamepad2 },
  { id: 'diagnostics', label: 'Diagnostics', icon: Wrench },
];

const HISTORY_LENGTH = 28;

function appendHistory(prev: number[], next: number): number[] {
  const arr = [...prev, next];
  return arr.length > HISTORY_LENGTH ? arr.slice(arr.length - HISTORY_LENGTH) : arr;
}

export const App: React.FC = () => {
  const [activeTab, setActiveTab] = useState<NavTab>('command');
  const [status, setStatus] = useState<AppStatus | null>(null);
  const [telemetry, setTelemetry] = useState<TelemetrySnapshot | null>(null);
  const [rgbState, setRgbState] = useState<RgbState | null>(null);
  const [ocState, setOcState] = useState<OcStateSnapshot | null>(null);
  const [profiles, setProfiles] = useState<GameProfile[]>([]);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [awccDismissed, setAwccDismissed] = useState(false);
  const [errorBanner, setErrorBanner] = useState<string | null>(null);
  const [history, setHistory] = useState<TelemetryHistory>({
    cpuTemp: [69, 70, 71, 70, 71],
    gpuTemp: [63, 64, 65, 64, 65],
    cpuFanRpm: [3450, 3510, 3540, 3520, 3550],
    gpuClock: [2265, 2280, 2280, 2295, 2280],
  });

  const pushTelemetry = useCallback((snap: TelemetrySnapshot) => {
    setTelemetry(snap);
    setHistory((prev) => ({
      cpuTemp:
        snap.cpuTempC !== null ? appendHistory(prev.cpuTemp, snap.cpuTempC) : prev.cpuTemp,
      gpuTemp:
        snap.gpuTempC !== null ? appendHistory(prev.gpuTemp, snap.gpuTempC) : prev.gpuTemp,
      cpuFanRpm:
        snap.cpuFanRpm !== null
          ? appendHistory(prev.cpuFanRpm, snap.cpuFanRpm)
          : prev.cpuFanRpm,
      gpuClock:
        snap.gpuCoreClockMhz !== null
          ? appendHistory(prev.gpuClock, snap.gpuCoreClockMhz)
          : prev.gpuClock,
    }));
  }, []);

  const refreshAll = useCallback(async () => {
    try {
      const [st, tel, rgb, oc, profs, sets] = await Promise.all([
        ipc.getStatus(),
        ipc.getTelemetry(),
        ipc.getRgbState(),
        ipc.getOcState(),
        ipc.listProfiles(),
        ipc.getSettings(),
      ]);
      setStatus(st);
      pushTelemetry(tel);
      setRgbState(rgb);
      setOcState(oc);
      setProfiles(profs);
      setSettings(sets);
      setErrorBanner(null);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : String(err));
    }
  }, [pushTelemetry]);

  useEffect(() => {
    void refreshAll();
  }, [refreshAll]);

  // 1 Hz telemetry loop + Tauri event subscriptions
  useEffect(() => {
    let active = true;
    const unlisteners: Array<() => void> = [];

    if (isTauriRuntime()) {
      void ipc.onTelemetryUpdate((snap) => {
        if (active) pushTelemetry(snap);
      }).then((fn) => unlisteners.push(fn));

      void ipc.onProfileSwitched(() => {
        if (active) void refreshAll();
      }).then((fn) => unlisteners.push(fn));

      void ipc.onSafetyAlert(() => {
        if (active) void refreshAll();
      }).then((fn) => unlisteners.push(fn));
    }

    const pollMs = settings?.pollIntervalActiveMs ?? 1000;
    const interval = window.setInterval(async () => {
      if (!active) return;
      try {
        const snap = await ipc.getTelemetry();
        if (active) pushTelemetry(snap);
      } catch {
        // Keep last valid telemetry frame on transient polling failure
      }
    }, Math.max(500, pollMs));

    return () => {
      active = false;
      window.clearInterval(interval);
      unlisteners.forEach((fn) => fn());
    };
  }, [pushTelemetry, refreshAll, settings?.pollIntervalActiveMs]);

  const handleToggleGMode = async (enabled: boolean) => {
    const snap = await ipc.setGMode(enabled);
    pushTelemetry(snap);
  };

  const handleSelectThermalMode = async (mode: ThermalMode) => {
    const snap = await ipc.setThermalMode(mode);
    pushTelemetry(snap);
  };

  const handleSetFanBoost = async (fanId: number, boostPercent: number) => {
    const snap = await ipc.setFanBoost(fanId, boostPercent);
    pushTelemetry(snap);
  };

  const handleApplyRgb = async (next: RgbState) => {
    const saved = await ipc.applyRgb(next);
    setRgbState(saved);
  };

  const handleIdentifyZones = async (zoneIds: [number, number, number, number]) => {
    await ipc.identifyRgbZones(zoneIds);
  };

  const handleApplyGpuOc = async (config: GpuOcConfig): Promise<OcPendingState> => {
    const pending = await ipc.applyGpuOc(config);
    const [oc, snap] = await Promise.all([ipc.getOcState(), ipc.getTelemetry()]);
    setOcState(oc);
    pushTelemetry(snap);
    return pending;
  };

  const handleConfirmGpuOc = async (): Promise<GpuOcConfig> => {
    const confirmed = await ipc.confirmGpuOc();
    const [oc, snap] = await Promise.all([ipc.getOcState(), ipc.getTelemetry()]);
    setOcState(oc);
    pushTelemetry(snap);
    return confirmed;
  };

  const handleResetGpuOc = async (): Promise<GpuOcConfig> => {
    const reset = await ipc.resetGpuOc();
    const [oc, snap] = await Promise.all([ipc.getOcState(), ipc.getTelemetry()]);
    setOcState(oc);
    pushTelemetry(snap);
    return reset;
  };

  const handleSetTccOffset = async (offsetC: number) => {
    await ipc.setTccOffset(offsetC);
    const [oc, snap] = await Promise.all([ipc.getOcState(), ipc.getTelemetry()]);
    setOcState(oc);
    pushTelemetry(snap);
  };

  const handleSetPowerBoost = async (mode: PowerBoostMode) => {
    await ipc.setPowerBoost(mode);
    const oc = await ipc.getOcState();
    setOcState(oc);
  };

  const handleSaveProfile = async (profile: GameProfile) => {
    const list = await ipc.saveProfile(profile);
    setProfiles(list);
  };

  const handleDeleteProfile = async (id: string) => {
    const list = await ipc.deleteProfile(id);
    setProfiles(list);
  };

  const handleActivateProfile = async (id: string) => {
    const snap = await ipc.activateProfile(id);
    pushTelemetry(snap);
    const [rgb, oc, st] = await Promise.all([
      ipc.getRgbState(),
      ipc.getOcState(),
      ipc.getStatus(),
    ]);
    setRgbState(rgb);
    setOcState(oc);
    setStatus(st);
  };

  const handleSaveSettings = async (next: AppSettings) => {
    const saved = await ipc.saveSettings(next);
    setSettings(saved);
    const st = await ipc.getStatus();
    setStatus(st);
  };

  const handleExportDiagnostics = async (): Promise<DiagnosticReport> => {
    return ipc.exportDiagnostics();
  };

  const demo = ipc.demoControls();

  if (!status || !telemetry || !rgbState || !ocState || !settings) {
    return (
      <div className="min-h-screen bg-[#090C11] text-[#EEF2F8] flex items-center justify-center font-mono text-xs tracking-wider uppercase">
        Initializing G-Command Hardware Telemetry...
      </div>
    );
  }

  const gModeActive = telemetry.gModeActive || telemetry.activeMode === 'gMode';

  return (
    <div className="min-h-screen bg-[#090C11] text-[#EEF2F8] flex">
      {/* Left Navigation Sidebar */}
      <aside className="w-56 shrink-0 bg-[#0D111A] border-r border-[#1E2738] flex flex-col justify-between">
        <div>
          {/* Brand Header */}
          <div className="h-14 px-4 border-b border-[#1E2738] flex items-center justify-between">
            <div className="flex items-center gap-2.5">
              <div className="w-7 h-7 rounded-sm bg-[#00D4FF]/15 border border-[#00D4FF]/50 flex items-center justify-center">
                <span className="font-mono font-bold text-xs text-[#00D4FF]">G</span>
              </div>
              <div>
                <div className="text-xs font-bold tracking-widest uppercase text-[#EEF2F8]">
                  G-COMMAND
                </div>
                <div className="text-[10px] font-mono text-[#5A677D]">
                  v{status.version} · {status.isMock ? 'DEMO' : 'LIVE'}
                </div>
              </div>
            </div>
          </div>

          {/* 5 Focused Navigation Views */}
          <nav className="p-2.5 space-y-1" aria-label="Primary Navigation">
            {NAV_ITEMS.map((item) => {
              const Icon = item.icon;
              const isActive = activeTab === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setActiveTab(item.id)}
                  className={`w-full flex items-center gap-2.5 px-3 py-2.5 rounded text-xs font-medium transition-colors border ${
                    isActive
                      ? 'bg-[#111621] border-[#00D4FF]/45 text-[#00D4FF]'
                      : 'border-transparent text-[#8E9BB0] hover:text-[#EEF2F8] hover:bg-[#111621]/60'
                  }`}
                >
                  <Icon className="w-4 h-4 shrink-0" />
                  <span>{item.label}</span>
                  {item.id === 'diagnostics' && status.dirtyShutdownRecovered && (
                    <span className="ml-auto w-2 h-2 rounded-full bg-[#FF3B5C]" />
                  )}
                </button>
              );
            })}
          </nav>
        </div>

        {/* Bottom Hardware & Power Footer */}
        <div className="p-3 border-t border-[#1E2738] space-y-2.5 text-[11px]">
          <div className="bg-[#111621] border border-[#1E2738] rounded p-2.5 space-y-1.5">
            <div className="font-semibold text-[#EEF2F8] truncate">
              {status.capabilities.deviceModel}
            </div>
            <div className="text-[10px] font-mono text-[#8E9BB0] truncate">
              {status.capabilities.gpu.gpuName ?? 'Integrated Graphics'}
            </div>
            <div className="flex items-center justify-between text-[10px] font-mono tabular-nums text-[#8E9BB0]">
              <span>APP RAM</span>
              <span className="text-[#10B981]">
                {status.appMemoryMb ?? (settings.destroyWebviewOnTray ? 12 : 94)} MB /{' '}
                {status.maxMemoryBudgetMb ?? 385} MB
              </span>
            </div>
            <div className="flex items-center justify-between pt-1 border-t border-[#1E2738]">
              <span className="inline-flex items-center gap-1 text-[10px] font-mono text-[#10B981]">
                <ShieldCheck className="w-3 h-3" /> Vanguard Safe
              </span>
              {demo && (
                <button
                  type="button"
                  onClick={async () => {
                    demo.setOnAcPower(!telemetry.onAcPower);
                    await refreshAll();
                  }}
                  title="Toggle AC / Battery simulation in Browser Demo Mode"
                  className="text-[10px] font-mono text-[#00D4FF] hover:underline"
                >
                  {telemetry.onAcPower ? 'AC' : 'DC'}
                </button>
              )}
            </div>
          </div>
        </div>
      </aside>

      {/* Main Content Shell */}
      <div className="flex-1 min-w-0 flex flex-col">
        {/* Persistent Top Telemetry Strip */}
        <header className="h-14 shrink-0 bg-[#111621] border-b border-[#1E2738] px-5 flex items-center justify-between gap-4 overflow-x-auto">
          <div className="flex items-center gap-5 font-mono text-xs tabular-nums shrink-0">
            <div className="flex items-center gap-1.5">
              <Cpu className="w-3.5 h-3.5 text-[#00D4FF]" />
              <span className="text-[#5A677D]">CPU</span>
              <span
                className={`font-semibold ${
                  (telemetry.cpuTempC ?? 0) >= 88
                    ? 'text-[#FF3B5C]'
                    : (telemetry.cpuTempC ?? 0) >= 80
                      ? 'text-[#FFB020]'
                      : 'text-[#EEF2F8]'
                }`}
              >
                {telemetry.cpuTempC !== null ? `${telemetry.cpuTempC.toFixed(0)}°C` : '--'}
              </span>
            </div>

            <div className="flex items-center gap-1.5">
              {telemetry.dgpuSleeping ? (
                <Moon className="w-3.5 h-3.5 text-[#00D4FF]" />
              ) : (
                <Thermometer className="w-3.5 h-3.5 text-[#00D4FF]" />
              )}
              <span className="text-[#5A677D]">GPU</span>
              <span className="font-semibold text-[#EEF2F8]">
                {telemetry.dgpuSleeping
                  ? 'D3cold'
                  : telemetry.gpuTempC !== null
                    ? `${telemetry.gpuTempC.toFixed(0)}°C`
                    : '--'}
              </span>
            </div>

            <div className="hidden sm:flex items-center gap-1.5">
              <Fan className="w-3.5 h-3.5 text-[#8E9BB0]" />
              <span className="text-[#EEF2F8]">
                {telemetry.cpuFanRpm ?? '--'} / {telemetry.gpuFanRpm ?? '--'}
              </span>
              <span className="text-[#5A677D]">RPM</span>
            </div>

            <div className="hidden lg:flex items-center gap-1.5">
              <Gauge className="w-3.5 h-3.5 text-[#8E9BB0]" />
              <span className="text-[#EEF2F8]">
                {telemetry.dgpuSleeping
                  ? '0W'
                  : telemetry.gpuCoreClockMhz !== null
                    ? `${telemetry.gpuCoreClockMhz} MHz`
                    : '--'}
              </span>
            </div>
          </div>

          <div className="flex items-center gap-2 shrink-0">
            <span className="hidden md:inline-flex items-center gap-1 px-2 py-1 text-[11px] font-mono bg-[#090C11] border border-[#1E2738] text-[#8E9BB0] rounded">
              <BatteryCharging className="w-3 h-3 text-[#10B981]" />
              {telemetry.onAcPower ? 'AC Power' : 'Battery DC'}
            </span>

            <button
              type="button"
              onClick={() => handleToggleGMode(!gModeActive)}
              className={`inline-flex items-center gap-1.5 px-2.5 py-1 text-[11px] font-mono font-semibold uppercase rounded border transition-colors ${
                gModeActive
                  ? 'bg-[#FF3B5C]/15 border-[#FF3B5C] text-[#FF3B5C]'
                  : 'bg-[#090C11] border-[#1E2738] text-[#8E9BB0] hover:border-[#FF3B5C]/50 hover:text-[#EEF2F8]'
              }`}
            >
              <Flame className="w-3 h-3" />
              {gModeActive ? 'G-MODE ON' : 'G-MODE OFF'}
            </button>

            {status.isMock && (
              <span className="px-2 py-1 text-[10px] font-mono uppercase bg-[#FFB020]/10 border border-[#FFB020]/30 text-[#FFB020] rounded">
                Browser Demo
              </span>
            )}
          </div>
        </header>

        {/* Active View Canvas */}
        <main className="flex-1 p-5 overflow-y-auto">
          <div className="max-w-7xl mx-auto space-y-4">
            {errorBanner && (
              <div className="bg-[#FF3B5C]/10 border border-[#FF3B5C]/50 rounded px-4 py-2.5 text-xs font-mono text-[#FF3B5C]">
                IPC Error: {errorBanner}
              </div>
            )}

            {activeTab === 'command' && (
              <CommandDeck
                status={status}
                telemetry={telemetry}
                history={history}
                awccDismissed={awccDismissed}
                onDismissAwcc={() => setAwccDismissed(true)}
                onToggleGMode={handleToggleGMode}
                onSelectThermalMode={handleSelectThermalMode}
                onSetFanBoost={handleSetFanBoost}
              />
            )}

            {activeTab === 'rgb' && (
              <KeyboardRgb
                rgbState={rgbState}
                capabilities={status.capabilities.rgb}
                cpuTempC={telemetry.cpuTempC}
                onApplyRgb={handleApplyRgb}
                onIdentifyZones={handleIdentifyZones}
              />
            )}

            {activeTab === 'overclock' && (
              <OverclockBios
                ocState={ocState}
                onApplyGpuOc={handleApplyGpuOc}
                onConfirmGpuOc={handleConfirmGpuOc}
                onResetGpuOc={handleResetGpuOc}
                onSetTccOffset={handleSetTccOffset}
                onSetPowerBoost={handleSetPowerBoost}
                onRefreshOcState={async () => {
                  const [oc, snap] = await Promise.all([
                    ipc.getOcState(),
                    ipc.getTelemetry(),
                  ]);
                  setOcState(oc);
                  pushTelemetry(snap);
                }}
              />
            )}

            {activeTab === 'profiles' && (
              <GameProfiles
                profiles={profiles}
                telemetry={telemetry}
                settings={settings}
                onSaveProfile={handleSaveProfile}
                onDeleteProfile={handleDeleteProfile}
                onActivateProfile={handleActivateProfile}
                onToggleAutoSwitch={(enabled) =>
                  handleSaveSettings({ ...settings, autoSwitchGameProfiles: enabled })
                }
              />
            )}

            {activeTab === 'diagnostics' && (
              <DiagnosticsSettings
                status={status}
                settings={settings}
                onSaveSettings={handleSaveSettings}
                onExportDiagnostics={handleExportDiagnostics}
                onDemoStateMutated={refreshAll}
              />
            )}
          </div>
        </main>
      </div>
    </div>
  );
};

export default App;
