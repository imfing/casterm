import { inputEl, progressEl, statusEl, termEl, toastEl, utf8 } from './dom';
import { normalizeProgress, type ProgressState } from './fidelity';
import { focusInput, installInput } from './input';
import { attached, openShell, resize, send } from './net';
import {
  buildRows, markPwdDirty, markTitleDirty, render, schedule, setCursorStyle, setThemeFavicon,
  setUnreadBadge,
} from './render';
import { installSettings, loadSettings } from './settings';
import {
  applyTheme, cellPx, encodeColorSchemeReport, encodeMode2048Resize, initTerminal, measure,
  resetTerminal, resizeTerminal, viewportPx, vt, vtWrite,
} from './terminal';
import { fetchThemes, resolveTheme, resolveThemeSpec, type Theme, type ThemePair } from './themes';
import { loadWasm } from './wasm';

const cfg = window.__CASTERM__;
const query = new URLSearchParams(location.search);
const queryThemeName = query.get('theme');
const queryCwd = query.get('cwd');
const lightMedia = window.matchMedia?.('(prefers-color-scheme: light)');
const settings = loadSettings();
let queryTheme: ThemePair | undefined;
let activeTheme: Theme;
let lastPxw = 0;
let lastPxh = 0;
let seenBytes = 0;
let replaying = false;

const VALID_SID = /^[A-Za-z0-9_-]{1,64}$/;
function initSessionId(): string | null {
  if (!cfg?.persist) return null;
  const existing = query.get('s');
  if (existing && VALID_SID.test(existing)) return existing;
  const buf = new Uint8Array(8);
  crypto.getRandomValues(buf);
  const id = Array.from(buf, (b) => b.toString(16).padStart(2, '0')).join('');
  const url = new URL(location.href);
  url.searchParams.set('s', id);
  history.replaceState(history.state, '', url.pathname + url.search + url.hash);
  return id;
}
const sessionId = initSessionId();

const savedThemePair = (): ThemePair | undefined =>
  settings.themeColors ? { dark: settings.themeColors, light: settings.themeLightColors } : undefined;
const currentTheme = () => resolveTheme(cfg, queryTheme, savedThemePair(), !!lightMedia?.matches);
const currentFontSize = () => settings.fontSize ?? cfg?.fontSize ?? 14;

function applyPageChrome(theme: Theme, fontSize: number) {
  const root = document.documentElement.style;
  const bg = theme[0]!;
  const fg = theme[1]!;
  const red = theme[4] ?? '#e06c75';
  const yellow = theme[6] ?? '#e5c07b';
  const accent = theme[7] ?? fg;
  root.setProperty('--bg', bg);
  root.setProperty('--fg', fg);
  root.setProperty('--red', red);
  root.setProperty('--yellow', yellow);
  root.setProperty('--accent', accent);
  root.setProperty('--font-size', `${fontSize}px`);
  root.background = bg;
  setThemeFavicon(bg, fg, accent);
}

activeTheme = currentTheme();
applyPageChrome(activeTheme, currentFontSize());
setCursorStyle(settings.cursorStyle ?? 'block');

const write = (data: Uint8Array) => { vtWrite(data); schedule(); };

/** navigator.clipboard needs a secure context, which a plain-http remote endpoint isn't. */
function copyText(text: string) {
  const legacy = () => {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.style.cssText = 'position:fixed;opacity:0';
    document.body.append(ta);
    ta.select();
    document.execCommand('copy');
    ta.remove();
    inputEl.focus({ preventScroll: true });
  };
  if (navigator.clipboard && isSecureContext) navigator.clipboard.writeText(text).catch(legacy);
  else legacy();
}

let lastBell = 0;
function onBell() {
  if (document.hidden || !document.hasFocus()) {
    setUnreadBadge(true);
    return;
  }
  const now = performance.now();
  if (now - lastBell < 250) return;
  lastBell = now;
  termEl.classList.remove('bell');
  void termEl.offsetWidth;
  termEl.classList.add('bell');
}

