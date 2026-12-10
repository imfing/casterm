import { inputEl, isMac, settingsEl, termEl, utf8 } from './dom';
import { isSafeLinkUrl, type LinkMatch } from './fidelity';
import { send } from './net';
import { render, schedule } from './render';
import {
  at, clearSelection, decMode, encodeFocus, extendSelection, hasSelection, hover, linkAt,
  readSelection, scroll, selectAll, selectionEvent, setOpt, termGet, vt, type AutoscrollDir,
} from './terminal';
import { E, F, bytes, ex, type, view, type WasmFn } from './wasm';

export interface InputHooks {
  copyText(text: string): void;
}

type KeyAction = 'PRESS' | 'REPEAT' | 'RELEASE';
type MouseAction = 'PRESS' | 'RELEASE' | 'MOTION';
type MouseButton = 'LEFT' | 'MIDDLE' | 'RIGHT' | 'FOUR' | 'FIVE';
/** Subset of KeyboardEvent the key encoder needs, so synthetic keys (wheel to arrows) work too. */
type KeyLike = Pick<KeyboardEvent, 'code' | 'key'> & Partial<KeyboardEvent>;

function runEncoder(fn: WasmFn, enc: number, ev: number) {
  const buf = vt.scratch + at.enc, lenPtr = vt.scratch + at.len;
  const rc = fn(enc, ev, buf, 256, lenPtr);
  const n = view().getUint32(lenPtr, true);
  return rc === 0 && n > 0 ? bytes(buf, n).slice() : null;
}

function mods(e: Partial<MouseEvent & KeyboardEvent>) {
  let m = 0;
  if (e.shiftKey) m |= 1 | (e.code === 'ShiftRight' ? 0x40 : 0);
  if (e.ctrlKey) m |= 2 | (e.code === 'ControlRight' ? 0x80 : 0);
  if (e.altKey) m |= 4 | (e.code === 'AltRight' ? 0x100 : 0);
  if (e.metaKey) m |= 8 | (e.code === 'MetaRight' ? 0x200 : 0);
  if (e.getModifierState?.('CapsLock')) m |= 0x10;
  if (e.getModifierState?.('NumLock')) m |= 0x20;
  return m;
}

const keyCodes: Record<string, number> = {};
const keyCode = (code: string) => (keyCodes[code] ??=
  type('GhosttyKey').values[code.replace(/^Key(?=[A-Z]$)/, '').replace(/([a-z])([A-Z0-9])/g, '$1_$2').toUpperCase()] ?? 0);

const SYM: Record<string, string> = { Minus: '-', Equal: '=', BracketLeft: '[', BracketRight: ']', Backslash: '\\', Semicolon: ';', Quote: "'", Backquote: '`', Comma: ',', Period: '.', Slash: '/', Space: ' ' };
function unshifted(e: KeyLike) {
  if (/^Key[A-Z]$/.test(e.code)) return e.code.charCodeAt(3) + 32;
  if (/^Digit\d$/.test(e.code)) return e.code.charCodeAt(5);
  if (SYM[e.code]) return SYM[e.code]!.charCodeAt(0);
  return [...e.key].length === 1 ? e.key.codePointAt(0)! : 0;
}

function encodeKey(e: KeyLike, action: KeyAction) {
  ex.ghostty_key_encoder_set_from_terminal!(vt.kenc, vt.term);
  // set_from_terminal resets option-as-alt; browsers on macOS report Option+a as "å".
  if (isMac) setOpt(ex.ghostty_key_encoder_set!, vt.kenc, 'GhosttyKeyEncoderOption', 'MACOS_OPTION_AS_ALT', E('GhosttyOptionAsAlt', 'TRUE'));
  const u = unshifted(e);
  let text = [...e.key].length === 1 ? e.key : '';
  if (isMac && e.altKey && u) text = e.shiftKey ? String.fromCodePoint(u).toUpperCase() : String.fromCodePoint(u);
  ex.ghostty_key_event_set_action!(vt.kev, E('GhosttyKeyAction', action));
  ex.ghostty_key_event_set_key!(vt.kev, keyCode(e.code));
  ex.ghostty_key_event_set_mods!(vt.kev, mods(e));
  ex.ghostty_key_event_set_consumed_mods!(vt.kev, text && e.shiftKey && text.codePointAt(0) !== u ? 1 : 0);
  ex.ghostty_key_event_set_unshifted_codepoint!(vt.kev, u);
  const encoded = utf8.encode(text).slice(0, 64);
  bytes(vt.scratch + at.utf8, encoded.length).set(encoded);
  // The event borrows these bytes rather than copying them; the scratch slot outlives the call.
  const str = vt.scratch + at.str;
  view().setUint32(str + F('GhosttyString', 'ptr'), vt.scratch + at.utf8, true);
  view().setUint32(str + F('GhosttyString', 'len'), encoded.length, true);
  ex.ghostty_key_event_set_utf8!(vt.kev, str);
  return runEncoder(ex.ghostty_key_encoder_encode!, vt.kenc, vt.kev);
}

