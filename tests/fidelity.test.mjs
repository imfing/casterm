import assert from 'node:assert/strict';
import test from 'node:test';
import {
  dimHex,
  faviconHref,
  findUrlInLine,
  formatTabTitle,
  isLightColor,
  isSafeLinkUrl,
  normalizeProgress,
  parseOsc7Pwd,
  pwdTitle,
} from '../web/src/fidelity.ts';
import { resolveTheme, resolveThemeSpec } from '../web/src/themes.ts';

test('dimHex blends foreground toward background without changing opacity', () => {
  assert.equal(dimHex('#ffffff', '#000000'), '#999999');
  assert.equal(dimHex('#000000', '#ffffff'), '#666666');
  assert.equal(dimHex('#ff0080', '#ff0080'), '#ff0080');
  assert.equal(dimHex('#ffffff', '#000000', 0.5), '#808080');
});

test('isLightColor distinguishes dark and light theme backgrounds', () => {
  assert.equal(isLightColor('#282c34'), false);
  assert.equal(isLightColor('#1e1e2e'), false);
  assert.equal(isLightColor('#ffffff'), true);
  assert.equal(isLightColor('#eff1f5'), true);
  assert.equal(isLightColor('#fdf6e3'), true);
});

test('parseOsc7Pwd decodes file URIs and pwdTitle extracts a clean tab label', () => {
  assert.equal(parseOsc7Pwd('file://myhost/Users/alice/my%20project'), '/Users/alice/my project');
  assert.equal(parseOsc7Pwd('file:///tmp/caf%C3%A9/'), '/tmp/café/');
  assert.equal(parseOsc7Pwd('file://localhost/C:/Users/alice'), 'C:/Users/alice');
  assert.equal(parseOsc7Pwd('/plain/path'), '/plain/path');
  assert.equal(parseOsc7Pwd('file://host-without-slash'), '');
  assert.equal(parseOsc7Pwd(''), '');

  assert.equal(pwdTitle('/Users/alice/my project'), 'my project');
  assert.equal(pwdTitle('/Users/alice/my project/'), 'my project');
  assert.equal(pwdTitle('/'), '/');
  assert.equal(pwdTitle('C:\\Users\\alice\\work'), 'work');
  assert.equal(pwdTitle(''), '');
});

test('isSafeLinkUrl allows web/mail schemes and rejects scriptable schemes', () => {
  assert.equal(isSafeLinkUrl('https://example.com/a?b=1'), true);
  assert.equal(isSafeLinkUrl('http://127.0.0.1:8080'), true);
  assert.equal(isSafeLinkUrl('ftp://files.example.com/pub'), true);
  assert.equal(isSafeLinkUrl('mailto:hi@example.com'), true);
  assert.equal(isSafeLinkUrl('javascript:alert(1)'), false);
  assert.equal(isSafeLinkUrl('data:text/html,hi'), false);
  assert.equal(isSafeLinkUrl('not a url'), false);
});

function cellsFromLines(lines, startRow = 0) {
  const cells = [];
  for (let i = 0; i < lines.length; i++) {
    let col = 0;
    for (const ch of lines[i]) {
      const wide = ch.codePointAt(0) > 0x2e80;
      const width = wide ? 2 : 1;
      cells.push({ row: startRow + i, col, text: ch, width });
      col += width;
    }
  }
  return cells;
}

test('findUrlInLine returns spans for plain URLs, trimming punctuation and respecting wide chars', () => {
  const cells = cellsFromLines(['中 (https://en.wikipedia.org/wiki/Rust_(lang)).']);
  // '中' occupies cols 0..2, ' ' col 2, '(' col 3, 'h' col 4
  const match = findUrlInLine(cells, 0, 10);
  assert.ok(match);
  assert.equal(match.url, 'https://en.wikipedia.org/wiki/Rust_(lang)');
  assert.deepEqual([...match.spans.entries()], [[0, [4, 4 + match.url.length]]]);

  assert.equal(findUrlInLine(cells, 0, 2), null);
});

