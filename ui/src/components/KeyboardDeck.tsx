import React, { useEffect, useState } from 'react';
import type { RgbColor, RgbState } from '../types/ipc';

interface KeyDef {
  id: string;
  label: string;
  w?: number; // grid width units (default 1)
  zone: 0 | 1 | 2 | 3;
  isWasd?: boolean;
  isGKey?: boolean;
}

const KEYBOARD_ROWS: KeyDef[][] = [
  [
    { id: 'esc', label: 'ESC', w: 1.1, zone: 0 },
    { id: 'f1', label: 'F1', zone: 0 },
    { id: 'f2', label: 'F2', zone: 0 },
    { id: 'f3', label: 'F3', zone: 0 },
    { id: 'f4', label: 'F4', zone: 0 },
    { id: 'f5', label: 'F5', zone: 1 },
    { id: 'f6', label: 'F6', zone: 1 },
    { id: 'f7', label: 'F7', zone: 1 },
    { id: 'f8', label: 'F8', zone: 1 },
    { id: 'f9', label: 'G·F9', zone: 2, isGKey: true },
    { id: 'f10', label: 'F10', zone: 2 },
    { id: 'f11', label: 'F11', zone: 2 },
    { id: 'f12', label: 'F12', zone: 2 },
    { id: 'del', label: 'DEL', zone: 3 },
    { id: 'home', label: 'HM', zone: 3 },
    { id: 'end', label: 'END', zone: 3 },
    { id: 'pgup', label: 'PU', zone: 3 },
  ],
  [
    { id: 'grv', label: '`', zone: 0 },
    { id: '1', label: '1', zone: 0 },
    { id: '2', label: '2', zone: 0 },
    { id: '3', label: '3', zone: 0 },
    { id: '4', label: '4', zone: 0 },
    { id: '5', label: '5', zone: 1 },
    { id: '6', label: '6', zone: 1 },
    { id: '7', label: '7', zone: 1 },
    { id: '8', label: '8', zone: 1 },
    { id: '9', label: '9', zone: 2 },
    { id: '0', label: '0', zone: 2 },
    { id: 'min', label: '-', zone: 2 },
    { id: 'eq', label: '=', zone: 2 },
    { id: 'bsp', label: 'BKSP', w: 1.7, zone: 2 },
    { id: 'num', label: 'NL', zone: 3 },
    { id: 'ndiv', label: '/', zone: 3 },
    { id: 'nmul', label: '*', zone: 3 },
  ],
  [
    { id: 'tab', label: 'TAB', w: 1.4, zone: 0 },
    { id: 'q', label: 'Q', zone: 0 },
    { id: 'w', label: 'W', zone: 0, isWasd: true },
    { id: 'e', label: 'E', zone: 0 },
    { id: 'r', label: 'R', zone: 1 },
    { id: 't', label: 'T', zone: 1 },
    { id: 'y', label: 'Y', zone: 1 },
    { id: 'u', label: 'U', zone: 1 },
    { id: 'i', label: 'I', zone: 2 },
    { id: 'o', label: 'O', zone: 2 },
    { id: 'p', label: 'P', zone: 2 },
    { id: 'lb', label: '[', zone: 2 },
    { id: 'rb', label: ']', zone: 2 },
    { id: 'bsl', label: '\\', w: 1.3, zone: 2 },
    { id: 'n7', label: '7', zone: 3 },
    { id: 'n8', label: '8', zone: 3 },
    { id: 'n9', label: '9', zone: 3 },
  ],
  [
    { id: 'caps', label: 'CAPS', w: 1.65, zone: 0 },
    { id: 'a', label: 'A', zone: 0, isWasd: true },
    { id: 's', label: 'S', zone: 0, isWasd: true },
    { id: 'd', label: 'D', zone: 0, isWasd: true },
    { id: 'f', label: 'F', zone: 1 },
    { id: 'g', label: 'G', zone: 1 },
    { id: 'h', label: 'H', zone: 1 },
    { id: 'j', label: 'J', zone: 1 },
    { id: 'k', label: 'K', zone: 2 },
    { id: 'l', label: 'L', zone: 2 },
    { id: 'sc', label: ';', zone: 2 },
    { id: 'qt', label: "'", zone: 2 },
    { id: 'ent', label: 'ENTER', w: 2.05, zone: 2 },
    { id: 'n4', label: '4', zone: 3 },
    { id: 'n5', label: '5', zone: 3 },
    { id: 'n6', label: '6', zone: 3 },
  ],
  [
    { id: 'lsh', label: 'SHIFT', w: 2.1, zone: 0 },
    { id: 'z', label: 'Z', zone: 0 },
    { id: 'x', label: 'X', zone: 0 },
    { id: 'c', label: 'C', zone: 1 },
    { id: 'v', label: 'V', zone: 1 },
    { id: 'b', label: 'B', zone: 1 },
    { id: 'n', label: 'N', zone: 1 },
    { id: 'm', label: 'M', zone: 2 },
    { id: 'cm', label: ',', zone: 2 },
    { id: 'dt', label: '.', zone: 2 },
    { id: 'sl', label: '/', zone: 2 },
    { id: 'rsh', label: 'SHIFT', w: 1.6, zone: 2 },
    { id: 'up', label: '▲', zone: 2 },
    { id: 'n1', label: '1', zone: 3 },
    { id: 'n2', label: '2', zone: 3 },
    { id: 'n3', label: '3', zone: 3 },
  ],
  [
    { id: 'lct', label: 'CTRL', w: 1.25, zone: 0 },
    { id: 'fn', label: 'FN', zone: 0 },
    { id: 'win', label: 'WIN', zone: 0 },
    { id: 'lalt', label: 'ALT', zone: 0 },
    { id: 'spc', label: '', w: 5.4, zone: 1 },
    { id: 'ralt', label: 'ALT', zone: 2 },
    { id: 'rct', label: 'CTRL', zone: 2 },
    { id: 'lft', label: '◀', zone: 2 },
    { id: 'dn', label: '▼', zone: 2 },
    { id: 'rgt', label: '▶', zone: 3 },
    { id: 'n0', label: '0', w: 1.5, zone: 3 },
    { id: 'ndot', label: '.', zone: 3 },
  ],
];

