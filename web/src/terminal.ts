import { measureEl, termEl, utf8, utf8dec } from './dom';
import {
  findUrlInLine, isLightColor, parseOsc7Pwd, type LineCell, type LinkMatch, type ProgressState,
} from './fidelity';
import type { Theme } from './themes';
import { E, F, bytes, callPtr, ex, newOpaque, type, view, wasmCallback, type WasmFn } from './wasm';

/** Byte offsets into the shared 6144-byte scratch buffer (8-byte aligned where needed). */
export const at = {
  out: 0, style: 128, colors: 256, mode: 1100, scroll: 1200, utf8: 1300, len: 1400, enc: 1408,
  mpos: 1700, msize: 1720, opt: 1800, str: 1808, cpbuf: 1816, reply: 1832, point: 1848, gref: 1872,
  glen: 1880, row: 1888, srep: 1896, ver: 1920, graph: 2048,
  sel: 4096, spos: 4128, sgeom: 4144, sbehav: 4160, svp: 4176, su64: 4184, srpt: 4192,
  sdist: 4200, sbool: 4208, rowsel: 4216, fout: 4224, flen: 4232,
};

/** Link under the pointer while the open-link modifier is held; render() underlines it and shows a pointer cursor. */
export const hover: { match: LinkMatch | null } = { match: null };

/** Wasm handles plus the current grid and CSS cell size. */
export const vt = {
  term: 0, rs: 0, iterSlot: 0, cellsSlot: 0, kenc: 0, kev: 0, menc: 0, mev: 0, gest: 0,
  scratch: 0, cols: 0, rows: 0, cw: 0, ch: 0,
};

let lightScheme = false;
let versionLen = 0;

export type SelectionEventKind = 'PRESS' | 'DRAG' | 'RELEASE' | 'AUTOSCROLL_TICK';
export type AutoscrollDir = 'NONE' | 'UP' | 'DOWN';

export interface TerminalHooks {
  /** Replies to queries (DSR, DECRQM, DA, ...) that must go back to the shell. */
  writePty(data: Uint8Array): void;
  titleChanged(): void;
  pwdChanged(): void;
  bell(): void;
  desktopNotification(title: string, body: string): void;
  progressReport(state: ProgressState, progress: number): void;
  /** OSC 52 and friends; the program expects the text on the system clipboard. */
  clipboardWrite(text: string): void;
  version?: string;
}

/** Cell dimensions in device pixels for libghostty-vt, TIOCSWINSZ, and CSI 14/16 t reports. */
export function cellPx(): [number, number] {
  const dpr = window.devicePixelRatio || 1;
  return [Math.max(1, Math.round(vt.cw * dpr)), Math.max(1, Math.round(vt.ch * dpr))];
}

/** Viewport dimensions in device pixels, clamped to POSIX winsize u16. */
export function viewportPx(): [number, number] {
  const [cw, ch] = cellPx();
  return [Math.min(65535, vt.cols * cw), Math.min(65535, vt.rows * ch)];
}

export function measure(): [number, number] {
  const r = measureEl.getBoundingClientRect();
  vt.cw = r.width / 10; vt.ch = r.height;
  termEl.style.setProperty('--cw', vt.cw + 'px');
  termEl.style.setProperty('--ch', vt.ch + 'px');
  const box = termEl.getBoundingClientRect();
  return [Math.max(2, Math.floor(box.width / vt.cw)), Math.max(2, Math.floor(box.height / vt.ch))];
}

function writeSizeReport(ptr: number) {
  const S = 'GhosttySizeReportSize';
  const [cw, ch] = cellPx();
  view().setUint16(ptr + F(S, 'rows'), vt.rows, true);
  view().setUint16(ptr + F(S, 'columns'), vt.cols, true);
  view().setUint32(ptr + F(S, 'cell_width'), cw, true);
  view().setUint32(ptr + F(S, 'cell_height'), ch, true);
}

