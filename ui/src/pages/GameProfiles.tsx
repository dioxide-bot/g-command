import React, { useState } from 'react';
import {
  Edit3,
  Gamepad2,
  Play,
  Plus,
  Radio,
  ShieldCheck,
  Trash2,
} from 'lucide-react';
import {
  rgbToHex,
  type AppSettings,
  type GameProfile,
  type TelemetrySnapshot,
  type ThermalMode,
} from '../types/ipc';
import { ProfileEditorModal } from '../components/ProfileEditorModal';

export interface GameProfilesProps {
  profiles: GameProfile[];
  telemetry: TelemetrySnapshot;
  settings: AppSettings;
  onSaveProfile: (profile: GameProfile) => Promise<void>;
  onDeleteProfile: (id: string) => Promise<void>;
  onActivateProfile: (id: string) => Promise<void>;
  onToggleAutoSwitch: (enabled: boolean) => Promise<void>;
}

const MODE_LABELS: Record<ThermalMode, string> = {
  balanced: 'Balanced',
  balancedPerformance: 'Performance',
  cool: 'Cool',
  quiet: 'Quiet',
  fullSpeed: 'Full Speed',
  batterySaver: 'Battery Saver',
  gMode: 'G-Mode',
  custom: 'Custom',
};

export const GameProfiles: React.FC<GameProfilesProps> = ({
  profiles,
  telemetry,
  settings,
  onSaveProfile,
  onDeleteProfile,
  onActivateProfile,
  onToggleAutoSwitch,
}) => {
  const [editingProfile, setEditingProfile] = useState<GameProfile | null | undefined>(
    undefined,
  );
  const [activatingId, setActivatingId] = useState<string | null>(null);

  const handleActivate = async (id: string) => {
    setActivatingId(id);
    try {
      await onActivateProfile(id);
    } finally {
      setActivatingId(null);
    }
  };

  const handleToggleProfileEnabled = async (profile: GameProfile) => {
    await onSaveProfile({ ...profile, enabled: !profile.enabled });
  };

  return (
    <div className="space-y-5">
      {/* Header & Auto-Switch Control Bar */}
      <div className="bg-[#111621] border border-[#1E2738] rounded-md p-4 flex flex-col md:flex-row md:items-center justify-between gap-4">
        <div className="flex items-start gap-3">
          <Gamepad2 className="w-5 h-5 text-[#00D4FF] mt-0.5 shrink-0" />
          <div>
            <div className="flex items-center gap-2 flex-wrap">
              <h2 className="text-sm font-semibold tracking-wider uppercase text-[#EEF2F8]">
                Game Profiles &amp; Auto-Switch Engine
              </h2>
              <span className="inline-flex items-center gap-1 px-2 py-0.5 text-[10px] font-mono bg-[#10B981]/10 border border-[#10B981]/30 text-[#10B981] rounded">
                <ShieldCheck className="w-3 h-3" /> Toolhelp32 Read-Only
              </span>
            </div>
            <p className="text-xs text-[#8E9BB0] mt-0.5">
              Polls process basenames at 0.5 Hz with launch/exit debounce — zero{' '}
              <code className="font-mono text-[#EEF2F8]/80">OpenProcess</code> or DLL injection.
            </p>
          </div>
        </div>

        <div className="flex items-center gap-3 flex-wrap">
          <label className="flex items-center gap-2.5 px-3 py-1.5 bg-[#090C11] border border-[#1E2738] rounded cursor-pointer">
            <Radio
              className={`w-3.5 h-3.5 ${
                settings.autoSwitchGameProfiles ? 'text-[#10B981]' : 'text-[#5A677D]'
              }`}
            />
            <span className="text-xs font-medium text-[#EEF2F8]">Auto-Switch</span>
            <input
              type="checkbox"
              checked={settings.autoSwitchGameProfiles}
              onChange={(e) => onToggleAutoSwitch(e.target.checked)}
              className="accent-[#00D4FF] w-3.5 h-3.5"
            />
          </label>

          <button
            type="button"
            onClick={() => setEditingProfile(null)}
            className="px-3.5 py-2 text-xs font-semibold uppercase tracking-wide bg-[#00D4FF] hover:bg-[#33DFFF] text-[#090C11] rounded flex items-center gap-1.5"
          >
            <Plus className="w-3.5 h-3.5" /> New Profile
          </button>
        </div>
      </div>

      {/* Live Detected Process Indicator */}
      {telemetry.detectedGame && (
        <div className="bg-[#00D4FF]/10 border border-[#00D4FF]/40 rounded-md px-4 py-2.5 flex items-center justify-between text-xs">
          <div className="flex items-center gap-2">
            <span className="w-2 h-2 rounded-full bg-[#00D4FF]" />
            <span className="text-[#8E9BB0]">Active Game Process Detected:</span>
            <span className="font-mono font-semibold text-[#00D4FF]">
              {telemetry.detectedGame}
            </span>
          </div>
          <span className="font-mono text-[11px] text-[#8E9BB0]">
            Clean baseline restore armed on exit
          </span>
        </div>
      )}

      {/* Profile Cards Grid */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
        {profiles.map((profile) => {
          const isActive = telemetry.activeProfileId === profile.id;
          const isEsportsTrigger = profile.executables.length > 0;
          const rgbZones =
            profile.rgbOverride?.enabled &&
            profile.rgbOverride.effect.type === 'static' &&
            profile.rgbOverride.effect.zones.length > 0
              ? profile.rgbOverride.effect.zones.slice(0, 4)
              : null;

          return (
            <div
              key={profile.id}
              className={`bg-[#111621] border rounded-md p-4 flex flex-col justify-between gap-4 transition-colors ${
                isActive ? 'border-[#00D4FF]' : 'border-[#1E2738]'
              }`}
            >
              <div className="space-y-3">
                <div className="flex items-start justify-between gap-2">
                  <div>
                    <div className="flex items-center gap-2 flex-wrap">
                      <h3 className="text-sm font-semibold text-[#EEF2F8]">{profile.name}</h3>
                      {isActive && (
                        <span className="px-2 py-0.5 text-[10px] font-mono font-semibold uppercase bg-[#00D4FF]/15 border border-[#00D4FF]/40 text-[#00D4FF] rounded">
                          ACTIVE
                        </span>
                      )}
                      {profile.builtin && (
                        <span className="px-1.5 py-0.5 text-[10px] font-mono uppercase bg-[#090C11] border border-[#1E2738] text-[#8E9BB0] rounded">
                          BUILT-IN
                        </span>
                      )}
                    </div>
                    <p className="text-xs text-[#8E9BB0] mt-1 leading-relaxed">
                      {profile.description}
                    </p>
                  </div>

                  {/* Auto-switch enable checkbox for game-triggered profiles */}
                  {isEsportsTrigger && (
                    <label
                      className="flex items-center gap-1.5 text-[11px] font-mono text-[#8E9BB0] shrink-0 cursor-pointer"
                      title="Enable automatic profile switch when executable runs"
                    >
                      <input
                        type="checkbox"
                        checked={profile.enabled}
                        onChange={() => handleToggleProfileEnabled(profile)}
                        className="accent-[#10B981]"
                      />
                      AUTO
                    </label>
                  )}
                </div>

                {/* Executable Chips */}
                {profile.executables.length > 0 && (
                  <div className="flex flex-wrap gap-1.5">
                    {profile.executables.map((exe) => (
                      <span
                        key={exe}
                        className="px-2 py-0.5 text-[11px] font-mono bg-[#090C11] border border-[#2C3A54] text-[#00D4FF] rounded"
                      >
                        {exe}
                      </span>
                    ))}
                  </div>
                )}

                {/* Tuning Metadata Grid */}
                <div className="grid grid-cols-2 sm:grid-cols-4 gap-2 text-[11px] font-mono tabular-nums">
                  <div className="bg-[#090C11] border border-[#1E2738] rounded px-2.5 py-1.5">
                    <div className="text-[10px] text-[#5A677D] uppercase">Thermal</div>
                    <div
                      className={
                        profile.gMode ? 'text-[#FF3B5C] font-semibold' : 'text-[#EEF2F8]'
                      }
                    >
                      {profile.gMode ? 'G-Mode' : MODE_LABELS[profile.thermalMode]}
                    </div>
                  </div>
                  <div className="bg-[#090C11] border border-[#1E2738] rounded px-2.5 py-1.5">
                    <div className="text-[10px] text-[#5A677D] uppercase">TCC Cap</div>
                    <div className="text-[#EEF2F8]">
                      {profile.tccOffsetC !== null ? `${100 - profile.tccOffsetC}°C` : 'Unchanged'}
                    </div>
                  </div>
                  <div className="bg-[#090C11] border border-[#1E2738] rounded px-2.5 py-1.5">
                    <div className="text-[10px] text-[#5A677D] uppercase">GPU OC</div>
                    <div
                      className={
                        profile.applyGpuOc ? 'text-[#FFB020] font-semibold' : 'text-[#5A677D]'
                      }
                    >
                      {profile.applyGpuOc
                        ? `+${profile.gpuOc.coreOffsetMhz}/+${profile.gpuOc.memOffsetMhz}`
                        : 'Stock (Off)'}
                    </div>
                  </div>
                  <div className="bg-[#090C11] border border-[#1E2738] rounded px-2.5 py-1.5">
                    <div className="text-[10px] text-[#5A677D] uppercase">CPU Boost</div>
                    <div className="text-[#EEF2F8] truncate">{profile.cpuBoostMode}</div>
                  </div>
                </div>

                {/* Mini 4-Zone RGB Swatch Strip */}
                {rgbZones && (
                  <div className="flex items-center gap-2">
                    <span className="text-[10px] font-mono uppercase text-[#5A677D]">RGB:</span>
                    <div className="flex-1 grid grid-cols-4 gap-1 h-1.5">
                      {rgbZones.map((c, idx) => (
                        <div
                          key={idx}
                          className="rounded-sm"
                          style={{ backgroundColor: rgbToHex(c) }}
                        />
                      ))}
                    </div>
                  </div>
                )}
              </div>

              {/* Card Action Footer */}
              <div className="flex items-center justify-between pt-3 border-t border-[#1E2738]">
                <div className="flex items-center gap-1.5">
                  <button
                    type="button"
                    onClick={() => setEditingProfile(profile)}
                    className="px-2.5 py-1.5 text-xs font-medium bg-[#090C11] border border-[#1E2738] hover:border-[#2C3A54] text-[#8E9BB0] hover:text-[#EEF2F8] rounded flex items-center gap-1.5"
                  >
                    <Edit3 className="w-3.5 h-3.5" /> Edit
                  </button>
                  {!profile.builtin && (
                    <button
                      type="button"
                      onClick={() => onDeleteProfile(profile.id)}
                      className="px-2.5 py-1.5 text-xs font-medium bg-[#090C11] border border-[#1E2738] hover:border-[#FF3B5C]/60 text-[#8E9BB0] hover:text-[#FF3B5C] rounded flex items-center gap-1.5"
                    >
                      <Trash2 className="w-3.5 h-3.5" /> Delete
                    </button>
                  )}
                </div>

                <button
                  type="button"
                  disabled={activatingId === profile.id}
                  onClick={() => handleActivate(profile.id)}
                  className={`px-3.5 py-1.5 text-xs font-semibold uppercase tracking-wide rounded flex items-center gap-1.5 transition-colors ${
                    isActive
                      ? 'bg-[#00D4FF]/15 border border-[#00D4FF]/50 text-[#00D4FF]'
                      : 'bg-[#161D2C] border border-[#2C3A54] text-[#EEF2F8] hover:border-[#00D4FF] hover:text-[#00D4FF]'
                  }`}
                >
                  <Play className="w-3 h-3" />
                  {activatingId === profile.id
                    ? 'Applying...'
                    : isActive
                      ? 'Re-Apply'
                      : 'Activate'}
                </button>
              </div>
            </div>
          );
        })}
      </div>

      {/* Custom / Built-In Profile Editor Modal */}
      {editingProfile !== undefined && (
        <ProfileEditorModal
          initialProfile={editingProfile}
          onSave={onSaveProfile}
          onClose={() => setEditingProfile(undefined)}
        />
      )}
    </div>
  );
};
