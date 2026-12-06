import { test } from 'node:test';
import assert from 'node:assert/strict';
import { findPaths, probeList, pickHits, rowsToText, cellRange, screenChoices, viewKindOf } from '../../src/pathlink-logic.js';
import { previewChanged, previewSeen, imageView, failedLoad } from '../../src/docview-logic.js';

/** The path spellings found in `text` (first try of each candidate), with their line. */
const paths = (text) => findPaths(text).map((f) => [f.tries[0], f.line]);
const span = (text, f) => text.slice(f.start, f.end);

test('pathlink: the shapes Claude Code prints (plan §4 measured: names, relative, C:\\, C:/, /c/, Hangul)', () => {
  assert.deepEqual(paths('계획은 plan.md 에 있습니다'), [['plan.md', null]]);
  assert.deepEqual(paths('see docs/guide/a.md and .\\x.txt'), [['docs/guide/a.md', null], ['.\\x.txt', null]]);
  assert.deepEqual(paths('C:\\workspace\\agentboard\\AB-PLAN.md'), [['C:\\workspace\\agentboard\\AB-PLAN.md', null]]);
  assert.deepEqual(paths('열기: C:/workspace/x.md'), [['C:/workspace/x.md', null]]);
  assert.deepEqual(paths('ls /c/workspace/shot.png'), [['/c/workspace/shot.png', null]]);
  assert.deepEqual(paths('plan/261204_창분할_경로열기/plan.md 참고'), [['plan/261204_창분할_경로열기/plan.md', null]]);
  assert.deepEqual(paths('보고서.md, 그림.PNG.'), [['보고서.md', null], ['그림.PNG', null]]);
});

test('pathlink: a glued Hangul particle, brackets, backticks, ** and quotes end the path', () => {
  // Claude prints inline code without backticks: `plan.md`를 → plan.md를
  assert.deepEqual(paths('plan.md를 열어 보세요'), [['plan.md', null]]);
  assert.deepEqual(paths('docs/보고서.md에서 확인'), [['docs/보고서.md', null]]);
  assert.deepEqual(paths('자세한 건 (docs/a.md) 참고'), [['docs/a.md', null]]);
  assert.deepEqual(paths('[링크](docs/a.md)'), [['docs/a.md', null]]);
  assert.deepEqual(paths('`src/pane.js` 와 `docs/a.md`를'), [['docs/a.md', null]]);
  assert.deepEqual(paths('**notes.txt** "log.txt" \'b.svg\''), [['notes.txt', null], ['log.txt', null], ['b.svg', null]]);
  assert.deepEqual(paths('경로:plan.md'), [['plan.md', null]], 'a colon that is not a drive ends it');
  // the link covers exactly the path (no particle, no bracket)
  const t = '(docs/a.md)를';
  assert.equal(span(t, findPaths(t)[0]), 'docs/a.md');
});

test('pathlink: a :line tail is dropped from the path but kept in the link', () => {
  const t = 'pane.js:381 · plan.md:12 · a.txt:12:3 · b.md:12-20 · c.md: 끝';
  assert.deepEqual(paths(t), [['plan.md', 12], ['a.txt', 12], ['b.md', 12], ['c.md', null]]);
  const f = findPaths('plan.md:12를')[0];
  assert.equal(span('plan.md:12를', f), 'plan.md:12');
});

test('pathlink: not paths — other extensions, URLs, UNC, home, a bare extension', () => {
  assert.deepEqual(paths('a.mdx b.md5 c.txt.bak d.json pane.js'), []);
  assert.deepEqual(paths('https://example.com/a.md http://x/y.png'), []);
  assert.deepEqual(paths('\\\\host\\share\\a.md //host/b.md ~/c.md'), []);
  assert.deepEqual(paths('.md 파일'), []);
  // a drive letter glued to a word is no drive
  assert.deepEqual(paths('xC:\\a.md'), [['\\a.md', null]]);
});

test('pathlink: narrower tries for @mentions and Hangul glued before an ASCII name', () => {
  assert.deepEqual(findPaths('@docs/a.md')[0].tries, ['@docs/a.md', 'docs/a.md']);
  assert.deepEqual(findPaths('파일plan.md')[0].tries, ['파일plan.md', 'plan.md']);
  assert.deepEqual(findPaths('보고서.md')[0].tries, ['보고서.md'], 'a Hangul name stays whole');
  // a path inside another (docs.md/inner.md) keeps the longer one
  assert.deepEqual(paths('docs.md/inner.md'), [['docs.md/inner.md', null]]);
});

test('pathlink: probe list, hits per candidate, kinds', () => {
  const found = findPaths('파일plan.md · plan.md · nope.md');
  assert.deepEqual(probeList(found), ['파일plan.md', 'plan.md', 'nope.md']);
  const hit = { path: 'C:/r/plan.md', rel: 'plan.md', kind: 'md' };
  const answers = new Map([['파일plan.md', null], ['plan.md', hit], ['nope.md', null]]);
  assert.deepEqual(pickHits(found, answers), [hit, hit, null]);
  assert.deepEqual(['a.md', 'b.TXT', 'c.jpeg', 'd.svg', 'e.js', ''].map(viewKindOf), ['md', 'txt', 'image', 'image', null, null]);
});