export function initTerminal(theme: Theme, hooks: TerminalHooks) {
  [vt.cols, vt.rows] = measure();
  const [cw, ch] = cellPx();
  vt.term = newOpaque((s) => ex.ghostty_terminal_new!(0, s, vt.cols, vt.rows));
  ex.ghostty_terminal_resize!(vt.term, vt.cols, vt.rows, cw, ch);
  vt.rs = newOpaque((s) => ex.ghostty_render_state_new!(0, s));
  vt.kenc = newOpaque((s) => ex.ghostty_key_encoder_new!(0, s));
  vt.kev = newOpaque((s) => ex.ghostty_key_event_new!(0, s));
  vt.menc = newOpaque((s) => ex.ghostty_mouse_encoder_new!(0, s));
  vt.mev = newOpaque((s) => ex.ghostty_mouse_event_new!(0, s));
  vt.gest = newOpaque((s) => ex.ghostty_selection_gesture_new!(0, s));
  // get(ROW_ITERATOR / CELLS) fills an existing handle, so keep the handles in slots.
  vt.iterSlot = ex.ghostty_wasm_alloc_opaque!();
  vt.cellsSlot = ex.ghostty_wasm_alloc_opaque!();
  // Create before calling view(): allocation may grow memory and detach the old buffer.
  const iter = newOpaque((s) => ex.ghostty_render_state_row_iterator_new!(0, s));
  const cells = newOpaque((s) => ex.ghostty_render_state_row_cells_new!(0, s));
  vt.scratch = (ex.ghostty_wasm_alloc!(6144 + 8) + 7) & ~7;
  view().setUint32(vt.iterSlot, iter, true);
  view().setUint32(vt.cellsSlot, cells, true);
  const verBytes = utf8.encode(hooks.version ? `casterm ${hooks.version}` : 'casterm').slice(0, 128);
  versionLen = verBytes.length;
  bytes(vt.scratch + at.ver, versionLen).set(verBytes);
  setOpt(ex.ghostty_mouse_encoder_set!, vt.menc, 'GhosttyMouseEncoderOption', 'TRACK_LAST_CELL', 1, 1);
  // Ghostty turns on grapheme clustering by default; libghostty leaves it off, which splits emoji like 👍🏽.
  const m = vt.scratch + at.mode, MC = 'GhosttyTerminalModeConfig';
  view().setUint16(m + F(MC, 'mode'), 2027, true);
  view().setUint8(m + F(MC, 'value'), 1);
  ex.ghostty_terminal_set!(vt.term, E('GhosttyTerminalOption', 'MODE_DEFAULT'), m);
  applyTheme(theme);
  installCallbacks(hooks);
}

