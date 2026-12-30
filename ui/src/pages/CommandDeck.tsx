import React, { useState } from 'react';
import {
  AlertTriangle,
  Cpu,
  Fan,
  Flame,
  Gauge,
  Moon,
  Sliders,
  Thermometer,
  Wind,
  X,
  Zap,
} from 'lucide-react';
import type { AppStatus, TelemetrySnapshot, ThermalMode } from '../types/ipc';
import { SparklineCard } from '../components/SparklineCard';

export interface TelemetryHistory {
  cpuTemp: number[];
  gpuTemp: number[];
  cpuFanRpm: number[];
  gpuClock: number[];
}

export interface CommandDeckProps {
  status: AppStatus;
  telemetry: TelemetrySnapshot;
  history: TelemetryHistory;
  awccDismissed: boolean;
  onDismissAwcc: () => void;
  onToggleGMode: (enabled: boolean) => Promise<void>;
  onSelectThermalMode: (mode: ThermalMode) => Promise<void>;
  onSetFanBoost: (fanId: number, boostPercent: number) => Promise<void>;
}

interface ProfileCardSpec {
  mode: ThermalMode;
  label: string;
  code: string;
  desc: string;
  accent: string;
}

const THERMAL_PROFILES: ProfileCardSpec[] = [
  {
    mode: 'balanced',
    label: 'Balanced',
    code: '0xA0',
    desc: 'Factory EC acoustic & thermal equilibrium',
    accent: '#00D4FF',
  },
  {
    mode: 'balancedPerformance',
    label: 'Performance',
    code: '0xA1',
    desc: 'Higher sustained wattage & aggressive ramp',
    accent: '#FFB020',
  },
  {
    mode: 'fullSpeed',
    label: 'Full Speed',
    code: '0xA4',
    desc: '100% fan airflow without G-Mode power boost',
    accent: '#00D4FF',
  },
  {
    mode: 'cool',
    label: 'Cool',
    code: '0xA2',
    desc: 'Elevated fan floor for lower palmrest temp',
    accent: '#10B981',
  },
  {
    mode: 'quiet',
    label: 'Quiet',
    code: '0xA3',
    desc: 'Acoustic cap & reduced power envelope',
    accent: '#8E9BB0',
  },
  {
    mode: 'custom',
    label: 'Custom',
    code: '0x00',
    desc: 'Unlocks manual per-fan EC boost sliders',
    accent: '#00D4FF',
  },
];