test('pathlink: rows → text and cell positions (wide Hangul cells, wrapped rows, surrogates)', () => {
  const cell = (chars, width = 1) => ({ chars, width });
  // "가.md" : 가 takes two cells (the second has width 0), then ".md"
  const row0 = { y: 4, cells: [cell('가', 2), cell('', 0), cell('.'), cell('m'), cell('d'), cell(''), cell('x')] };
  const { text, pos } = rowsToText([row0]);
  assert.equal(text, '가.md x');
  const f = findPaths(text)[0];
  assert.deepEqual(cellRange(f, pos), { start: { x: 1, y: 5 }, end: { x: 5, y: 5 } });
  // a path wrapped onto the next row: one logical line, the range spans both rows
  const r1 = { y: 0, cells: [...'see docs/'].map((c) => cell(c)) };
  const r2 = { y: 1, cells: [...'a.md ok'].map((c) => cell(c)) };
  const w = rowsToText([r1, r2]);
  const g = findPaths(w.text)[0];
  assert.equal(g.tries[0], 'docs/a.md');
  assert.deepEqual(cellRange(g, w.pos), { start: { x: 5, y: 1 }, end: { x: 4, y: 2 } });
  // a wide last character ends on its right cell
  const r3 = { y: 0, cells: [cell('a'), cell('.'), cell('m'), cell('d'), cell(' '), cell('😀', 2), cell('', 0)] };
  const v = rowsToText([r3]);
  assert.equal(v.pos.length, v.text.length, 'a surrogate pair maps both units');
  assert.deepEqual(cellRange({ start: 5, end: 7 }, v.pos), { start: { x: 6, y: 1 }, end: { x: 7, y: 1 } });
});

test('pathlink: the 「화면 경로」 list is newest first, one per file', () => {
  const a = { path: 'C:/r/a.md', rel: 'a.md', kind: 'md' };
  const b = { path: 'C:/r/b.png', rel: 'b.png', kind: 'image' };
  const items = [{ hit: a }, { hit: null }, { hit: b }, { hit: { ...a, path: 'c:/R/A.md' } }];
  assert.deepEqual(screenChoices(items), [
    { label: 'a.md', hint: '문서', value: 'c:/R/A.md' },
    { label: 'b.png', hint: '그림', value: 'C:/r/b.png' },
  ]);
  assert.deepEqual(screenChoices([]), []);
});

test('preview sync: a new path or a new preview counter shows the path again, nothing else', () => {
  const seen = previewSeen({ docPath: 'C:/r/a.md', previewSeq: 1 });
  assert.equal(previewChanged(seen, { docPath: 'C:/r/a.md', previewSeq: 1 }), false, 'every snapshot: no reload (keeps a followed link)');
  assert.equal(previewChanged(seen, { docPath: 'C:/r/a.md', previewSeq: 2 }), true, 'the same path clicked again');
  assert.equal(previewChanged(seen, { docPath: 'C:/r/b.md', previewSeq: 2 }), true);
  assert.equal(previewChanged(seen, { docPath: null, previewSeq: 3 }), false, 'no path: nothing to show');
  // a plain document tab (no counter) never reloads from a snapshot
  const doc = previewSeen({ docPath: 'C:/r/a.md' });
  assert.equal(previewChanged(doc, { docPath: 'C:/r/a.md' }), false);
});

test('preview image: only a data:image URL reaches the <img>, the header is the rel', () => {
  const png = { url: 'data:image/png;base64,iVBORw==', rel: 'docs/chart.png', path: 'C:/r/docs/chart.png' };
  assert.deepEqual(imageView(png), png);
  // an svg stays a data: URL for an <img> (never inlined)
  assert.equal(imageView({ url: 'data:image/svg+xml;base64,PHN2Zy8+', rel: 's.svg' }).url, 'data:image/svg+xml;base64,PHN2Zy8+');
  assert.equal(imageView({ url: 'data:image/png;base64,AA==', rel: 'a.png' }).path, 'a.png', 'no path: the rel');
  for (const bad of [
    null,
    {},
    { url: 'https://example.com/a.png', rel: 'a.png' },
    { url: 'javascript:alert(1)', rel: 'a.png' },
    { url: 'data:text/html;base64,PGI+', rel: 'a.png' },
    { url: 'data:image/svg+xml,<svg onload=alert(1)>', rel: 's.svg' }, // not base64
    { url: 'blob:x', rel: 'a.png' },
  ]) {
    assert.throws(() => imageView(bad), (e) => e === '그림을 표시할 수 없습니다', JSON.stringify(bad));
  }
});

test('preview load failure: a link or back/forward keeps the view (toast), the first show or r says it in the view', () => {
  assert.equal(failedLoad('push'), 'toast');
  assert.equal(failedLoad('history'), 'toast');
  assert.equal(failedLoad('init'), 'message');
  assert.equal(failedLoad('reload'), 'message');
});