function installCallbacks(hooks: TerminalHooks) {
  const opt = (name: string) => E('GhosttyTerminalOption', name);
  // fish blocks on the DA1 reply at startup.
  ex.ghostty_terminal_set!(vt.term, opt('WRITE_PTY'), wasmCallback((_t, _u, ptr, len) => {
    hooks.writePty(bytes(ptr!, len!).slice());
  }, 4, false));
  // The new title/pwd is only readable after this returns, so callers should read it later.
  ex.ghostty_terminal_set!(vt.term, opt('TITLE_CHANGED'), wasmCallback(() => hooks.titleChanged(), 2, false));
  ex.ghostty_terminal_set!(vt.term, opt('PWD_CHANGED'), wasmCallback(() => hooks.pwdChanged(), 2, false));
  ex.ghostty_terminal_set!(vt.term, opt('BELL'), wasmCallback(() => hooks.bell(), 2, false));
  ex.ghostty_terminal_set!(vt.term, opt('DESKTOP_NOTIFICATION'), wasmCallback((_t, _u, p) => {
    const D = 'GhosttyTerminalDesktopNotification', S = 'GhosttyString';
    const str = (off: number) => {
      const len = view().getUint32(p! + off + F(S, 'len'), true);
      return len ? utf8dec.decode(bytes(view().getUint32(p! + off + F(S, 'ptr'), true), len)) : '';
    };
    hooks.desktopNotification(str(F(D, 'title')), str(F(D, 'body')));
  }, 3, false));
  const progNames: Record<number, ProgressState> = Object.fromEntries(
    Object.entries(type('GhosttyTerminalProgressState').values)
      .filter(([k]) => k !== 'MAX_VALUE')
      .map(([k, v]) => [v, k.toLowerCase() as ProgressState]),
  );
  ex.ghostty_terminal_set!(vt.term, opt('PROGRESS_REPORT'), wasmCallback((_t, _u, p) => {
    const P = 'GhosttyTerminalProgressReport';
    const state = progNames[view().getInt32(p! + F(P, 'state'), true)] ?? 'remove';
    const progress = view().getInt8(p! + F(P, 'progress'));
    hooks.progressReport(state, progress);
  }, 3, false));
  ex.ghostty_terminal_set!(vt.term, opt('SIZE'), wasmCallback((_t, _u, out) => {
    writeSizeReport(out!);
    return 1;
  }, 3, true));
  ex.ghostty_terminal_set!(vt.term, opt('COLOR_SCHEME'), wasmCallback((_t, _u, out) => {
    view().setInt32(out!, E('GhosttyColorScheme', lightScheme ? 'LIGHT' : 'DARK'), true);
    return 1;
  }, 3, true));
  // GhosttyString is 8 bytes, returned via an sret pointer as param 0 under the wasm32 C ABI.
  ex.ghostty_terminal_set!(vt.term, opt('XTVERSION'), wasmCallback((sret) => {
    view().setUint32(sret! + F('GhosttyString', 'ptr'), vt.scratch + at.ver, true);
    view().setUint32(sret! + F('GhosttyString', 'len'), versionLen, true);
  }, 3, false));
  ex.ghostty_terminal_set!(vt.term, opt('CLIPBOARD_WRITE'), wasmCallback((_t, _u, w) => {
    const W = 'GhosttyClipboardWrite', C = 'GhosttyClipboardContent', S = 'GhosttyString';
    const str = (p: number) => {
      const len = view().getUint32(p + F(S, 'len'), true);
      return len ? utf8dec.decode(bytes(view().getUint32(p + F(S, 'ptr'), true), len)) : '';
    };
    const list = view().getUint32(w! + F(W, 'contents'), true);
    const n = view().getUint32(w! + F(W, 'contents_len'), true);
    let text = '';
    for (let i = 0; i < n; i++) {
      const c = list + i * type(C).size;
      if (str(c + F(C, 'mime')).startsWith('text/plain')) { text = str(c + F(C, 'data')); break; }
    }
    if (!n || text) hooks.clipboardWrite(text);
    // The browser write is async but the reply must happen before returning, so answer optimistically.
    const R = 'GhosttyClipboardWriteReply', r = vt.scratch + at.reply;
    bytes(r, type(R).size).fill(0);
    view().setUint32(r + F(R, 'size'), type(R).size, true);
    view().setInt32(r + F(R, 'result'), E('GhosttyClipboardWriteResult', !n || text ? 'SUCCESS' : 'UNSUPPORTED'), true);
    callPtr(view().getUint32(w! + F(W, 'reply'), true), w!, r);
  }, 3, false));
  ex.ghostty_terminal_set!(vt.term, opt('DEVICE_ATTRIBUTES'), wasmCallback((_t, _u, out) => {
    const D = 'GhosttyDeviceAttributes', P = 'GhosttyDeviceAttributesPrimary', S2 = 'GhosttyDeviceAttributesSecondary';
    bytes(out!, type(D).size).fill(0);
    const prim = out! + F(D, 'primary'), sec = out! + F(D, 'secondary');
    view().setUint16(prim + F(P, 'conformance_level'), 62, true); // VT220
    view().setUint16(prim + F(P, 'features'), 22, true); // ANSI color
    view().setUint32(prim + F(P, 'num_features'), 1, true);
    view().setUint16(sec + F(S2, 'device_type'), 1, true); // VT220
    view().setUint16(sec + F(S2, 'firmware_version'), 10, true);
    return 1;
  }, 3, true));
}

