import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  THEME_KEY, FONT_KEY, FONT_DEFAULT, FONT_MIN, FONT_MAX, TERMINAL_FOLLOWS_THEME,
  readPrefs, writePref, nextTheme, stepFont, termThemeOf, terminalColors, focusMenuOptions, statusButtons,
} from '../../src/ui-prefs-logic.js';

const mem = (init = {}) => {
  const m = new Map(Object.entries(init));
  return { getItem: (k) => (m.has(k) ? m.get(k) : null), setItem: (k, v) => m.set(k, String(v)), m };
};
const throwing = { getItem() { throw new Error('blocked'); }, setItem() { throw new Error('blocked'); } };

test('readPrefs: defaults when empty, missing or blocked storage', () => {
  assert.deepEqual(readPrefs(mem()), { theme: 'dark', termFont: 14 });
  assert.deepEqual(readPrefs(null), { theme: 'dark', termFont: 14 });
  assert.deepEqual(readPrefs(throwing), { theme: 'dark', termFont: 14 });
});
test('readPrefs: valid values kept, junk falls back per field', () => {
  assert.deepEqual(readPrefs(mem({ [THEME_KEY]: 'light', [FONT_KEY]: '18' })), { theme: 'light', termFont: 18 });
  assert.deepEqual(readPrefs(mem({ [THEME_KEY]: 'blue', [FONT_KEY]: 'x' })), { theme: 'dark', termFont: 14 });
  assert.equal(readPrefs(mem({ [FONT_KEY]: '99' })).termFont, FONT_MAX);
  assert.equal(readPrefs(mem({ [FONT_KEY]: '3' })).termFont, FONT_MIN);
  assert.equal(readPrefs(mem({ [FONT_KEY]: '15.6' })).termFont, 16);
});
test('writePref: true on success, false when storage throws or is missing', () => {
  const s = mem();
  assert.equal(writePref(s, THEME_KEY, 'light'), true);
  assert.equal(s.m.get(THEME_KEY), 'light');
  assert.equal(writePref(throwing, THEME_KEY, 'light'), false);
  assert.equal(writePref(null, THEME_KEY, 'light'), false);
});
test('nextTheme toggles; unknown → light (from the dark default)', () => {
  assert.equal(nextTheme('dark'), 'light');
  assert.equal(nextTheme('light'), 'dark');
  assert.equal(nextTheme(undefined), 'light');
});
test('stepFont: ±1 within 8..28, reset = 14', () => {
  assert.equal(stepFont(14, 'bigger'), 15);
  assert.equal(stepFont(14, 'smaller'), 13);
  assert.equal(stepFont(28, 'bigger'), 28);
  assert.equal(stepFont(8, 'smaller'), 8);
  assert.equal(stepFont(20, 'reset'), FONT_DEFAULT);
  assert.equal(stepFont(NaN, 'bigger'), 15);
});
test('the terminal follows the theme (TERMINAL_FOLLOWS_THEME, plan §5 — decision ① changed)', () => {
  assert.equal(TERMINAL_FOLLOWS_THEME, true);
  assert.equal(termThemeOf('light'), 'light');
  assert.equal(termThemeOf('dark'), 'dark');
  assert.equal(terminalColors('dark').background, '#18191c');
  assert.equal(terminalColors('light').background, '#fbfbfa');
});
test('focusMenuOptions: three modes, the current one marked; null while unknown', () => {
  assert.equal(focusMenuOptions(null), null);
  const o = focusMenuOptions({ mode: 'focus', since: 'x' });
  assert.deepEqual(o.map((x) => x.value), ['normal', 'focus', 'hold']);
  assert.deepEqual(o.map((x) => x.label), ['일반', '집중근무', '전달 멈춤']);
  assert.equal(o[1].hint, '● 지금');
  assert.notEqual(o[0].hint, '● 지금');
});
test('statusButtons: order, symbols, on-states and key hints in titles', () => {
  const b = statusButtons({ focusMode: 'hold', theme: 'dark', termFont: 14, fullscreen: false, bindings: { 'ui.theme': 'Ctrl+Alt+t', 'ui.fontSmaller': 'Ctrl+-', 'ui.fontBigger': 'Ctrl+=', 'ui.fullscreen': 'F11', 'ui.focusMode': 'Ctrl+Alt+f' } });
  assert.deepEqual(b.map((x) => x.id), ['focus', 'theme', 'fontSmaller', 'fontBigger', 'fullscreen']);
  assert.deepEqual(b.map((x) => x.text), ['집중', '🌙', 'A−', 'A+', '⛶']);
  assert.equal(b[0].on, true);
  assert.match(b[1].title, /밝은 화면으로 \(Ctrl\+Alt\+t\)/);
  assert.match(b[2].title, /지금 14px/);
  assert.equal(b[4].on, false);
  const l = statusButtons({ focusMode: 'normal', theme: 'light', termFont: 20, fullscreen: true, bindings: {} });
  assert.equal(l[0].on, false);
  assert.equal(l[1].text, '☀');
  assert.match(l[1].title, /어두운 화면으로$/); // no key → no "( )"
  assert.equal(l[4].on, true);
});
test('theme-boot.js reads the same storage key', () => {
  const boot = readFileSync(new URL('../../src/theme-boot.js', import.meta.url), 'utf8');
  assert.ok(boot.includes(`'${THEME_KEY}'`));
});

