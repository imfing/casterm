import { settingsEl, statusEl } from './dom';
import type { CursorStyle } from './render';
import { ADAPTIVE_PAIRS, fetchThemes, resolveThemeSpec, type Theme } from './themes';

const SETTINGS_KEY = 'casterm.settings';
const CURSOR_STYLES: readonly CursorStyle[] = ['block', 'bar', 'underline', 'auto'];

export interface SavedSettings {
  theme?: string;
  themeColors?: Theme;
  themeLightColors?: Theme;
  fontSize?: number;
  cursorStyle?: CursorStyle;
  notifications?: boolean;
}

export interface SettingsHooks {
  defaultFontSize: number;
  onChange(settings: SavedSettings): void;
  onClose(): void;
}

const isThemeArray = (v: unknown): v is Theme =>
  Array.isArray(v) && v.length === 19 && v.every((c) => typeof c === 'string');

export function loadSettings(): SavedSettings {
  try {
    const raw = JSON.parse(localStorage.getItem(SETTINGS_KEY) ?? 'null') as Record<string, unknown> | null;
    if (!raw || typeof raw !== 'object') return {};
    const out: SavedSettings = {};
    if (typeof raw.theme === 'string' && raw.theme) out.theme = raw.theme;
    if (isThemeArray(raw.themeColors)) out.themeColors = raw.themeColors;
    if (isThemeArray(raw.themeLightColors)) out.themeLightColors = raw.themeLightColors;
    if (typeof raw.fontSize === 'number' && Number.isInteger(raw.fontSize) && raw.fontSize >= 6 && raw.fontSize <= 72) {
      out.fontSize = raw.fontSize;
    }
    if (typeof raw.cursorStyle === 'string' && CURSOR_STYLES.includes(raw.cursorStyle as CursorStyle)) {
      out.cursorStyle = raw.cursorStyle as CursorStyle;
    }
    if (raw.notifications === true) out.notifications = true;
    return out;
  } catch {
    return {};
  }
}

function saveSettings(s: SavedSettings) {
  try {
    if (s.theme || s.fontSize !== undefined || s.cursorStyle || s.notifications) localStorage.setItem(SETTINGS_KEY, JSON.stringify(s));
    else localStorage.removeItem(SETTINGS_KEY);
  } catch {
    // storage disabled
  }
}

/** Wires the simplified settings panel (?settings or clicking the status corner). Returns true if initially open. */
export function installSettings(settings: SavedSettings, hooks: SettingsHooks) {
  const themeSelect = settingsEl.elements.namedItem('theme') as HTMLSelectElement;
  const fontInput = settingsEl.elements.namedItem('fontSize') as HTMLInputElement;
  const cursorSelect = settingsEl.elements.namedItem('cursorStyle') as HTMLSelectElement;
  const notifSelect = settingsEl.elements.namedItem('notifications') as HTMLSelectElement;
  const resetBtn = settingsEl.querySelector<HTMLButtonElement>('[data-action="reset"]')!;
  const closeBtn = settingsEl.querySelector<HTMLButtonElement>('[data-action="close"]')!;
  fontInput.placeholder = String(hooks.defaultFontSize);

  let populated = false;
  let applying = Promise.resolve();

  const sync = () => {
    themeSelect.value = settings.theme ?? '';
    fontInput.value = settings.fontSize !== undefined ? String(settings.fontSize) : '';
    cursorSelect.value = settings.cursorStyle && settings.cursorStyle !== 'block' ? settings.cursorStyle : '';
    notifSelect.value = settings.notifications ? 'on' : '';
    if (typeof Notification === 'undefined') notifSelect.disabled = true;
  };

  const populate = async () => {
    if (populated) return;
    populated = true;
    const map = await fetchThemes();
    const autoGroup = document.createElement('optgroup');
    autoGroup.label = 'auto (system)';
    for (const pair of ADAPTIVE_PAIRS) {
      if (!map.has(pair.dark) || !map.has(pair.light)) continue;
      const opt = document.createElement('option');
      opt.value = pair.id;
      opt.textContent = `${pair.label} (auto)`;
      autoGroup.append(opt);
    }
    if (autoGroup.childElementCount) themeSelect.append(autoGroup);

    const fixedGroup = document.createElement('optgroup');
    fixedGroup.label = 'fixed';
    for (const name of map.keys()) {
      const opt = document.createElement('option');
      opt.value = name;
      opt.textContent = name;
      fixedGroup.append(opt);
    }
    if (fixedGroup.childElementCount) themeSelect.append(fixedGroup);
    sync();
  };

  const open = () => {
    settingsEl.hidden = false;
    statusEl.classList.add('open');
    sync();
    void populate();
    themeSelect.focus();
  };

  const close = () => {
    settingsEl.hidden = true;
    statusEl.classList.remove('open');
    const url = new URL(location.href);
    if (url.searchParams.has('settings')) {
      url.searchParams.delete('settings');
      history.replaceState(history.state, '', url.pathname + url.search + url.hash);
    }
    hooks.onClose();
  };

  const read = () => {
    const themeName = themeSelect.value || undefined;
    const size = Number(fontInput.value);
    const validSize = fontInput.value !== '' && fontInput.checkValidity() && Number.isInteger(size);
    const cursorVal = cursorSelect.value as CursorStyle | '';
    const wantNotif = notifSelect.value === 'on';
    settings.fontSize = validSize ? size : undefined;
    settings.cursorStyle = cursorVal || undefined;
    settings.theme = themeName;
    if (wantNotif && !settings.notifications && typeof Notification !== 'undefined') {
      if (Notification.permission === 'granted') {
        settings.notifications = true;
      } else if (Notification.permission === 'denied') {
        notifSelect.value = '';
        delete settings.notifications;
      } else {
        void Notification.requestPermission().then((perm) => {
          if (perm === 'granted') settings.notifications = true;
          else delete settings.notifications;
          saveSettings(settings);
          sync();
        });
      }
    } else if (!wantNotif) {
      delete settings.notifications;
    }
    if (!themeName) {
      delete settings.themeColors;
      delete settings.themeLightColors;
      saveSettings(settings);
      hooks.onChange(settings);
      return;
    }
    applying = applying.then(async () => {
      const map = await fetchThemes();
      const pair = resolveThemeSpec(themeName, map);
      settings.themeColors = pair?.dark;
      if (pair?.light) settings.themeLightColors = pair.light;
      else delete settings.themeLightColors;
      saveSettings(settings);
      hooks.onChange(settings);
    });
  };

  settingsEl.addEventListener('submit', (e) => e.preventDefault());
  settingsEl.addEventListener('change', read);
  fontInput.addEventListener('input', () => {
    if (fontInput.value === '' || fontInput.checkValidity()) read();
  });
  settingsEl.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      close();
    }
  });
  resetBtn.addEventListener('click', () => {
    delete settings.theme;
    delete settings.themeColors;
    delete settings.themeLightColors;
    delete settings.fontSize;
    delete settings.cursorStyle;
    delete settings.notifications;
    saveSettings(settings);
    sync();
    hooks.onChange(settings);
  });
  closeBtn.addEventListener('click', close);
  statusEl.addEventListener('click', () => {
    if (settingsEl.hidden) open();
    else close();
  });

  if (new URLSearchParams(location.search).has('settings')) {
    open();
    return true;
  }
  return false;
}
