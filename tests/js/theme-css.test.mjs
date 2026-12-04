// Theme tokens (plan/261202_상태바버튼 §1.3, Task 6): every UI color in style.css is a variable;
// :root holds the dark values (unchanged from 0c58bc8), :root[data-theme="light"] the light ones.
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

test('the dark values of the original ten tokens are unchanged (dark screen = 0c58bc8)', () => {
  const root = block(':root');
  const was = {
    '--bg': '#1e1e1e', '--chrome': '#252526', '--chrome-2': '#2d2d2d', '--line': '#3c3c3c', '--text': '#dddddd',
    '--muted': '#8a8a8a', '--accent': '#4ea1ff', '--warn': '#f5c542', '--bad': '#f06464', '--ok': '#5fcf80',
  };
  for (const [k, v] of Object.entries(was)) assert.equal(value(root, k), v, k);
});

test('the terminal area paints --term-bg: dark in :root, light only through data-term-theme', () => {
  assert.equal(value(block(':root'), '--term-bg'), '#1e1e1e');
  assert.match(block('.term-host'), /background:\s*var\(--term-bg\)/);
  const termLight = block(':root[data-term-theme="light"]');
  assert.deepEqual([...vars(termLight)].filter((v) => !TERM(v)), []);
  assert.equal(value(termLight, '--term-bg'), 'var(--bg)', 'the light terminal is the UI background (#ffffff)');
});
