// 문서 미리보기 글자 크기 · 그림 전체 화면 (plan 261207_문서미리보기_글자크기_전체화면 §2 A·B, §6):
// the document pane keys (= - 0 v, the old ones unchanged), the head bar's A− n A+, the palette
// entries, the CSS that lets code blocks and .txt follow the size, the app wiring.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { docKeyAction, docFontButtons } from '../../src/docview-logic.js';
import { paletteItems, paletteSearchText, commandLabel } from '../../src/overlay-logic.js';
import { fuzzyRank } from '../../src/fuzzy.js';
import { PENDING_IDS, planCommand } from '../../src/commands.js';

const src = (p) => readFileSync(new URL(`../../${p}`, import.meta.url), 'utf8').replace(/\r\n/g, '\n');
const defaults = JSON.parse(src('src-tauri/defaults/keybindings.json'));
const key = (code, o = {}) => ({ code, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, repeat: false, ...o });

// ---------------------------------------------------------------- keys (§2 A, A2 a: no Ctrl)

test('doc keys: = (+) bigger · - smaller · 0 default · v figure; numpad too', () => {
  assert.equal(docKeyAction(key('Equal')), 'fontBigger');
  assert.equal(docKeyAction(key('Equal', { shiftKey: true })), 'fontBigger', '+ is Shift+= on the keyboard');
  assert.equal(docKeyAction(key('NumpadAdd')), 'fontBigger');
  assert.equal(docKeyAction(key('Minus')), 'fontSmaller');
  assert.equal(docKeyAction(key('NumpadSubtract')), 'fontSmaller');
  assert.equal(docKeyAction(key('Digit0')), 'fontReset');
  assert.equal(docKeyAction(key('Numpad0')), 'fontReset');
  assert.equal(docKeyAction(key('KeyV')), 'figure');
});

test('doc keys: Ctrl/Alt chords stay the app\'s (Ctrl+= is still the terminal font), IME ignored', () => {
  for (const code of ['Equal', 'Minus', 'Digit0', 'KeyV']) {
    assert.equal(docKeyAction(key(code, { ctrlKey: true })), null, `Ctrl+${code}`);
    assert.equal(docKeyAction(key(code, { altKey: true })), null, `Alt+${code}`);
    assert.equal(docKeyAction(key(code, { metaKey: true })), null, `Meta+${code}`);
    assert.equal(docKeyAction(key(code, { isComposing: true })), null, `IME ${code}`);
  }
  assert.equal(docKeyAction(key('Minus', { shiftKey: true })), null, '_ is not a key here');
  assert.equal(docKeyAction(key('Digit0', { shiftKey: true })), null);
  assert.equal(docKeyAction(key('KeyV', { shiftKey: true })), null);
});

test('doc keys: a held = / - keeps stepping; 0 and v act once', () => {
  assert.equal(docKeyAction(key('Equal', { repeat: true })), 'fontBigger');
  assert.equal(docKeyAction(key('Minus', { repeat: true })), 'fontSmaller');
  assert.equal(docKeyAction(key('Digit0', { repeat: true })), null);
  assert.equal(docKeyAction(key('KeyV', { repeat: true })), null);
});

test('doc keys: Enter opens the viewer only in a picture preview', () => {
  assert.equal(docKeyAction(key('Enter'), { image: true }), 'figure');
  assert.equal(docKeyAction(key('NumpadEnter'), { image: true }), 'figure');
  assert.equal(docKeyAction(key('Enter')), null, 'a document: Enter does nothing');
  assert.equal(docKeyAction(key('Enter'), { image: false }), null);
  assert.equal(docKeyAction(key('Enter', { repeat: true }), { image: true }), null);
  assert.equal(docKeyAction(key('Enter', { ctrlKey: true }), { image: true }), null);
  assert.equal(docKeyAction(key('Enter', { shiftKey: true }), { image: true }), null);
  // the other keys are the same in a picture preview
  assert.equal(docKeyAction(key('KeyV'), { image: true }), 'figure');
  assert.equal(docKeyAction(key('KeyJ'), { image: true }), 'lineDown');
});

