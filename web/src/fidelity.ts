/** Pure helpers for terminal fidelity: faint color blending, theme luminance, OSC 7 paths, and link matching. */

export interface LinkMatch {
  url: string;
  /** Viewport row index -> [startCol, endCol) inclusive-exclusive cell range. */
  spans: ReadonlyMap<number, readonly [number, number]>;
}

export interface LineCell {
  row: number;
  col: number;
  text: string;
  width?: number;
}

const parseHex = (h: string): [number, number, number] => [
  parseInt(h.slice(1, 3), 16),
  parseInt(h.slice(3, 5), 16),
  parseInt(h.slice(5, 7), 16),
];

/** Blends `#rrggbb` foreground toward `#rrggbb` background so faint text doesn't dim cell backgrounds. */
export function dimHex(fg: string, bg: string, factor = 0.6): string {
  const [fr, fg_, fb] = parseHex(fg);
  const [br, bg_, bb] = parseHex(bg);
  const mix = (a: number, b: number) => Math.round(a * factor + b * (1 - factor)).toString(16).padStart(2, '0');
  return `#${mix(fr, br)}${mix(fg_, bg_)}${mix(fb, bb)}`;
}

/** Perceived sRGB luminance check (Rec. 601) for dark/light color-scheme reporting (CSI ? 996 n / mode 2031). */
export function isLightColor(hex: string): boolean {
  const [r, g, b] = parseHex(hex);
  return 0.299 * r + 0.587 * g + 0.114 * b > 127.5;
}

/** Parses an OSC 7 `file://[host]/path` URI (or plain path) into a display path, or `""` if empty. */
export function parseOsc7Pwd(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return '';
  let path = trimmed;
  if (/^file:\/\//i.test(trimmed)) {
    const rest = trimmed.slice(7);
    const slash = rest.indexOf('/');
    if (slash < 0) return '';
    path = rest.slice(slash);
    // Strip leading slash from Windows drive URIs like file:///C:/Users/alice.
    if (/^\/[A-Za-z]:\//.test(path)) path = path.slice(1);
  }
  try {
    return decodeURIComponent(path);
  } catch {
    return path;
  }
}

/** Short label for the browser tab when no explicit OSC 0/2 title is set. */
export function pwdTitle(path: string): string {
  if (!path) return '';
  const clean = path.replace(/[\\/]+$/, '');
  if (!clean) return path[0] === '/' ? '/' : path;
  const idx = Math.max(clean.lastIndexOf('/'), clean.lastIndexOf('\\'));
  return idx >= 0 ? clean.slice(idx + 1) : clean;
}

export type ProgressState = 'remove' | 'set' | 'error' | 'indeterminate' | 'pause';

export interface ProgressView {
  visible: boolean;
  mode: ProgressState;
  pct: number;
}

/** Normalizes an OSC 9;4 progress report into clamped visual bar state. */
export function normalizeProgress(state: ProgressState, progress: number): ProgressView {
  if (state === 'remove') return { visible: false, mode: 'remove', pct: 0 };
  if (state === 'indeterminate') return { visible: true, mode: 'indeterminate', pct: 100 };
  const clamped = progress >= 0 ? Math.min(100, Math.max(0, progress)) : (state === 'set' ? 0 : 100);
  return { visible: true, mode: state, pct: clamped };
}

/** Composes the browser tab title from explicit OSC 0/2 title, OSC 7 pwd, fallback, and unread bell/notification badge. */
export function formatTabTitle(title: string, pwd: string, fallback: string, unread = false): string {
  const base = title || pwdTitle(pwd) || fallback;
  return unread ? `• ${base}` : base;
}

/** Inline SVG favicon data URI (Cast + `>_` mark); shows a subtle badge dot when `badge` is true. */
export function faviconHref(bg: string, fg: string, accent: string, badge: boolean): string {
  const dot = badge ? `<circle cx="13" cy="3" r="3" fill="${accent}"/>` : '';
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">`
    + `<rect width="16" height="16" rx="3.5" fill="${bg}"/>`
    + `<path d="M2.5 7V5a1.5 1.5 0 0 1 1.5-1.5h8A1.5 1.5 0 0 1 13.5 5v6a1.5 1.5 0 0 1-1.5 1.5H9M6.8 5.6l2 1.65-2 1.65" stroke="${fg}" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>`
    + `<path d="M2.5 9a3.5 3.5 0 0 1 3.5 3.5M9.7 8.9h2" stroke="${accent}" stroke-width="1.35" stroke-linecap="round"/>`
    + `<path d="M2.8 12.2h.01" stroke="${accent}" stroke-width="2" stroke-linecap="round"/>`
    + `${dot}</svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

/** Restricts link opening to safe navigation protocols (blocks e.g. `javascript:` from untrusted OSC 8). */
export function isSafeLinkUrl(url: string): boolean {
  try {
    const proto = new URL(url).protocol;
    return proto === 'http:' || proto === 'https:' || proto === 'ftp:' || proto === 'mailto:';
  } catch {
    return false;
  }
}

const URL_RE = /\b(?:https?|ftp):\/\/[^\s<>"'`]+/g;

/**
 * Finds a plain-text URL covering `(targetRow, targetCol)` across a logical (possibly soft-wrapped) line
 * and returns both the unwrapped URL and the per-row `[startCol, endCol)` cell spans to underline.
 */
export function findUrlInLine(cells: readonly LineCell[], targetRow: number, targetCol: number): LinkMatch | null {
  let text = '';
  let targetOffset = -1;
  const spans: { start: number; end: number; row: number; col: number; colEnd: number }[] = [];
  for (const cell of cells) {
    const start = text.length;
    text += cell.text;
    const end = text.length;
    const colEnd = cell.col + (cell.width ?? 1);
    spans.push({ start, end, row: cell.row, col: cell.col, colEnd });
    if (cell.row === targetRow && targetCol >= cell.col && targetCol < colEnd) {
      targetOffset = start;
    }
  }
  if (targetOffset < 0) return null;

  for (const m of text.matchAll(URL_RE)) {
    // Trailing punctuation is usually sentence text; keep a ')' only if the URL opened one.
    let url = m[0].replace(/[.,;:!?'"]+$/, '');
    while (url.endsWith(')') && (url.match(/\(/g)?.length ?? 0) < (url.match(/\)/g)?.length ?? 0)) {
      url = url.slice(0, -1);
    }
    const urlStart = m.index;
    const urlEnd = urlStart + url.length;
    if (targetOffset >= urlStart && targetOffset < urlEnd) {
      const rowSpans = new Map<number, [number, number]>();
      for (const s of spans) {
        if (s.end <= urlStart || s.start >= urlEnd) continue;
        const cur = rowSpans.get(s.row);
        if (cur) {
          cur[0] = Math.min(cur[0], s.col);
          cur[1] = Math.max(cur[1], s.colEnd);
        } else {
          rowSpans.set(s.row, [s.col, s.colEnd]);
        }
      }
      return { url, spans: rowSpans };
    }
  }
  return null;
}