const MOUSE_BUTTONS: (MouseButton | undefined)[] = ['LEFT', 'MIDDLE', 'RIGHT'];
function encodeMouse(e: MouseEvent, action: MouseAction, button: MouseButton | null | undefined) {
  ex.ghostty_mouse_encoder_set_from_terminal!(vt.menc, vt.term);
  // The encoder takes integer cell sizes, so report positions on an integer grid
  // scaled from the fractional CSS cell size.
  const cwI = Math.max(1, Math.round(vt.cw)), chI = Math.max(1, Math.round(vt.ch));
  const M = 'GhosttyMouseEncoderSize', p = vt.scratch + at.msize;
  bytes(p, type(M).size).fill(0);
  view().setUint32(p + F(M, 'size'), type(M).size, true);
  view().setUint32(p + F(M, 'screen_width'), vt.cols * cwI, true);
  view().setUint32(p + F(M, 'screen_height'), vt.rows * chI, true);
  view().setUint32(p + F(M, 'cell_width'), cwI, true);
  view().setUint32(p + F(M, 'cell_height'), chI, true);
  ex.ghostty_mouse_encoder_set!(vt.menc, E('GhosttyMouseEncoderOption', 'SIZE'), p);
  setOpt(ex.ghostty_mouse_encoder_set!, vt.menc, 'GhosttyMouseEncoderOption', 'ANY_BUTTON_PRESSED', e.buttons ? 1 : 0, 1);

  ex.ghostty_mouse_event_set_action!(vt.mev, E('GhosttyMouseAction', action));
  if (button) ex.ghostty_mouse_event_set_button!(vt.mev, E('GhosttyMouseButton', button));
  else ex.ghostty_mouse_event_clear_button!(vt.mev);
  ex.ghostty_mouse_event_set_mods!(vt.mev, mods(e));
  const r = termEl.getBoundingClientRect();
  const pos = vt.scratch + at.mpos;
  view().setFloat32(pos, Math.max(0, (e.clientX - r.left) / vt.cw * cwI), true);
  view().setFloat32(pos + 4, Math.max(0, (e.clientY - r.top) / vt.ch * chI), true);
  // By-value struct args are passed indirectly under the wasm32 C ABI.
  ex.ghostty_mouse_event_set_position!(vt.mev, pos);
  return runEncoder(ex.ghostty_mouse_encoder_encode!, vt.menc, vt.mev);
}

const linkMod = (e: MouseEvent) => (isMac ? e.metaKey : e.ctrlKey);
function cellAt(e: MouseEvent): [number, number] {
  const r = termEl.getBoundingClientRect();
  const clamp = (v: number, n: number) => Math.min(n - 1, Math.max(0, Math.floor(v)));
  return [clamp((e.clientX - r.left) / vt.cw, vt.cols), clamp((e.clientY - r.top) / vt.ch, vt.rows)];
}

// Shift bypasses mouse reporting so text can still be selected, like most terminals.
const reportingMouse = (e: MouseEvent) => !!vt.term && !e.shiftKey && !!termGet('MOUSE_TRACKING', 1);

export const focusInput = () => inputEl.focus({ preventScroll: true });

