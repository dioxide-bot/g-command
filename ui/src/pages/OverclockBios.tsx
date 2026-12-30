import React, { useEffect, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Cpu,
  Gauge,
  Lock,
  Moon,
  RotateCcw,
  ShieldCheck,
  Thermometer,
  Zap,
} from 'lucide-react';
import type {
  BiosOcStatus,
  GpuOcConfig,
  OcPendingState,
  OcStateSnapshot,
  PowerBoostMode,
} from '../types/ipc';

export interface OverclockBiosProps {
  ocState: OcStateSnapshot;
  onApplyGpuOc: (config: GpuOcConfig) => Promise<OcPendingState>;
  onConfirmGpuOc: () => Promise<GpuOcConfig>;
  onResetGpuOc: () => Promise<GpuOcConfig>;
  onSetTccOffset: (offsetC: number) => Promise<void>;
  onSetPowerBoost: (mode: PowerBoostMode) => Promise<void>;
  onRefreshOcState: () => Promise<void>;
}

const POWER_BOOST_OPTIONS: { value: PowerBoostMode; label: string; hint: string }[] = [
  { value: 'disabled', label: 'Disabled (0)', hint: 'Base clocks only — lowest heat on battery' },
  { value: 'enabled', label: 'Enabled (1)', hint: 'Standard turbo boost ramp' },
  { value: 'aggressive', label: 'Aggressive (2)', hint: 'Max single-core burst for Valorant / CS2' },
  { value: 'efficientEnabled', label: 'Efficient Enabled (3)', hint: 'Power-aware turbo scaling' },
  {
    value: 'efficientAggressive',
    label: 'Efficient Aggressive (4)',
    hint: 'Best thermal / FPS balance for Dell G15/G16',
  },
];

function biosStatusBadge(status: BiosOcStatus): {
  label: string;
  classes: string;
} {
  switch (status) {
    case 'enabled':
      return {
        label: 'Enabled',
        classes: 'bg-[#10B981]/15 border-[#10B981]/40 text-[#10B981]',
      };
    case 'lockedInBios':
      return {
        label: 'Locked in BIOS',
        classes: 'bg-[#FFB020]/15 border-[#FFB020]/40 text-[#FFB020]',
      };
    case 'unsupported':
      return {
        label: 'Unsupported',
        classes: 'bg-[#1E2738] border-[#2C3A54] text-[#8E9BB0]',
      };
    default:
      return {
        label: 'Unknown',
        classes: 'bg-[#1E2738] border-[#2C3A54] text-[#8E9BB0]',
      };
  }
}