test('doc keys: every key that was there before is unchanged (plan §6)', () => {
  const before = {
    KeyJ: 'lineDown', ArrowDown: 'lineDown', KeyK: 'lineUp', ArrowUp: 'lineUp', Space: 'pageDown',
    PageDown: 'pageDown', PageUp: 'pageUp', KeyG: 'top', Home: 'top', End: 'bottom', Slash: 'search',
    KeyN: 'next', KeyO: 'toc', KeyF: 'links', BracketLeft: 'back', BracketRight: 'forward', KeyR: 'reload',
  };
  for (const [code, a] of Object.entries(before)) assert.equal(docKeyAction(key(code)), a, code);
  const shifted = { Space: 'pageUp', KeyG: 'bottom', KeyN: 'prev' };
  for (const [code, a] of Object.entries(shifted)) assert.equal(docKeyAction(key(code, { shiftKey: true })), a, `Shift+${code}`);
  for (const code of ['KeyJ', 'KeyK', 'Space', 'PageDown', 'PageUp', 'KeyN']) assert.ok(docKeyAction(key(code, { repeat: true })), `held ${code}`);
  for (const code of ['KeyR', 'KeyO', 'KeyF', 'BracketLeft', 'Slash', 'KeyG']) assert.equal(docKeyAction(key(code, { repeat: true })), null, `held ${code}`);
  assert.equal(docKeyAction(key('KeyX')), null);
  assert.equal(docKeyAction(null), null);
});

// ---------------------------------------------------------------- head bar A− n A+ (§2 A)

test('docFontButtons: A− n A+, the number resets, the keys in the titles', () => {
  const b = docFontButtons(14);
  assert.deepEqual(b.map((x) => x.id), ['smaller', 'reset', 'bigger']);
  assert.deepEqual(b.map((x) => x.text), ['A−', '14', 'A+']);
  assert.equal(b[0].title, '문서 글자 작게 (-) — 지금 14px');
  assert.equal(b[1].title, '문서 글자 기본 크기로 (0) — 기본 14px');
  assert.equal(b[2].title, '문서 글자 크게 (= 또는 +) — 지금 14px');
  const big = docFontButtons(21);
  assert.equal(big[1].text, '21');
  assert.match(big[0].title, /지금 21px$/);
  assert.match(big[2].title, /지금 21px$/);
});

// ---------------------------------------------------------------- palette (§3: 팔레트)

const leaf = (id) => ({ leaf: id });
function ws(paneKind) {
  return {
    groupLayout: leaf('g1'),
    groups: { g1: { id: 'g1', name: 'work', tabIds: ['t1'], activeTabId: 't1' } },
    tabs: { t1: { id: 't1', name: 'api', isDispatcher: false, layout: leaf('p1'), lastFocusedPaneId: 'p1', maximizedPaneId: null } },
    panes: { p1: { id: 'p1', tab: 't1', name: 'main', ...(paneKind ? { kind: paneKind } : {}) } },
    focus: { groupId: 'g1' },
    lastLocation: null,
    groupMaximized: null,
  };
}
const DOC = { type: 'applet', kind: 'doc' };
const DOC_IDS = ['doc.fontBigger', 'doc.fontSmaller', 'doc.fontReset', 'doc.figure'];
const bound = Object.fromEntries(Object.entries(defaults).filter(([, v]) => v != null)); // what the app gets

