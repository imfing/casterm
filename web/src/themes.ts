/** [background, foreground, cursor, ...16 ANSI colors]. */
export type Theme = readonly string[];

export interface PageConfig {
  authed?: boolean;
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

const FALLBACK_THEME: Theme = [
  '#282c34', '#ffffff', '#ffffff',
  '#1d1f21', '#cc6666', '#b5bd68', '#f0c674', '#81a2be', '#b294bb', '#8abeb7', '#c5c8c6',
  '#666666', '#d54e53', '#b9ca4a', '#e7c547', '#7aa6da', '#c397d8', '#70c0b1', '#eaeaea',
];

let themesPromise: Promise<Map<string, Theme>> | null = null;

export function fetchThemes() {
  themesPromise ??= fetch('themes.json', { cache: 'no-cache' })
    .then((r) => (r.ok ? (r.json() as Promise<[string, Theme][]>) : []))
    .catch(() => [] as [string, Theme][])
    .then((list) => new Map(list));
  return themesPromise;
}

export function resolveTheme(
  cfg: PageConfig | undefined,
  queryTheme: Theme | undefined,
  savedTheme: Theme | undefined,
  prefersLight: boolean,
): Theme {
  if (queryTheme) return queryTheme;
  if (savedTheme) return savedTheme;
  if (prefersLight && cfg?.themeLight) return cfg.themeLight;
  return cfg?.theme ?? FALLBACK_THEME;
}
