import { inputEl, statusEl, utf8 } from './dom';
import { focusInput, installInput } from './input';
import { attached, openShell, resize, send } from './net';
import { buildRows, markPwdDirty, markTitleDirty, render, schedule, setCursorStyle } from './render';
import { installSettings, loadSettings } from './settings';
import {
  applyTheme, cellPx, encodeColorSchemeReport, encodeMode2048Resize, initTerminal, measure,
  resizeTerminal, viewportPx, vt, vtWrite,
} from './terminal';
import { fetchThemes, resolveTheme, type Theme } from './themes';
import { loadWasm } from './wasm';

const cfg = window.__CASTERM__;
const query = new URLSearchParams(location.search);
const queryThemeName = query.get('theme');
const queryCwd = query.get('cwd');
const lightMedia = window.matchMedia?.('(prefers-color-scheme: light)');
const settings = loadSettings();
let queryTheme: Theme | undefined;
let lastPxw = 0;
let lastPxh = 0;

const currentTheme = () => resolveTheme(cfg, queryTheme, settings.themeColors, !!lightMedia?.matches);
const currentFontSize = () => settings.fontSize ?? cfg?.fontSize ?? 14;

function applyPageChrome(theme: Theme, fontSize: number) {
  const root = document.documentElement.style;
  root.setProperty('--bg', theme[0]!);
  root.setProperty('--fg', theme[1]!);
  root.setProperty('--font-size', `${fontSize}px`);
  root.background = theme[0]!;
}

const initialTheme = currentTheme();
applyPageChrome(initialTheme, currentFontSize());
setCursorStyle(settings.cursorStyle ?? 'block');

const write = (data: Uint8Array) => { vtWrite(data); schedule(); };

installInput();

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
    if (attached()) statusEl.textContent = `${c}×${r}`;
    render(true);
  } else if (forceRender) {
    render(true);
  }
}

const settingsOpen = installSettings(settings, {
  defaultFontSize: cfg?.fontSize ?? 14,
  onChange() {
    const theme = currentTheme();
    applyPageChrome(theme, currentFontSize());
    setCursorStyle(settings.cursorStyle ?? 'block');
    if (vt.term) {
      if (applyTheme(theme)) send(encodeColorSchemeReport());
      refit(true);
    }
  },
  onClose: focusInput,
});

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

// Reloading or closing kills the shell, so ask first while one is attached.
window.addEventListener('beforeunload', (e) => {
  if (attached()) { e.preventDefault(); e.returnValue = ''; }
});

lightMedia?.addEventListener('change', () => {
  if (!vt.term || queryTheme || settings.themeColors || !cfg?.themeLight) return;
  const theme = currentTheme();
  applyPageChrome(theme, currentFontSize());
  if (applyTheme(theme)) send(encodeColorSchemeReport());
  render(true);
});

let resizeTimer: ReturnType<typeof setTimeout> | undefined;
window.addEventListener('resize', () => {
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(() => refit(), 100);
});

async function connect() {
  statusEl.textContent = `${vt.cols}×${vt.rows}`;
  [lastPxw, lastPxh] = viewportPx();
  await openShell(vt.cols, vt.rows, lastPxw, lastPxh, queryCwd, write);
  write(utf8.encode('\r\n\x1b[2m[process exited, reload for a new shell]\x1b[0m'));
  statusEl.textContent = 'exited';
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
    statusEl.textContent = '';
  } else {
    statusEl.textContent = `${what} ${how}`;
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
      queryTheme = themes.get(queryThemeName.trim().toLowerCase().replace(/[ _]/g, '-'));
      if (queryTheme) applyPageChrome(queryTheme, currentFontSize());
    }
    initTerminal(currentTheme(), {
      writePty: send,
      titleChanged: markTitleDirty,
      pwdChanged: markPwdDirty,
      clipboardWrite: copyText,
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