export const CommandDeck: React.FC<CommandDeckProps> = ({
  status,
  telemetry,
  history,
  awccDismissed,
  onDismissAwcc,
  onToggleGMode,
  onSelectThermalMode,
  onSetFanBoost,
}) => {
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [draftBoosts, setDraftBoosts] = useState<Record<number, number>>({});

  const awcc = status.capabilities.awccConflicts;
  const gModeActive = telemetry.gModeActive || telemetry.activeMode === 'gMode';
  const cpuTemp = telemetry.cpuTempC;
  const gpuTemp = telemetry.gpuTempC;
  const tccCeiling =
    telemetry.tccOffsetC !== null ? 100 - telemetry.tccOffsetC : 100;

  const cpuAccent =
    cpuTemp !== null && cpuTemp >= 90
      ? 'crimson'
      : cpuTemp !== null && cpuTemp >= 80
        ? 'amber'
        : 'cyan';

  const gpuAccent = telemetry.dgpuSleeping
    ? 'muted'
    : gpuTemp !== null && gpuTemp >= 84
      ? 'crimson'
      : gpuTemp !== null && gpuTemp >= 75
        ? 'amber'
        : 'cyan';

  const handleGModeToggle = async () => {
    setBusyAction('gmode');
    try {
      await onToggleGMode(!gModeActive);
    } finally {
      setBusyAction(null);
    }
  };

  const handleModeClick = async (mode: ThermalMode) => {
    setBusyAction(mode);
    try {
      await onSelectThermalMode(mode);
    } finally {
      setBusyAction(null);
    }
  };

  const handleBoostCommit = async (fanId: number, value: number) => {
    setBusyAction(`fan-${fanId}`);
    try {
      await onSetFanBoost(fanId, value);
    } finally {
      setBusyAction(null);
      setDraftBoosts((prev) => {
        const next = { ...prev };
        delete next[fanId];
        return next;
      });
    }
  };

  return (
    <div className="space-y-5">
      {/* Dismissible AWCC Conflict Warning Banner */}
      {awcc.hasConflict && !awccDismissed && (
        <div
          role="alert"
          className="bg-[#FFB020]/10 border border-[#FFB020]/40 rounded-md px-4 py-3 flex items-start justify-between gap-4"
        >
          <div className="flex items-start gap-3">
            <AlertTriangle className="w-4 h-4 text-[#FFB020] shrink-0 mt-0.5" />
            <div className="space-y-1">
              <div className="text-xs font-semibold tracking-wide uppercase text-[#FFB020]">
                Alienware Command Center Conflict Detected
              </div>
              <p className="text-xs text-[#EEF2F8]/90 leading-relaxed">
                {awcc.summary ||
                  'Active Dell AWCC services can overwrite G-Command fan curves and USB HID keyboard colors.'}
              </p>
              {awcc.runningServices.length > 0 && (
                <div className="flex flex-wrap gap-1.5 pt-1">
                  {awcc.runningServices.map((svc) => (
                    <span
                      key={svc}
                      className="px-2 py-0.5 text-[11px] font-mono bg-[#090C11] border border-[#FFB020]/30 text-[#FFB020] rounded"
                    >
                      SVC: {svc}
                    </span>
                  ))}
                  {awcc.runningProcesses.map((proc) => (
                    <span
                      key={proc}
                      className="px-2 py-0.5 text-[11px] font-mono bg-[#090C11] border border-[#1E2738] text-[#8E9BB0] rounded"
                    >
                      PROC: {proc}
                    </span>
                  ))}
                </div>
              )}
            </div>
          </div>
          <button
            type="button"
            onClick={onDismissAwcc}
            aria-label="Dismiss AWCC conflict banner"
            className="p-1 text-[#FFB020]/70 hover:text-[#FFB020] rounded"
          >
            <X className="w-4 h-4" />
          </button>
        </div>
      )}

      {/* Hero G-MODE (FULL SPEED FANS) Toggle Strip */}
      <div
        className={`relative rounded-md border p-5 transition-colors ${
          gModeActive
            ? 'bg-[#191018] border-[#FF3B5C]/70'
            : 'bg-[#111621] border-[#1E2738]'
        }`}
      >
        <div className="flex flex-col md:flex-row md:items-center justify-between gap-4">
          <div className="space-y-1.5">
            <div className="flex items-center gap-2.5 flex-wrap">
              <div
                className={`w-2 h-2 rounded-full ${
                  gModeActive ? 'bg-[#FF3B5C]' : 'bg-[#5A677D]'
                }`}
              />
              <h2 className="text-base font-semibold tracking-wider uppercase text-[#EEF2F8]">
                G-MODE{' '}
                <span className={gModeActive ? 'text-[#FF3B5C]' : 'text-[#8E9BB0]'}>
                  (FULL SPEED FANS)
                </span>
              </h2>
              <span className="inline-flex items-center gap-1 px-2 py-0.5 text-[11px] font-mono bg-[#090C11] border border-[#2C3A54] text-[#EEF2F8] rounded">
                Fn+F9 / F17
              </span>
              {gModeActive && (
                <span className="px-2 py-0.5 text-[11px] font-mono font-semibold uppercase bg-[#FF3B5C]/15 border border-[#FF3B5C]/50 text-[#FF3B5C] rounded">
                  ARMED · 0xAB
                </span>
              )}
            </div>
            <p className="text-xs text-[#8E9BB0] max-w-2xl">
              Engages Dell ACPI-WMI Game Shift (<code className="font-mono text-[#EEF2F8]/80">Thermal_Control 0xAB</code> +{' '}
              <code className="font-mono text-[#EEF2F8]/80">GameShiftStatus 0x25</code>) for maximum dual-fan RPM, raised CPU PL1/PL2 wattage, and full NVIDIA Dynamic Boost TGP.
            </p>
          </div>

          <div className="flex items-center gap-4 shrink-0">
            <div className="hidden sm:flex flex-col items-end font-mono tabular-nums">
              <span className="text-[11px] uppercase tracking-wider text-[#5A677D]">
                Fan Target
              </span>
              <span
                className={`text-sm font-semibold ${
                  gModeActive ? 'text-[#FF3B5C]' : 'text-[#EEF2F8]'
                }`}
              >
                {gModeActive ? '100% MAX COOLING' : `${telemetry.cpuFanPercent ?? '--'}% AUTO`}
              </span>
            </div>

            <button
              type="button"
              role="switch"
              aria-checked={gModeActive}
              disabled={!status.capabilities.thermal.supportsGMode || busyAction === 'gmode'}
              onClick={handleGModeToggle}
              className={`relative inline-flex items-center h-11 w-28 rounded px-1.5 border font-mono text-xs font-semibold tracking-wider uppercase transition-all disabled:opacity-50 ${
                gModeActive
                  ? 'bg-[#FF3B5C] border-[#FF3B5C] text-[#090C11] justify-between'
                  : 'bg-[#090C11] border-[#2C3A54] text-[#8E9BB0] hover:border-[#FF3B5C]/60 justify-between'
              }`}
            >
              <span className={`px-1.5 ${gModeActive ? 'opacity-100' : 'opacity-40'}`}>ON</span>
              <span
                className={`w-7 h-7 rounded-sm flex items-center justify-center transition-colors ${
                  gModeActive ? 'bg-[#090C11] text-[#FF3B5C]' : 'bg-[#1E2738] text-[#8E9BB0]'
                }`}
              >
                <Flame className="w-4 h-4" />
              </span>
            </button>
          </div>
        </div>
      </div>

      {/* Live Hardware Telemetry Cards with SVG Sparklines */}
      <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-3.5">
        <SparklineCard
          label="CPU Package"
          value={cpuTemp !== null ? cpuTemp.toFixed(0) : '--'}
          unit="°C"
          sublabel={`TCC Cap ${tccCeiling}°C`}
          badge={telemetry.tccOffsetC ? `-${telemetry.tccOffsetC}°C TCC` : 'STOCK'}
          accent={cpuAccent}
          history={history.cpuTemp}
          minValue={35}
          maxValue={100}
          icon={<Cpu className="w-3.5 h-3.5" />}
        />

        <SparklineCard
          label="NVIDIA GPU"
          value={
            telemetry.dgpuSleeping
              ? 'D3cold'
              : gpuTemp !== null
                ? gpuTemp.toFixed(0)
                : '--'
          }
          unit={telemetry.dgpuSleeping ? undefined : '°C'}
          sublabel={
            telemetry.dgpuSleeping
              ? 'Battery sleep · 0W'
              : `${telemetry.gpuUtilizationPercent ?? '--'}% · ${telemetry.gpuPowerWatts?.toFixed(0) ?? '--'}W`
          }
          badge={telemetry.dgpuSleeping ? 'OPTIMUS' : 'NVAPI'}
          accent={gpuAccent}
          history={history.gpuTemp}
          minValue={30}
          maxValue={95}
          icon={
            telemetry.dgpuSleeping ? (
              <Moon className="w-3.5 h-3.5" />
            ) : (
              <Thermometer className="w-3.5 h-3.5" />
            )
          }
        />

        <SparklineCard
          label="Cooling Fans"
          value={telemetry.cpuFanRpm !== null ? String(telemetry.cpuFanRpm) : '--'}
          unit="RPM"
          sublabel={`GPU ${telemetry.gpuFanRpm ?? '--'} RPM (${telemetry.gpuFanPercent ?? '--'}%)`}
          badge={`CPU ${telemetry.cpuFanPercent ?? '--'}%`}
          accent={gModeActive || telemetry.fullSpeedActive ? 'crimson' : 'cyan'}
          history={history.cpuFanRpm}
          minValue={1500}
          maxValue={5600}
          icon={<Fan className="w-3.5 h-3.5" />}
        />

        <SparklineCard
          label="GPU Clocks"
          value={
            telemetry.dgpuSleeping
              ? 'IDLE'
              : telemetry.gpuCoreClockMhz !== null
                ? String(telemetry.gpuCoreClockMhz)
                : '--'
          }
          unit={telemetry.dgpuSleeping ? undefined : 'MHz'}
          sublabel={
            telemetry.dgpuSleeping
              ? 'Polling paused on DC'
              : `VRAM ${telemetry.gpuMemClockMhz ?? '--'} MHz`
          }
          badge={
            telemetry.gpuCoreOffsetMhz !== 0 || telemetry.gpuMemOffsetMhz !== 0
              ? `${telemetry.gpuCoreOffsetMhz >= 0 ? '+' : ''}${telemetry.gpuCoreOffsetMhz}/${telemetry.gpuMemOffsetMhz >= 0 ? '+' : ''}${telemetry.gpuMemOffsetMhz}`
              : 'STOCK'
          }
          accent={
            telemetry.gpuCoreOffsetMhz !== 0 || telemetry.gpuMemOffsetMhz !== 0
              ? 'amber'
              : telemetry.dgpuSleeping
                ? 'muted'
                : 'emerald'
          }
          history={history.gpuClock}
          minValue={1200}
          maxValue={2800}
          icon={<Gauge className="w-3.5 h-3.5" />}
        />
      </div>

      {/* Thermal Profile Grid */}
      <section className="bg-[#111621] border border-[#1E2738] rounded-md p-5 space-y-4">
        <div className="flex items-center justify-between flex-wrap gap-2">
          <div className="flex items-center gap-2">
            <Wind className="w-4 h-4 text-[#00D4FF]" />
            <h3 className="text-xs font-semibold tracking-wider uppercase text-[#EEF2F8]">
              Dell AWCC Thermal Profiles
            </h3>
            <span className="px-2 py-0.5 text-[10px] font-mono uppercase bg-[#090C11] border border-[#1E2738] text-[#8E9BB0] rounded">
              TABLE: {status.capabilities.thermal.tableKind}
            </span>
          </div>
          <span className="text-xs font-mono tabular-nums text-[#8E9BB0]">
            Ambient: {telemetry.ambientTempC !== null ? `${telemetry.ambientTempC.toFixed(0)}°C` : '--'}
          </span>
        </div>

        <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
          {THERMAL_PROFILES.map((item) => {
            const supported =
              status.capabilities.thermal.supportedModes.length === 0 ||
              status.capabilities.thermal.supportedModes.includes(item.mode);
            const active = !gModeActive && telemetry.activeMode === item.mode;
            return (
              <button
                key={item.mode}
                type="button"
                disabled={!supported || busyAction !== null}
                onClick={() => handleModeClick(item.mode)}
                className={`text-left p-3.5 rounded border transition-all disabled:opacity-40 ${
                  active
                    ? 'bg-[#161D2C] border-[#00D4FF]'
                    : 'bg-[#0C1018] border-[#1E2738] hover:border-[#2C3A54]'
                }`}
              >
                <div className="flex items-center justify-between mb-1.5">
                  <span
                    className={`text-sm font-semibold ${
                      active ? 'text-[#00D4FF]' : 'text-[#EEF2F8]'
                    }`}
                  >
                    {item.label}
                  </span>
                  <div className="flex items-center gap-1.5">
                    {active && (
                      <span className="px-1.5 py-0.5 text-[10px] font-mono font-semibold uppercase bg-[#00D4FF]/15 text-[#00D4FF] rounded">
                        ACTIVE
                      </span>
                    )}
                    <span className="text-[11px] font-mono tabular-nums text-[#5A677D]">
                      {item.code}
                    </span>
                  </div>
                </div>
                <p className="text-xs text-[#8E9BB0] leading-snug">{item.desc}</p>
              </button>
            );
          })}
        </div>
      </section>

      {/* Manual Fan Boost Sliders (Active in Custom Mode) */}
      <section className="bg-[#111621] border border-[#1E2738] rounded-md p-5 space-y-4">
        <div className="flex items-center justify-between flex-wrap gap-2">
          <div className="flex items-center gap-2">
            <Sliders className="w-4 h-4 text-[#00D4FF]" />
            <h3 className="text-xs font-semibold tracking-wider uppercase text-[#EEF2F8]">
              Manual Fan Boost Override
            </h3>
            <span className="text-[11px] font-mono text-[#5A677D]">
              Thermal_Control 0x02
            </span>
          </div>
          {telemetry.activeMode !== 'custom' ? (
            <button
              type="button"
              onClick={() => handleModeClick('custom')}
              className="px-3 py-1 text-xs font-medium bg-[#090C11] border border-[#2C3A54] text-[#00D4FF] hover:border-[#00D4FF] rounded flex items-center gap-1.5"
            >
              <Zap className="w-3.5 h-3.5" /> Switch to Custom (0x00) to Unlock
            </button>
          ) : (
            <span className="px-2 py-0.5 text-[11px] font-mono uppercase bg-[#00D4FF]/10 border border-[#00D4FF]/30 text-[#00D4FF] rounded">
              Custom Curve Active
            </span>
          )}
        </div>

        <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
          {telemetry.fans.map((fan) => {
            const val = draftBoosts[fan.id] ?? fan.boostPercent;
            const unlocked = telemetry.activeMode === 'custom';
            return (
              <div
                key={fan.id}
                className={`p-4 rounded border ${
                  unlocked
                    ? 'bg-[#0C1018] border-[#1E2738]'
                    : 'bg-[#090C11]/70 border-[#1E2738]/70 opacity-70'
                }`}
              >
                <div className="flex items-center justify-between mb-2">
                  <div>
                    <span className="text-sm font-medium text-[#EEF2F8]">{fan.name}</span>
                    <span className="ml-2 text-[11px] font-mono text-[#5A677D]">
                      ID 0x{fan.id.toString(16).toUpperCase()}
                    </span>
                  </div>
                  <div className="text-right font-mono tabular-nums">
                    <span className="text-sm font-semibold text-[#00D4FF]">{val}%</span>
                    <span className="ml-2 text-xs text-[#8E9BB0]">{fan.rpm} RPM</span>
                  </div>
                </div>

                <input
                  type="range"
                  min={0}
                  max={100}
                  step={5}
                  disabled={!unlocked || !status.capabilities.thermal.supportsManualFanBoost}
                  value={val}
                  onChange={(e) =>
                    setDraftBoosts((prev) => ({ ...prev, [fan.id]: Number(e.target.value) }))
                  }
                  onMouseUp={() => handleBoostCommit(fan.id, val)}
                  onTouchEnd={() => handleBoostCommit(fan.id, val)}
                  onKeyUp={() => handleBoostCommit(fan.id, val)}
                  className="w-full"
                />

                <div className="flex items-center justify-between mt-1.5 text-[11px] font-mono tabular-nums text-[#5A677D]">
                  <span>Min {fan.minRpm} RPM (EC Floor Protected)</span>
                  <span>Peak {fan.maxRpm} RPM</span>
                </div>
              </div>
            );
          })}
        </div>
      </section>
    </div>
  );
};