/** Applies palette/default colors and returns true if the light/dark polarity changed. */
export function applyTheme(theme: Theme): boolean {
  const nextLight = isLightColor(theme[0]!);
  const schemeChanged = nextLight !== lightScheme;
  lightScheme = nextLight;
  const rgb = (h: string) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
  // Indices 16-255 keep the standard xterm color cube and grayscale ramp.
  const lv = [0, 95, 135, 175, 215, 255];
  const palette = theme.slice(3).map(rgb);
  for (let i = 0; i < 216; i++) palette.push([lv[Math.floor(i / 36)]!, lv[Math.floor(i / 6) % 6]!, lv[i % 6]!]);
  for (let i = 0; i < 24; i++) palette.push(Array<number>(3).fill(8 + i * 10));
  const p = ex.ghostty_wasm_alloc!(768);
  bytes(p, 768).set(palette.flat());
  ex.ghostty_terminal_set!(vt.term, E('GhosttyTerminalOption', 'COLOR_PALETTE'), p);
  for (const [name, i] of [['COLOR_BACKGROUND', 0], ['COLOR_FOREGROUND', 1], ['COLOR_CURSOR', 2]] as const) {
    bytes(p, 3).set(rgb(theme[i]!));
    ex.ghostty_terminal_set!(vt.term, E('GhosttyTerminalOption', name), p);
  }
  ex.ghostty_wasm_free!(p, 768);
  return schemeChanged;
}

export function setOpt(fn: WasmFn, handle: number, t: string, name: string, value: number, width = 4) {
  const p = vt.scratch + at.opt;
  if (width === 1) view().setUint8(p, value); else view().setInt32(p, value, true);
  fn(handle, E(t, name), p);
}

export function termGet(name: string, width = 4) {
  const p = vt.scratch + at.out;
  view().setInt32(p, 0, true);
  ex.ghostty_terminal_get!(vt.term, E('GhosttyTerminalData', name), p);
  return width === 1 ? view().getUint8(p) : view().getInt32(p, true);
}

export function decMode(n: number) {
  const p = vt.scratch + at.mode;
  view().setUint16(p, n, true);
  view().setUint8(p + 2, 0);
  ex.ghostty_terminal_get!(vt.term, E('GhosttyTerminalData', 'MODE'), p);
  return !!view().getUint8(p + 2);
}

function readTermString(name: string) {
  const S = vt.scratch + at.out;
  ex.ghostty_terminal_get!(vt.term, E('GhosttyTerminalData', name), S);
  const len = view().getUint32(S + F('GhosttyString', 'len'), true);
  const ptr = view().getUint32(S + F('GhosttyString', 'ptr'), true);
  return len ? utf8dec.decode(bytes(ptr, len)) : '';
}

export const readTitle = () => readTermString('TITLE');
export const readPwd = () => parseOsc7Pwd(readTermString('PWD'));

function encodeIntoScratch(fn: (buf: number, cap: number, lenPtr: number) => number) {
  const buf = vt.scratch + at.enc, lenPtr = vt.scratch + at.len;
  const rc = fn(buf, 256, lenPtr);
  const n = view().getUint32(lenPtr, true);
  return rc === 0 && n > 0 ? bytes(buf, n).slice() : null;
}

/** Encodes a focus in/out report when DEC mode 1004 is enabled. */
export function encodeFocus(gained: boolean) {
  if (!vt.term || !decMode(1004)) return null;
  const ev = E('GhosttyFocusEvent', gained ? 'GAINED' : 'LOST');
  return encodeIntoScratch((buf, cap, len) => ex.ghostty_focus_encode!(ev, buf, cap, len));
}

/** Encodes an unsolicited color-scheme notification when DEC mode 2031 is enabled. */
export function encodeColorSchemeReport() {
  if (!vt.term || !decMode(2031)) return null;
  const scheme = E('GhosttyColorScheme', lightScheme ? 'LIGHT' : 'DARK');
  return encodeIntoScratch((buf, cap, len) => ex.ghostty_color_scheme_report_encode!(scheme, buf, cap, len));
}

/** Encodes an in-band resize notification when DEC mode 2048 is enabled. */
export function encodeMode2048Resize() {
  if (!vt.term || !decMode(2048)) return null;
  const sz = vt.scratch + at.srep;
  writeSizeReport(sz);
  const style = E('GhosttySizeReportStyle', 'MODE_2048');
  return encodeIntoScratch((buf, cap, len) => ex.ghostty_size_report_encode!(style, sz, buf, cap, len));
}

export function vtWrite(data: Uint8Array) {
  const p = ex.ghostty_wasm_alloc!(data.length);
  bytes(p, data.length).set(data);
  ex.ghostty_terminal_vt_write!(vt.term, p, data.length);
  ex.ghostty_wasm_free!(p, data.length);
}