function hslToRgb(h: number, s: number, l: number): RgbColor {
  const hue = ((h % 360) + 360) % 360;
  const c = (1 - Math.abs(2 * l - 1)) * s;
  const x = c * (1 - Math.abs(((hue / 60) % 2) - 1));
  const m = l - c / 2;
  let r = 0;
  let g = 0;
  let b = 0;
  if (hue < 60) [r, g, b] = [c, x, 0];
  else if (hue < 120) [r, g, b] = [x, c, 0];
  else if (hue < 180) [r, g, b] = [0, c, x];
  else if (hue < 240) [r, g, b] = [0, x, c];
  else if (hue < 300) [r, g, b] = [x, 0, c];
  else [r, g, b] = [c, 0, x];
  return {
    r: Math.round((r + m) * 255),
    g: Math.round((g + m) * 255),
    b: Math.round((b + m) * 255),
  };
}

function lerpColor(a: RgbColor, b: RgbColor, t: number): RgbColor {
  const k = Math.max(0, Math.min(1, t));
  return {
    r: Math.round(a.r + (b.r - a.r) * k),
    g: Math.round(a.g + (b.g - a.g) * k),
    b: Math.round(a.b + (b.b - a.b) * k),
  };
}

const IDENTIFY_COLORS: [RgbColor, RgbColor, RgbColor, RgbColor] = [
  { r: 255, g: 59, b: 92 },  // Zone 1: Crimson
  { r: 255, g: 176, b: 32 }, // Zone 2: Amber
  { r: 0, g: 212, b: 255 },  // Zone 3: Electric Cyan
  { r: 16, g: 185, b: 129 }, // Zone 4: Emerald
];

