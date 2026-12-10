import { sprite } from './blocks';
import { cursorEl, faviconEl, inputEl, statusEl, termEl } from './dom';
import { dimHex, faviconHref, formatTabTitle } from './fidelity';
import { at, hover, readPwd, readTitle, termGet, vt } from './terminal';
import { E, F, ex, type, view } from './wasm';

export type CursorStyle = 'block' | 'bar' | 'underline' | 'auto';

let rowEls: HTMLDivElement[] = [];
let scheduled = false;
let titleDirty = false;
let pwdDirty = false;
let unreadBadge = false;
let currentTitle = '';
let currentPwd = '';
let faviconColors: [string, string, string] = ['#282c34', '#ffffff', '#61afef'];
let cursorStyle: CursorStyle = 'block';
let prevHoverSpans: ReadonlyMap<number, readonly [number, number]> | null = null;
let shapeNames: Record<number, string> | undefined;
let styleNames: Record<number, string> | undefined;
let underlineStyles: Record<number, string> | undefined;
const DEFAULT_TITLE = document.title;

export function setCursorStyle(style: CursorStyle) {
  cursorStyle = style;
}

const hex = (o: number) => '#' + [0, 1, 2].map((i) => view().getUint8(o + i).toString(16).padStart(2, '0')).join('');
const ESC: Record<string, string> = { '&': '&amp;', '<': '&lt;', '>': '&gt;' };
const esc = (s: string) => s.replace(/[&<>]/g, (c) => ESC[c]!);
const invert = (values: Record<string, number>, fmt: (k: string) => string) =>
  Object.fromEntries(Object.entries(values).map(([k, v]) => [v, fmt(k)]));

export function buildRows() {
  rowEls.forEach((r) => r.remove());
  rowEls = Array.from({ length: vt.rows }, () => termEl.insertBefore(document.createElement('div'), cursorEl));
}

export function schedule() {
  if (!scheduled) { scheduled = true; requestAnimationFrame(() => render()); }
}

export function markTitleDirty() {
  titleDirty = true;
  schedule();
}

export function markPwdDirty() {
  pwdDirty = true;
  schedule();
}

function syncChromeTitle() {
  document.title = formatTabTitle(currentTitle, currentPwd, DEFAULT_TITLE, unreadBadge);
  statusEl.title = currentPwd ? `${currentPwd} — Settings` : 'Settings';
  faviconEl.href = faviconHref(faviconColors[0], faviconColors[1], faviconColors[2], unreadBadge);
}

export function setThemeFavicon(bg: string, fg: string, accent: string) {
  faviconColors = [bg, fg, accent];
  syncChromeTitle();
}

export function setUnreadBadge(unread: boolean) {
  if (unreadBadge === unread) return;
  unreadBadge = unread;
  syncChromeTitle();
}

function cellColor(kind: number) {
  const out = vt.scratch + at.out;
  const rc = ex.ghostty_render_state_row_cells_get!(view().getUint32(vt.cellsSlot, true), kind, out);
  return rc === 0 ? hex(out) : null;
}