let toastTimer: ReturnType<typeof setTimeout> | undefined;
function showToast(title: string, body: string) {
  toastEl.replaceChildren();
  if (title) {
    const h = document.createElement('strong');
    h.textContent = title;
    toastEl.append(h);
  }
  if (body) toastEl.append(document.createTextNode(body));
  toastEl.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { toastEl.hidden = true; }, 4000);
}
toastEl.addEventListener('click', () => {
  clearTimeout(toastTimer);
  toastEl.hidden = true;
  focusInput();
});

function onNotification(title: string, body: string) {
  if (!title && !body) return;
  const unfocused = document.hidden || !document.hasFocus();
  if (unfocused) setUnreadBadge(true);
  const canBrowserAlert = unfocused && settings.notifications
    && typeof Notification !== 'undefined' && Notification.permission === 'granted';
  if (canBrowserAlert) {
    const n = new Notification(title || 'casterm', body ? { body } : undefined);
    n.onclick = () => { window.focus(); n.close(); };
  } else {
    showToast(title, body);
  }
}

function onProgress(state: ProgressState, progress: number) {
  const view = normalizeProgress(state, progress);
  progressEl.hidden = !view.visible;
  if (!view.visible) {
    delete progressEl.dataset.state;
    return;
  }
  progressEl.dataset.state = view.mode;
  progressEl.style.setProperty('--pct', `${view.pct}%`);
}

window.addEventListener('focus', () => setUnreadBadge(false));
document.addEventListener('visibilitychange', () => {
  if (!document.hidden && document.hasFocus()) setUnreadBadge(false);
});

installInput({ copyText });

let statusTimer: ReturnType<typeof setTimeout> | undefined;
function setStatus(text: string, autoHide = false) {
  statusEl.textContent = text;
  clearTimeout(statusTimer);
  statusEl.classList.remove('idle');
  if (autoHide) statusTimer = setTimeout(() => statusEl.classList.add('idle'), 2000);
}

function refit(forceRender = false) {
  if (!vt.term) return;
  const [c, r] = measure();
  const [cw, ch] = cellPx();
  const pxw = Math.min(65535, c * cw);
  const pxh = Math.min(65535, r * ch);
  const gridChanged = c !== vt.cols || r !== vt.rows;
  if (gridChanged || pxw !== lastPxw || pxh !== lastPxh) {
    lastPxw = pxw;
    lastPxh = pxh;
    resizeTerminal(c, r);
    if (gridChanged) buildRows();
    resize(c, r, pxw, pxh);
    send(encodeMode2048Resize());
    if (attached()) setStatus(`${c}×${r}`, true);
    render(true);
  } else if (forceRender) {
    render(true);
  }
}

const settingsOpen = installSettings(settings, {
  defaultFontSize: cfg?.fontSize ?? 14,
  onChange() {
    activeTheme = currentTheme();
    applyPageChrome(activeTheme, currentFontSize());
    setCursorStyle(settings.cursorStyle ?? 'block');
    if (vt.term) {
      if (applyTheme(activeTheme)) send(encodeColorSchemeReport());
      refit(true);
    }
  },
  onClose: focusInput,
});

// Reloading or closing kills ephemeral shells, so ask first unless --persist is enabled.
window.addEventListener('beforeunload', (e) => {
  if (attached() && !cfg?.persist) { e.preventDefault(); e.returnValue = ''; }
});

lightMedia?.addEventListener('change', () => {
  const next = currentTheme();
  if (next === activeTheme) return;
  activeTheme = next;
  applyPageChrome(activeTheme, currentFontSize());
  if (vt.term) {
    if (applyTheme(activeTheme)) send(encodeColorSchemeReport());
    render(true);
  }
});

let resizeTimer: ReturnType<typeof setTimeout> | undefined;
window.addEventListener('resize', () => {
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(() => refit(), 100);
});