export function scroll(tag: string, delta = 0) {
  const p = vt.scratch + at.scroll, V = 'GhosttyTerminalScrollViewport';
  view().setInt32(p + F(V, 'tag'), E('GhosttyTerminalScrollViewportTag', tag), true);
  view().setInt32(p + F(V, 'value'), delta, true);
  ex.ghostty_terminal_scroll_viewport!(vt.term, p);
}

/** Writes a grid ref for a viewport cell into the scratch buffer; false if the cell doesn't exist. */
function gridRef(x: number, y: number) {
  const P = 'GhosttyPoint', PC = 'GhosttyPointCoordinate', p = vt.scratch + at.point;
  bytes(p, type(P).size).fill(0);
  view().setInt32(p + F(P, 'tag'), E('GhosttyPointTag', 'VIEWPORT'), true);
  view().setUint16(p + F(P, 'value') + F(PC, 'x'), x, true);
  view().setUint32(p + F(P, 'value') + F(PC, 'y'), y, true);
  return ex.ghostty_terminal_grid_ref!(vt.term, p, vt.scratch + at.gref) === 0;
}

function osc8At(x: number, y: number) {
  const buf = vt.scratch + at.graph, len = vt.scratch + at.glen;
  if (!gridRef(x, y)) return '';
  if (ex.ghostty_grid_ref_hyperlink_uri!(vt.scratch + at.gref, buf, 2048, len) !== 0) return '';
  const n = view().getUint32(len, true);
  return n ? utf8dec.decode(bytes(buf, n)) : '';
}

function rowFlag(y: number, dataName: 'WRAP' | 'WRAP_CONTINUATION') {
  if (!gridRef(0, y)) return false;
  if (ex.ghostty_grid_ref_row!(vt.scratch + at.gref, vt.scratch + at.row) !== 0) return false;
  const rowVal = view().getBigUint64(vt.scratch + at.row, true);
  view().setUint8(vt.scratch + at.out, 0);
  if (ex.ghostty_row_get!(rowVal, E('GhosttyRowData', dataName), vt.scratch + at.out) !== 0) return false;
  return !!view().getUint8(vt.scratch + at.out);
}

function cellWide(x: number, y: number) {
  if (!gridRef(x, y)) return false;
  if (ex.ghostty_grid_ref_cell!(vt.scratch + at.gref, vt.scratch + at.row) !== 0) return false;
  const cellVal = view().getBigUint64(vt.scratch + at.row, true);
  view().setInt32(vt.scratch + at.out, 0, true);
  if (ex.ghostty_cell_get!(cellVal, E('GhosttyCellData', 'WIDE'), vt.scratch + at.out) !== 0) return false;
  return view().getInt32(vt.scratch + at.out, true) === E('GhosttyCellWide', 'WIDE');
}

/** OSC 8 hyperlink at a viewport cell, else a plain URL across the soft-wrapped logical line. */
export function linkAt(x: number, y: number): LinkMatch | null {
  const uri = osc8At(x, y);
  if (uri) {
    const spans = new Map<number, [number, number]>();
    let l = x;
    while (l > 0 && osc8At(l - 1, y) === uri) l--;
    let r = x + 1;
    while (r < vt.cols && osc8At(r, y) === uri) r++;
    spans.set(y, [l, r]);
    // Continue across wrapped rows carrying the same OSC 8 URI.
    for (let cy = y - 1; cy >= 0 && l === 0 && osc8At(vt.cols - 1, cy) === uri; cy--) {
      l = vt.cols - 1;
      while (l > 0 && osc8At(l - 1, cy) === uri) l--;
      spans.set(cy, [l, vt.cols]);
    }
    for (let cy = y + 1; cy < vt.rows && r === vt.cols && osc8At(0, cy) === uri; cy++) {
      r = 1;
      while (r < vt.cols && osc8At(r, cy) === uri) r++;
      spans.set(cy, [0, r]);
    }
    return { url: uri, spans };
  }

  let top = y;
  while (top > 0 && rowFlag(top, 'WRAP_CONTINUATION')) top--;
  let bot = y;
  while (bot + 1 < vt.rows && rowFlag(bot, 'WRAP')) bot++;

  const buf = vt.scratch + at.graph, len = vt.scratch + at.glen;
  const cells: LineCell[] = [];
  for (let cy = top; cy <= bot; cy++) {
    for (let cx = 0; cx < vt.cols; cx++) {
      let text = ' ';
      let wide = false;
      if (gridRef(cx, cy) && ex.ghostty_grid_ref_graphemes!(vt.scratch + at.gref, buf, 16, len) === 0) {
        const n = view().getUint32(len, true);
        if (n) {
          text = String.fromCodePoint(...Array.from({ length: n }, (_, i) => view().getUint32(buf + i * 4, true)));
          wide = cellWide(cx, cy);
        }
      }
      cells.push({ row: cy, col: cx, text, width: wide ? 2 : 1 });
      if (wide) cx++;
    }
  }
  return findUrlInLine(cells, y, x);
}

