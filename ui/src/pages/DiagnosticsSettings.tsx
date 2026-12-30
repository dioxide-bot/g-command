import React, { useEffect, useRef, useState } from 'react';
import {
  AlertOctagon,
  Check,
  Copy,
  Cpu,
  Download,
  FileJson,
  HardDrive,
  Keyboard,
  MemoryStick,
  Monitor,
  Settings,
  ShieldCheck,
  SlidersHorizontal,
} from 'lucide-react';
import type {
  AppSettings,
  AppStatus,
  BiosOcStatus,
  DiagnosticReport,
} from '../types/ipc';
import { ipc } from '../lib/ipc';

const MAX_RAM_BUDGET_MB = 385;

export interface DiagnosticsSettingsProps {
  status: AppStatus;
  settings: AppSettings;
  onSaveSettings: (next: AppSettings) => Promise<void>;
  onExportDiagnostics: () => Promise<DiagnosticReport>;
  onDemoStateMutated?: () => Promise<void>;
}

export const DiagnosticsSettings: React.FC<DiagnosticsSettingsProps> = ({
  status,
  settings,
  onSaveSettings,
  onExportDiagnostics,
  onDemoStateMutated,
}) => {
  const [diagReport, setDiagReport] = useState<DiagnosticReport | null>(null);
  const [exporting, setExporting] = useState(false);
  const [copied, setCopied] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const demo = ipc.demoControls();
  const caps = status.capabilities;
  const maxRamMb = status.maxMemoryBudgetMb ?? MAX_RAM_BUDGET_MB;
  const appRamMb = status.appMemoryMb ?? (settings.destroyWebviewOnTray ? 12 : 94);
  const ramPct = Math.min(100, Math.round((appRamMb / maxRamMb) * 100));

  const vidPid =
    caps.rgb.vid !== null && caps.rgb.pid !== null
      ? `0x${caps.rgb.vid.toString(16).toUpperCase().padStart(4, '0')} : 0x${caps.rgb.pid
          .toString(16)
          .toUpperCase()
          .padStart(4, '0')}`
      : 'None / Single-Color EC';

  const handleExport = async () => {
    setExporting(true);
    try {
      const report = await onExportDiagnostics();
      setDiagReport(report);
    } finally {
      setExporting(false);
    }
  };

  const handleDownloadJson = () => {
    if (!diagReport) return;
    const blob = new Blob([JSON.stringify(diagReport, null, 2)], {
      type: 'application/json',
    });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `g-command-diagnostics-${new Date().toISOString().slice(0, 10)}.json`;
    a.click();
    URL.revokeObjectURL(url);
  };

  const handleCopyJson = async () => {
    if (!diagReport) return;
    await navigator.clipboard.writeText(JSON.stringify(diagReport, null, 2));
    setCopied(true);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
    }
    copyTimerRef.current = window.setTimeout(() => {
      setCopied(false);
      copyTimerRef.current = null;
    }, 1800);
  };

  const toggleSetting = async (key: keyof AppSettings, value: boolean) => {
    await onSaveSettings({
      ...settings,
      [key]: value,
    });
  };

  return (
    <div className="space-y-5">
      {/* Dirty-Shutdown Recovery Alert */}
      {status.dirtyShutdownRecovered && (
        <div
          role="alert"
          className="bg-[#FF3B5C]/12 border border-[#FF3B5C]/60 rounded-md p-4 flex items-start gap-3"
        >
          <AlertOctagon className="w-5 h-5 text-[#FF3B5C] shrink-0 mt-0.5" />
          <div>
            <div className="text-xs font-semibold uppercase tracking-wider text-[#FF3B5C]">
              Dirty-Shutdown Overclock Recovery Triggered
            </div>
            <p className="text-xs text-[#EEF2F8]/90 mt-1 leading-relaxed">
              G-Command detected an active <code className="font-mono">oc_active.lock</code> from
              an unexpected shutdown or GPU driver TDR. Startup overclocking was skipped and NVIDIA
              clocks were safely reset to <span className="font-mono text-[#10B981]">0 / 0 MHz</span> stock.
            </p>
          </div>
        </div>
      )}

      {/* Detected Hardware Summary Grid */}
      <section className="bg-[#111621] border border-[#1E2738] rounded-md p-5 space-y-4">
        <div className="flex items-center justify-between flex-wrap gap-2">
          <div className="flex items-center gap-2">
            <HardDrive className="w-4 h-4 text-[#00D4FF]" />
            <h2 className="text-xs font-semibold tracking-wider uppercase text-[#EEF2F8]">
              Detected Hardware Inventory
            </h2>
          </div>
          <div className="flex items-center gap-2">
            <span className="px-2 py-0.5 text-[11px] font-mono bg-[#090C11] border border-[#1E2738] text-[#8E9BB0] rounded">
              v{status.version}
            </span>
            <span
              className={`px-2 py-0.5 text-[11px] font-mono rounded border ${
                status.elevatedAdmin
                  ? 'bg-[#10B981]/10 border-[#10B981]/30 text-[#10B981]'
                  : 'bg-[#FFB020]/10 border-[#FFB020]/30 text-[#FFB020]'
              }`}
            >
              {status.elevatedAdmin ? 'UAC ELEVATED' : 'STANDARD USER'}
            </span>
          </div>
        </div>

        <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-4 gap-3">
          <div className="bg-[#0C1018] border border-[#1E2738] rounded p-3.5 space-y-1.5">
            <div className="flex items-center gap-1.5 text-[11px] uppercase tracking-wider text-[#5A677D]">
              <Monitor className="w-3.5 h-3.5 text-[#00D4FF]" /> DMI Platform
            </div>
            <div className="text-sm font-semibold text-[#EEF2F8]">{caps.deviceModel}</div>
            <div className="text-xs font-mono text-[#8E9BB0]">BIOS {caps.biosVersion}</div>
          </div>

          <div className="bg-[#0C1018] border border-[#1E2738] rounded p-3.5 space-y-1.5">
            <div className="flex items-center gap-1.5 text-[11px] uppercase tracking-wider text-[#5A677D]">
              <Cpu className="w-3.5 h-3.5 text-[#00D4FF]" /> WMI Thermal Table
            </div>
            <div className="text-sm font-semibold font-mono uppercase text-[#EEF2F8]">
              {caps.thermal.supported ? `${caps.thermal.tableKind} AWCC` : 'Unavailable'}
            </div>
            <div className="text-xs font-mono tabular-nums text-[#8E9BB0]">
              {caps.thermal.fanCount} Fans · {caps.thermal.sensorCount} Sensors · G-Mode{' '}
              {caps.thermal.supportsGMode ? 'Yes' : 'No'}
            </div>
          </div>

          <div className="bg-[#0C1018] border border-[#1E2738] rounded p-3.5 space-y-1.5">
            <div className="flex items-center gap-1.5 text-[11px] uppercase tracking-wider text-[#5A677D]">
              <Keyboard className="w-3.5 h-3.5 text-[#00D4FF]" /> USB HID RGB
            </div>
            <div className="text-sm font-semibold font-mono text-[#EEF2F8]">{vidPid}</div>
            <div className="text-xs text-[#8E9BB0] truncate">{caps.rgb.protocolName}</div>
          </div>

          <div className="bg-[#0C1018] border border-[#1E2738] rounded p-3.5 space-y-1.5">
            <div className="flex items-center gap-1.5 text-[11px] uppercase tracking-wider text-[#5A677D]">
              <SlidersHorizontal className="w-3.5 h-3.5 text-[#FFB020]" /> NVIDIA GPU (NVAPI)
            </div>
            <div className="text-sm font-semibold text-[#EEF2F8] truncate">
              {caps.gpu.gpuName ?? 'Not Detected'}
            </div>
            <div className="text-xs font-mono text-[#8E9BB0]">
              NVAPI {caps.gpu.nvapiAvailable ? 'Ready' : 'Offline'} · OC{' '}
              {caps.gpu.supportsOc ? 'Supported' : 'Locked'}
            </div>
          </div>
        </div>

        {/* Strict Low-RAM Budget Telemetry Strip */}
        <div className="bg-[#0C1018] border border-[#1E2738] rounded p-3.5 flex flex-col md:flex-row md:items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <MemoryStick className="w-4 h-4 text-[#10B981] shrink-0" />
            <div>
              <div className="text-xs font-semibold text-[#EEF2F8] flex items-center gap-2 flex-wrap">
                <span>App RAM Usage</span>
                <span className="font-mono tabular-nums text-[#10B981]">
                  {appRamMb} MB / {maxRamMb} MB max
                </span>
                <span className="px-1.5 py-0.5 text-[10px] font-mono uppercase bg-[#10B981]/10 border border-[#10B981]/30 text-[#10B981] rounded">
                  {settings.destroyWebviewOnTray ? 'Tray Gaming Target: 10–15 MB' : 'UI Resident: <150 MB'}
                </span>
              </div>
              <div className="text-[11px] text-[#8E9BB0] mt-0.5">
                Bounded sparkline ring buffers (28 pts) · Ephemeral WebView2 teardown · vs AWCC 800 MB–1.5 GB
              </div>
            </div>
          </div>

          <div className="w-full md:w-52 shrink-0 space-y-1">
            <div className="h-2 w-full bg-[#090C11] border border-[#1E2738] rounded overflow-hidden">
              <div
                className={`h-full transition-all ${
                  appRamMb > 300
                    ? 'bg-[#FF3B5C]'
                    : appRamMb > 180
                      ? 'bg-[#FFB020]'
                      : 'bg-[#10B981]'
                }`}
                style={{ width: `${Math.max(4, ramPct)}%` }}
              />
            </div>
            <div className="flex justify-between text-[10px] font-mono tabular-nums text-[#5A677D]">
              <span>{ramPct}% of ceiling</span>
              <span>Cap {maxRamMb} MB</span>
            </div>
          </div>
        </div>
      </section>

      <div className="grid grid-cols-1 xl:grid-cols-12 gap-5">
        {/* Application & Gaming Footprint Settings */}
        <section className="xl:col-span-7 bg-[#111621] border border-[#1E2738] rounded-md p-5 space-y-4">
          <div className="flex items-center gap-2">
            <Settings className="w-4 h-4 text-[#00D4FF]" />
            <h3 className="text-xs font-semibold tracking-wider uppercase text-[#EEF2F8]">
              System &amp; Zero-Bloat Gaming Settings
            </h3>
          </div>

          <div className="divide-y divide-[#1E2738]">
            {[
              {
                key: 'startWithWindows' as const,
                title: 'Start with Windows (Task Scheduler Elevated Logon)',
                desc: 'Creates a HighestAvailable logon task so WMI controls start silently without UAC prompts.',
              },
              {
                key: 'destroyWebviewOnTray' as const,
                title: 'Close-to-Tray — 0 MB WebView2 Gaming Mode',
                desc: 'Destroys msedgewebview2.exe when closed to system tray (~10 MB native Rust daemon only during Valorant/CS2).',
              },
              {
                key: 'minimizeToTrayOnClose' as const,
                title: 'Keep Daemon Resident in System Tray on Window Close',
                desc: 'Maintains fan safety guard, G-Key hotkey, and game auto-profile watcher in background.',
              },
              {
                key: 'pauseNvapiOnBattery' as const,
                title: 'Optimus Battery Guard (Pause NVAPI on DC)',
                desc: 'Prevents telemetry polling from waking the NVIDIA dGPU out of D3cold 0W sleep on battery.',
              },
              {
                key: 'registerGKeyHotkey' as const,
                title: 'Register Hardware G-Key Hotkey (Fn+F9 / VK_F17)',
                desc: 'Captures Dell G-Key presses to toggle G-Mode directly when AWCC is stopped.',
              },
            ].map((item) => {
              const checked = Boolean(settings[item.key]);
              return (
                <label
                  key={item.key}
                  className="py-3 flex items-start justify-between gap-4 cursor-pointer"
                >
                  <div>
                    <div className="text-xs font-medium text-[#EEF2F8]">{item.title}</div>
                    <div className="text-[11px] text-[#8E9BB0] mt-0.5 leading-relaxed">
                      {item.desc}
                    </div>
                  </div>
                  <input
                    type="checkbox"
                    checked={checked}
                    onChange={(e) => toggleSetting(item.key, e.target.checked)}
                    className="mt-0.5 accent-[#00D4FF] w-4 h-4 shrink-0"
                  />
                </label>
              );
            })}
          </div>

          {/* Thermal Emergency Guard Thresholds */}
          <div className="bg-[#0C1018] border border-[#1E2738] rounded p-3.5 grid grid-cols-1 sm:grid-cols-3 gap-3 text-xs">
            <div>
              <div className="text-[11px] text-[#8E9BB0] mb-1">
                GPU Guard Limit ({settings.thermalGuardGpuC}°C)
              </div>
              <input
                type="range"
                min={75}
                max={92}
                value={settings.thermalGuardGpuC}
                onChange={(e) =>
                  onSaveSettings({ ...settings, thermalGuardGpuC: Number(e.target.value) })
                }
                className="w-full slider-crimson"
              />
            </div>
            <div>
              <div className="text-[11px] text-[#8E9BB0] mb-1">
                CPU Guard Limit ({settings.thermalGuardCpuC}°C)
              </div>
              <input
                type="range"
                min={85}
                max={102}
                value={settings.thermalGuardCpuC}
                onChange={(e) =>
                  onSaveSettings({ ...settings, thermalGuardCpuC: Number(e.target.value) })
                }
                className="w-full slider-crimson"
              />
            </div>
            <div>
              <div className="text-[11px] text-[#8E9BB0] mb-1">
                Sustained Window ({settings.thermalGuardDurationSecs}s)
              </div>
              <input
                type="range"
                min={3}
                max={30}
                value={settings.thermalGuardDurationSecs}
                onChange={(e) =>
                  onSaveSettings({
                    ...settings,
                    thermalGuardDurationSecs: Number(e.target.value),
                  })
                }
                className="w-full"
              />
            </div>
          </div>
        </section>

        {/* Sanitized Diagnostics JSON Export */}
        <section className="xl:col-span-5 bg-[#111621] border border-[#1E2738] rounded-md p-5 flex flex-col justify-between gap-4">
          <div className="space-y-3">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2">
                <FileJson className="w-4 h-4 text-[#00D4FF]" />
                <h3 className="text-xs font-semibold tracking-wider uppercase text-[#EEF2F8]">
                  Sanitized Diagnostics Export
                </h3>
              </div>
              <span className="inline-flex items-center gap-1 px-2 py-0.5 text-[10px] font-mono bg-[#10B981]/10 border border-[#10B981]/30 text-[#10B981] rounded">
                <ShieldCheck className="w-3 h-3" /> PII Stripped
              </span>
            </div>

            <p className="text-xs text-[#8E9BB0] leading-relaxed">
              Exports WMI thermal table probes, USB HID VID/PID descriptors, NVAPI OC bounds, and
              AWCC conflict states for bug reports. Windows usernames, hostnames, and Dell Service
              Tags are never included.
            </p>

            <div className="flex items-center gap-2 flex-wrap">
              <button
                type="button"
                disabled={exporting}
                onClick={handleExport}
                className="px-4 py-2 text-xs font-semibold uppercase tracking-wide bg-[#00D4FF] hover:bg-[#33DFFF] text-[#090C11] rounded flex items-center gap-2 disabled:opacity-50"
              >
                <FileJson className="w-3.5 h-3.5" />
                {exporting ? 'Generating...' : 'Export Sanitized Diagnostics JSON'}
              </button>

              {diagReport && (
                <>
                  <button
                    type="button"
                    onClick={handleDownloadJson}
                    className="px-3 py-2 text-xs font-medium bg-[#0C1018] border border-[#2C3A54] text-[#EEF2F8] hover:border-[#00D4FF] rounded flex items-center gap-1.5"
                  >
                    <Download className="w-3.5 h-3.5" /> Download
                  </button>
                  <button
                    type="button"
                    onClick={handleCopyJson}
                    className="px-3 py-2 text-xs font-medium bg-[#0C1018] border border-[#1E2738] text-[#8E9BB0] hover:text-[#EEF2F8] rounded flex items-center gap-1.5"
                  >
                    {copied ? <Check className="w-3.5 h-3.5 text-[#10B981]" /> : <Copy className="w-3.5 h-3.5" />}
                    {copied ? 'Copied' : 'Copy'}
                  </button>
                </>
              )}
            </div>

            {diagReport && (
              <pre className="bg-[#090C11] border border-[#1E2738] rounded p-3 text-[11px] font-mono text-[#8E9BB0] max-h-64 overflow-auto leading-relaxed">
                {JSON.stringify(diagReport, null, 2)}
              </pre>
            )}
          </div>

          {/* Browser Demo Mode Interactive Simulator Controls */}
          {demo && (
            <div className="pt-4 border-t border-[#1E2738] space-y-2.5">
              <div className="text-[11px] font-mono uppercase tracking-wider text-[#FFB020]">
                Browser Demo Simulator Controls
              </div>
              <div className="grid grid-cols-2 gap-2 text-xs">
                <button
                  type="button"
                  onClick={async () => {
                    demo.setAwccConflict(!caps.awccConflicts.hasConflict);
                    await onDemoStateMutated?.();
                  }}
                  className="px-2.5 py-1.5 bg-[#090C11] border border-[#1E2738] hover:border-[#FFB020]/50 text-[#EEF2F8] rounded text-left"
                >
                  AWCC Conflict: {caps.awccConflicts.hasConflict ? 'ON' : 'OFF'}
                </button>
                <button
                  type="button"
                  onClick={async () => {
                    demo.setDirtyShutdown(!status.dirtyShutdownRecovered);
                    await onDemoStateMutated?.();
                  }}
                  className="px-2.5 py-1.5 bg-[#090C11] border border-[#1E2738] hover:border-[#FF3B5C]/50 text-[#EEF2F8] rounded text-left"
                >
                  Dirty Recovery: {status.dirtyShutdownRecovered ? 'ON' : 'OFF'}
                </button>
                <button
                  type="button"
                  onClick={async () => {
                    const nextStatus: BiosOcStatus =
                      caps.biosOc.status === 'enabled' ? 'lockedInBios' : 'enabled';
                    demo.setBiosOcStatus(nextStatus);
                    await onDemoStateMutated?.();
                  }}
                  className="px-2.5 py-1.5 bg-[#090C11] border border-[#1E2738] hover:border-[#00D4FF]/50 text-[#EEF2F8] rounded text-left"
                >
                  BIOS OC: {caps.biosOc.status === 'enabled' ? 'Enabled' : 'Locked'}
                </button>
                <button
                  type="button"
                  onClick={async () => {
                    const nextGame =
                      status.detectedGame === 'VALORANT-Win64-Shipping.exe'
                        ? 'cs2.exe'
                        : status.detectedGame === 'cs2.exe'
                          ? null
                          : 'VALORANT-Win64-Shipping.exe';
                    demo.setSimulatedGame(nextGame);
                    await onDemoStateMutated?.();
                  }}
                  className="px-2.5 py-1.5 bg-[#090C11] border border-[#1E2738] hover:border-[#00D4FF]/50 text-[#EEF2F8] rounded text-left truncate"
                >
                  Game: {status.detectedGame ?? 'None'}
                </button>
              </div>
            </div>
          )}
        </section>
      </div>
    </div>
  );
};