test('findUrlInLine spans soft-wrapped URLs across multiple rows', () => {
  const cells = cellsFromLines(['see https://example.', 'com/path/to/page end'], 3);
  const match = findUrlInLine(cells, 4, 2);
  assert.ok(match);
  assert.equal(match.url, 'https://example.com/path/to/page');
  assert.deepEqual(
    [...match.spans.entries()],
    [
      [3, [4, 20]],
      [4, [0, 16]],
    ],
  );
});

test('normalizeProgress clamps and maps all OSC 9;4 progress states', () => {
  assert.deepEqual(normalizeProgress('remove', 50), { visible: false, mode: 'remove', pct: 0 });
  assert.deepEqual(normalizeProgress('set', 42), { visible: true, mode: 'set', pct: 42 });
  assert.deepEqual(normalizeProgress('set', 150), { visible: true, mode: 'set', pct: 100 });
  assert.deepEqual(normalizeProgress('set', -1), { visible: true, mode: 'set', pct: 0 });
  assert.deepEqual(normalizeProgress('indeterminate', -1), { visible: true, mode: 'indeterminate', pct: 100 });
  assert.deepEqual(normalizeProgress('error', -1), { visible: true, mode: 'error', pct: 100 });
  assert.deepEqual(normalizeProgress('error', 75), { visible: true, mode: 'error', pct: 75 });
  assert.deepEqual(normalizeProgress('pause', 30), { visible: true, mode: 'pause', pct: 30 });
  assert.deepEqual(normalizeProgress('pause', -1), { visible: true, mode: 'pause', pct: 100 });
});

test('formatTabTitle and faviconHref reflect title, pwd, and unread bell/notification badge', () => {
  assert.equal(formatTabTitle('vim', '/Users/alice/app', 'casterm', false), 'vim');
  assert.equal(formatTabTitle('', '/Users/alice/app', 'casterm', false), 'app');
  assert.equal(formatTabTitle('', '', 'casterm', false), 'casterm');
  assert.equal(formatTabTitle('', '/Users/alice/app', 'casterm', true), '• app');

  const plain = decodeURIComponent(faviconHref('#282c34', '#ffffff', '#61afef', false));
  const badged = decodeURIComponent(faviconHref('#282c34', '#ffffff', '#61afef', true));
  assert.ok(plain.startsWith('data:image/svg+xml,<svg'));
  assert.ok(!plain.includes('<circle'));
  assert.ok(badged.includes('<circle') && badged.includes('#61afef'));
});

test('resolveThemeSpec and resolveTheme support adaptive system light/dark pairs', () => {
  const dark = ['#1e1e2e'];
  const light = ['#eff1f5'];
  const ghDark = ['#0d1117'];
  const ghLight = ['#ffffff'];
  const map = new Map([
    ['ghostty', ['#282c34']],
    ['ghostty-light', ['#ffffff']],
    ['catppuccin-mocha', dark],
    ['catppuccin-latte', light],
    ['github-dark', ghDark],
    ['github-light', ghLight],
  ]);

  assert.deepEqual(resolveThemeSpec('auto', map), { dark: ['#282c34'], light: ['#ffffff'] });
  const cat = resolveThemeSpec('auto:catppuccin', map);
  assert.deepEqual(cat, { dark, light });
  assert.deepEqual(resolveThemeSpec('light:github-light,dark:catppuccin-mocha', map), { dark, light: ghLight });
  assert.deepEqual(resolveThemeSpec('github-dark', map), { dark: ghDark });
  assert.equal(resolveThemeSpec('unknown', map), undefined);

  assert.equal(resolveTheme(undefined, undefined, cat, false), dark);
  assert.equal(resolveTheme(undefined, undefined, cat, true), light);
  assert.equal(resolveTheme({ theme: ghDark, themeLight: ghLight }, undefined, undefined, true), ghLight);
  assert.equal(resolveTheme({ theme: ghDark, themeLight: ghLight }, { dark }, undefined, true), dark);
});
