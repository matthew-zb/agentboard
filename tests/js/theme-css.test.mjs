// Theme tokens (plan/261202_상태바버튼 §1.3, Task 6): every UI color in style.css is a variable;
// :root holds the dark values (B graphite, plan 261206_UI시안 §5), :root[data-theme="light"] the light ones.
// Terminal tokens (--term-*) follow data-term-theme, not data-theme: :root has the dark terminal,
// :root[data-term-theme="light"] the light one (plan §5 — the terminal follows the theme now).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const css = readFileSync(new URL('../../src/style.css', import.meta.url), 'utf8');
const block = (sel) => {
  const i = css.indexOf(`${sel} {`);
  assert.ok(i >= 0, `${sel} block`);
  return css.slice(i, css.indexOf('}', i));
};
const vars = (b) => new Set([...b.matchAll(/(--[\w-]+)\s*:/g)].map((m) => m[1]));
const value = (b, name) => {
  const m = new RegExp(`${name}\\s*:\\s*([^;]+);`).exec(b);
  return m && m[1].trim();
};
const TERM = (v) => v.startsWith('--term-');

test('every UI color token has a light value; terminal tokens are not in the UI light block', () => {
  const dark = vars(block(':root'));
  const light = vars(block(':root[data-theme="light"]'));
  const ui = [...dark].filter((v) => !TERM(v));
  assert.ok(ui.length >= 30, `tokens: ${ui.length}`);
  assert.deepEqual(ui.filter((v) => !light.has(v)), []);
  assert.deepEqual([...light].filter(TERM), []);
  assert.deepEqual([...light].filter((v) => !dark.has(v)), []);
});

test('no literal colors outside the token blocks', () => {
  const rest = css.replace(block(':root'), '').replace(block(':root[data-theme="light"]'), '');
  const hits = rest.split('\n').filter((l) => /#[0-9a-fA-F]{3,8}\b|rgba?\(/.test(l));
  assert.deepEqual(hits, []);
});

test('the dark values of the ten base tokens are the B graphite (plan 261206_UI시안 §5 — the look the user chose)', () => {
  const root = block(':root');
  const was = {
    '--bg': '#18191c', '--chrome': '#1e1f23', '--chrome-2': '#26282d', '--line': '#2c2e34', '--text': '#d6d8dd',
    '--muted': '#868b95', '--accent': '#78a0f0', '--warn': '#e3b25a', '--bad': '#e07070', '--ok': '#73c391',
  };
  for (const [k, v] of Object.entries(was)) assert.equal(value(root, k), v, k);
});

// plan 261207_포커스표시_마젠타 (M1 a · M2 a): the "where you are" cues — the focused group's active tab
// underline (F1), the focused pane's header underline (F2), the sidebar's current tab (F3) — use their
// own magenta token; --accent (buttons, links, badges, rows picked inside an applet) stays blue.
test('the focus cues are magenta (--focus), the accent stays blue', () => {
  const want = {
    ':root': { '--focus': '#e070e0', '--focus-soft': 'rgba(224, 112, 224, 0.14)' },
    ':root[data-theme="light"]': { '--focus': '#b02a9e', '--focus-soft': 'rgba(176, 42, 158, 0.1)' },
  };
  for (const [sel, toks] of Object.entries(want)) {
    const b = block(sel);
    for (const [k, v] of Object.entries(toks)) assert.equal(value(b, k), v, `${sel} ${k}`);
    assert.notEqual(value(b, '--focus'), value(b, '--accent'), `${sel} --focus is not --accent`);
  }
  assert.match(block('.tabbar.focused .tab.active'), /box-shadow:\s*inset 0 -2px 0 var\(--focus\)/, 'F1');
  assert.match(block('.pane.focused .pane-header'), /box-shadow:\s*inset 0 -2px 0 var\(--focus\)/, 'F2');
  assert.match(block('.tree-tab.mark'), /background:\s*var\(--focus-soft\)/, 'F3');
  // not focus cues: they keep the accent
  assert.match(block('.dash-row.sel'), /var\(--accent\)/);
  assert.match(block('.inbox-detail.active'), /var\(--accent\)/);
  assert.match(block('.todo-side.focus'), /var\(--accent\)/);
  assert.match(block('.ov-item.sel'), /var\(--accent-soft\)/);
  assert.match(block('.tab-icon'), /var\(--accent\)/);
  // a group without focus keeps the grey underline
  assert.match(css, /^\.tab\.active \{[^}]*inset 0 -2px 0 var\(--line-strong\)/m);
});

test('the terminal area paints --term-bg: dark in :root, light only through data-term-theme', () => {
  assert.equal(value(block(':root'), '--term-bg'), value(block(':root'), '--bg'), 'the dark terminal is the UI graphite (no band under the header)');
  assert.match(block('.term-host'), /background:\s*var\(--term-bg\)/);
  const termLight = block(':root[data-term-theme="light"]');
  assert.deepEqual([...vars(termLight)].filter((v) => !TERM(v)), []);
  assert.equal(value(termLight, '--term-bg'), 'var(--bg)', 'the light terminal is the UI background');
});

// plan 261206_다크스크롤바: without color-scheme WebView2 paints the light default scrollbars (white
// track, grey thumb) in the dark theme too. The page scheme follows data-theme; the scrollbar colours
// are tokens, set once on html (scrollbar-color is inherited); highlighted code stays dark in both.
test('the colour scheme and the scrollbars follow the theme', () => {
  const page = block('html');
  assert.match(page, /color-scheme:\s*dark/);
  assert.match(page, /scrollbar-color:\s*var\(--scroll-thumb\)\s+var\(--scroll-track\)/);
  assert.match(block('html[data-theme="light"]'), /color-scheme:\s*light/);
  for (const sel of [':root', ':root[data-theme="light"]']) {
    for (const t of ['--scroll-thumb', '--scroll-track', '--scroll-thumb-dark']) assert.ok(value(block(sel), t), `${sel} ${t}`);
  }
  assert.notEqual(value(block(':root'), '--scroll-thumb'), value(block(':root[data-theme="light"]'), '--scroll-thumb'), 'a light thumb in the light theme');
  assert.equal(value(block(':root'), '--scroll-thumb-dark'), value(block(':root[data-theme="light"]'), '--scroll-thumb-dark'), 'the dark-box thumb is the same in both');
  const code = block('.markdown-body pre:has(> code.hljs)');
  assert.match(code, /color-scheme:\s*dark/);
  assert.match(code, /scrollbar-color:\s*var\(--scroll-thumb-dark\)/);
});
