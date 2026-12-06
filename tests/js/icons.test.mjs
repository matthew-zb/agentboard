// Line icons for the symbol characters (plan 261206_UI시안 §5 V2, V9): every mark the app draws has
// an icon; an unknown character stays text; a document without SVG (this fake DOM) draws the
// character as before; with SVG the character stays as hidden text, the aria-label and data-symbol.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { ICONS, GLYPHS, TONES, iconOf, splitGlyph, setIcon } from '../../src/icons.js';
import { statusSymbol } from '../../src/pane.js';
import { statusButtons } from '../../src/ui-prefs-logic.js';
import { issueMark } from '../../src/issues-logic.js';

const src = (p) => readFileSync(new URL(`../../${p}`, import.meta.url), 'utf8');

// a node: textContent = own text + the children's, like the DOM
const node = (tag, ns = null) => ({
  tag, ns, attrs: {}, dataset: {}, children: [], _text: '', className: '',
  setAttribute(k, v) { this.attrs[k] = String(v); },
  appendChild(c) { this.children.push(c); return c; },
  append(...cs) { for (const c of cs) this.children.push(c); },
  get textContent() { return this._text + this.children.map((c) => (typeof c === 'string' ? c : c.textContent)).join(''); },
  set textContent(v) { this._text = String(v); this.children = []; },
});
const textDoc = { createElement: (t) => node(t) }; // the Node tests' fake DOM: no SVG
const svgDoc = { createElement: (t) => node(t), createElementNS: (ns, t) => node(t, ns) };

test('every status character the app draws has an icon', () => {
  const marks = new Set();
  // status-logic's activity characters (⚠ ? ✕ ◌ ● ○)
  for (const m of src('src/status-logic.js').matchAll(/sym:\s*'([^']+)'/g)) marks.add(m[1]);
  assert.ok(marks.size >= 6, `status-logic sym: ${[...marks]}`);
  // the process states of a pane (✕ ◌ ?)
  for (const state of ['exited', 'starting', 'failed', 'unknown']) {
    const s = statusSymbol({ status: { state, code: 1 } });
    if (s.symbol) marks.add(s.symbol);
  }
  // the dispatcher tab ◆, the ✓N badge, the sidebar ⏳N
  for (const c of ['◆', '✓']) marks.add(c);
  marks.add(splitGlyph(issueMark({ open: 3 }))[0]);
  // the status bar buttons, both themes (집중 is a word, not a mark)
  for (const theme of ['dark', 'light']) {
    for (const b of statusButtons({ focusMode: 'normal', theme, termFont: 14, fullscreen: false, bindings: {} })) {
      if (b.id !== 'focus') marks.add(b.text);
    }
  }
  for (const c of marks) {
    const name = iconOf(c);
    assert.ok(name, `no icon for ${c}`);
    assert.ok(Array.isArray(ICONS[name]) && ICONS[name].length > 0, `no shapes for ${name}`);
  }
  // and nothing in the table points at a missing icon
  for (const [c, name] of Object.entries(GLYPHS)) assert.ok(ICONS[name], `${c} → ${name}`);
  for (const c of Object.keys(TONES)) assert.ok(iconOf(c), `tone without icon: ${c}`);
});

test('iconOf / splitGlyph: unknown text has no icon; the longest character first', () => {
  assert.equal(iconOf('결정 3'), null);
  assert.equal(iconOf('x'), null);
  assert.equal(iconOf(undefined), null);
  assert.equal(iconOf('toString'), null, 'own keys only');
  assert.deepEqual(splitGlyph('⏳12'), ['⏳', '12']);
  assert.deepEqual(splitGlyph('A+'), ['A+', '']);
  assert.equal(splitGlyph('결정 3'), null);
  assert.equal(splitGlyph(null), null);
});

test('setIcon: an unknown character stays text, no data-symbol', () => {
  const el = node('span');
  setIcon(el, '결정', ' 3', {}, svgDoc);
  assert.equal(el.textContent, '결정 3');
  assert.equal(el.children.length, 0);
  assert.equal(el.dataset.symbol, undefined);
});