export function resizeTerminal(cols: number, rows: number) {
  vt.cols = cols; vt.rows = rows;
  const [cw, ch] = cellPx();
  ex.ghostty_terminal_resize!(vt.term, cols, rows, cw, ch);
}

/** Resets VT state before replaying a wrapped server ring buffer on reconnect. */
export function resetTerminal(theme: Theme) {
  if (!vt.term) return;
  ex.ghostty_terminal_reset!(vt.term);
  applyTheme(theme);
}

/** Feeds a pointer press/drag/release/autoscroll event into libghostty's selection gesture engine. */
export function selectionEvent(
  kind: SelectionEventKind,
  col: number,
  row: number,
  relX: number,
  relY: number,
  timeMs: number,
  rectangle: boolean,
): { active: boolean; autoscroll: AutoscrollDir } {
  if (!vt.term || !gridRef(col, row)) return { active: false, autoscroll: 'NONE' };
  const ev = newOpaque((s) => ex.ghostty_selection_gesture_event_new!(0, s, E('GhosttySelectionGestureEventType', kind)));
  try {
    const opt = (name: string) => E('GhosttySelectionGestureEventOption', name);
    const s = vt.scratch;
    ex.ghostty_selection_gesture_event_set!(ev, opt('REF'), s + at.gref);
    view().setFloat64(s + at.spos, relX, true);
    view().setFloat64(s + at.spos + 8, relY, true);
    ex.ghostty_selection_gesture_event_set!(ev, opt('POSITION'), s + at.spos);
    view().setBigUint64(s + at.su64, BigInt(Math.max(0, Math.round(timeMs * 1e6))), true);
    ex.ghostty_selection_gesture_event_set!(ev, opt('TIME_NS'), s + at.su64);
    view().setBigUint64(s + at.srpt, 500_000_000n, true);
    ex.ghostty_selection_gesture_event_set!(ev, opt('REPEAT_INTERVAL_NS'), s + at.srpt);
    view().setFloat64(s + at.sdist, 5, true);
    ex.ghostty_selection_gesture_event_set!(ev, opt('REPEAT_DISTANCE'), s + at.sdist);
    view().setInt32(s + at.sbehav, E('GhosttySelectionGestureBehavior', 'CELL'), true);
    view().setInt32(s + at.sbehav + 4, E('GhosttySelectionGestureBehavior', 'WORD'), true);
    view().setInt32(s + at.sbehav + 8, E('GhosttySelectionGestureBehavior', 'LINE'), true);
    ex.ghostty_selection_gesture_event_set!(ev, opt('BEHAVIORS'), s + at.sbehav);
    view().setUint8(s + at.sbool, rectangle ? 1 : 0);
    ex.ghostty_selection_gesture_event_set!(ev, opt('RECTANGLE'), s + at.sbool);
    const G = 'GhosttySelectionGestureGeometry';
    view().setUint32(s + at.sgeom + F(G, 'columns'), vt.cols, true);
    view().setUint32(s + at.sgeom + F(G, 'cell_width'), Math.max(1, Math.round(vt.cw)), true);
    view().setUint32(s + at.sgeom + F(G, 'padding_left'), 0, true);
    view().setUint32(s + at.sgeom + F(G, 'screen_height'), Math.max(1, Math.round(vt.rows * vt.ch)), true);
    ex.ghostty_selection_gesture_event_set!(ev, opt('GEOMETRY'), s + at.sgeom);
    const PC = 'GhosttyPointCoordinate';
    view().setUint16(s + at.svp + F(PC, 'x'), col, true);
    view().setUint32(s + at.svp + F(PC, 'y'), row, true);
    ex.ghostty_selection_gesture_event_set!(ev, opt('VIEWPORT'), s + at.svp);

    const rc = ex.ghostty_selection_gesture_event!(vt.gest, vt.term, ev, s + at.sel);
    if (rc === 0) ex.ghostty_terminal_set!(vt.term, E('GhosttyTerminalOption', 'SELECTION'), s + at.sel);
    else if (kind === 'PRESS') ex.ghostty_terminal_set!(vt.term, E('GhosttyTerminalOption', 'SELECTION'), 0);

    view().setInt32(s + at.out, 0, true);
    ex.ghostty_selection_gesture_get!(vt.gest, vt.term, E('GhosttySelectionGestureData', 'AUTOSCROLL'), s + at.out);
    const dirVal = view().getInt32(s + at.out, true);
    const autoscroll: AutoscrollDir = dirVal === E('GhosttySelectionGestureAutoscroll', 'UP')
      ? 'UP'
      : dirVal === E('GhosttySelectionGestureAutoscroll', 'DOWN')
        ? 'DOWN'
        : 'NONE';
    return { active: rc === 0, autoscroll };
  } finally {
    ex.ghostty_selection_gesture_event_free!(ev);
  }
}

