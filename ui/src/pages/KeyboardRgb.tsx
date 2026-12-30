import React, { useEffect, useRef, useState } from 'react';
import { Crosshair, Keyboard, Palette, Power, Sliders, Sparkles } from 'lucide-react';
import {
  hexToRgb,
  rgbToHex,
  type RgbColor,
  type RgbDeviceCapabilities,
  type RgbEffect,
  type RgbState,
} from '../types/ipc';
import { KeyboardDeck } from '../components/KeyboardDeck';

interface EsportsPalette {
  name: string;
  hex: string;
  color: RgbColor;
}

const ESPORTS_PALETTES: EsportsPalette[] = [
  { name: 'Alien Cyan', hex: '#00D4FF', color: { r: 0, g: 212, b: 255 } },
  { name: 'Valorant Red', hex: '#FF2A4B', color: { r: 255, g: 42, b: 75 } },
  { name: 'CS2 Amber', hex: '#FFB020', color: { r: 255, g: 176, b: 32 } },
  { name: 'Arctic White', hex: '#F8FAFC', color: { r: 248, g: 250, b: 252 } },
  { name: 'Tactical Green', hex: '#10B981', color: { r: 16, g: 185, b: 129 } },
];

type EffectSelectorKey = 'static' | 'breathing' | 'spectrum' | 'wave' | 'morph' | 'off';

const EFFECT_OPTIONS: { key: EffectSelectorKey; label: string; desc: string }[] = [
  { key: 'static', label: 'Static', desc: 'Zero CPU · per-zone color lock' },
  { key: 'breathing', label: 'Breathing', desc: 'Smooth hardware pulse fade' },
  { key: 'spectrum', label: 'Spectrum', desc: 'Continuous full-hue sweep' },
  { key: 'wave', label: 'Wave', desc: 'Rolling 4-zone esports wave' },
  { key: 'morph', label: 'Color Cycle', desc: 'Multi-color tactical morph' },
  { key: 'off', label: 'Off', desc: '0% brightness stealth mode' },
];

const G15_ZONE_IDS: [number, number, number, number] = [8, 9, 10, 11];
const G5_G7_ZONE_IDS: [number, number, number, number] = [0, 1, 2, 3];

export interface KeyboardRgbProps {
  rgbState: RgbState;
  capabilities: RgbDeviceCapabilities;
  cpuTempC?: number | null;
  onApplyRgb: (next: RgbState) => Promise<void>;
  onIdentifyZones: (zoneIds: [number, number, number, number]) => Promise<void>;
}

function getPrimaryColor(rgbState: RgbState, selectedZone: number | 'all'): RgbColor {
  const eff = rgbState.effect;
  if (eff.type === 'static') {
    if (selectedZone !== 'all' && eff.zones[selectedZone]) {
      return eff.zones[selectedZone];
    }
    return eff.zones[0] ?? { r: 0, g: 212, b: 255 };
  }
  if (eff.type === 'breathing' || eff.type === 'pulse') {
    return eff.color;
  }
  if ((eff.type === 'wave' || eff.type === 'morph') && eff.colors.length > 0) {
    return eff.colors[0];
  }
  return { r: 0, g: 212, b: 255 };
}

function getEffectSpeed(effect: RgbEffect): number {
  if ('speed' in effect) return effect.speed;
  return 5;
}