export function render(forceAll = false) {
  scheduled = false;
  ex.ghostty_render_state_update!(vt.rs, vt.term);
  const S = vt.scratch + at.out, ST = vt.scratch + at.style, G = vt.scratch + at.graph;
  const CELLS = type('GhosttyRenderStateRowCellsData').values;
  const ROW_DATA = type('GhosttyRenderStateRowData').values;
  const BITS = type('GhosttyStyleFlags').bits;
  const COLOR_TAG = type('GhosttyStyleColorTag').values;
  const ulColorOff = F('GhosttyStyle', 'underline_color');
  const styleFlagsOff = F('GhosttyStyle', 'flags');
  const paletteOff = F('GhosttyRenderStateColors', 'palette');
  const rowSelPtr = vt.scratch + at.rowsel;
  const rowSelSize = type('GhosttyRenderStateRowSelection').size;
  const selStartOff = F('GhosttyRenderStateRowSelection', 'start_x');
  const selEndOff = F('GhosttyRenderStateRowSelection', 'end_x');
  const flag = (flags: number, f: string) => (flags >> BITS[f]!.lsb) & ((1 << BITS[f]!.width) - 1);
  // CSS has no single/double distinction beyond `double`; SINGLE maps to the default solid line.
  underlineStyles ??= invert(type('GhosttySgrUnderline').values, (k) =>
    ({ DOUBLE: ' double', CURLY: ' wavy', DOTTED: ' dotted', DASHED: ' dashed' })[k] ?? '');
  const CP = 'GhosttyCodepointBuffer', cpbuf = vt.scratch + at.cpbuf;
  view().setUint32(cpbuf + F(CP, 'ptr'), G, true);
  view().setUint32(cpbuf + F(CP, 'cap'), 512, true);

  const colorsPtr = vt.scratch + at.colors;
  view().setUint32(colorsPtr, type('GhosttyRenderStateColors').size, true);
  ex.ghostty_render_state_get!(vt.rs, E('GhosttyRenderStateData', 'COLORS'), colorsPtr);
  const defBg = hex(colorsPtr + F('GhosttyRenderStateColors', 'background'));
  const defFg = hex(colorsPtr + F('GhosttyRenderStateColors', 'foreground'));
  document.documentElement.style.background = document.body.style.background = defBg;

  ex.ghostty_render_state_get!(vt.rs, E('GhosttyRenderStateData', 'ROW_ITERATOR'), vt.iterSlot);
  const iter = view().getUint32(vt.iterSlot, true);
  let y = 0;
  while (ex.ghostty_render_state_row_iterator_next!(iter)) {
    const rowIdx = y++;
    const rowEl = rowEls[rowIdx];
    if (!rowEl) break;
    const curHover = hover.match?.spans.get(rowIdx);
    const prevHover = prevHoverSpans?.get(rowIdx);
    const hoverChanged = curHover?.[0] !== prevHover?.[0] || curHover?.[1] !== prevHover?.[1];
    ex.ghostty_render_state_row_get!(iter, ROW_DATA.DIRTY!, S);
    if (!forceAll && !hoverChanged && !view().getUint8(S)) continue;
    view().setUint32(rowSelPtr, rowSelSize, true);
    const hasSel = ex.ghostty_render_state_row_get!(iter, ROW_DATA.SELECTION!, rowSelPtr) === 0;
    const selStart = hasSel ? view().getUint16(rowSelPtr + selStartOff, true) : -1;
    const selEnd = hasSel ? view().getUint16(rowSelPtr + selEndOff, true) : -1;
    ex.ghostty_render_state_row_get!(iter, ROW_DATA.CELLS!, vt.cellsSlot);
    const cells = view().getUint32(vt.cellsSlot, true);

    let html = '', runKey: string | null = null, runText = '', skipTail = false;
    let x = -1;
    const flush = () => { if (runText) html += `<span style="${runKey}">${esc(runText)}</span>`; runText = ''; };
    while (ex.ghostty_render_state_row_cells_next!(cells)) {
      x++;
      ex.ghostty_render_state_row_cells_get!(cells, CELLS.GRAPHEMES_LEN!, S);
      const len = view().getUint32(S, true);
      if (len === 0 && skipTail) { skipTail = false; continue; }
      let text = ' ';
      let wide = false;
      if (len > 0) {
        if (len > 512) continue;
        ex.ghostty_render_state_row_cells_get!(cells, CELLS.GRAPHEMES_BUF!, cpbuf);
        const cps: number[] = [];
        for (let i = 0; i < len; i++) cps.push(view().getUint32(G + i * 4, true));
        text = String.fromCodePoint(...cps);
        ex.ghostty_render_state_row_cells_get!(cells, CELLS.RAW!, S);
        ex.ghostty_cell_get!(view().getBigUint64(S, true), E('GhosttyCellData', 'WIDE'), S);
        wide = view().getInt32(S, true) === E('GhosttyCellWide', 'WIDE');
        skipTail = wide;
      }
      ex.ghostty_render_state_row_cells_get!(cells, CELLS.STYLE!, ST);
      const flags = view().getUint16(ST + styleFlagsOff, true);
      const b = (f: string) => flag(flags, f);
      let fg = cellColor(CELLS.FG_COLOR!) || defFg;
      let bg = cellColor(CELLS.BG_COLOR!) || defBg;
      if (b('inverse')) [fg, bg] = [bg, fg];
      const invisible = !!b('invisible');
      if (invisible) fg = bg;
      else if (b('faint')) fg = dimHex(fg, bg);
      if (hasSel && x >= selStart && x <= selEnd) {
        if (fg === bg) { fg = defBg; bg = defFg; }
        else [fg, bg] = [bg, fg];
      }
      const ul = b('underline');
      const hoverUl = curHover !== undefined && x >= curHover[0] && x < curHover[1];
      let ulColor = '';
      if (ul && !invisible) {
        const uPtr = ST + ulColorOff;
        const uTag = view().getUint8(uPtr);
        if (uTag === COLOR_TAG.RGB) ulColor = hex(uPtr + 1);
        else if (uTag === COLOR_TAG.PALETTE) ulColor = hex(colorsPtr + paletteOff + view().getUint8(uPtr + 1) * 3);
      }
      const deco = [ul || hoverUl ? 'underline' : '', b('strikethrough') ? 'line-through' : '', b('overline') ? 'overline' : ''].join(' ').trim() + (ul ? underlineStyles[ul] : '');
      const key = `color:${fg};background:${bg}` + (b('bold') ? ';font-weight:bold' : '') + (b('italic') ? ';font-style:italic' : '') +
        (deco ? `;text-decoration:${deco}` : '') + (ulColor ? `;text-decoration-color:${ulColor}` : '');
      const cp = text.codePointAt(0)!;
      const drawn = text.length === 1 ? sprite(cp, fg, bg, vt.cw, vt.ch) : null;
      if (drawn) {
        flush();
        html += drawn;
        runKey = null;
        continue;
      }
      if (wide || text.length > 1 || cp > 0x7e) {
        flush();
        html += `<span class="${wide ? 'w' : 'c'}" style="${key}">${esc(text)}</span>`;
        runKey = null;
        continue;
      }
      if (key !== runKey) { flush(); runKey = key; }
      runText += text;
    }
    flush();
    rowEl.innerHTML = html;
  }
  prevHoverSpans = hover.match?.spans ?? null;

  const C = 'GhosttyRenderStateCursor';
  view().setUint32(S, type(C).size, true);
  ex.ghostty_render_state_get!(vt.rs, E('GhosttyRenderStateData', 'CURSOR'), S);
  const visible = view().getUint8(S + F(C, 'visible')) && view().getUint8(S + F(C, 'viewport_has_value'));
  const cx = view().getUint16(S + F(C, 'viewport_x'), true) * vt.cw + 'px';
  const cy = view().getUint16(S + F(C, 'viewport_y'), true) * vt.ch + 'px';
  cursorEl.style.display = visible ? '' : 'none';
  if (cursorEl.style.left !== cx || cursorEl.style.top !== cy) {
    // Restart the blink so the cursor is visible right after it moves.
    cursorEl.classList.remove('blink');
    void cursorEl.offsetWidth;
  }
  cursorEl.style.left = inputEl.style.left = cx; // keeps the IME candidate window next to the cursor
  cursorEl.style.top = inputEl.style.top = cy;
  const cursorHas = view().getUint8(colorsPtr + F('GhosttyRenderStateColors', 'cursor_has_value'));
  cursorEl.style.setProperty('--cc', cursorHas ? hex(colorsPtr + F('GhosttyRenderStateColors', 'cursor')) : defFg);
  styleNames ??= invert(type('GhosttyCursorStyle').values, (k) => k.toLowerCase());
  const focused = document.activeElement === inputEl && document.hasFocus();
  const vtStyle = styleNames[view().getInt32(S + F(C, 'visual_style'), true)] ?? 'block';
  cursorEl.dataset.style = focused ? (cursorStyle === 'auto' ? vtStyle : cursorStyle) : 'block_hollow';
  cursorEl.classList.toggle('blink', focused && !!view().getUint8(S + F(C, 'blinking')));

  if (titleDirty || pwdDirty) {
    if (titleDirty) { currentTitle = readTitle(); titleDirty = false; }
    if (pwdDirty) { currentPwd = readPwd(); pwdDirty = false; }
    syncChromeTitle();
  }

  shapeNames ??= invert(type('GhosttyMouseShape').values, (k) => k.toLowerCase().replace(/_/g, '-'));
  const shape = shapeNames[termGet('MOUSE_SHAPE')];
  termEl.style.cursor = hover.match ? 'pointer' : !shape || shape === 'default' ? 'text' : shape;

  ex.ghostty_render_state_clean!(vt.rs);
}