/** Extends the active selection's end to `(col, row)` (Shift+click). Returns false if no selection exists. */
export function extendSelection(col: number, row: number) {
  if (!vt.term) return false;
  const sel = vt.scratch + at.sel;
  if (ex.ghostty_terminal_get!(vt.term, E('GhosttyTerminalData', 'SELECTION'), sel) !== 0) return false;
  if (!gridRef(col, row)) return false;
  bytes(sel + F('GhosttySelection', 'end'), 8).set(bytes(vt.scratch + at.gref, 8));
  ex.ghostty_terminal_set!(vt.term, E('GhosttyTerminalOption', 'SELECTION'), sel);
  return true;
}

export function selectAll() {
  if (!vt.term) return false;
  const sel = vt.scratch + at.sel;
  if (ex.ghostty_terminal_select_all!(vt.term, sel) !== 0) return false;
  ex.ghostty_terminal_set!(vt.term, E('GhosttyTerminalOption', 'SELECTION'), sel);
  return true;
}

export function hasSelection() {
  return !!vt.term && ex.ghostty_terminal_get!(vt.term, E('GhosttyTerminalData', 'SELECTION'), vt.scratch + at.sel) === 0;
}

export function clearSelection() {
  if (!hasSelection()) return false;
  ex.ghostty_terminal_set!(vt.term, E('GhosttyTerminalOption', 'SELECTION'), 0);
  ex.ghostty_selection_gesture_reset!(vt.gest, vt.term);
  return true;
}

/** Extracts trimmed, unwrapped plain text for the active VT selection (including off-screen scrollback). */
export function readSelection() {
  if (!hasSelection()) return '';
  const fmt = newOpaque((s) => ex.ghostty_formatter_terminal_new!(0, s, vt.term));
  try {
    const opt = (name: string) => E('GhosttyFormatterOption', name);
    const p = vt.scratch + at.opt;
    view().setInt32(p, E('GhosttyFormatterFormat', 'PLAIN'), true);
    ex.ghostty_formatter_set!(fmt, opt('EMIT'), p);
    view().setUint8(p, 1);
    ex.ghostty_formatter_set!(fmt, opt('TRIM'), p);
    ex.ghostty_formatter_set!(fmt, opt('UNWRAP'), p);
    ex.ghostty_formatter_set!(fmt, opt('SELECTION'), vt.scratch + at.sel);
    const outPtr = vt.scratch + at.fout, outLen = vt.scratch + at.flen;
    if (ex.ghostty_formatter_format_alloc!(fmt, 0, outPtr, outLen) !== 0) return '';
    const ptr = view().getUint32(outPtr, true);
    const len = view().getUint32(outLen, true);
    try {
      return len ? utf8dec.decode(bytes(ptr, len)) : '';
    } finally {
      if (ptr) ex.ghostty_free!(0, ptr, len);
    }
  } finally {
    ex.ghostty_formatter_free!(fmt);
  }
}