const sleepOrOnline = (ms: number) => new Promise<void>((resolve) => {
  const done = () => { clearTimeout(t); window.removeEventListener('online', done); resolve(); };
  const t = setTimeout(done, ms);
  window.addEventListener('online', done, { once: true });
});

function handleControl(msg: string) {
  if (msg.startsWith('replay ')) {
    const parts = msg.split(' ');
    replaying = true;
    seenBytes = Number(parts[1]) || 0;
    if (parts[2] === '1') {
      onProgress('remove', 0);
      resetTerminal(activeTheme);
    }
  } else if (msg === 'live') {
    replaying = false;
    render(true);
  }
}

async function connect() {
  const onData = (data: Uint8Array) => {
    seenBytes += data.byteLength;
    write(data);
  };
  let everOpened = false;
  let backoff = 500;
  for (;;) {
    replaying = false;
    [lastPxw, lastPxh] = viewportPx();
    const res = await openShell({
      cols: vt.cols,
      rows: vt.rows,
      pxw: lastPxw,
      pxh: lastPxh,
      cwd: queryCwd,
      sessionId,
      after: seenBytes,
      onOpen() {
        everOpened = true;
        backoff = 500;
        setStatus(`${vt.cols}×${vt.rows}`, true);
      },
      onData,
      onControl: handleControl,
    });
    if (!res.opened && !everOpened) throw new Error('unreachable');
    if (!sessionId || res.code === 1000) {
      onProgress('remove', 0);
      write(utf8.encode('\r\n\x1b[2m[process exited, reload for a new shell]\x1b[0m'));
      setStatus('exited');
      return;
    }
    if (res.code === 1001) {
      onProgress('remove', 0);
      write(utf8.encode('\r\n\x1b[2m[server stopped, reload once restarted]\x1b[0m'));
      setStatus('disconnected');
      return;
    }
    setStatus('reconnecting…');
    await sleepOrOnline(backoff);
    backoff = Math.min(5000, backoff * 2);
  }
}

const HINTS: Record<string, [string, string]> = {
  unauthed: ['Session not authenticated.', 'Open the /auth/... URL printed by casterm.'],
  unreachable: ['Cannot reach the server.', 'Check that casterm is still running, then reload.'],
};

/** Shown in the terminal itself; the status corner is too easy to miss. */
function fail(err: Error) {
  const [what, how] = HINTS[err.message] ?? [err.message, 'Reload to try again.'];
  if (vt.term) {
    write(utf8.encode(`\x1b[1;31m✗ casterm: ${what}\x1b[0m\r\n  \x1b[2m${how}\x1b[0m\r\n`));
    setStatus('');
  } else {
    setStatus(`${what} ${how}`);
    statusEl.style.color = '#f66';
  }
}

(async () => {
  try {
    // Cell metrics must come from the real font, not a fallback.
    const [, , themes] = await Promise.all([
      Promise.all(['400', '700'].map((w) => document.fonts.load(`${w} 1em "Ioskeley Mono"`))),
      loadWasm('ghostty-vt.wasm'),
      queryThemeName ? fetchThemes() : Promise.resolve(null),
    ]);
    if (queryThemeName && themes) {
      queryTheme = resolveThemeSpec(queryThemeName, themes);
      if (queryTheme) {
        activeTheme = currentTheme();
        applyPageChrome(activeTheme, currentFontSize());
      }
    }
    initTerminal(activeTheme, {
      writePty: (d) => { if (!replaying) send(d); },
      titleChanged: markTitleDirty,
      pwdChanged: markPwdDirty,
      bell: () => { if (!replaying) onBell(); },
      desktopNotification: (t, b) => { if (!replaying) onNotification(t, b); },
      progressReport: onProgress,
      clipboardWrite: (t) => { if (!replaying) copyText(t); },
      version: cfg?.version,
    });
    buildRows();
    render(true);
    if (!settingsOpen) focusInput();
    if (!cfg?.authed) throw new Error('unauthed');
    await connect();
  } catch (e) {
    fail(e as Error);
  }
})();
