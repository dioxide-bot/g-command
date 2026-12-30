import React, { useState } from 'react';
import { X, Plus, Trash2 } from 'lucide-react';
import type {
  GameProfile,
  PowerBoostMode,
  PowerPlanPreset,
  RgbColor,
  RgbState,
  ThermalMode,
} from '../types/ipc';

const RGB_PRESET_OPTIONS: { id: string; label: string; rgb: RgbState | null }[] = [
  { id: 'none', label: 'Keep Current Lighting', rgb: null },
  {
    id: 'valorant',
    label: 'Valorant Red / Cyan Split',
    rgb: {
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
    id: 'cs2',
    label: 'CS2 Tactical Amber / Cyan',
    rgb: {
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
    id: 'cyan',
    label: 'Alien Cyan Solid',
    rgb: {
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
    },
  },
  {
    id: 'green',
    label: 'Tactical Green Solid',
    rgb: {
      enabled: true,
      brightness: 80,
      effect: {
        type: 'static',
        zones: [
          { r: 16, g: 185, b: 129 },
          { r: 16, g: 185, b: 129 },
          { r: 16, g: 185, b: 129 },
          { r: 16, g: 185, b: 129 },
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
    id: 'off',
    label: 'Lights Off (Stealth)',
    rgb: {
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
];

function guessRgbPresetId(rgb: RgbState | null): string {
  if (!rgb) return 'none';
  if (!rgb.enabled || rgb.effect.type === 'off') return 'off';
  if (rgb.effect.type === 'static' && rgb.effect.zones.length > 0) {
    const first: RgbColor = rgb.effect.zones[0];
    if (first.r > 200 && first.g < 80) return 'valorant';
    if (first.r > 200 && first.g > 140 && first.b < 60) return 'cs2';
    if (first.g > 150 && first.r < 50 && first.b < 160) return 'green';
    return 'cyan';
  }
  return 'cyan';
}

export interface ProfileEditorModalProps {
  initialProfile: GameProfile | null;
  onSave: (profile: GameProfile) => Promise<void>;
  onClose: () => void;
}

export const ProfileEditorModal: React.FC<ProfileEditorModalProps> = ({
  initialProfile,
  onSave,
  onClose,
}) => {
  const isNew = initialProfile === null;
  const [name, setName] = useState(initialProfile?.name ?? '');
  const [description, setDescription] = useState(initialProfile?.description ?? '');
  const [executables, setExecutables] = useState<string[]>(initialProfile?.executables ?? []);
  const [exeInput, setExeInput] = useState('');
  const [thermalMode, setThermalMode] = useState<ThermalMode>(
    initialProfile?.thermalMode ?? 'gMode',
  );
  const [gMode, setGMode] = useState(initialProfile?.gMode ?? true);
  const [fullSpeedFans, setFullSpeedFans] = useState(initialProfile?.fullSpeedFans ?? false);
  const [tccOffsetC, setTccOffsetC] = useState<number>(initialProfile?.tccOffsetC ?? 5);
  const [powerPlan, setPowerPlan] = useState<PowerPlanPreset>(
    initialProfile?.powerPlan ?? 'ultimatePerformance',
  );
  const [cpuBoostMode, setCpuBoostMode] = useState<PowerBoostMode>(
    initialProfile?.cpuBoostMode ?? 'aggressive',
  );
  const [applyGpuOc, setApplyGpuOc] = useState(initialProfile?.applyGpuOc ?? false);
  const [coreOffsetMhz, setCoreOffsetMhz] = useState(initialProfile?.gpuOc.coreOffsetMhz ?? 75);
  const [memOffsetMhz, setMemOffsetMhz] = useState(initialProfile?.gpuOc.memOffsetMhz ?? 0);
  const [rgbPresetId, setRgbPresetId] = useState<string>(
    guessRgbPresetId(initialProfile?.rgbOverride ?? null),
  );
  const [saving, setSaving] = useState(false);

  const addExecutable = () => {
    const trimmed = exeInput.trim();
    if (!trimmed) return;
    if (!executables.some((e) => e.toLowerCase() === trimmed.toLowerCase())) {
      setExecutables([...executables, trimmed]);
    }
    setExeInput('');
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim()) return;
    setSaving(true);
    try {
      const slug =
        initialProfile?.id ??
        `custom-${name
          .toLowerCase()
          .replace(/[^a-z0-9]+/g, '-')
          .replace(/^-|-$/g, '')}-${Date.now().toString(36)}`;
      const chosenRgb =
        RGB_PRESET_OPTIONS.find((opt) => opt.id === rgbPresetId)?.rgb ??
        initialProfile?.rgbOverride ??
        null;

      const profile: GameProfile = {
        id: slug,
        name: name.trim(),
        description: description.trim() || 'Custom hardware performance profile',
        builtin: initialProfile?.builtin ?? false,
        enabled: initialProfile?.enabled ?? true,
        executables,
        thermalMode,
        gMode: gMode || thermalMode === 'gMode',
        fullSpeedFans: fullSpeedFans || thermalMode === 'fullSpeed',
        tccOffsetC,
        powerPlan,
        cpuBoostMode,
        gpuOc: { coreOffsetMhz, memOffsetMhz },
        applyGpuOc,
        rgbOverride: chosenRgb,
      };
      await onSave(profile);
      onClose();
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-4">
      <div className="bg-[#111621] border border-[#2C3A54] rounded-md w-full max-w-2xl max-h-[90vh] flex flex-col overflow-hidden">
        <div className="flex items-center justify-between px-5 py-3.5 border-b border-[#1E2738]">
          <div>
            <h2 className="text-sm font-semibold tracking-wide uppercase text-[#EEF2F8]">
              {isNew ? 'Create Game Profile' : `Edit Profile — ${initialProfile.name}`}
            </h2>
            <p className="text-xs text-[#8E9BB0]">
              Read-only Toolhelp32 auto-switch matching (Riot Vanguard &amp; VAC safe)
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="p-1.5 text-[#8E9BB0] hover:text-[#EEF2F8] rounded hover:bg-[#1E2738]"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <form onSubmit={handleSubmit} className="p-5 space-y-4 overflow-y-auto">
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div>
              <label className="block text-xs font-medium text-[#8E9BB0] mb-1">
                Profile Name
              </label>
              <input
                type="text"
                required
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="e.g. Apex Legends Ranked"
                className="w-full px-3 py-2 text-sm bg-[#090C11] border border-[#1E2738] rounded text-[#EEF2F8] focus:outline-none focus:border-[#00D4FF]"
              />
            </div>
            <div>
              <label className="block text-xs font-medium text-[#8E9BB0] mb-1">
                Description
              </label>
              <input
                type="text"
                value={description}
                onChange={(e) => setDescription(e.target.value)}
                placeholder="Short tuning summary"
                className="w-full px-3 py-2 text-sm bg-[#090C11] border border-[#1E2738] rounded text-[#EEF2F8] focus:outline-none focus:border-[#00D4FF]"
              />
            </div>
          </div>

          {/* Executable List */}
          <div>
            <label className="block text-xs font-medium text-[#8E9BB0] mb-1">
              Trigger Executables (Auto-Switch Process Basenames)
            </label>
            <div className="flex gap-2">
              <input
                type="text"
                value={exeInput}
                onChange={(e) => setExeInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    addExecutable();
                  }
                }}
                placeholder="e.g. VALORANT-Win64-Shipping.exe or r5apex.exe"
                className="flex-1 px-3 py-1.5 text-sm font-mono bg-[#090C11] border border-[#1E2738] rounded text-[#EEF2F8] focus:outline-none focus:border-[#00D4FF]"
              />
              <button
                type="button"
                onClick={addExecutable}
                className="px-3 py-1.5 text-xs font-medium bg-[#161D2C] border border-[#2C3A54] text-[#00D4FF] rounded hover:border-[#00D4FF] flex items-center gap-1"
              >
                <Plus className="w-3.5 h-3.5" /> Add
              </button>
            </div>
            {executables.length > 0 && (
              <div className="flex flex-wrap gap-1.5 mt-2">
                {executables.map((exe) => (
                  <span
                    key={exe}
                    className="inline-flex items-center gap-1.5 px-2 py-0.5 text-xs font-mono bg-[#090C11] border border-[#1E2738] rounded text-[#EEF2F8]"
                  >
                    {exe}
                    <button
                      type="button"
                      onClick={() => setExecutables(executables.filter((x) => x !== exe))}
                      className="text-[#5A677D] hover:text-[#FF3B5C]"
                    >
                      <Trash2 className="w-3 h-3" />
                    </button>
                  </span>
                ))}
              </div>
            )}
          </div>

          {/* Thermal & Power Grid */}
          <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
            <div>
              <label className="block text-xs font-medium text-[#8E9BB0] mb-1">
                Thermal Profile
              </label>
              <select
                value={thermalMode}
                onChange={(e) => {
                  const val = e.target.value as ThermalMode;
                  setThermalMode(val);
                  if (val === 'gMode') {
                    setGMode(true);
                    setFullSpeedFans(false);
                  } else if (val === 'fullSpeed') {
                    setGMode(false);
                    setFullSpeedFans(true);
                  }
                }}
                className="w-full px-2.5 py-2 text-xs bg-[#090C11] border border-[#1E2738] rounded text-[#EEF2F8] focus:outline-none focus:border-[#00D4FF]"
              >
                <option value="gMode">G-Mode (0xAB)</option>
                <option value="balancedPerformance">Performance (0xA1)</option>
                <option value="balanced">Balanced (0xA0)</option>
                <option value="fullSpeed">Full Speed (0xA4)</option>
                <option value="cool">Cool (0xA2)</option>
                <option value="quiet">Quiet (0xA3)</option>
                <option value="custom">Custom (0x00)</option>
              </select>
            </div>
            <div>
              <label className="block text-xs font-medium text-[#8E9BB0] mb-1">
                CPU Boost (PERFBOOSTMODE)
              </label>
              <select
                value={cpuBoostMode}
                onChange={(e) => setCpuBoostMode(e.target.value as PowerBoostMode)}
                className="w-full px-2.5 py-2 text-xs bg-[#090C11] border border-[#1E2738] rounded text-[#EEF2F8] focus:outline-none focus:border-[#00D4FF]"
              >
                <option value="disabled">Disabled</option>
                <option value="enabled">Enabled</option>
                <option value="aggressive">Aggressive</option>
                <option value="efficientEnabled">Efficient Enabled</option>
                <option value="efficientAggressive">Efficient Aggressive</option>
              </select>
            </div>
            <div>
              <label className="block text-xs font-medium text-[#8E9BB0] mb-1">
                Windows Power Plan
              </label>
              <select
                value={powerPlan}
                onChange={(e) => setPowerPlan(e.target.value as PowerPlanPreset)}
                className="w-full px-2.5 py-2 text-xs bg-[#090C11] border border-[#1E2738] rounded text-[#EEF2F8] focus:outline-none focus:border-[#00D4FF]"
              >
                <option value="ultimatePerformance">Ultimate Performance</option>
                <option value="highPerformance">High Performance</option>
                <option value="balanced">Balanced</option>
                <option value="powerSaver">Power Saver</option>
              </select>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-6 pt-1">
            <label className="flex items-center gap-2 text-xs text-[#EEF2F8] cursor-pointer">
              <input
                type="checkbox"
                checked={gMode}
                onChange={(e) => setGMode(e.target.checked)}
                className="accent-[#FF3B5C]"
              />
              Engage G-Mode (Max Cooling + PL1/PL2 Boost)
            </label>
            <label className="flex items-center gap-2 text-xs text-[#EEF2F8] cursor-pointer">
              <input
                type="checkbox"
                checked={fullSpeedFans}
                onChange={(e) => setFullSpeedFans(e.target.checked)}
                className="accent-[#00D4FF]"
              />
              Full Speed Fans
            </label>
          </div>

          {/* TCC Offset & RGB Preset */}
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 bg-[#090C11] border border-[#1E2738] rounded p-3.5">
            <div>
              <div className="flex items-center justify-between text-xs mb-1.5">
                <span className="text-[#8E9BB0]">TCC Activation Offset</span>
                <span className="font-mono tabular-nums text-[#00D4FF]">
                  -{tccOffsetC}°C (TjMax {100 - tccOffsetC}°C)
                </span>
              </div>
              <input
                type="range"
                min={0}
                max={15}
                step={1}
                value={tccOffsetC}
                onChange={(e) => setTccOffsetC(Number(e.target.value))}
                className="w-full"
              />
            </div>

            <div>
              <label className="block text-xs text-[#8E9BB0] mb-1">Keyboard RGB Preset</label>
              <select
                value={rgbPresetId}
                onChange={(e) => setRgbPresetId(e.target.value)}
                className="w-full px-2.5 py-1.5 text-xs bg-[#111621] border border-[#1E2738] rounded text-[#EEF2F8] focus:outline-none focus:border-[#00D4FF]"
              >
                {RGB_PRESET_OPTIONS.map((opt) => (
                  <option key={opt.id} value={opt.id}>
                    {opt.label}
                  </option>
                ))}
              </select>
            </div>
          </div>

          {/* Optional GPU OC */}
          <div className="bg-[#090C11] border border-[#1E2738] rounded p-3.5 space-y-3">
            <label className="flex items-center justify-between cursor-pointer">
              <div>
                <div className="text-xs font-medium text-[#EEF2F8]">
                  Apply NVIDIA GPU Overclock (Opt-In)
                </div>
                <div className="text-[11px] text-[#5A677D]">
                  Clamped to safe laptop bounds; auto-reverts to stock on exit or battery
                </div>
              </div>
              <input
                type="checkbox"
                checked={applyGpuOc}
                onChange={(e) => setApplyGpuOc(e.target.checked)}
                className="accent-[#FFB020] w-4 h-4"
              />
            </label>

            {applyGpuOc && (
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 pt-1">
                <div>
                  <div className="flex justify-between text-xs mb-1">
                    <span className="text-[#8E9BB0]">Core Offset</span>
                    <span className="font-mono tabular-nums text-[#FFB020]">
                      {coreOffsetMhz >= 0 ? `+${coreOffsetMhz}` : coreOffsetMhz} MHz
                    </span>
                  </div>
                  <input
                    type="range"
                    min={-300}
                    max={200}
                    step={5}
                    value={coreOffsetMhz}
                    onChange={(e) => setCoreOffsetMhz(Number(e.target.value))}
                    className="w-full slider-amber"
                  />
                </div>
                <div>
                  <div className="flex justify-between text-xs mb-1">
                    <span className="text-[#8E9BB0]">Memory Offset</span>
                    <span className="font-mono tabular-nums text-[#FFB020]">
                      {memOffsetMhz >= 0 ? `+${memOffsetMhz}` : memOffsetMhz} MHz
                    </span>
                  </div>
                  <input
                    type="range"
                    min={-500}
                    max={600}
                    step={25}
                    value={memOffsetMhz}
                    onChange={(e) => setMemOffsetMhz(Number(e.target.value))}
                    className="w-full slider-amber"
                  />
                </div>
              </div>
            )}
          </div>

          <div className="flex justify-end gap-2 pt-2 border-t border-[#1E2738]">
            <button
              type="button"
              onClick={onClose}
              className="px-4 py-2 text-xs font-medium text-[#8E9BB0] hover:text-[#EEF2F8] bg-[#090C11] border border-[#1E2738] rounded"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={saving || !name.trim()}
              className="px-4 py-2 text-xs font-semibold text-[#090C11] bg-[#00D4FF] hover:bg-[#33DFFF] disabled:opacity-50 rounded"
            >
              {saving ? 'Saving...' : 'Save Profile'}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
};