// ---- Task 4: the buttons' place, the fullscreen permission, every ui.* key has a handler
const srcText = (p) => readFileSync(new URL(`../../${p}`, import.meta.url), 'utf8');

test('index.html: #status ends with the .status-buttons box', () => {
  const html = srcText('src/index.html');
  assert.match(html, /<div id="status">[^\n]*<span class="status-buttons"><\/span><\/div>/);
});
test('capability: the window may set fullscreen (core:default only allows reading it)', () => {
  const cap = JSON.parse(srcText('src-tauri/capabilities/default.json'));
  assert.ok(cap.permissions.includes('core:window:allow-set-fullscreen'));
});
test('app.js registers every ui.* command of the default key table', () => {
  const app = srcText('src/app.js');
  const ids = Object.keys(JSON.parse(srcText('src-tauri/defaults/keybindings.json'))).filter((id) => id.startsWith('ui.'));
  assert.equal(ids.length, 6);
  for (const id of ids) assert.ok(app.includes(`registerCommand('${id}'`), id);
});

// ---- Task 5: applyTheme + theme-boot in <head>
import { applyTheme } from '../../src/theme.js';

const fakeDoc = () => {
  const meta = { attrs: {}, setAttribute(k, v) { this.attrs[k] = v; } };
  return { documentElement: { dataset: {} }, querySelector: (s) => (s === 'meta[name="theme-color"]' ? meta : null), meta };
};

test('applyTheme: data-theme, the terminal follows (plan §5), theme-color, xterm colors with their theme', () => {
  const d = fakeDoc();
  const colors = [];
  applyTheme('light', d, (c, t) => colors.push([c, t]));
  assert.equal(d.documentElement.dataset.theme, 'light');
  assert.equal(d.documentElement.dataset.termTheme, 'light');
  assert.equal(d.meta.attrs.content, '#f3f3f1');
  assert.deepEqual([colors.at(-1)[0].background, colors.at(-1)[1]], ['#fbfbfa', 'light']);
  applyTheme('dark', d, (c, t) => colors.push([c, t]));
  assert.equal(d.documentElement.dataset.theme, 'dark');
  assert.equal(d.documentElement.dataset.termTheme, 'dark');
  assert.equal(d.meta.attrs.content, '#18191c');
  assert.deepEqual(colors.at(-1), [{ background: '#18191c' }, 'dark']);
  applyTheme('blue', d, (c) => colors.push(c)); // junk → dark
  assert.equal(d.documentElement.dataset.theme, 'dark');
  // no theme-color meta (e.g. another page): no error
  applyTheme('light', { documentElement: { dataset: {} }, querySelector: () => null }, () => {});
});

test('index.html: theme-boot.js runs before any stylesheet; app.js applies the theme through theme.js', () => {
  const html = srcText('src/index.html');
  const boot = html.indexOf('<script src="theme-boot.js"></script>');
  assert.ok(boot > 0, 'theme-boot.js script tag');
  assert.ok(boot < html.indexOf('<link rel="stylesheet"'), 'before the first stylesheet');
  assert.ok(boot < html.indexOf('href="style.css"'));
  const app = srcText('src/app.js');
  assert.match(app, /import \{ applyTheme \} from '\.\/theme\.js';/);
  assert.match(app, /applyTheme\(prefs\.theme\)/);
});