test('setIcon: a document without SVG draws the character as before (and still marks data-symbol)', () => {
  const el = node('span');
  setIcon(el, '✓', '2', {}, textDoc);
  assert.equal(el.textContent, '✓2');
  assert.equal(el.children.length, 0);
  assert.equal(el.dataset.symbol, '✓');
});

test('setIcon with SVG: [svg, hidden character, rest]; same textContent; aria-label and data-symbol', () => {
  const el = node('span');
  el.textContent = 'old';
  setIcon(el, '⏳', '4', {}, svgDoc);
  const [svg, alt, rest] = el.children;
  assert.equal(svg.tag, 'svg');
  assert.equal(svg.ns, 'http://www.w3.org/2000/svg');
  assert.equal(svg.attrs.class, 'ico ico-issues');
  assert.equal(svg.attrs.viewBox, '0 0 24 24');
  assert.equal(svg.attrs.role, 'img');
  assert.equal(svg.attrs['aria-label'], '⏳');
  assert.equal(svg.children.length, ICONS.issues.length);
  assert.equal(alt.className, 'ico-alt');
  assert.equal(alt.attrs['aria-hidden'], 'true');
  assert.equal(rest, '4');
  assert.equal(el.textContent, '⏳4', 'copy and the tests read the character');
  assert.equal(el.dataset.symbol, '⏳');
});

test('setIcon options: tone colours a sidebar mark; name draws another icon (the close x)', () => {
  const busy = node('span');
  setIcon(busy, '●', ' billing', { tone: true }, svgDoc);
  assert.equal(busy.children[0].attrs.class, 'ico ico-busy st-busy');
  const plain = node('span');
  setIcon(plain, '◆', '', { tone: true }, svgDoc);
  assert.equal(plain.children[0].attrs.class, 'ico ico-dispatcher', 'no tone for a non-status mark');
  const close = node('button');
  setIcon(close, '✕', '', { name: 'close' }, svgDoc);
  assert.equal(close.children[0].attrs.class, 'ico ico-close');
  assert.equal(close.dataset.symbol, '✕');
  assert.equal(close.textContent, '✕');
});

test('setIcon without a character: the 집중 button — a decorative target before its visible word', () => {
  const el = node('button');
  setIcon(el, '', '집중', { name: 'focus' }, svgDoc);
  const [svg, word] = el.children;
  assert.equal(svg.attrs.class, 'ico ico-focus');
  assert.equal(svg.attrs['aria-hidden'], 'true');
  assert.equal(svg.attrs.role, undefined);
  assert.equal(word, '집중');
  assert.equal(el.children.length, 2, 'no hidden character');
  assert.equal(el.textContent, '집중');
  assert.equal(el.dataset.symbol, undefined);
  const plain = node('button');
  setIcon(plain, '', '집중', { name: 'focus' }, textDoc);
  assert.equal(plain.textContent, '집중');
  assert.match(src('src/app.js'), /if \(b\.id === 'focus'\) setIcon\(el, '', b\.text, \{ name: 'focus' \}\);/);
});

test('style.css: the icon rules use theme colours; every state colour is in both themes', () => {
  const css = src('src/style.css');
  const block = (sel) => {
    const i = css.indexOf(`${sel} {`);
    assert.ok(i >= 0, `${sel} block`);
    return css.slice(i, css.indexOf('}', i));
  };
  assert.match(block('.ico'), /stroke:\s*currentColor/);
  assert.match(block('.ico-alt'), /position:\s*absolute/);
  // tap targets keep their size with icons (plan V6): a pane button never shrinks to its 12px icon
  const paneBtn = block('.pane-btn');
  assert.match(paneBtn, /flex-shrink:\s*0/);
  assert.match(paneBtn, /width:\s*22px/);
  const dark = block(':root');
  const light = block(':root[data-theme="light"]');
  for (const v of ['--bg', '--chrome', '--line', '--text', '--muted', '--accent', '--st-attn', '--st-ask', '--st-off', '--st-busy', '--st-wait']) {
    assert.match(dark, new RegExp(`${v}\\s*:`), `dark ${v}`);
    assert.match(light, new RegExp(`${v}\\s*:`), `light ${v}`);
  }
});