export function installInput(hooks: InputHooks) {
  const settingsFocused = () => !settingsEl.hidden && settingsEl.contains(document.activeElement);
  const pasteText = (raw: string) => {
    if (!vt.term || !raw) return;
    const text = raw.replace(/\r?\n/g, '\r');
    clearSelection();
    scroll('BOTTOM');
    schedule();
    send(decMode(2004) ? `\x1b[200~${text}\x1b[201~` : text);
  };

  inputEl.addEventListener('keydown', (e) => {
    if (!vt.term) return;
    if (e.isComposing || e.keyCode === 229) return; // IME owns this key
    const macCmd = isMac && e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey;
    const ctrlShift = e.ctrlKey && e.shiftKey && !e.altKey && !e.metaKey;
    if (e.code === 'KeyC' && (macCmd || ctrlShift)) {
      if (hasSelection()) {
        e.preventDefault();
        hooks.copyText(readSelection());
        return;
      }
      if (ctrlShift) { e.preventDefault(); return; }
    }
    if (ctrlShift && e.code === 'KeyV') {
      e.preventDefault();
      navigator.clipboard?.readText?.().then(pasteText).catch(() => {});
      return;
    }
    if (e.code === 'KeyA' && (isMac ? macCmd : ctrlShift)) {
      e.preventDefault();
      if (selectAll()) schedule();
      return;
    }
    if (isMac && e.metaKey) return; // Cmd shortcuts (paste, reload, etc.) stay with the browser
    const out = encodeKey(e, e.repeat ? 'REPEAT' : 'PRESS');
    if (out) { e.preventDefault(); clearSelection(); scroll('BOTTOM'); schedule(); send(out); }
  });
  inputEl.addEventListener('keyup', (e) => {
    if (!vt.term) return;
    if (e.isComposing || (isMac && e.metaKey)) return;
    send(encodeKey(e, 'RELEASE')); // only produces bytes under kitty "report events"
  });
  inputEl.addEventListener('compositionend', (e) => { clearSelection(); send(e.data); inputEl.value = ''; });
  inputEl.addEventListener('input', (e) => {
    const ie = e as InputEvent;
    if (ie.isComposing) return;
    if (ie.inputType === 'insertText') { clearSelection(); send(ie.data); } // emoji picker, dictation, etc.
    inputEl.value = '';
  });
  document.addEventListener('copy', (e) => {
    if (!vt.term || settingsFocused() || !hasSelection()) return;
    e.clipboardData?.setData('text/plain', readSelection());
    e.preventDefault();
  });
  document.addEventListener('paste', (e) => {
    if (!vt.term || settingsFocused()) return;
    e.preventDefault();
    pasteText(e.clipboardData?.getData('text') ?? '');
  });

  // Unfocused terminals show a hollow cursor and report focus changes under DEC mode 1004.
  let termFocused = false;
  const syncFocus = () => {
    const next = document.activeElement === inputEl && document.hasFocus();
    if (next !== termFocused) {
      termFocused = next;
      send(encodeFocus(next));
    }
    if (vt.term) render();
  };
  for (const ev of ['focus', 'blur']) {
    inputEl.addEventListener(ev, syncFocus);
    window.addEventListener(ev, syncFocus);
  }
  // Cmd/Ctrl+click opens links even when the app owns the mouse, like Ghostty.
  let linkClick = false;
  let selecting = false;
  let autoscrollDir: AutoscrollDir = 'NONE';
  let autoscrollTimer: ReturnType<typeof setInterval> | undefined;
  let lastDrag = { col: 0, row: 0, relX: 0, relY: 0, alt: false };

  const stopAutoscroll = () => {
    autoscrollDir = 'NONE';
    if (autoscrollTimer !== undefined) {
      clearInterval(autoscrollTimer);
      autoscrollTimer = undefined;
    }
  };

  const setAutoscroll = (dir: AutoscrollDir) => {
    if (dir === autoscrollDir) return;
    stopAutoscroll();
    autoscrollDir = dir;
    if (dir === 'NONE') return;
    autoscrollTimer = setInterval(() => {
      if (!selecting || !vt.term) { stopAutoscroll(); return; }
      selectionEvent('AUTOSCROLL_TICK', lastDrag.col, lastDrag.row, lastDrag.relX, lastDrag.relY, performance.now(), lastDrag.alt);
      schedule();
    }, 60);
  };

  const relPos = (e: MouseEvent): [number, number] => {
    const r = termEl.getBoundingClientRect();
    return [e.clientX - r.left, e.clientY - r.top];
  };

  termEl.addEventListener('pointerdown', (e) => {
    linkClick = false;
    if (vt.term && linkMod(e) && e.button === 0) {
      const match = linkAt(...cellAt(e));
      if (match && isSafeLinkUrl(match.url)) {
        e.preventDefault();
        linkClick = true;
        window.open(match.url, '_blank', 'noopener');
        return;
      }
    }
    if (reportingMouse(e)) {
      e.preventDefault();
      focusInput();
      termEl.setPointerCapture(e.pointerId);
      send(encodeMouse(e, 'PRESS', MOUSE_BUTTONS[e.button]));
      return;
    }
    if (!vt.term || e.button !== 0) return;
    e.preventDefault();
    focusInput();
    const [col, row] = cellAt(e);
    if (e.shiftKey && !termGet('MOUSE_TRACKING', 1) && extendSelection(col, row)) {
      schedule();
      return;
    }
    const [relX, relY] = relPos(e);
    selecting = true;
    lastDrag = { col, row, relX, relY, alt: e.altKey };
    termEl.setPointerCapture(e.pointerId);
    selectionEvent('PRESS', col, row, relX, relY, e.timeStamp, e.altKey);
    schedule();
  });
  const finishSelection = (e: PointerEvent) => {
    if (!selecting) return;
    stopAutoscroll();
    selecting = false;
    const [col, row] = cellAt(e);
    const [relX, relY] = relPos(e);
    selectionEvent('RELEASE', col, row, relX, relY, e.timeStamp, e.altKey);
    schedule();
  };
  termEl.addEventListener('pointerup', (e) => {
    if (linkClick) { linkClick = false; return; }
    if (selecting) { finishSelection(e); return; }
    if (reportingMouse(e)) send(encodeMouse(e, 'RELEASE', MOUSE_BUTTONS[e.button]));
    else focusInput();
  });
  termEl.addEventListener('pointercancel', finishSelection);
  let hoverCell = '';
  const clearHover = () => {
    if (!hover.match) return;
    hover.match = null;
    termEl.title = '';
    hoverCell = '';
    schedule();
  };
  window.addEventListener('keyup', (e) => {
    if (isMac ? e.key === 'Meta' : e.key === 'Control') clearHover();
  });
  window.addEventListener('blur', clearHover);
  termEl.addEventListener('pointerleave', clearHover);
  const sameLink = (a: LinkMatch | null, b: LinkMatch | null) => {
    if (a === b) return true;
    if (!a || !b || a.url !== b.url || a.spans.size !== b.spans.size) return false;
    for (const [row, [s, e]] of a.spans) {
      const other = b.spans.get(row);
      if (!other || other[0] !== s || other[1] !== e) return false;
    }
    return true;
  };
  termEl.addEventListener('pointermove', (e) => {
    if (selecting) {
      const [col, row] = cellAt(e);
      const [relX, relY] = relPos(e);
      lastDrag = { col, row, relX, relY, alt: e.altKey };
      const { autoscroll } = selectionEvent('DRAG', col, row, relX, relY, e.timeStamp, e.altKey);
      setAutoscroll(autoscroll);
      schedule();
      return;
    }
    const cell = vt.term && linkMod(e) && !e.buttons ? cellAt(e).join() : '';
    if (cell !== hoverCell) {
      hoverCell = cell;
      const found = cell ? linkAt(...cellAt(e)) : null;
      const next = found && isSafeLinkUrl(found.url) ? found : null;
      if (!sameLink(next, hover.match)) {
        hover.match = next;
        termEl.title = next?.url ?? '';
        schedule();
      }
    }
    if (!reportingMouse(e)) return;
    const held = e.buttons & 1 ? 'LEFT' : e.buttons & 4 ? 'MIDDLE' : e.buttons & 2 ? 'RIGHT' : null;
    send(encodeMouse(e, 'MOTION', held));
  });
  termEl.addEventListener('contextmenu', (e) => { if (reportingMouse(e)) e.preventDefault(); });

  let wheelAcc = 0;
  termEl.addEventListener('wheel', (e) => {
    e.preventDefault();
    if (!vt.term) return;
    wheelAcc += e.deltaMode === 1 ? e.deltaY * vt.ch : e.deltaY;
    const n = Math.trunc(wheelAcc / vt.ch);
    if (!n) return;
    wheelAcc -= n * vt.ch;
    if (reportingMouse(e)) {
      for (let i = 0; i < Math.abs(n); i++) send(encodeMouse(e, 'PRESS', n < 0 ? 'FOUR' : 'FIVE'));
    } else if (termGet('ACTIVE_SCREEN') === E('GhosttyTerminalScreen', 'ALTERNATE') && decMode(1007)) {
      // Alternate scroll mode: wheel becomes arrow keys for pagers and editors.
      const code = n < 0 ? 'ArrowUp' : 'ArrowDown';
      for (let i = 0; i < Math.abs(n); i++) send(encodeKey({ code, key: code }, 'PRESS'));
    } else {
      scroll('DELTA', n);
      schedule();
    }
  }, { passive: false });
}
