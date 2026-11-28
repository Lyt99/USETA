/** @type {import('tailwindcss').Config} */
export default {
  content: ['./index.html', './src/**/*.{ts,tsx}'],
  corePlugins: { preflight: false },
  theme: {
    extend: {
      colors: {
        border: 'hsl(var(--ds-border) / <alpha-value>)',
        input: 'hsl(var(--ds-input) / <alpha-value>)',
        ring: 'hsl(var(--ds-ring) / <alpha-value>)',
        background: 'hsl(var(--ds-background) / <alpha-value>)',
        foreground: 'hsl(var(--ds-foreground) / <alpha-value>)',
        primary: { DEFAULT: 'hsl(var(--ds-primary) / <alpha-value>)', foreground: 'hsl(var(--ds-primary-foreground) / <alpha-value>)' },
        secondary: { DEFAULT: 'hsl(var(--ds-secondary) / <alpha-value>)', foreground: 'hsl(var(--ds-secondary-foreground) / <alpha-value>)' },
        destructive: { DEFAULT: 'hsl(var(--ds-destructive) / <alpha-value>)', foreground: 'hsl(var(--ds-destructive-foreground) / <alpha-value>)' },
        muted: { DEFAULT: 'hsl(var(--ds-muted) / <alpha-value>)', foreground: 'hsl(var(--ds-muted-foreground) / <alpha-value>)' },
        accent: { DEFAULT: 'hsl(var(--ds-accent) / <alpha-value>)', foreground: 'hsl(var(--ds-accent-foreground) / <alpha-value>)' },
        card: { DEFAULT: 'hsl(var(--ds-card) / <alpha-value>)', foreground: 'hsl(var(--ds-card-foreground) / <alpha-value>)' },
      },
    },
  },
  plugins: [],
};
