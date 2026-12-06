// Light theme for the terminal too (plan 261202 상태바버튼 §5, T2 — gate test 12-04): the terminal
// follows the theme; Claude panes start with this PC's theme (term_theme_set, this PC only) and the
// board reports the theme each one started with (claudeThemes); a pane whose Claude theme no longer
// matches its terminal, and every light terminal, gets xterm's contrast boost.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  TERMINAL_FOLLOWS_THEME,
  termThemeOf,
  terminalColors,
  terminalContrast,
  CONTRAST_RAISED,
  claudeThemeNotice,
  CLAUDE_RESTART_NOTICE,
} from '../../src/ui-prefs-logic.js';

const src = (p) => readFileSync(new URL(`../../${p}`, import.meta.url), 'utf8');
const ANSI = ['black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white',
  'brightBlack', 'brightRed', 'brightGreen', 'brightYellow', 'brightBlue', 'brightMagenta', 'brightCyan', 'brightWhite'];
const hex = /^#[0-9a-f]{6}$/;
const lum = (h) => {
  const c = [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16) / 255).map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
};
const ratio = (a, b) => (Math.max(lum(a), lum(b)) + 0.05) / (Math.min(lum(a), lum(b)) + 0.05);
// a token of a style.css block (`:root`, `:root[data-theme="light"]`)
const cssVar = (sel, name) => {
  const css = src('src/style.css');
  const at = css.indexOf(`${sel} {`);
  assert.ok(at >= 0, `${sel} block`);
  const m = new RegExp(`${name}\\s*:\\s*([^;]+);`).exec(css.slice(at, css.indexOf('}', at)));
  return m && m[1].trim();
};

test('the terminal follows the theme now (decision ① changed)', () => {
  assert.equal(TERMINAL_FOLLOWS_THEME, true);
  assert.equal(termThemeOf('light'), 'light');
  assert.equal(termThemeOf('dark'), 'dark');
  assert.equal(termThemeOf('blue'), 'dark');
});

test('the dark terminal: the xterm default colors on the UI graphite (style.css :root --term-bg, plan 261206_UI시안 §5 V4)', () => {
  assert.equal(cssVar(':root', '--term-bg'), '#18191c');
  assert.deepEqual(terminalColors('dark'), { background: cssVar(':root', '--term-bg') });
  assert.deepEqual(terminalColors('anything'), { background: cssVar(':root', '--term-bg') });
});

test('the light terminal: the UI light values, 16 ANSI colors for a white background, no white text', () => {
  const c = terminalColors('light');
  const light = ':root[data-theme="light"]';
  assert.equal(c.background, cssVar(light, '--bg'), 'UI --bg (the light terminal is var(--bg))');
  assert.equal(c.foreground, cssVar(light, '--text'), 'UI --text');
  assert.equal(c.cursor, c.foreground);
  assert.equal(c.cursorAccent, c.background);
  assert.equal(c.selectionBackground, '#cce0f7', 'UI --sel');
  for (const k of ANSI) assert.match(c[k], hex, k);
  assert.ok(ratio(c.white, c.background) >= 4.5, `white is a grey that shows: ${c.white}`);
  assert.ok(ratio(c.brightWhite, c.background) >= 2, `brightWhite is a grey, not white: ${c.brightWhite}`);
  assert.ok(ratio(c.foreground, c.background) >= 15);
});

test('contrast: 4.5 on a light terminal; on a dark one only for a Claude pane started light', () => {
  assert.equal(CONTRAST_RAISED, 4.5);
  assert.equal(terminalContrast('light', undefined), 4.5, 'a light shell too');
  assert.equal(terminalContrast('light', 'light'), 4.5);
  assert.equal(terminalContrast('light', 'dark'), 4.5, 'a Claude started dark, before it is started again');
  assert.equal(terminalContrast('dark', 'light'), 4.5, 'its black and grey text on the dark background');
  assert.equal(terminalContrast('dark', 'dark'), 1, 'the dark screen does not change by a pixel');
  assert.equal(terminalContrast('dark', undefined), 1);
  assert.equal(terminalContrast('dark', null), 1);
});

test('the notice after a theme switch: only while a Claude pane runs with the other theme', () => {
  assert.equal(CLAUDE_RESTART_NOTICE, 'Claude 창은 다시 띄우면 새 색으로 맞춰집니다');
  assert.equal(claudeThemeNotice({ p1: 'dark', p2: 'light' }, 'light'), CLAUDE_RESTART_NOTICE);
  assert.equal(claudeThemeNotice({ p1: 'light' }, 'light'), null);
  assert.equal(claudeThemeNotice({}, 'dark'), null);
  assert.equal(claudeThemeNotice(undefined, 'dark'), null, 'board not read yet / an older backend');
});

test('api.js: term_theme_set (the remote table denies it)', () => {
  assert.match(src('src/api.js'), /export function termThemeSet\(theme\) \{\s*return invoke\('term_theme_set', \{ theme \}\);/);
});

test('app.js: this PC tells the app its theme at start and on every change; the notice on this PC only', () => {
  const app = src('src/app.js');
  const tell = app.slice(app.indexOf('function tellTermTheme('), app.indexOf('\n}\n', app.indexOf('function tellTermTheme(')));
  assert.match(tell, /if \(api\.isRemote\(\)\) return;/, 'a remote browser never sends it');
  assert.match(tell, /api\.termThemeSet\(termThemeOf\(t\)\)/);
  assert.match(app, /applyTheme\(prefs\.theme\);[^\n]*\ntellTermTheme\(prefs\.theme\);/, 'at start, right after the first applyTheme');
  const set = app.slice(app.indexOf('function setTheme('), app.indexOf('\n}\n', app.indexOf('function setTheme(')));
  assert.match(set, /applyTheme\(t\);\s*tellTermTheme\(t\);/);
  assert.match(set, /!api\.isRemote\(\)/);
  assert.match(set, /claudeThemeNotice\(board && board\.claudeThemes, termThemeOf\(t\)\)/);
  const refresh = app.slice(app.indexOf('function refreshBoard('), app.indexOf('function renderMarks('));
  assert.match(refresh, /setClaudeThemes\(board && board\.claudeThemes\)/, 'each pane learns its Claude theme from the board');
});

test('pane.js: every terminal gets its contrast — at creation, on a theme change, on a board change', () => {
  const pane = src('src/pane.js');
  assert.match(pane, /minimumContrastRatio: terminalContrast\(termTheme, claudeThemes\[id\]\)/);
  const colors = pane.slice(pane.indexOf('export function setTermColors('), pane.indexOf('\n}\n', pane.indexOf('export function setTermColors(')));
  assert.match(colors, /termTheme = theme/);
  assert.match(colors, /applyContrast\(/);
  const themes = pane.slice(pane.indexOf('export function setClaudeThemes('), pane.indexOf('\n}\n', pane.indexOf('export function setClaudeThemes(')));
  assert.match(themes, /applyContrast\(/);
});

test('theme.js: the terminal colors and the terminal theme go to the panes together', () => {
  const t = src('src/theme.js');
  assert.match(t, /setColors\(terminalColors\(term\), term\)/);
  assert.doesNotMatch(t, /decision ①: UI only/);
});
