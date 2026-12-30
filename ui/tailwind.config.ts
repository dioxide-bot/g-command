import type { Config } from 'tailwindcss';

export default {
  content: ['./index.html', './src/**/*.{ts,tsx}'],
  theme: {
    extend: {
      colors: {
        canvas: '#090C11',
        panel: '#111621',
        elevated: '#161D2C',
        border: '#1E2738',
        'border-bright': '#2C3A54',
        cyan: {
          electric: '#00D4FF',
        },
        amber: {
          boost: '#FFB020',
        },
        crimson: {
          gmode: '#FF3B5C',
        },
        emerald: {
          safe: '#10B981',
        },
        ink: {
          primary: '#EEF2F8',
          secondary: '#8E9BB0',
          muted: '#5A677D',
        },
      },
      fontFamily: {
        sans: ['Inter', 'Segoe UI', 'system-ui', '-apple-system', 'sans-serif'],
        mono: ['JetBrains Mono', 'Cascadia Code', 'Fira Code', 'ui-monospace', 'SFMono-Regular', 'monospace'],
      },
    },
  },
  plugins: [],
} satisfies Config;