export interface KeyboardDeckProps {
  rgbState: RgbState;
  selectedZone: number | 'all';
  onSelectZone: (zone: number | 'all') => void;
  visualMode: '4zone' | 'perKey';
  perKeyColors: Record<string, RgbColor>;
  onPaintKey: (keyId: string) => void;
  identifyingZones: boolean;
  cpuTempC?: number | null;
}

export const KeyboardDeck: React.FC<KeyboardDeckProps> = ({
  rgbState,
  selectedZone,
  onSelectZone,
  visualMode,
  perKeyColors,
  onPaintKey,
  identifyingZones,
  cpuTempC,
}) => {
  const [phase, setPhase] = useState(0);

  const isAnimated =
    rgbState.enabled &&
    (rgbState.effect.type === 'breathing' ||
      rgbState.effect.type === 'pulse' ||
      rgbState.effect.type === 'spectrum' ||
      rgbState.effect.type === 'wave' ||
      rgbState.effect.type === 'morph');

  useEffect(() => {
    if (!isAnimated) return;
    let rafId = 0;
    let last = performance.now();
    const tick = (now: number) => {
      const dt = (now - last) / 1000;
      last = now;
      const speed =
        'speed' in rgbState.effect ? Math.max(1, Math.min(10, rgbState.effect.speed)) : 5;
      setPhase((p) => (p + dt * (0.22 + speed * 0.14)) % 1000);
      rafId = requestAnimationFrame(tick);
    };
    rafId = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(rafId);
  }, [isAnimated, rgbState.effect]);

  const computeZoneColor = (zoneIdx: 0 | 1 | 2 | 3): { color: RgbColor; intensity: number } => {
    if (identifyingZones) {
      return { color: IDENTIFY_COLORS[zoneIdx], intensity: 1 };
    }
    if (!rgbState.enabled || rgbState.effect.type === 'off' || rgbState.brightness === 0) {
      return { color: { r: 28, g: 36, b: 50 }, intensity: 0 };
    }

    const bright = rgbState.brightness / 100;
    const eff = rgbState.effect;

    if (eff.type === 'static') {
      const c = eff.zones[zoneIdx] ?? eff.zones[0] ?? { r: 0, g: 212, b: 255 };
      return { color: c, intensity: bright };
    }
    if (eff.type === 'breathing') {
      const wave = 0.25 + 0.75 * ((Math.sin(phase * Math.PI * 2) + 1) / 2);
      return { color: eff.color, intensity: bright * wave };
    }
    if (eff.type === 'pulse') {
      const saw = 1 - (phase % 1);
      return { color: eff.color, intensity: bright * (0.15 + 0.85 * saw * saw) };
    }
    if (eff.type === 'spectrum') {
      const hue = (phase * 120 + zoneIdx * 24) % 360;
      return { color: hslToRgb(hue, 0.95, 0.54), intensity: bright };
    }
    if (eff.type === 'wave') {
      const palette =
        eff.colors.length >= 2
          ? eff.colors
          : [
              { r: 0, g: 212, b: 255 },
              { r: 255, g: 59, b: 92 },
            ];
      const pos = (phase + zoneIdx * 0.25) % 1;
      const scaled = pos * palette.length;
      const idxA = Math.floor(scaled) % palette.length;
      const idxB = (idxA + 1) % palette.length;
      const frac = scaled - Math.floor(scaled);
      return { color: lerpColor(palette[idxA], palette[idxB], frac), intensity: bright };
    }
    if (eff.type === 'morph') {
      const palette =
        eff.colors.length >= 2
          ? eff.colors
          : [
              { r: 0, g: 212, b: 255 },
              { r: 255, g: 176, b: 32 },
              { r: 16, g: 185, b: 129 },
            ];
      const scaled = (phase % 1) * palette.length;
      const idxA = Math.floor(scaled) % palette.length;
      const idxB = (idxA + 1) % palette.length;
      const frac = scaled - Math.floor(scaled);
      return { color: lerpColor(palette[idxA], palette[idxB], frac), intensity: bright };
    }
    if (eff.type === 'tempReactive') {
      const t = cpuTempC ?? 68;
      if (t <= 65) {
        return { color: lerpColor(eff.low, eff.mid, Math.max(0, (t - 40) / 25)), intensity: bright };
      }
      return { color: lerpColor(eff.mid, eff.high, Math.min(1, (t - 65) / 25)), intensity: bright };
    }

    return { color: { r: 0, g: 212, b: 255 }, intensity: bright };
  };

  const zoneResolved: [
    { color: RgbColor; intensity: number },
    { color: RgbColor; intensity: number },
    { color: RgbColor; intensity: number },
    { color: RgbColor; intensity: number },
  ] = [
    computeZoneColor(0),
    computeZoneColor(1),
    computeZoneColor(2),
    computeZoneColor(3),
  ];

  return (
    <div className="bg-[#0C1018] border border-[#1E2738] rounded-md p-4 select-none">
      {/* Zone clickable selector bar in 4-zone mode */}
      {visualMode === '4zone' && (
        <div className="grid grid-cols-4 gap-2 mb-3">
          {([0, 1, 2, 3] as const).map((zIdx) => {
            const z = zoneResolved[zIdx];
            const isSelected = selectedZone === zIdx;
            const zoneIdNum = rgbState.zoneConfig.zoneIds[zIdx];
            const label = rgbState.zoneConfig.labels[zIdx] ?? `Zone ${zIdx + 1}`;
            const swatch = `rgb(${z.color.r}, ${z.color.g}, ${z.color.b})`;
            return (
              <button
                key={zIdx}
                type="button"
                onClick={() => onSelectZone(isSelected ? 'all' : zIdx)}
                className={`flex items-center justify-between px-3 py-1.5 rounded border text-left transition-colors ${
                  isSelected
                    ? 'bg-[#161D2C] border-[#00D4FF] text-[#EEF2F8]'
                    : 'bg-[#111621] border-[#1E2738] text-[#8E9BB0] hover:border-[#2C3A54]'
                }`}
              >
                <div className="flex items-center gap-2 min-w-0">
                  <span
                    className="w-2.5 h-2.5 rounded-sm shrink-0 border border-white/15"
                    style={{
                      backgroundColor: swatch,
                      opacity: Math.max(0.25, z.intensity),
                      boxShadow: z.intensity > 0.05 ? `0 0 8px ${swatch}` : 'none',
                    }}
                  />
                  <span className="text-xs font-medium truncate">
                    Z{zIdx + 1} · {label}
                  </span>
                </div>
                <span className="text-[10px] font-mono tabular-nums text-[#5A677D] ml-1">
                  ID {zoneIdNum}
                </span>
              </button>
            );
          })}
        </div>
      )}

      {/* Laptop Chassis Keyboard Frame */}
      <div className="relative bg-[#07090D] border border-[#1E2738] rounded-md p-3 overflow-x-auto">
        {/* Ambient under-deck backlight plate per zone */}
        <div
          className="grid grid-cols-4 gap-1 absolute inset-x-3 inset-y-3 pointer-events-none rounded opacity-40"
          aria-hidden="true"
        >
          {zoneResolved.map((z, idx) => (
            <div
              key={idx}
              className="rounded-sm transition-colors duration-150"
              style={{
                background:
                  z.intensity > 0.02
                    ? `radial-gradient(ellipse at center, rgba(${z.color.r},${z.color.g},${z.color.b},${(
                        0.28 * z.intensity
                      ).toFixed(3)}) 0%, rgba(0,0,0,0) 78%)`
                    : 'transparent',
              }}
            />
          ))}
        </div>

        {/* Key Rows */}
        <div className="relative flex flex-col gap-1.5 min-w-[680px]">
          {KEYBOARD_ROWS.map((row, rIdx) => (
            <div key={rIdx} className="flex gap-1.5">
              {row.map((k) => {
                const z = zoneResolved[k.zone];
                const customKey = visualMode === 'perKey' ? perKeyColors[k.id] : undefined;
                const activeColor = customKey ?? z.color;
                const intensity =
                  visualMode === 'perKey' && customKey
                    ? rgbState.enabled
                      ? rgbState.brightness / 100
                      : 0
                    : z.intensity;

                const rgbCss = `rgb(${activeColor.r}, ${activeColor.g}, ${activeColor.b})`;
                const isZoneFocused =
                  visualMode === '4zone' &&
                  (selectedZone === 'all' || selectedZone === k.zone);

                const borderColor =
                  intensity > 0.04
                    ? `rgba(${activeColor.r}, ${activeColor.g}, ${activeColor.b}, ${(
                        0.32 +
                        intensity * 0.48
                      ).toFixed(2)})`
                    : '#1E2738';

                const glowShadow =
                  intensity > 0.04
                    ? `0 0 ${Math.round(5 + intensity * 8)}px rgba(${activeColor.r}, ${activeColor.g}, ${activeColor.b}, ${(
                        0.26 * intensity
                      ).toFixed(2)}), inset 0 0 6px rgba(${activeColor.r}, ${activeColor.g}, ${activeColor.b}, ${(
                        0.16 * intensity
                      ).toFixed(2)})`
                    : 'none';

                return (
                  <button
                    key={k.id}
                    type="button"
                    onClick={() => {
                      if (visualMode === 'perKey') {
                        onPaintKey(k.id);
                      } else {
                        onSelectZone(k.zone);
                      }
                    }}
                    style={{
                      flex: k.w ?? 1,
                      borderColor,
                      boxShadow: glowShadow,
                    }}
                    title={
                      visualMode === 'perKey'
                        ? `Paint key ${k.label || 'SPACE'} (Darfon V5 Per-Key)`
                        : `Zone ${k.zone + 1} (${rgbState.zoneConfig.labels[k.zone]}) — ID ${rgbState.zoneConfig.zoneIds[k.zone]}`
                    }
                    className={`h-9 rounded-[3px] bg-[#10151F] border text-[10px] font-mono font-medium flex items-center justify-center transition-all relative ${
                      isZoneFocused ? 'opacity-100' : 'opacity-55 hover:opacity-90'
                    } ${k.isWasd ? 'ring-1 ring-inset ring-white/15' : ''}`}
                  >
                    <span
                      style={{
                        color: intensity > 0.05 ? rgbCss : '#5A677D',
                      }}
                      className="tracking-tight leading-none"
                    >
                      {k.label}
                    </span>
                    {k.isGKey && (
                      <span className="absolute -top-1 -right-1 w-1.5 h-1.5 rounded-full bg-[#FF3B5C]" />
                    )}
                  </button>
                );
              })}
            </div>
          ))}
        </div>
      </div>

      {/* Footer legend */}
      <div className="flex items-center justify-between mt-2.5 text-[11px] font-mono text-[#5A677D]">
        <span>
          {visualMode === 'perKey'
            ? 'DARFON V5 PER-KEY MODE — CLICK ANY KEYCAP TO PAINT'
            : selectedZone === 'all'
              ? '4-ZONE MODE — ALL ZONES LINKED (CLICK A ZONE TO EDIT INDIVIDUALLY)'
              : `4-ZONE MODE — EDITING ZONE ${selectedZone + 1} (HW LIGHT ID ${rgbState.zoneConfig.zoneIds[selectedZone]})`}
        </span>
        <span className="tabular-nums text-[#8E9BB0]">
          MAPPING [{rgbState.zoneConfig.zoneIds.join(', ')}]
        </span>
      </div>
    </div>
  );
};
