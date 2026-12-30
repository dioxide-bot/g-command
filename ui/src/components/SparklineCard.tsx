import React, { useId } from 'react';

export interface SparklineCardProps {
  label: string;
  value: string;
  unit?: string;
  sublabel: string;
  badge?: string;
  accent?: 'cyan' | 'amber' | 'crimson' | 'emerald' | 'muted';
  history: number[];
  minValue?: number;
  maxValue?: number;
  icon?: React.ReactNode;
}

const ACCENT_STYLES: Record<
  NonNullable<SparklineCardProps['accent']>,
  { stroke: string; text: string; badgeBg: string; border: string }
> = {
  cyan: {
    stroke: '#00D4FF',
    text: 'text-[#00D4FF]',
    badgeBg: 'bg-[#00D4FF]/10 text-[#00D4FF] border-[#00D4FF]/25',
    border: 'border-[#1E2738]',
  },
  amber: {
    stroke: '#FFB020',
    text: 'text-[#FFB020]',
    badgeBg: 'bg-[#FFB020]/10 text-[#FFB020] border-[#FFB020]/25',
    border: 'border-[#FFB020]/30',
  },
  crimson: {
    stroke: '#FF3B5C',
    text: 'text-[#FF3B5C]',
    badgeBg: 'bg-[#FF3B5C]/10 text-[#FF3B5C] border-[#FF3B5C]/30',
    border: 'border-[#FF3B5C]/40',
  },
  emerald: {
    stroke: '#10B981',
    text: 'text-[#10B981]',
    badgeBg: 'bg-[#10B981]/10 text-[#10B981] border-[#10B981]/25',
    border: 'border-[#1E2738]',
  },
  muted: {
    stroke: '#5A677D',
    text: 'text-[#8E9BB0]',
    badgeBg: 'bg-[#1E2738] text-[#8E9BB0] border-[#2C3A54]',
    border: 'border-[#1E2738]',
  },
};

export const SparklineCard: React.FC<SparklineCardProps> = ({
  label,
  value,
  unit,
  sublabel,
  badge,
  accent = 'cyan',
  history,
  minValue,
  maxValue,
  icon,
}) => {
  const gradId = useId();
  const palette = ACCENT_STYLES[accent];

  const width = 200;
  const height = 44;
  const padY = 4;

  const points = history.length >= 2 ? history : [history[0] ?? 0, history[0] ?? 0];
  const min = minValue ?? Math.min(...points, 0);
  const rawMax = maxValue ?? Math.max(...points, min + 1);
  const max = rawMax > min ? rawMax : min + 1;

  const coords = points.map((pt, i) => {
    const x = (i / (points.length - 1)) * width;
    const norm = Math.max(0, Math.min(1, (pt - min) / (max - min)));
    const y = height - padY - norm * (height - padY * 2);
    return { x, y };
  });

  const linePath = coords
    .map((c, i) => `${i === 0 ? 'M' : 'L'}${c.x.toFixed(1)},${c.y.toFixed(1)}`)
    .join(' ');
  const areaPath = `${linePath} L${width},${height} L0,${height} Z`;
  const last = coords[coords.length - 1];

  return (
    <div
      className={`bg-[#111621] border ${palette.border} rounded-md p-4 flex flex-col justify-between gap-3 transition-colors`}
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2 text-xs font-medium tracking-wider uppercase text-[#8E9BB0]">
          {icon}
          <span>{label}</span>
        </div>
        {badge && (
          <span
            className={`px-2 py-0.5 text-[11px] font-mono tabular-nums rounded border ${palette.badgeBg}`}
          >
            {badge}
          </span>
        )}
      </div>

      <div className="flex items-baseline justify-between gap-2">
        <div className="flex items-baseline gap-1.5">
          <span className="text-3xl font-semibold font-mono tabular-nums tracking-tight text-[#EEF2F8]">
            {value}
          </span>
          {unit && (
            <span className={`text-sm font-mono font-medium ${palette.text}`}>{unit}</span>
          )}
        </div>
        <span className="text-xs font-mono tabular-nums text-[#8E9BB0] truncate">{sublabel}</span>
      </div>

      <div className="h-11 w-full overflow-hidden">
        <svg
          viewBox={`0 0 ${width} ${height}`}
          preserveAspectRatio="none"
          className="w-full h-full block"
          aria-hidden="true"
        >
          <defs>
            <linearGradient id={gradId} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor={palette.stroke} stopOpacity="0.24" />
              <stop offset="100%" stopColor={palette.stroke} stopOpacity="0.0" />
            </linearGradient>
          </defs>
          <path d={areaPath} fill={`url(#${gradId})`} />
          <path
            d={linePath}
            fill="none"
            stroke={palette.stroke}
            strokeWidth="1.75"
            strokeLinejoin="round"
            strokeLinecap="round"
          />
          {last && (
            <circle cx={last.x} cy={last.y} r="2.5" fill={palette.stroke} />
          )}
        </svg>
      </div>
    </div>
  );
};