test('doc.* commands: no default key, Korean labels, pending until app.js registers them', () => {
  for (const id of DOC_IDS) {
    assert.ok(Object.hasOwn(defaults, id), id);
    assert.equal(defaults[id], null, `${id}: no default key`);
    assert.ok(PENDING_IDS.includes(id), id);
    assert.deepEqual(planCommand(id, ws(), {}), [], id);
  }
  assert.equal(commandLabel('doc.fontBigger'), '문서 글자 크게');
  assert.equal(commandLabel('doc.fontSmaller'), '문서 글자 작게');
  assert.equal(commandLabel('doc.fontReset'), '문서 글자 기본 크기');
  assert.equal(commandLabel('doc.figure'), '그림 전체 화면');
  const app = src('src/app.js');
  for (const id of ['doc.fontBigger', 'doc.fontSmaller', 'doc.fontReset']) assert.ok(app.includes(`registerCommand('${id}', () => stepDocFont(`), id);
});

test('palette: the three doc font entries are always there, found by 글자/폰트/font', () => {
  const items = paletteItems(ws(), { bindings: bound, has: () => true });
  const font = items.filter((i) => /^doc\.font/.test(i.action.id || ''));
  assert.deepEqual(font.map((i) => i.label), ['문서 글자 크게', '문서 글자 작게', '문서 글자 기본 크기']);
  assert.ok(font.every((i) => !i.hint), 'no key → no hint');
  const texts = items.map(paletteSearchText);
  for (const q of ['문서 글자', '폰트', 'font', '글씨']) {
    const found = fuzzyRank(texts, q).map((i) => items[i].action.id);
    assert.ok(found.includes('doc.fontBigger'), `${q}: ${found}`);
  }
  // no handler → not listed; a key the user bound → its hint, still once
  assert.equal(paletteItems(ws(), { bindings: bound, has: (id) => !id.startsWith('doc.') }).filter((i) => /^doc\./.test(i.action.id || '')).length, 0);
  const withKey = paletteItems(ws(), { bindings: { ...bound, 'doc.fontBigger': 'Ctrl+Alt+=' }, has: () => true }).filter((i) => i.action.id === 'doc.fontBigger');
  assert.deepEqual(withKey.map((i) => i.hint), ['Ctrl+Alt+=']);
});

test('palette: 「그림 전체 화면」 only while a document pane is focused', () => {
  const fig = (w, o = {}) => paletteItems(w, { bindings: bound, has: () => true, ...o }).filter((i) => i.action.id === 'doc.figure');
  assert.equal(fig(ws()).length, 0, 'a terminal pane');
  assert.equal(fig(ws({ type: 'applet', kind: 'memo' })).length, 0, 'the memo');
  const got = fig(ws(DOC));
  assert.equal(got.length, 1);
  assert.equal(got[0].label, '그림 전체 화면');
  const items = paletteItems(ws(DOC), { bindings: bound, has: () => true });
  const texts = items.map(paletteSearchText);
  for (const q of ['그림', '다이어그램', '이미지', '전체 화면', 'image']) {
    const found = fuzzyRank(texts, q).map((i) => items[i].action.id);
    assert.ok(found.includes('doc.figure'), `${q}: ${found}`);
  }
  assert.equal(fig(ws(DOC), { has: (id) => id !== 'doc.figure' }).length, 0, 'no handler');
  assert.deepEqual(fig(ws(DOC), { bindings: { ...bound, 'doc.figure': 'Ctrl+Alt+v' } }).map((i) => i.hint), ['Ctrl+Alt+v'], 'bound: its hint, once');
});

// ---------------------------------------------------------------- CSS (§2 A: code and .txt follow)

const css = src('src/style.css');
const rule = (sel) => {
  const i = css.indexOf(`\n${sel} {`); // a rule at the start of a line (not `.memo .markdown-body` for `.markdown-body`)
  assert.ok(i >= 0, sel);
  return css.slice(i, css.indexOf('}', i));
};

test('style.css: the document text size is --doc-font (14px when unset); code blocks and .txt in em', () => {
  assert.match(rule('.markdown-body'), /font-size: var\(--doc-font, 14px\)/);
  assert.match(rule('.markdown-body pre code'), /font-size: \.9em/);
  assert.match(rule('.markdown-body pre.doc-txt'), /font-size: \.9em/);
  const doc = css.slice(css.indexOf('/* ---- document tab (docview.js)'), css.indexOf('/* ---- status bar buttons'));
  assert.doesNotMatch(doc, /12\.5px/, 'no fixed code size left in the document rules');
});

