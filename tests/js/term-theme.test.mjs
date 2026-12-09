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
  mismatchedClaude,
  claudeThemeMark,
  claudeThemeFlag,
  claudeRestartFlow,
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
  // plan 261209 ②: the cursor in the focus magenta, the character under it in the background
  const dark = { background: cssVar(':root', '--term-bg'), cursor: cssVar(':root', '--focus'), cursorAccent: cssVar(':root', '--term-bg') };
  assert.deepEqual(terminalColors('dark'), dark);
  assert.deepEqual(terminalColors('anything'), dark);
  assert.ok(ratio(dark.cursor, dark.background) >= 4.5, 'the magenta cursor shows on the graphite');
});

test('the light terminal: the UI light values, 16 ANSI colors for a white background, no white text', () => {
  const c = terminalColors('light');
  const light = ':root[data-theme="light"]';
  assert.equal(c.background, cssVar(light, '--bg'), 'UI --bg (the light terminal is var(--bg))');
  assert.equal(c.foreground, cssVar(light, '--text'), 'UI --text');
  assert.equal(c.cursor, cssVar(light, '--focus'), 'plan 261209 ②: the focus magenta');
  assert.equal(c.cursorAccent, c.background);
  assert.ok(ratio(c.cursor, c.background) >= 4.5, 'the magenta cursor shows on white');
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

// Theme-mismatched Claude panes (plan 261207 밝은테마_diff배경 A — G0 failed: a running Claude
// never re-reads its --settings theme, gate-settings-reload.md): marked in the pane header, counted
// in a status bar flag that stays, and restarted on request (idle panes only, after a confirm).
const NOW = Date.parse('2026-12-07T15:00:00+09:00');
const run = { state: 'running' };
const claudePane = (id, extra = {}) => ({ id, name: `s-${id}`, role: 'member', kind: { type: 'terminal' }, status: run, attention: false, ...extra });
const idleEntry = { idle: true, lastPrompt: null, lastReply: null, updatedAt: NOW - 60000 };
const busyEntry = { idle: false, lastPrompt: '빌드', lastReply: null, updatedAt: NOW - 60000 };

test('mismatchedClaude: the workspace panes whose Claude theme is not the terminal theme, in pane order', () => {
  const panes = { a: claudePane('a'), b: claudePane('b'), c: claudePane('c'), sh: claudePane('sh', { role: null }) };
  assert.deepEqual(mismatchedClaude({ c: 'dark', a: 'dark', b: 'light' }, 'light', panes), ['a', 'c'], 'started dark on a light terminal');
  assert.deepEqual(mismatchedClaude({ c: 'dark', a: 'dark', b: 'light' }, 'dark', panes), ['b'], 'back to dark: the panes started light (plan §5)');
  assert.deepEqual(mismatchedClaude({ a: 'light', b: 'light' }, 'light', panes), [], 'all match');
  assert.deepEqual(mismatchedClaude({ gone: 'dark' }, 'light', panes), [], 'a pane no longer in the workspace');
  assert.deepEqual(mismatchedClaude({ a: 'auto', b: null, c: 7 }, 'light', panes), [], 'not a theme the app gave');
  assert.deepEqual(mismatchedClaude(undefined, 'light', panes), [], 'board not read yet / an older backend');
  assert.deepEqual(mismatchedClaude({ a: 'dark' }, 'light', null), []);
});

test('claudeThemeMark: the header mark of a pane started with the other theme', () => {
  const dark = claudeThemeMark('dark', 'light');
  assert.equal(dark.text, '◐ 어두운 Claude');
  assert.match(dark.title, /어두운 테마로 떴습니다/);
  assert.match(dark.title, /⟳ 다시 띄우면 지금 테마로/);
  assert.match(dark.title, /새 대화/, 'restarting does not resume the conversation');
  assert.equal(claudeThemeMark('light', 'dark').text, '◐ 밝은 Claude');
  assert.equal(claudeThemeMark('dark', 'dark'), null);
  assert.equal(claudeThemeMark('light', 'light'), null);
  assert.equal(claudeThemeMark(undefined, 'light'), null, 'a shell, or a pane the app gave no theme');
  assert.equal(claudeThemeMark('auto', 'light'), null);
});

test('claudeThemeFlag: the status bar count that stays while a mismatched pane remains', () => {
  assert.equal(claudeThemeFlag(0), null);
  const f = claudeThemeFlag(3);
  assert.equal(f.text, 'Claude 창 3개가 이전 테마 · 다시 띄우기');
  assert.match(f.title, /쉬고 있는/);
  assert.match(f.title, /건너뜁니다/);
  assert.match(f.title, /새 대화/);
});

const flowDeps = (over = {}) => {
  const calls = { confirm: [], restart: [], toast: [] };
  const deps = {
    ids: ['a', 'b', 'c', 'd'],
    panes: {
      a: claudePane('a'),
      b: claudePane('b'),
      c: claudePane('c', { attention: true, attentionKind: 'permission', attentionReason: '권한 승인 대기' }),
      d: claudePane('d'),
    },
    board: { panes: { a: idleEntry, b: busyEntry, c: idleEntry, d: idleEntry } },
    termTheme: 'light',
    nowMs: NOW,
    confirm: async (msg, opts) => (calls.confirm.push({ msg, opts }), true),
    restart: async (ids) => void calls.restart.push(ids),
    toast: (msg) => void calls.toast.push(msg),
    ...over,
  };
  return { deps, calls };
};

test('claudeRestartFlow: idle panes only, after a confirm that names them; the skipped count is shown (D2 a)', async () => {
  const { deps, calls } = flowDeps();
  assert.equal(await claudeRestartFlow(deps), 2);
  assert.equal(calls.confirm.length, 1);
  const { msg, opts } = calls.confirm[0];
  assert.match(msg, /^Claude 창 2개를 지금 테마\(밝은\)로 다시 띄울까요\?/);
  assert.match(msg, /s-a, s-d/);
  assert.match(msg, /새 대화로 시작합니다/);
  assert.match(msg, /쉬고 있지 않은 창 2개는 건너뜁니다/, 'b works (●), c waits for a permission (⚠)');
  assert.deepEqual(opts, { enterYes: false }, 'a held Enter must not restart conversations');
  assert.deepEqual(calls.restart, [['a', 'd']]);
  assert.deepEqual(calls.toast, ['Claude 창 2개를 다시 띄웠습니다 · 2개 건너뜀']);
});

test('claudeRestartFlow: no → nothing restarts; no idle pane → no question, the skipped count', async () => {
  const no = flowDeps({ confirm: async () => false });
  assert.equal(await claudeRestartFlow(no.deps), 0);
  assert.deepEqual(no.calls.restart, []);
  assert.deepEqual(no.calls.toast, []);

  const allBusy = flowDeps({ board: { panes: { a: busyEntry, b: busyEntry, c: busyEntry, d: busyEntry } } });
  assert.equal(await claudeRestartFlow(allBusy.deps), 0);
  assert.deepEqual(allBusy.calls.confirm, []);
  assert.deepEqual(allBusy.calls.restart, []);
  assert.deepEqual(allBusy.calls.toast, ['다시 띄울 쉬는 Claude 창이 없습니다 — 쉬고 있지 않은 창 4개는 끝난 뒤 다시 누르세요']);

  const none = flowDeps({ ids: [] });
  assert.equal(await claudeRestartFlow(none.deps), 0);
  assert.deepEqual([none.calls.confirm, none.calls.restart, none.calls.toast], [[], [], []], 'nothing to do, nothing said');
});

test('claudeRestartFlow: all idle → no skipped part; many panes → the first five names and the rest counted; dark wording', async () => {
  const ids = ['a', 'b', 'c', 'd', 'e', 'f', 'g'];
  const panes = Object.fromEntries(ids.map((id) => [id, claudePane(id)]));
  const board = { panes: Object.fromEntries(ids.map((id) => [id, idleEntry])) };
  const { deps, calls } = flowDeps({ ids, panes, board, termTheme: 'dark' });
  assert.equal(await claudeRestartFlow(deps), 7);
  const { msg } = calls.confirm[0];
  assert.match(msg, /^Claude 창 7개를 지금 테마\(어두운\)로 다시 띄울까요\?/);
  assert.match(msg, /s-a, s-b, s-c, s-d, s-e 외 2개/);
  assert.doesNotMatch(msg, /건너뜁니다/);
  assert.deepEqual(calls.restart, [ids]);
  assert.deepEqual(calls.toast, ['Claude 창 7개를 다시 띄웠습니다']);
});

test('api.js: term_theme_set (the remote table denies it)', () => {
  assert.match(src('src/api.js'), /export function termThemeSet\(theme\) \{\s*return invoke\('term_theme_set', \{ theme \}\);/);
});

test('app.js: this PC tells the app its theme at start and on every change; no toast — the flag stays', () => {
  const app = src('src/app.js');
  const fn = (name) => app.slice(app.indexOf(`function ${name}(`), app.indexOf('\n}\n', app.indexOf(`function ${name}(`)));
  const tell = fn('tellTermTheme');
  assert.match(tell, /if \(api\.isRemote\(\)\) return;/, 'a remote browser never sends it');
  assert.match(tell, /api\.termThemeSet\(termThemeOf\(t\)\)/);
  assert.match(app, /applyTheme\(prefs\.theme\);[^\n]*\ntellTermTheme\(prefs\.theme\);/, 'at start, right after the first applyTheme');
  const set = fn('setTheme');
  assert.match(set, /applyTheme\(t\);\s*tellTermTheme\(t\);/);
  assert.doesNotMatch(set, /toast\(/, 'the one-off toast became the status bar flag');
  assert.match(set, /renderMarks\(\)/, 'the header marks follow the new terminal theme');
  assert.match(set, /renderStatus\(current\)/, 'and the status bar flag');
  const refresh = app.slice(app.indexOf('function refreshBoard('), app.indexOf('function renderMarks('));
  assert.match(refresh, /setClaudeThemes\(board && board\.claudeThemes\)/, 'each pane learns its Claude theme from the board');
  assert.match(refresh, /claudeMismatchKey\(\) !== mismatchShown/, 'a restarted pane drops out of the flag (board change)');
  assert.match(refresh, /renderStatus\(current\)/);
});

test('app.js: the status bar flag on this PC only; a click runs the restart flow (idle panes, confirm)', () => {
  const app = src('src/app.js');
  const fn = (name) => app.slice(app.indexOf(`function ${name}(`), app.indexOf('\n}\n', app.indexOf(`function ${name}(`)));
  assert.match(fn('mismatchedIds'), /if \(api\.isRemote\(\) \|\| !current\) return \[\];/, 'a remote browser: its theme is its own (plan §5, §6)');
  assert.match(fn('mismatchedIds'), /mismatchedClaude\(board && board\.claudeThemes, termThemeOf\(prefs\.theme\), current\.workspace\.panes\)/);
  const status = fn('renderStatus');
  assert.match(status, /claudeThemeFlag\(mismatched\.length\)/);
  assert.match(status, /flag\(ct\.text, 'claude-theme', ct\.title\)/);
  assert.match(status, /if \(!overlayOpen\(\)\) restartMismatched\(\);/);
  const flow = fn('restartMismatched');
  assert.match(flow, /claudeRestartFlow\(\{/);
  assert.match(flow, /ids: mismatchedIds\(\)/);
  assert.match(flow, /restart: \(ids\) => execute\(ids\.map\(\(pane\) => \(\{ type: 'restartPane', pane \}\)\)\)/, 'the same RestartPane as ⟳');
  assert.match(flow, /confirm,/);
  assert.match(src('src/style.css'), /\.flag\.claude-theme \{[^}]*cursor: pointer;/);
});

test('pane.js: the header mark from the pane\'s Claude theme and this PC\'s terminal theme, next to ⟳', () => {
  const pane = src('src/pane.js');
  const head = pane.slice(pane.indexOf('export function paneHeader('), pane.indexOf('\n}\n', pane.indexOf('export function paneHeader(')));
  assert.match(head, /claudeThemeMark\(api\.isRemote\(\) \? null : claudeThemes\[pane\.id\], termTheme\)/, 'not on a remote browser');
  assert.ok(head.indexOf('pane-theme-mark') > head.indexOf("h.appendChild(spacer)"), 'after the spacer');
  assert.ok(head.indexOf('pane-theme-mark') < head.indexOf("button('restart'"), 'before ⟳');
  assert.match(src('src/style.css'), /\.pane-theme-mark \{/);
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