export const KeyboardRgb: React.FC<KeyboardRgbProps> = ({
  rgbState,
  capabilities,
  cpuTempC,
  onApplyRgb,
  onIdentifyZones,
}) => {
  const [selectedZone, setSelectedZone] = useState<number | 'all'>('all');
  const [visualMode, setVisualMode] = useState<'4zone' | 'perKey'>(
    capabilities.supportsPerKey ? 'perKey' : '4zone',
  );
  const [perKeyColors, setPerKeyColors] = useState<Record<string, RgbColor>>({});
  const [identifying, setIdentifying] = useState(false);
  const identifyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (identifyTimerRef.current !== null) {
        window.clearTimeout(identifyTimerRef.current);
      }
    };
  }, []);

  const activeColor = getPrimaryColor(rgbState, selectedZone);
  const activeHex = rgbToHex(activeColor);
  const speed = getEffectSpeed(rgbState.effect);

  const currentZoneMapping: 'g15' | 'g5' =
    rgbState.zoneConfig.zoneIds[0] === 0 ? 'g5' : 'g15';

  const commitState = async (next: RgbState) => {
    await onApplyRgb(next);
  };

  const applyColor = async (color: RgbColor) => {
    const eff = rgbState.effect;
    let nextEffect: RgbEffect;

    if (eff.type === 'static' || eff.type === 'off') {
      const baseZones: RgbColor[] =
        eff.type === 'static' && eff.zones.length >= 4
          ? [...eff.zones.slice(0, 4)]
          : [color, color, color, color];
      if (selectedZone === 'all') {
        nextEffect = { type: 'static', zones: [color, color, color, color] };
      } else {
        baseZones[selectedZone] = color;
        nextEffect = { type: 'static', zones: baseZones };
      }
    } else if (eff.type === 'breathing') {
      nextEffect = { type: 'breathing', color, speed: eff.speed };
    } else if (eff.type === 'pulse') {
      nextEffect = { type: 'pulse', color, speed: eff.speed };
    } else if (eff.type === 'wave') {
      nextEffect = {
        type: 'wave',
        colors: [color, { r: 0, g: 212, b: 255 }],
        speed: eff.speed,
      };
    } else if (eff.type === 'morph') {
      nextEffect = {
        type: 'morph',
        colors: [color, { r: 0, g: 212, b: 255 }, { r: 255, g: 176, b: 32 }],
        speed: eff.speed,
      };
    } else {
      nextEffect = { type: 'static', zones: [color, color, color, color] };
    }

    await commitState({
      ...rgbState,
      enabled: true,
      brightness: rgbState.brightness === 0 ? 85 : rgbState.brightness,
      effect: nextEffect,
    });
  };

  const selectEffect = async (key: EffectSelectorKey) => {
    const curSpeed = speed;
    let nextEffect: RgbEffect;
    let enabled = true;

    switch (key) {
      case 'static':
        nextEffect = {
          type: 'static',
          zones: [activeColor, activeColor, activeColor, activeColor],
        };
        break;
      case 'breathing':
        nextEffect = { type: 'breathing', color: activeColor, speed: curSpeed };
        break;
      case 'spectrum':
        nextEffect = { type: 'spectrum', speed: curSpeed };
        break;
      case 'wave':
        nextEffect = {
          type: 'wave',
          colors: [activeColor, { r: 255, g: 59, b: 92 }, { r: 0, g: 212, b: 255 }],
          speed: curSpeed,
        };
        break;
      case 'morph':
        nextEffect = {
          type: 'morph',
          colors: [activeColor, { r: 255, g: 176, b: 32 }, { r: 16, g: 185, b: 129 }],
          speed: curSpeed,
        };
        break;
      case 'off':
        nextEffect = { type: 'off' };
        enabled = false;
        break;
    }

    await commitState({
      ...rgbState,
      enabled,
      effect: nextEffect,
    });
  };

  const handleSpeedChange = async (nextSpeed: number) => {
    const eff = rgbState.effect;
    if (!('speed' in eff)) return;
    await commitState({
      ...rgbState,
      effect: { ...eff, speed: nextSpeed },
    });
  };

  const handleBrightnessChange = async (nextBrightness: number) => {
    await commitState({
      ...rgbState,
      enabled: nextBrightness > 0 && rgbState.effect.type !== 'off',
      brightness: nextBrightness,
    });
  };

  const handleZoneMappingChange = async (mapping: 'g15' | 'g5') => {
    const ids = mapping === 'g15' ? G15_ZONE_IDS : G5_G7_ZONE_IDS;
    await commitState({
      ...rgbState,
      zoneConfig: {
        ...rgbState.zoneConfig,
        zoneIds: [...ids] as [number, number, number, number],
        customRemapped: true,
      },
    });
  };

  const handleIdentifyZones = async () => {
    if (identifyTimerRef.current !== null) {
      window.clearTimeout(identifyTimerRef.current);
    }
    setIdentifying(true);
    try {
      await onIdentifyZones(rgbState.zoneConfig.zoneIds);
    } finally {
      identifyTimerRef.current = window.setTimeout(() => {
        setIdentifying(false);
        identifyTimerRef.current = null;
      }, 2600);
    }
  };

  const handlePaintKey = (keyId: string) => {
    setPerKeyColors((prev) => ({
      ...prev,
      [keyId]: activeColor,
    }));
  };

  const applyWasdEsportsHighlight = () => {
    setPerKeyColors({
      w: { r: 255, g: 42, b: 75 },
      a: { r: 255, g: 42, b: 75 },
      s: { r: 255, g: 42, b: 75 },
      d: { r: 255, g: 42, b: 75 },
      f9: { r: 255, g: 176, b: 32 },
      esc: { r: 255, g: 42, b: 75 },
    });
  };

  const vidHex =
    capabilities.vid !== null
      ? `0x${capabilities.vid.toString(16).toUpperCase().padStart(4, '0')}`
      : 'N/A';
  const pidHex =
    capabilities.pid !== null
      ? `0x${capabilities.pid.toString(16).toUpperCase().padStart(4, '0')}`
      : 'N/A';

  return (
    <div className="space-y-5">
      {/* Header & Visual Mode Switch */}
      <div className="bg-[#111621] border border-[#1E2738] rounded-md p-4 flex flex-col md:flex-row md:items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <Keyboard className="w-5 h-5 text-[#00D4FF]" />
          <div>
            <div className="flex items-center gap-2">
              <h2 className="text-sm font-semibold tracking-wider uppercase text-[#EEF2F8]">
                Dell G-Series Keyboard Lighting Deck
              </h2>
              <span className="px-2 py-0.5 text-[11px] font-mono bg-[#090C11] border border-[#1E2738] text-[#8E9BB0] rounded">
                HID {vidHex}:{pidHex}
              </span>
            </div>
            <p className="text-xs text-[#8E9BB0]">{capabilities.protocolName}</p>
          </div>
        </div>

        <div className="flex items-center gap-2">
          {/* 4-Zone vs Per-Key Visual Mode Toggle */}
          <div className="inline-flex bg-[#090C11] border border-[#1E2738] rounded p-0.5">
            <button
              type="button"
              onClick={() => setVisualMode('4zone')}
              className={`px-3 py-1 text-xs font-medium rounded-sm transition-colors ${
                visualMode === '4zone'
                  ? 'bg-[#161D2C] text-[#00D4FF] border border-[#00D4FF]/30'
                  : 'text-[#8E9BB0] hover:text-[#EEF2F8]'
              }`}
            >
              4-Zone (V4)
            </button>
            <button
              type="button"
              onClick={() => setVisualMode('perKey')}
              className={`px-3 py-1 text-xs font-medium rounded-sm transition-colors ${
                visualMode === 'perKey'
                  ? 'bg-[#161D2C] text-[#00D4FF] border border-[#00D4FF]/30'
                  : 'text-[#8E9BB0] hover:text-[#EEF2F8]'
              }`}
            >
              Per-Key (G16 Darfon V5)
            </button>
          </div>

          <button
            type="button"
            onClick={() =>
              commitState({
                ...rgbState,
                enabled: !rgbState.enabled,
                effect:
                  !rgbState.enabled && rgbState.effect.type === 'off'
                    ? { type: 'static', zones: [activeColor, activeColor, activeColor, activeColor] }
                    : rgbState.effect,
              })
            }
            className={`px-3 py-1.5 text-xs font-mono font-semibold uppercase rounded border flex items-center gap-1.5 ${
              rgbState.enabled && rgbState.effect.type !== 'off'
                ? 'bg-[#00D4FF]/15 border-[#00D4FF]/40 text-[#00D4FF]'
                : 'bg-[#090C11] border-[#1E2738] text-[#8E9BB0]'
            }`}
          >
            <Power className="w-3.5 h-3.5" />
            {rgbState.enabled && rgbState.effect.type !== 'off' ? 'ON' : 'OFF'}
          </button>
        </div>
      </div>

      {/* Interactive Keyboard Visual Deck */}
      <KeyboardDeck
        rgbState={rgbState}
        selectedZone={selectedZone}
        onSelectZone={setSelectedZone}
        visualMode={visualMode}
        perKeyColors={perKeyColors}
        onPaintKey={handlePaintKey}
        identifyingZones={identifying}
        cpuTempC={cpuTempC}
      />

      {visualMode === 'perKey' && (
        <div className="flex items-center justify-between bg-[#111621] border border-[#1E2738] rounded-md px-4 py-2.5 text-xs">
          <span className="text-[#8E9BB0]">
            Per-Key Darfon V5 (<code className="font-mono text-[#EEF2F8]">0x0D62:0xCCBC</code>) canvas — pick a color below and click individual keys.
          </span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={applyWasdEsportsHighlight}
              className="px-2.5 py-1 text-xs font-medium bg-[#090C11] border border-[#2C3A54] text-[#00D4FF] rounded hover:border-[#00D4FF]"
            >
              WASD Esports Highlight
            </button>
            <button
              type="button"
              onClick={() => setPerKeyColors({})}
              className="px-2.5 py-1 text-xs text-[#8E9BB0] hover:text-[#EEF2F8] bg-[#090C11] border border-[#1E2738] rounded"
            >
              Clear Overrides
            </button>
          </div>
        </div>
      )}

      {/* Controls Grid */}
      <div className="grid grid-cols-1 lg:grid-cols-12 gap-4">
        {/* Color Picker & Quick Esports Palettes */}
        <div className="lg:col-span-5 bg-[#111621] border border-[#1E2738] rounded-md p-5 space-y-4">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2">
              <Palette className="w-4 h-4 text-[#00D4FF]" />
              <h3 className="text-xs font-semibold tracking-wider uppercase text-[#EEF2F8]">
                Color &amp; Esports Palettes
              </h3>
            </div>
            {visualMode === '4zone' && (
              <button
                type="button"
                onClick={() => setSelectedZone('all')}
                className={`text-[11px] font-mono px-2 py-0.5 rounded border ${
                  selectedZone === 'all'
                    ? 'bg-[#00D4FF]/15 border-[#00D4FF]/40 text-[#00D4FF]'
                    : 'bg-[#090C11] border-[#1E2738] text-[#8E9BB0] hover:text-[#EEF2F8]'
                }`}
              >
                {selectedZone === 'all' ? 'All 4 Zones' : `Zone ${selectedZone + 1} · Reset All`}
              </button>
            )}
          </div>

          {/* Native Color Picker + Hex Input */}
          <div className="flex items-center gap-3 bg-[#090C11] border border-[#1E2738] rounded p-3">
            <input
              type="color"
              aria-label="RGB color picker"
              value={activeHex}
              onChange={(e) => applyColor(hexToRgb(e.target.value))}
              className="w-12 h-10 bg-transparent border-0 cursor-pointer rounded shrink-0"
            />
            <div className="flex-1 min-w-0">
              <div className="text-[11px] uppercase tracking-wider text-[#5A677D]">
                Selected Hex / sRGB
              </div>
              <div className="flex items-center gap-2 mt-0.5">
                <span className="text-sm font-mono font-semibold tabular-nums text-[#EEF2F8]">
                  {activeHex}
                </span>
                <span className="text-xs font-mono tabular-nums text-[#8E9BB0]">
                  ({activeColor.r}, {activeColor.g}, {activeColor.b})
                </span>
              </div>
            </div>
          </div>

          {/* Quick Esports Palettes */}
          <div className="space-y-2">
            <div className="text-[11px] uppercase tracking-wider text-[#5A677D]">
              Quick Esports Palettes
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
              {ESPORTS_PALETTES.map((pal) => {
                const isMatch = activeHex === pal.hex;
                return (
                  <button
                    key={pal.name}
                    type="button"
                    onClick={() => applyColor(pal.color)}
                    className={`flex items-center gap-2.5 px-3 py-2 rounded border text-left transition-colors ${
                      isMatch
                        ? 'bg-[#161D2C] border-[#00D4FF]'
                        : 'bg-[#0C1018] border-[#1E2738] hover:border-[#2C3A54]'
                    }`}
                  >
                    <span
                      className="w-3.5 h-3.5 rounded-sm shrink-0 border border-white/20"
                      style={{ backgroundColor: pal.hex }}
                    />
                    <div className="min-w-0">
                      <div className="text-xs font-medium text-[#EEF2F8] truncate">
                        {pal.name}
                      </div>
                      <div className="text-[10px] font-mono text-[#5A677D]">{pal.hex}</div>
                    </div>
                  </button>
                );
              })}
            </div>
          </div>
        </div>

        {/* Effect Selector, Brightness, Speed & Hardware Zone Mapping */}
        <div className="lg:col-span-7 bg-[#111621] border border-[#1E2738] rounded-md p-5 space-y-5">
          {/* Effects */}
          <div className="space-y-2.5">
            <div className="flex items-center gap-2">
              <Sparkles className="w-4 h-4 text-[#00D4FF]" />
              <h3 className="text-xs font-semibold tracking-wider uppercase text-[#EEF2F8]">
                Lighting Effect
              </h3>
            </div>
            <div className="grid grid-cols-2 sm:grid-cols-3 gap-2">
              {EFFECT_OPTIONS.map((opt) => {
                const isActive = rgbState.effect.type === opt.key;
                return (
                  <button
                    key={opt.key}
                    type="button"
                    onClick={() => selectEffect(opt.key)}
                    className={`p-2.5 rounded border text-left transition-colors ${
                      isActive
                        ? 'bg-[#161D2C] border-[#00D4FF]'
                        : 'bg-[#0C1018] border-[#1E2738] hover:border-[#2C3A54]'
                    }`}
                  >
                    <div
                      className={`text-xs font-semibold ${
                        isActive ? 'text-[#00D4FF]' : 'text-[#EEF2F8]'
                      }`}
                    >
                      {opt.label}
                    </div>
                    <div className="text-[11px] text-[#5A677D] mt-0.5 leading-tight">
                      {opt.desc}
                    </div>
                  </button>
                );
              })}
            </div>
          </div>

          {/* Brightness & Speed Sliders */}
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 pt-1 border-t border-[#1E2738]">
            <div className="space-y-2 pt-3">
              <div className="flex items-center justify-between text-xs">
                <span className="text-[#8E9BB0] flex items-center gap-1.5">
                  <Sliders className="w-3.5 h-3.5" /> Brightness
                </span>
                <span className="font-mono font-semibold tabular-nums text-[#00D4FF]">
                  {rgbState.brightness}%
                </span>
              </div>
              <input
                type="range"
                min={0}
                max={100}
                step={5}
                value={rgbState.brightness}
                onChange={(e) => handleBrightnessChange(Number(e.target.value))}
                className="w-full"
              />
              <div className="flex justify-between text-[10px] font-mono text-[#5A677D]">
                <span>0% (Dim 0x64)</span>
                <span>100% (Dim 0x00)</span>
              </div>
            </div>

            <div className="space-y-2 pt-3">
              <div className="flex items-center justify-between text-xs">
                <span className="text-[#8E9BB0]">Animation Speed</span>
                <span className="font-mono font-semibold tabular-nums text-[#00D4FF]">
                  {speed} / 10
                </span>
              </div>
              <input
                type="range"
                min={1}
                max={10}
                step={1}
                disabled={!('speed' in rgbState.effect)}
                value={speed}
                onChange={(e) => handleSpeedChange(Number(e.target.value))}
                className="w-full"
              />
              <div className="flex justify-between text-[10px] font-mono text-[#5A677D]">
                <span>1 (Slow)</span>
                <span>10 (Fast)</span>
              </div>
            </div>
          </div>

          {/* Zone Mapping Selector + Identify Zones Hardware Test */}
          <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3 pt-4 border-t border-[#1E2738]">
            <div className="space-y-1">
              <div className="text-xs font-medium text-[#EEF2F8]">
                AlienFX V4 Hardware Zone Mapping
              </div>
              <div className="inline-flex bg-[#090C11] border border-[#1E2738] rounded p-0.5">
                <button
                  type="button"
                  onClick={() => handleZoneMappingChange('g15')}
                  className={`px-3 py-1 text-xs font-mono rounded-sm transition-colors ${
                    currentZoneMapping === 'g15'
                      ? 'bg-[#161D2C] text-[#00D4FF] border border-[#00D4FF]/30'
                      : 'text-[#8E9BB0] hover:text-[#EEF2F8]'
                  }`}
                >
                  G15 [8,9,10,11]
                </button>
                <button
                  type="button"
                  onClick={() => handleZoneMappingChange('g5')}
                  className={`px-3 py-1 text-xs font-mono rounded-sm transition-colors ${
                    currentZoneMapping === 'g5'
                      ? 'bg-[#161D2C] text-[#00D4FF] border border-[#00D4FF]/30'
                      : 'text-[#8E9BB0] hover:text-[#EEF2F8]'
                  }`}
                >
                  G5/G7 [0,1,2,3]
                </button>
              </div>
            </div>

            <button
              type="button"
              onClick={handleIdentifyZones}
              disabled={identifying}
              className="px-4 py-2 text-xs font-semibold uppercase tracking-wide bg-[#161D2C] border border-[#00D4FF]/40 text-[#00D4FF] hover:bg-[#00D4FF]/15 rounded flex items-center justify-center gap-2 shrink-0 disabled:opacity-60"
            >
              <Crosshair className="w-4 h-4" />
              {identifying ? 'Flashing Zones 1–4...' : 'Identify Zones'}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
};