test('style.css: the memo keeps its own size (plan §5 A3 a — not part of this)', () => {
  assert.match(rule('.memo .markdown-body'), /font-size: var\(--fs-l\)/);
  assert.match(rule('.memo .markdown-body pre code'), /font-size: 12\.5px/);
});

// ---------------------------------------------------------------- wiring

test('app.js: the doc font is read with the prefs, saved under its key and applied to every document pane', () => {
  const app = src('src/app.js');
  assert.match(app, /setDocFont\(prefs\.docFont\)/, 'applied at start');
  assert.match(app, /writePref\(safeStorage\(\), DOC_FONT_KEY, px\)/);
  assert.match(app, /stepFont\(prefs\.docFont, op, DOC_FONT\)/);
  assert.match(app, /configureDocView\(\{[^}]*docFont: stepDocFont/);
  const dv = src('src/docview.js');
  assert.match(dv, /export function setDocFont\(px\)/);
  assert.match(dv, /setProperty\('--doc-font', `\$\{px\}px`\)/);
});

// ---------------------------------------------------------------- 그림 고르기 (§2 B: v)

import { mermaidKindLabel, figureNames, figureChoices } from '../../src/docview-logic.js';

test('mermaidKindLabel: the diagram kind from its first keyword (comments, init and front matter skipped)', () => {
  assert.equal(mermaidKindLabel('sequenceDiagram\n  A->>B: hi'), '시퀀스 다이어그램');
  assert.equal(mermaidKindLabel('flowchart LR\n a-->b'), '흐름도');
  assert.equal(mermaidKindLabel('graph TD\n a-->b'), '흐름도');
  assert.equal(mermaidKindLabel('stateDiagram-v2\n [*] --> A'), '상태 다이어그램');
  assert.equal(mermaidKindLabel('classDiagram\n A <|-- B'), '클래스 다이어그램');
  assert.equal(mermaidKindLabel('erDiagram'), 'ER 다이어그램');
  assert.equal(mermaidKindLabel('gantt\n title x'), '간트 차트');
  assert.equal(mermaidKindLabel('pie title x'), '파이 차트');
  assert.equal(mermaidKindLabel('%% a comment\n\n  %%{init: {"theme":"dark"}}%%\nsequenceDiagram'), '시퀀스 다이어그램');
  assert.equal(mermaidKindLabel('---\ntitle: 흐름\n---\nflowchart TD'), '흐름도');
  assert.equal(mermaidKindLabel('somethingNew\n x'), '다이어그램');
  assert.equal(mermaidKindLabel(''), '다이어그램');
  assert.equal(mermaidKindLabel(null), '다이어그램');
});

test('figureNames: diagrams = kind + number per kind; pictures = alt text, else 그림 N', () => {
  const figs = [
    { kind: 'diagram', source: 'sequenceDiagram\nA->>B: x' },
    { kind: 'image', alt: '  구성   도 ' },
    { kind: 'diagram', source: 'flowchart TD' },
    { kind: 'image', alt: '' },
    { kind: 'diagram', source: 'sequenceDiagram' },
    { kind: 'image' },
  ];
  assert.deepEqual(figureNames(figs), ['시퀀스 다이어그램 1', '구성 도', '흐름도 1', '그림 2', '시퀀스 다이어그램 2', '그림 3']);
  assert.deepEqual(figureNames([]), []);
  assert.deepEqual(figureNames(null), []);
});

test('figureChoices: what is on screen first, then the rest, each in document order; value = the figure index', () => {
  const figs = [
    { kind: 'image', alt: '첫 그림', visible: false },
    { kind: 'diagram', source: 'sequenceDiagram', visible: true },
    { kind: 'image', alt: '', visible: false },
    { kind: 'diagram', source: 'flowchart LR', visible: true },
  ];
  assert.deepEqual(figureChoices(figs), [
    { label: '시퀀스 다이어그램 1', hint: '화면에 보임', value: 1 },
    { label: '흐름도 1', hint: '화면에 보임', value: 3 },
    { label: '첫 그림', hint: '그림', value: 0 },
    { label: '그림 2', hint: '그림', value: 2 },
  ]);
  assert.deepEqual(figureChoices([]), []);
});

// ---------------------------------------------------------------- the viewer (§2 B, §3 보안)

test('doc.figure: registered by app.js for the focused document pane', () => {
  const app = src('src/app.js');
  assert.match(app, /registerCommand\('doc\.figure', /);
  assert.match(app, /openDocFigures\(/);
  assert.match(src('src/docview.js'), /export function openDocFigures\(paneId\)/);
});

test('figview.js: an overlays.js overlay (open → openOverlay) on document.body, never HTML strings', () => {
  const fv = src('src/figview.js');
  assert.match(fv, /import \{[^}]*openOverlay[^}]*\} from '\.\/overlays\.js'/);
  assert.match(fv, /document\.body\.appendChild\(/);
  assert.doesNotMatch(fv, /innerHTML|outerHTML|insertAdjacentHTML|createContextualFragment|DOMParser/);
  assert.match(src('src/overlays.js'), /export \{ open as openOverlay \}/);
});

test('figview.js: a picture is the data: URL it already had, only ever in an <img>', () => {
  const fv = src('src/figview.js');
  assert.match(fv, /h\('img'/);
  assert.ok(fv.includes(String.raw`/^data:image\//`), 'only a data:image/ URL is shown');
  assert.doesNotMatch(fv, /api\.|invoke\(/, 'no new read: no backend call from the viewer');
});

test('docview.js: the viewer\'s diagram is drawn again from its source under a new render id and cleaned', () => {
  const dv = src('src/docview.js');
  const i = dv.indexOf('async function drawDiagram(');
  assert.ok(i > 0, 'drawDiagram');
  const body = dv.slice(i, dv.indexOf('\n}\n', i));
  assert.match(body, /const rid = `mermaid-svg-\$\{\+\+mermaidSeq\}`;/);
  assert.match(body, /await m\.render\(rid, source\)/);
  assert.match(body, /return cleanMermaidSvg\(svg, rid\);/);
  assert.match(dv, /mermaidSource\.set\(div, /, 'each rendered block keeps its source');
});

test('figview.js loads in Node (no top-level DOM access)', async () => {
  const m = await import('../../src/figview.js');
  assert.equal(typeof m.openFigureViewer, 'function');
});

test('style.css: the viewer covers the whole window above the panes; its two backgrounds are tokens', () => {
  const v = rule('.fig-view');
  assert.match(v, /position: fixed/);
  assert.match(v, /inset: 0/);
  assert.match(v, /z-index: 50/);
  assert.match(rule('.fig-stage[data-bg="light"]'), /background: var\(--fig-bg-light\)/);
  assert.match(rule('.fig-stage[data-bg="dark"]'), /background: var\(--fig-bg-dark\)/);
  assert.match(rule('.fig-stage'), /touch-action: pinch-zoom/, 'one finger drags; the browser keeps its own pinch (B4 a)');
  const root = css.slice(css.indexOf(':root {'), css.indexOf('}', css.indexOf(':root {')));
  const light = css.slice(css.indexOf(':root[data-theme="light"] {'), css.indexOf('}', css.indexOf(':root[data-theme="light"] {')));
  for (const t of ['--fig-bg-light', '--fig-bg-dark']) {
    assert.ok(root.includes(`${t}:`), `${t} dark`);
    assert.ok(light.includes(`${t}:`), `${t} light`);
  }
  assert.match(rule('.doc-fig-btn'), /position: absolute/);
});