export const OverclockBios: React.FC<OverclockBiosProps> = ({
  ocState,
  onApplyGpuOc,
  onConfirmGpuOc,
  onResetGpuOc,
  onSetTccOffset,
  onSetPowerBoost,
  onRefreshOcState,
}) => {
  const [coreDraft, setCoreDraft] = useState(ocState.currentGpuOc.coreOffsetMhz);
  const [memDraft, setMemDraft] = useState(ocState.currentGpuOc.memOffsetMhz);
  const [tccDraft, setTccDraft] = useState(ocState.biosOc.tcc.currentOffsetC);
  const [guideOpen, setGuideOpen] = useState(ocState.biosOc.status === 'lockedInBios');
  const [pending, setPending] = useState<OcPendingState | null>(ocState.pendingOc);
  const [countdown, setCountdown] = useState<number>(ocState.pendingOc?.remainingSecs ?? 0);
  const [busy, setBusy] = useState(false);

  // Sync draft values when external state changes (e.g. profile switch or reset)
  useEffect(() => {
    setCoreDraft(ocState.currentGpuOc.coreOffsetMhz);
    setMemDraft(ocState.currentGpuOc.memOffsetMhz);
  }, [ocState.currentGpuOc.coreOffsetMhz, ocState.currentGpuOc.memOffsetMhz]);

  useEffect(() => {
    setTccDraft(ocState.biosOc.tcc.currentOffsetC);
  }, [ocState.biosOc.tcc.currentOffsetC]);

  useEffect(() => {
    setPending(ocState.pendingOc);
    if (ocState.pendingOc?.pending) {
      setCountdown(ocState.pendingOc.remainingSecs);
    }
  }, [ocState.pendingOc]);

  // Live 1-second safety rollback countdown
  useEffect(() => {
    if (!pending?.pending) return;
    const timer = window.setInterval(() => {
      setCountdown((prev) => {
        if (prev <= 1) {
          window.clearInterval(timer);
          void onRefreshOcState();
          setPending(null);
          return 0;
        }
        return prev - 1;
      });
    }, 1000);
    return () => window.clearInterval(timer);
  }, [pending?.pending, onRefreshOcState]);

  const limits = ocState.gpu.limits;
  const effectiveCoreMin = Math.max(-300, limits.coreMinMhz);
  const effectiveCoreMax = Math.min(200, limits.coreMaxMhz);
  const effectiveMemMin = Math.max(-500, limits.memMinMhz);
  const effectiveMemMax = Math.min(600, limits.memMaxMhz);

  const biosBadge = biosStatusBadge(ocState.biosOc.status);
  const maxTcc = ocState.biosOc.tcc.maxTccC || 100;
  const maxOffset = Math.min(15, ocState.biosOc.tcc.maxOffsetC || 15);
  const effectiveTjMax = maxTcc - tccDraft;

  const canApplyGpuOc =
    ocState.gpu.nvapiAvailable && ocState.gpu.supportsOc && !ocState.dgpuSleeping && ocState.onAcPower;

  const handleApplyOc = async () => {
    setBusy(true);
    try {
      const res = await onApplyGpuOc({
        coreOffsetMhz: coreDraft,
        memOffsetMhz: memDraft,
      });
      if (res.pending) {
        setPending(res);
        setCountdown(res.remainingSecs);
      } else {
        setPending(null);
      }
    } finally {
      setBusy(false);
    }
  };

  const handleConfirmOc = async () => {
    setBusy(true);
    try {
      await onConfirmGpuOc();
      setPending(null);
      setCountdown(0);
    } finally {
      setBusy(false);
    }
  };

  const handleRevertOrReset = async () => {
    setBusy(true);
    try {
      await onResetGpuOc();
      setPending(null);
      setCountdown(0);
      setCoreDraft(0);
      setMemDraft(0);
    } finally {
      setBusy(false);
    }
  };

  const handleTccCommit = async (val: number) => {
    setTccDraft(val);
    await onSetTccOffset(val);
  };

  const xmpLabel =
    !ocState.biosOc.memoryOc.supported
      ? 'Unsupported'
      : ocState.biosOc.memoryOc.currentXmpProfile === 0
        ? 'Default JEDEC (0)'
        : `XMP Profile ${ocState.biosOc.memoryOc.currentXmpProfile}`;

  return (
    <div className="space-y-5">
      {/* Prominent Vanguard & VAC Safe Status Pill */}
      <div className="bg-[#10B981]/10 border border-[#10B981]/35 rounded-md px-4 py-3 flex flex-col sm:flex-row sm:items-center justify-between gap-2">
        <div className="flex items-center gap-2.5">
          <ShieldCheck className="w-5 h-5 text-[#10B981] shrink-0" />
          <span className="text-xs sm:text-sm font-semibold text-[#10B981] tracking-wide">
            Riot Vanguard &amp; VAC Safe — 100% Signed APIs, Zero Kernel Drivers
          </span>
        </div>
        <span className="text-[11px] font-mono text-[#8E9BB0]">
          wmiacpi.sys · nvapi64.dll · PowrProf.dll · No WinRing0
        </span>
      </div>

      {/* Live 15-Second Confirmation Rollback Bar */}
      {pending?.pending && (
        <div
          role="alert"
          className="bg-[#FFB020]/12 border border-[#FFB020] rounded-md p-4 space-y-3"
        >
          <div className="flex flex-col md:flex-row md:items-center justify-between gap-3">
            <div className="flex items-start gap-3">
              <AlertTriangle className="w-5 h-5 text-[#FFB020] shrink-0 mt-0.5" />
              <div>
                <div className="text-xs font-semibold uppercase tracking-wider text-[#FFB020]">
                  15-Second Overclock Safety Watchdog Active
                </div>
                <p className="text-xs text-[#EEF2F8] mt-0.5 font-mono tabular-nums">
                  Testing Core {pending.target.coreOffsetMhz >= 0 ? '+' : ''}
                  {pending.target.coreOffsetMhz} MHz / Memory{' '}
                  {pending.target.memOffsetMhz >= 0 ? '+' : ''}
                  {pending.target.memOffsetMhz} MHz — Auto-reverting in{' '}
                  <strong className="text-[#FFB020]">{countdown}s</strong> if unconfirmed.
                </p>
              </div>
            </div>

            <div className="flex items-center gap-2 shrink-0">
              <button
                type="button"
                disabled={busy}
                onClick={handleConfirmOc}
                className="px-4 py-2 text-xs font-semibold uppercase tracking-wide bg-[#10B981] hover:bg-[#34D399] text-[#090C11] rounded flex items-center gap-1.5"
              >
                <CheckCircle2 className="w-3.5 h-3.5" />
                Keep Overclock ({countdown}s)
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={handleRevertOrReset}
                className="px-4 py-2 text-xs font-semibold uppercase tracking-wide bg-[#090C11] border border-[#FF3B5C] text-[#FF3B5C] hover:bg-[#FF3B5C]/15 rounded flex items-center gap-1.5"
              >
                <RotateCcw className="w-3.5 h-3.5" />
                Revert Now
              </button>
            </div>
          </div>

          <div className="h-1.5 w-full bg-[#090C11] rounded overflow-hidden">
            <div
              className="h-full bg-[#FFB020] transition-all duration-1000 ease-linear"
              style={{
                width: `${Math.max(0, Math.min(100, (countdown / (pending.timeoutSecs || 15)) * 100))}%`,
              }}
            />
          </div>
        </div>
      )}

      <div className="grid grid-cols-1 xl:grid-cols-2 gap-5">
        {/* Panel 1: Dell BIOS Overclocking & TCC */}
        <section className="bg-[#111621] border border-[#1E2738] rounded-md p-5 flex flex-col justify-between gap-5">
          <div className="space-y-5">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <Cpu className="w-4 h-4 text-[#00D4FF]" />
                <h3 className="text-xs font-semibold tracking-wider uppercase text-[#EEF2F8]">
                  Dell BIOS Overclocking &amp; TCC
                </h3>
              </div>
              <span
                className={`px-2.5 py-0.5 text-[11px] font-mono font-semibold rounded border ${biosBadge.classes}`}
              >
                BIOS OC: {biosBadge.label}
              </span>
            </div>

            {/* TCC Activation Offset Slider */}
            <div className="bg-[#0C1018] border border-[#1E2738] rounded p-4 space-y-3">
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <Thermometer className="w-4 h-4 text-[#00D4FF]" />
                  <div>
                    <div className="text-xs font-semibold text-[#EEF2F8]">
                      TCC Activation Offset
                    </div>
                    <div className="text-[11px] font-mono text-[#5A677D]">
                      AWCC WMI TccControl (0x1E) · Live without reboot
                    </div>
                  </div>
                </div>
                <div className="text-right font-mono tabular-nums">
                  <div className="text-lg font-semibold text-[#00D4FF]">
                    {effectiveTjMax}°C
                  </div>
                  <div className="text-[11px] text-[#8E9BB0]">
                    {maxTcc}°C - {tccDraft}°C
                  </div>
                </div>
              </div>

              <input
                type="range"
                min={0}
                max={maxOffset}
                step={1}
                disabled={!ocState.biosOc.tcc.supported}
                value={tccDraft}
                onChange={(e) => setTccDraft(Number(e.target.value))}
                onMouseUp={() => handleTccCommit(tccDraft)}
                onTouchEnd={() => handleTccCommit(tccDraft)}
                onKeyUp={() => handleTccCommit(tccDraft)}
                className="w-full"
              />

              <div className="flex items-center justify-between gap-1.5 flex-wrap">
                {[
                  { offset: 0, label: '0°C (100°C Stock)' },
                  { offset: 5, label: '5°C (95°C CS2)' },
                  { offset: 10, label: '10°C (90°C Val)' },
                  { offset: 15, label: '15°C (85°C Cool)' },
                ].map((preset) => (
                  <button
                    key={preset.offset}
                    type="button"
                    disabled={!ocState.biosOc.tcc.supported || preset.offset > maxOffset}
                    onClick={() => handleTccCommit(preset.offset)}
                    className={`px-2 py-1 text-[11px] font-mono tabular-nums rounded border transition-colors ${
                      tccDraft === preset.offset
                        ? 'bg-[#00D4FF]/15 border-[#00D4FF]/50 text-[#00D4FF]'
                        : 'bg-[#090C11] border-[#1E2738] text-[#8E9BB0] hover:text-[#EEF2F8]'
                    }`}
                  >
                    {preset.label}
                  </button>
                ))}
              </div>
            </div>

            {/* Memory OC Status + Windows PERFBOOSTMODE */}
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <div className="bg-[#0C1018] border border-[#1E2738] rounded p-3.5">
                <div className="text-[11px] uppercase tracking-wider text-[#5A677D] mb-1">
                  Memory OC (XMP · 0x17)
                </div>
                <div className="text-sm font-mono font-semibold text-[#EEF2F8]">{xmpLabel}</div>
                <div className="text-[11px] text-[#5A677D] mt-1">
                  Read-only WMI status · BIOS reboot required for XMP change
                </div>
              </div>

              <div className="bg-[#0C1018] border border-[#1E2738] rounded p-3.5">
                <label
                  htmlFor="perfboostmode-select"
                  className="block text-[11px] uppercase tracking-wider text-[#5A677D] mb-1.5"
                >
                  Windows PERFBOOSTMODE
                </label>
                <select
                  id="perfboostmode-select"
                  value={ocState.activeCpuBoost}
                  onChange={(e) => onSetPowerBoost(e.target.value as PowerBoostMode)}
                  className="w-full px-2.5 py-1.5 text-xs font-mono bg-[#090C11] border border-[#2C3A54] rounded text-[#EEF2F8] focus:outline-none focus:border-[#00D4FF]"
                >
                  {POWER_BOOST_OPTIONS.map((opt) => (
                    <option key={opt.value} value={opt.value}>
                      {opt.label}
                    </option>
                  ))}
                </select>
                <div className="text-[11px] text-[#8E9BB0] mt-1.5">
                  {POWER_BOOST_OPTIONS.find((o) => o.value === ocState.activeCpuBoost)?.hint}
                </div>
              </div>
            </div>
          </div>

          {/* Expandable Step-by-Step Dell F2 BIOS Unlock Guide */}
          <div className="border border-[#1E2738] rounded bg-[#0C1018] overflow-hidden">
            <button
              type="button"
              onClick={() => setGuideOpen((o) => !o)}
              className="w-full px-4 py-3 flex items-center justify-between text-left hover:bg-[#161D2C]/60 transition-colors"
            >
              <div className="flex items-center gap-2">
                <span className="px-1.5 py-0.5 text-[10px] font-mono font-bold bg-[#161D2C] border border-[#2C3A54] text-[#00D4FF] rounded">
                  F2
                </span>
                <span className="text-xs font-semibold uppercase tracking-wider text-[#EEF2F8]">
                  Dell G15 / G16 BIOS Overclocking Unlock Guide
                </span>
              </div>
              {guideOpen ? (
                <ChevronUp className="w-4 h-4 text-[#8E9BB0]" />
              ) : (
                <ChevronDown className="w-4 h-4 text-[#8E9BB0]" />
              )}
            </button>

            {guideOpen && (
              <ol className="px-4 pb-4 pt-2 border-t border-[#1E2738] space-y-2 text-xs text-[#8E9BB0]">
                {ocState.biosOc.unlockInstructions.map((step, idx) => (
                  <li key={idx} className="flex items-start gap-2.5">
                    <span className="w-5 h-5 rounded-sm bg-[#161D2C] border border-[#2C3A54] text-[#00D4FF] font-mono text-[11px] flex items-center justify-center shrink-0">
                      {idx + 1}
                    </span>
                    <span className="text-[#EEF2F8]/90 leading-relaxed">{step}</span>
                  </li>
                ))}
              </ol>
            )}
          </div>
        </section>

        {/* Panel 2: NVIDIA GPU Overclock (NVAPI) */}
        <section className="bg-[#111621] border border-[#1E2738] rounded-md p-5 flex flex-col justify-between gap-5">
          <div className="space-y-4">
            <div className="flex items-start justify-between gap-2 flex-wrap">
              <div className="flex items-center gap-2">
                <Gauge className="w-4 h-4 text-[#FFB020]" />
                <div>
                  <h3 className="text-xs font-semibold tracking-wider uppercase text-[#EEF2F8]">
                    NVIDIA GPU Overclock (NVAPI)
                  </h3>
                  <div className="text-xs text-[#8E9BB0] mt-0.5">
                    {ocState.gpu.gpuName ?? 'No NVIDIA GPU Detected'}
                  </div>
                </div>
              </div>

              <div className="flex items-center gap-1.5 flex-wrap">
                {(!ocState.onAcPower || ocState.dgpuSleeping) && (
                  <span className="inline-flex items-center gap-1 px-2 py-0.5 text-[11px] font-mono bg-[#00D4FF]/10 border border-[#00D4FF]/35 text-[#00D4FF] rounded">
                    <Moon className="w-3 h-3" /> Optimus D3cold · Battery Sleep
                  </span>
                )}
                <span className="inline-flex items-center gap-1 px-2 py-0.5 text-[11px] font-mono bg-[#090C11] border border-[#1E2738] text-[#8E9BB0] rounded">
                  <Lock className="w-3 h-3 text-[#10B981]" /> Voltage Locked (0 mV)
                </span>
              </div>
            </div>

            {(!ocState.onAcPower || ocState.dgpuSleeping) && (
              <div className="bg-[#0C1018] border border-[#00D4FF]/30 rounded p-3 text-xs text-[#8E9BB0]">
                Running on DC battery power. GPU overclocking is paused and NVAPI polling stays
                asleep so the discrete GPU remains in <span className="font-mono text-[#00D4FF]">D3cold (0W)</span>.
                Plug in AC power to tune clock offsets.
              </div>
            )}

            {/* Core Clock Offset Slider */}
            <div className="bg-[#0C1018] border border-[#1E2738] rounded p-4 space-y-2.5">
              <div className="flex items-center justify-between">
                <div>
                  <div className="text-xs font-semibold text-[#EEF2F8]">
                    Core Clock Offset (P0 Domain 0)
                  </div>
                  <div className="text-[11px] font-mono text-[#5A677D]">
                    Safe clamp [{effectiveCoreMin}, +{effectiveCoreMax}] MHz
                  </div>
                </div>
                <div className="text-right font-mono tabular-nums">
                  <span
                    className={`text-lg font-semibold ${
                      coreDraft > 0
                        ? 'text-[#FFB020]'
                        : coreDraft < 0
                          ? 'text-[#00D4FF]'
                          : 'text-[#EEF2F8]'
                    }`}
                  >
                    {coreDraft >= 0 ? `+${coreDraft}` : coreDraft}
                  </span>
                  <span className="text-xs text-[#8E9BB0] ml-1">MHz</span>
                </div>
              </div>

              <input
                type="range"
                min={effectiveCoreMin}
                max={effectiveCoreMax}
                step={5}
                disabled={!canApplyGpuOc}
                value={coreDraft}
                onChange={(e) => setCoreDraft(Number(e.target.value))}
                className="w-full slider-amber"
              />

              <div className="flex justify-between text-[10px] font-mono tabular-nums text-[#5A677D]">
                <span>{effectiveCoreMin} MHz</span>
                <span>0 MHz (Stock)</span>
                <span>+{effectiveCoreMax} MHz</span>
              </div>
            </div>

            {/* Memory Clock Offset Slider */}
            <div className="bg-[#0C1018] border border-[#1E2738] rounded p-4 space-y-2.5">
              <div className="flex items-center justify-between">
                <div>
                  <div className="text-xs font-semibold text-[#EEF2F8]">
                    Memory Clock Offset (P0 Domain 4)
                  </div>
                  <div className="text-[11px] font-mono text-[#5A677D]">
                    Safe clamp [{effectiveMemMin}, +{effectiveMemMax}] MHz
                  </div>
                </div>
                <div className="text-right font-mono tabular-nums">
                  <span
                    className={`text-lg font-semibold ${
                      memDraft > 0
                        ? 'text-[#FFB020]'
                        : memDraft < 0
                          ? 'text-[#00D4FF]'
                          : 'text-[#EEF2F8]'
                    }`}
                  >
                    {memDraft >= 0 ? `+${memDraft}` : memDraft}
                  </span>
                  <span className="text-xs text-[#8E9BB0] ml-1">MHz</span>
                </div>
              </div>

              <input
                type="range"
                min={effectiveMemMin}
                max={effectiveMemMax}
                step={25}
                disabled={!canApplyGpuOc}
                value={memDraft}
                onChange={(e) => setMemDraft(Number(e.target.value))}
                className="w-full slider-amber"
              />

              <div className="flex justify-between text-[10px] font-mono tabular-nums text-[#5A677D]">
                <span>{effectiveMemMin} MHz</span>
                <span>0 MHz (Stock)</span>
                <span>+{effectiveMemMax} MHz</span>
              </div>
            </div>

            {/* Quick Safe Presets */}
            <div className="flex items-center gap-2 flex-wrap">
              <span className="text-[11px] uppercase tracking-wider text-[#5A677D] mr-1">
                Safe Presets:
              </span>
              {[
                { label: 'Stock (0 / 0)', core: 0, mem: 0 },
                { label: 'Valorant (+75 / +0)', core: 75, mem: 0 },
                { label: 'CS2 (+100 / +250)', core: 100, mem: 250 },
                { label: 'Max Safe (+150 / +400)', core: 150, mem: 400 },
              ].map((p) => (
                <button
                  key={p.label}
                  type="button"
                  disabled={!canApplyGpuOc}
                  onClick={() => {
                    setCoreDraft(Math.min(p.core, effectiveCoreMax));
                    setMemDraft(Math.min(p.mem, effectiveMemMax));
                  }}
                  className="px-2.5 py-1 text-[11px] font-mono tabular-nums bg-[#090C11] border border-[#1E2738] text-[#8E9BB0] hover:text-[#EEF2F8] hover:border-[#2C3A54] rounded disabled:opacity-40"
                >
                  {p.label}
                </button>
              ))}
            </div>
          </div>

          {/* Action Buttons */}
          <div className="space-y-2.5 pt-3 border-t border-[#1E2738]">
            <div className="flex items-center justify-between text-xs font-mono tabular-nums text-[#8E9BB0]">
              <span>Active Hardware Offsets:</span>
              <span className="text-[#EEF2F8]">
                Core {ocState.currentGpuOc.coreOffsetMhz >= 0 ? '+' : ''}
                {ocState.currentGpuOc.coreOffsetMhz} MHz · Mem{' '}
                {ocState.currentGpuOc.memOffsetMhz >= 0 ? '+' : ''}
                {ocState.currentGpuOc.memOffsetMhz} MHz
              </span>
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
              <button
                type="button"
                disabled={!canApplyGpuOc || busy}
                onClick={handleApplyOc}
                className="px-4 py-2.5 text-xs font-semibold uppercase tracking-wide bg-[#FFB020] hover:bg-[#FFC14D] text-[#090C11] rounded flex items-center justify-center gap-2 disabled:opacity-40"
              >
                <Zap className="w-4 h-4" />
                Apply with 15s Safety Rollback
              </button>

              <button
                type="button"
                disabled={busy}
                onClick={handleRevertOrReset}
                className="px-4 py-2.5 text-xs font-semibold uppercase tracking-wide bg-[#FF3B5C]/10 hover:bg-[#FF3B5C]/20 border border-[#FF3B5C]/50 text-[#FF3B5C] rounded flex items-center justify-center gap-2 disabled:opacity-40"
              >
                <RotateCcw className="w-4 h-4" />
                Emergency Reset to Stock (0 MHz)
              </button>
            </div>
          </div>
        </section>
      </div>
    </div>
  );
};
