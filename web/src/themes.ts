/** [background, foreground, cursor, ...16 ANSI colors]. */
export type Theme = readonly string[];

export interface ThemePair {
  dark: Theme;
  light?: Theme;
}

export interface PageConfig {
  authed?: boolean;
  persist?: boolean;
  version?: string;
  fontSize?: number;
  theme?: Theme;
  themeLight?: Theme;
}

declare global {
  interface Window {
    __CASTERM__?: PageConfig;
  }
}

export interface AdaptivePair {
  id: string;
  label: string;
  light: string;
  dark: string;
}

/** Built-in theme families that adapt automatically to the browser's light/dark scheme. */
export const ADAPTIVE_PAIRS: readonly AdaptivePair[] = [
  { id: 'auto:ghostty', label: 'ghostty', light: 'ghostty-light', dark: 'ghostty' },
  { id: 'auto:catppuccin', label: 'catppuccin', light: 'catppuccin-latte', dark: 'catppuccin-mocha' },
  { id: 'auto:gruvbox', label: 'gruvbox', light: 'gruvbox-light', dark: 'gruvbox-dark' },
  { id: 'auto:solarized', label: 'solarized', light: 'solarized-light', dark: 'solarized-dark' },
  { id: 'auto:tokyo-night', label: 'tokyo-night', light: 'tokyo-night-day', dark: 'tokyo-night' },
  { id: 'auto:one', label: 'one', light: 'one-light', dark: 'one-dark' },
  { id: 'auto:github', label: 'github', light: 'github-light', dark: 'github-dark' },
  { id: 'auto:github-high-contrast', label: 'github-high-contrast', light: 'github-light-high-contrast', dark: 'github-dark-high-contrast' },
  { id: 'auto:rose-pine', label: 'rose-pine', light: 'rose-pine-dawn', dark: 'rose-pine' },
];

const FALLBACK_DARK: Theme = [
  '#282c34', '#ffffff', '#ffffff',
  '#1d1f21', '#cc6666', '#b5bd68', '#f0c674', '#81a2be', '#b294bb', '#8abeb7', '#c5c8c6',
  '#666666', '#d54e53', '#b9ca4a', '#e7c547', '#7aa6da', '#c397d8', '#70c0b1', '#eaeaea',
];

const FALLBACK_LIGHT: Theme = [
  '#ffffff', '#4d4d4c', '#4d4d4c',
  '#000000', '#c82829', '#718c00', '#eab700', '#4271ae', '#8959a8', '#3e999f', '#bfbfbf',
  '#000000', '#c82829', '#718c00', '#eab700', '#4271ae', '#8959a8', '#3e999f', '#ffffff',
];

const normalizeName = (name: string) => name.trim().toLowerCase().replace(/[ _]/g, '-');

let themesPromise: Promise<Map<string, Theme>> | null = null;

export function fetchThemes() {
  themesPromise ??= fetch('themes.json', { cache: 'no-cache' })
    .then((r) => (r.ok ? (r.json() as Promise<[string, Theme][]>) : []))
    .catch(() => [] as [string, Theme][])
    .then((list) => new Map(list));
  return themesPromise;
}

/** Resolves `"auto"`, `"auto:<family>"`, `"light:A,dark:B"`, or a single built-in theme name. */
export function resolveThemeSpec(spec: string, map: ReadonlyMap<string, Theme>): ThemePair | undefined {
  const trimmed = spec.trim();
  if (!trimmed) return undefined;
  const lower = trimmed.toLowerCase();
  if (lower === 'auto') return resolveThemeSpec('auto:ghostty', map);
  if (lower.startsWith('auto:')) {
    const key = `auto:${normalizeName(lower.slice(5))}`;
    const pair = ADAPTIVE_PAIRS.find((p) => p.id === key);
    if (!pair) return undefined;
    const dark = map.get(pair.dark);
    const light = map.get(pair.light);
    return dark ? { dark, light } : undefined;
  }
  if (lower.startsWith('light:') || lower.startsWith('dark:')) {
    let light: Theme | undefined;
    let dark: Theme | undefined;
    for (const part of trimmed.split(',')) {
      const p = part.trim();
      if (/^light:/i.test(p)) light = map.get(normalizeName(p.slice(6)));
      else if (/^dark:/i.test(p)) dark = map.get(normalizeName(p.slice(5)));
      else return undefined;
    }
    return dark && light ? { dark, light } : undefined;
  }
  const single = map.get(normalizeName(trimmed));
  return single ? { dark: single } : undefined;
}

export function resolveTheme(
  cfg: PageConfig | undefined,
  queryPair: ThemePair | undefined,
  savedPair: ThemePair | undefined,
  prefersLight: boolean,
): Theme {
  const pair: ThemePair = queryPair ?? savedPair ?? (cfg?.theme
    ? { dark: cfg.theme, light: cfg.themeLight }
    : { dark: FALLBACK_DARK, light: FALLBACK_LIGHT });
  return prefersLight && pair.light ? pair.light : pair.dark;
}
