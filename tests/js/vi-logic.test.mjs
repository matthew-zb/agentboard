// Memo vi editing (memo spec §8, decisions V1 a · V2 a): the pure state machine.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createVi, viKey, viKeyFromEvent, viLeaveInsert, viCommand, viSearch, viDirty, viReload, viPending, VI_KEYS, VI_COUNT_MAX } from '../../src/vi-logic.js';
import { buildKeymap, matchEvent } from '../../src/keys.js';

/** Run tokens from `state` in normal mode; returns the last result ({state, action}). */
function run(state, ...tokens) {
  let r = { state };
  for (const t of tokens) r = viKey(r.state, t);
  return r;
}
const at = (s) => s.text.slice(s.cursor, s.cursor + 1);

const ev = (code, mods = '', extra = {}) => ({
  code,
  key: '?',
  ctrlKey: mods.includes('C'),
  altKey: mods.includes('A'),
  shiftKey: mods.includes('S'),
  metaKey: false,
  isComposing: false,
  repeat: false,
  ...extra,
});

test('viKeyFromEvent maps KeyboardEvent.code (Hangul layout safe); app chords are not vi keys', () => {
  assert.equal(viKeyFromEvent(ev('KeyH'), 'normal'), 'h');
  assert.equal(viKeyFromEvent(ev('KeyH', '', { key: 'ㅗ', isComposing: true }), 'normal'), 'h', 'normal mode reads the code even while composing');
  assert.equal(viKeyFromEvent(ev('KeyA', 'S'), 'normal'), 'A');
  assert.equal(viKeyFromEvent(ev('Digit0'), 'normal'), '0');
  assert.equal(viKeyFromEvent(ev('Digit4', 'S'), 'normal'), '$');
  assert.equal(viKeyFromEvent(ev('Slash'), 'normal'), '/');
  assert.equal(viKeyFromEvent(ev('Semicolon', 'S'), 'normal'), ':');
  assert.equal(viKeyFromEvent(ev('Escape'), 'normal'), 'Esc');
  assert.equal(viKeyFromEvent(ev('BracketLeft', 'C'), 'normal'), 'C-[');
  assert.equal(viKeyFromEvent(ev('KeyR', 'C'), 'normal'), 'C-r');
  assert.equal(viKeyFromEvent(ev('KeyD', 'C'), 'normal'), 'C-d');
  assert.equal(viKeyFromEvent(ev('Enter', 'C'), 'normal'), 'C-Enter');
  // arrows / Home / End move like h j k l 0 $ (the read-only textarea's own caret never moves)
  assert.deepEqual(['ArrowLeft', 'ArrowDown', 'ArrowUp', 'ArrowRight', 'Home', 'End'].map((c) => viKeyFromEvent(ev(c), 'normal')), ['h', 'j', 'k', 'l', '0', '$']);
  assert.equal(viKeyFromEvent(ev('ArrowLeft'), 'insert'), null, 'insert mode: the textarea moves its caret');
  assert.equal(viKeyFromEvent(ev('KeyH', 'A'), 'normal'), null, 'Alt+h is an app chord');
  assert.equal(viKeyFromEvent(ev('KeyX', 'C'), 'normal'), null);
  // insert mode: only leaving and saving; typing (and an IME composition) is the textarea's
  assert.equal(viKeyFromEvent(ev('Escape'), 'insert'), 'Esc');
  assert.equal(viKeyFromEvent(ev('BracketLeft', 'C'), 'insert'), 'C-[');
  assert.equal(viKeyFromEvent(ev('Enter', 'C'), 'insert'), 'C-Enter');
  assert.equal(viKeyFromEvent(ev('KeyH'), 'insert'), null);
  assert.equal(viKeyFromEvent(ev('Escape', '', { isComposing: true }), 'insert'), null, 'Esc ends the composition first');
  assert.equal(viKeyFromEvent(null, 'normal'), null);
});

test('vi keys never collide with app shortcuts (memo spec V4)', () => {
  const km = buildKeymap(JSON.parse(readFileSync(new URL('../../src-tauri/defaults/keybindings.json', import.meta.url), 'utf8')));
  assert.ok(VI_KEYS.length >= 32, `${VI_KEYS.length} vi keys`);
  for (const [token, code, mods] of VI_KEYS) {
    const e = ev(code, mods);
    assert.equal(viKeyFromEvent(e, 'normal'), token, token);
    assert.equal(matchEvent(km, e), null, `${token} (${mods}+${code}) is an app shortcut`);
  }
  // and the app's pane moves stay app chords
  for (const c of ['KeyH', 'KeyJ', 'KeyK', 'KeyL']) assert.ok(matchEvent(km, ev(c, 'A')), `Alt+${c}`);
});

test('motions h j k l 0 $ w b gg G stay on lines and remember the column', () => {
  const s = createVi('abc def\nx\nlonger line', { cursor: 0 });
  assert.equal(s.mode, 'normal');
  assert.equal(at(run(s, 'l', 'l').state), 'c');
  assert.equal(run(s, 'h').state.cursor, 0, 'h stops at the line start');
  assert.equal(at(run(s, '$').state), 'f');
  assert.equal(run(s, '$', 'l').state.cursor, 6, 'l stops on the last character');
  assert.equal(run(s, '$', '0').state.cursor, 0);
  // j/k keep the wanted column; a short line clamps without forgetting it
  let r = run(s, 'l', 'l', 'l', 'l', 'j');
  assert.equal(r.state.cursor, 8, "'x' (short line)");
  r = run(r.state, 'j');
  assert.equal(at(r.state), 'e', 'column 4 again on the long line');
  assert.equal(run(r.state, 'k', 'k').state.cursor, 4);
  // words: w to the next word start (across lines), b back
  assert.equal(at(run(s, 'w').state), 'd');
  assert.equal(at(run(s, 'w', 'w').state), 'x');
  assert.equal(at(run(s, 'w', 'w', 'w').state), 'l');
  assert.equal(at(run(s, 'w', 'w', 'w', 'b').state), 'x');
  assert.equal(run(s, 'w', 'b').state.cursor, 0);
  const k = createVi('한글 메모, 끝', { cursor: 0 });
  assert.equal(at(run(k, 'w').state), '메');
  assert.equal(at(run(k, 'w', 'w').state), ',');
  // gg / G: first / last line, first non-blank
  const g = createVi('  one\ntwo\n  three', { cursor: 8 });
  assert.equal(at(run(g, 'G').state), 't');
  assert.equal(run(g, 'G').state.cursor, 12);
  assert.equal(run(g, 'g', 'g').state.cursor, 2);
  assert.equal(run(g, 'g', 'x').state.text, g.text, "'g' then another key: nothing (no x)");
});

test('i a A o O enter insert mode at the right place; Esc leaves one to the left', () => {
  const s = createVi('ab\ncd', { cursor: 1 }); // on 'b'
  let r = run(s, 'i');
  assert.deepEqual([r.state.mode, r.state.cursor, r.action], ['insert', 1, { type: 'insert' }]);
  assert.equal(run(s, 'a').state.cursor, 2);
  assert.equal(run(s, 'A').state.cursor, 2);
  r = run(s, 'o');
  assert.deepEqual([r.state.text, r.state.cursor], ['ab\n\ncd', 3]);
  r = run(s, 'O');
  assert.deepEqual([r.state.text, r.state.cursor], ['\nab\ncd', 0]);
  // typing happens in the textarea; Esc takes its text and caret back (cursor one left)
  const i = run(s, 'A').state;
  const back = viLeaveInsert(i, 'abXY\ncd', 4);
  assert.deepEqual([back.mode, back.text, back.cursor], ['normal', 'abXY\ncd', 3]);
  assert.equal(viLeaveInsert(run(s, '0', 'i').state, 'ab\ncd', 0).cursor, 0, 'never left of the line start');
});

test('x dd yy p P edit through a register (characters / lines)', () => {
  const s = createVi('one\ntwo\nthree', { cursor: 4 }); // on 't' of two
  let r = run(s, 'x');
  assert.deepEqual([r.state.text, at(r.state)], ['one\nwo\nthree', 'w']);
  r = run(r.state, 'p'); // the deleted 't' after the cursor
  assert.equal(r.state.text, 'one\nwto\nthree');
  r = run(s, 'd', 'd');
  assert.deepEqual([r.state.text, at(r.state)], ['one\nthree', 't']);
  r = run(r.state, 'p'); // the line below
  assert.equal(r.state.text, 'one\nthree\ntwo');
  r = run(run(s, 'd', 'd').state, 'P'); // the line above
  assert.equal(r.state.text, 'one\ntwo\nthree');
  r = run(s, 'y', 'y', 'G', 'p');
  assert.deepEqual([r.state.text, r.state.cursor], ['one\ntwo\nthree\ntwo', 14]);
  // dd on the last line removes the line break before it; on a one-line text leaves it empty
  assert.equal(run(s, 'G', 'd', 'd').state.text, 'one\ntwo');
  assert.equal(run(createVi('only'), 'd', 'd').state.text, '');
  assert.equal(run(createVi(''), 'x').state.text, '', 'x on an empty text does nothing');
});

test('u undoes a whole insert session or an edit; Ctrl+r redoes', () => {
  const s = createVi('ab', { cursor: 0 });
  let st = run(s, 'A').state;
  st = viLeaveInsert(st, 'abcd', 4);
  st = run(st, 'x').state; // 'abc'
  assert.equal(st.text, 'abc');
  st = run(st, 'u').state;
  assert.equal(st.text, 'abcd');
  st = run(st, 'u').state;
  assert.equal(st.text, 'ab', 'the whole insert session at once');
  assert.equal(run(st, 'u').state.message, '더 되돌릴 것이 없습니다');
  st = run(st, 'C-r').state;
  assert.equal(st.text, 'abcd');
  st = run(st, 'C-r').state;
  assert.equal(st.text, 'abc');
  // an insert session that changed nothing leaves no undo step
  const n = viLeaveInsert(run(s, 'i').state, 'ab', 0);
  assert.equal(run(n, 'u').state.message, '더 되돌릴 것이 없습니다');
});

test('search: / asks for the pattern, n / N go on (wrapping), a miss is a message', () => {
  const s = createVi('alpha beta\nbeta gamma\nalpha', { cursor: 0 });
  assert.deepEqual(run(s, '/').action, { type: 'prompt', kind: '/' });
  let st = viSearch(s, 'beta').state;
  assert.equal(st.cursor, 6);
  st = run(st, 'n').state;
  assert.equal(st.cursor, 11);
  st = run(st, 'n').state;
  assert.equal(st.cursor, 6, 'wraps to the top');
  st = run(st, 'N').state;
  assert.equal(st.cursor, 11, 'N goes the other way (wrapping)');
  const miss = viSearch(s, '없는말').state;
  assert.deepEqual([miss.cursor, miss.message], [0, '패턴 없음: 없는말']);
  assert.equal(run(s, 'n').state.message, '검색어가 없습니다');
  assert.equal(viSearch(createVi('한글 메모 한글'), '한글').state.cursor, 6, 'Korean patterns (from the cursor on)');
});

test(':w :wq :q! :q ZZ save / save and leave / leave; unknown commands are a message', () => {
  const s = createVi('memo');
  assert.deepEqual(run(s, ':').action, { type: 'prompt', kind: ':' });
  assert.deepEqual(viCommand(s, 'w').action, { type: 'save' });
  assert.deepEqual(viCommand(s, ' wq ').action, { type: 'saveQuit' });
  assert.deepEqual(viCommand(s, 'x').action, { type: 'saveQuit' });
  assert.deepEqual(run(s, 'Z', 'Z').action, { type: 'saveQuit' });
  assert.deepEqual(viCommand(s, 'q!').action, { type: 'quit', force: true });
  assert.deepEqual(viCommand(s, 'q').action, { type: 'quit', force: false }, 'nothing changed: :q leaves');
  const changed = run(s, 'x').state;
  assert.equal(viDirty(changed), true);
  const q = viCommand(changed, 'q');
  assert.equal(q.action, undefined);
  assert.equal(q.state.message, '바뀐 내용이 있습니다 — 저장은 :w, 버리기는 :q!');
  assert.equal(viCommand(s, 'set nu').state.message, '알 수 없는 명령: set nu');
  assert.equal(viDirty(s), false);
});

test('Ctrl+d / Ctrl+u move half a page; Esc and Ctrl+[ cancel a pending operator', () => {
  const text = Array.from({ length: 30 }, (_, i) => `line ${i}`).join('\n');
  const s = createVi(text, { cursor: 0 });
  const line = (st) => st.text.slice(0, st.cursor).split('\n').length - 1;
  assert.equal(line(viKey(s, 'C-d', { rows: 20 }).state), 10);
  assert.equal(line(viKey(viKey(s, 'G').state, 'C-u', { rows: 20 }).state), 19);
  assert.equal(line(viKey(s, 'C-d').state), 5, 'without a size: 5 lines');
  for (const esc of ['Esc', 'C-[']) {
    const p = run(s, 'd', esc, 'd');
    assert.equal(p.state.text, text, `${esc} dropped the pending d`);
    assert.equal(run(s, 'd', esc).state.pending, '');
  }
  // keys that are not vi keys do nothing (and are reported as unused)
  assert.equal(viKey(s, 'q').state, s);
});

// ---------------------------------------------------------------- counts (2026-12-02: 「10dd」)

const lineOf = (st) => st.text.slice(0, st.cursor).split('\n').length - 1;
const numbered = (n, word = '') => Array.from({ length: n }, (_, i) => `line ${i}${word}`).join('\n');

test('counts: 1-9 start a count, 0 continues it; 0 alone is still the line start', () => {
  for (const d of '123456789') assert.equal(viKeyFromEvent(ev(`Digit${d}`), 'normal'), d);
  assert.equal(viKeyFromEvent(ev('Numpad3', '', { key: '3' }), 'normal'), '3', 'number pad (NumLock on)');
  assert.equal(viKeyFromEvent(ev('Numpad0', '', { key: '0' }), 'normal'), '0');
  assert.equal(viKeyFromEvent(ev('Numpad3', '', { key: 'PageDown' }), 'normal'), null, 'NumLock off: not a digit');
  assert.equal(viKeyFromEvent(ev('Digit1', 'S'), 'normal'), null, 'Shift+1 is not a count');
  assert.equal(viKeyFromEvent(ev('Digit1', 'C'), 'normal'), null);
  assert.equal(viKeyFromEvent(ev('Digit1'), 'insert'), null, 'insert mode: digits are typed');
  const s = createVi('abc def');
  assert.equal(run(s, '1').state.count, '1');
  assert.equal(run(s, '1').state.cursor, 0, 'a count alone does not move');
  assert.equal(run(s, '1', '0').state.count, '10', '0 after a digit is part of the count');
  assert.equal(run(s, 'w', '0').state.cursor, 0, '0 without a count: line start');
  assert.equal(run(s, 'w', '0').state.count, '');
  assert.equal(viPending(run(s, '1', '0').state), '10');
  assert.equal(viPending(run(s, '1', '0', 'd').state), '10d');
  assert.equal(viPending(run(s, '2', 'd', '3').state), '2d3');
  assert.equal(viPending(s), '');
  for (const esc of ['Esc', 'C-[']) assert.equal(viPending(run(s, '3', 'd', '2', esc).state), '', `${esc} drops count and operator`);
  assert.equal(run(s, ...'123456'.split('')).state.count, String(VI_COUNT_MAX), 'a count stops at its maximum');
  // keys a count means nothing to: the count is dropped, the key does what it always does
  assert.deepEqual(run(s, '3', ':').action, { type: 'prompt', kind: ':' });
  assert.equal(run(s, '3', ':').state.count, '');
  assert.deepEqual(run(s, '3', 'i').action, { type: 'insert' });
  assert.equal(run(s, '3', 'i').state.text, s.text, 'no repeated insert');
  assert.equal(run(s, '3', '$').state.cursor, 6, '$ stays on the line');
  assert.equal(run(s, '5', 'g', '2').state.pending, '', 'a digit inside g… drops both');
  assert.equal(run(s, '3', 'q').state.count, '', 'not a vi key: the count is dropped');
});

test('10dd deletes ten lines in one undo step; past the end it stops at the last line', () => {
  const text = numbered(15);
  const s = createVi(text);
  const d = run(s, '1', '0', 'd', 'd').state;
  assert.equal(d.text, numbered(15).split('\n').slice(10).join('\n'));
  assert.deepEqual(d.reg, { text: `${numbered(10)}\n`, lines: true });
  assert.equal(viDirty(d), true);
  assert.equal(run(d, 'u').state.text, text, 'one u brings all ten back');
  assert.equal(run(d, 'u', 'C-r').state.text, d.text);
  assert.equal(run(s, 'd', '3', 'd').state.text, run(s, '3', 'd', 'd').state.text, 'd3d = 3dd');
  assert.equal(run(s, '2', 'd', '3', 'd').state.text, numbered(15).split('\n').slice(6).join('\n'), '2d3d = 6 lines');
  assert.equal(run(s, '1', 'd', 'd').state.text, run(s, 'd', 'd').state.text, '1dd = dd');
  // from line 12 of 15: 10dd takes 12..14 and the line break before them
  const end = run(s, '1', '2', 'j', '1', '0', 'd', 'd').state;
  assert.equal(end.text, numbered(12));
  assert.equal(lineOf(end), 11);
  assert.equal(run(s, '9', '9', 'd', 'd').state.text, '', 'more than there are: all of it');
  // 3yy: three lines in the register, the text as it was
  const y = run(s, '3', 'y', 'y').state;
  assert.deepEqual(y.reg, { text: `${numbered(3)}\n`, lines: true });
  assert.equal(y.text, text, 'yy does not change the text');
  assert.equal(viDirty(y), false);
});

test('counts repeat motions; G and gg with a count go to that line', () => {
  const s = createVi(numbered(20, ' word'));
  assert.equal(lineOf(run(s, '5', 'j').state), 5);
  assert.equal(lineOf(run(s, '5', 'j', '3', 'k').state), 2);
  assert.equal(lineOf(run(s, '9', '9', 'j').state), 19, 'stops at the last line');
  assert.equal(run(s, '3', 'l').state.cursor, 3);
  assert.equal(run(s, '9', '9', 'l').state.cursor, 'line 0 word'.length - 1, 'l stays on its line');
  assert.equal(run(s, '$', '2', 'h').state.cursor, 8);
  assert.equal(run(s, '$', '9', '9', 'h').state.cursor, 0, 'h stays on its line');
  assert.equal(run(s, '2', 'w').state.cursor, 7);
  assert.equal(run(s, '$', '2', 'b').state.cursor, 5);
  assert.equal(lineOf(run(s, '5', 'G').state), 4, '5G: the fifth line');
  assert.equal(lineOf(run(s, 'G', '3', 'g', 'g').state), 2, '3gg: the third line');
  assert.equal(lineOf(run(s, '9', '9', 'G').state), 19, 'past the end: the last line');
  assert.equal(lineOf(run(s, '5', 'j', 'G').state), 19, 'G without a count: the last line');
  assert.equal(lineOf(run(s, 'G', 'g', 'g').state), 0, 'gg without a count: the first line');
  const f = viSearch(createVi('a x b x c x'), 'x').state;
  assert.equal(f.cursor, 2);
  assert.equal(run(f, '2', 'n').state.cursor, 10);
  assert.equal(run(f, '2', 'N').state.cursor, 6, 'N twice backwards (wrapping)');
});

test('counts on x, p / P, u / Ctrl+r — each count edit is one undo step', () => {
  const s = createVi('abcdef\nxyz');
  const x = run(s, '3', 'x').state;
  assert.equal(x.text, 'def\nxyz');
  assert.deepEqual(x.reg, { text: 'abc', lines: false });
  assert.equal(run(x, 'u').state.text, s.text, 'one u brings the three back');
  assert.equal(run(s, '9', 'x').state.text, '\nxyz', 'x stays on its line');
  const p = run(createVi('a\nb'), 'y', 'y', '3', 'p').state;
  assert.equal(p.text, 'a\na\na\na\nb');
  assert.equal(lineOf(p), 1, 'on the first put line');
  assert.equal(run(p, 'u').state.text, 'a\nb');
  assert.equal(run(createVi('a\nb'), 'j', 'y', 'y', '2', 'P').state.text, 'a\nb\nb\nb');
  const c = run(createVi('ab'), 'x', '3', 'p').state;
  assert.equal(c.text, 'baaa');
  assert.equal(c.cursor, 3, 'on the last put character');
  assert.equal(run(createVi('ab'), 'x', '2', 'P').state.text, 'aab');
  const e = run(createVi('abcd'), 'x', 'x', 'x').state;
  assert.equal(e.text, 'd');
  assert.equal(run(e, '2', 'u').state.text, 'bcd');
  assert.equal(run(e, '9', 'u').state.text, 'abcd', 'as many steps as there are');
  assert.equal(run(e, '9', 'u').state.message, '');
  assert.equal(run(e, '3', 'u', '2', 'C-r').state.text, 'cd');
  assert.equal(run(createVi('a'), '3', 'u').state.message, '더 되돌릴 것이 없습니다');
});

// ---------------------------------------------------------------- :r (2026-12-02: 「memo refresh」)

test(':r / :e reload when nothing changed; with changes only :r! / :e! (the draft is never dropped silently)', () => {
  const s = createVi('memo');
  assert.deepEqual(viCommand(s, 'r').action, { type: 'reload' });
  assert.deepEqual(viCommand(s, ' e ').action, { type: 'reload' });
  const changed = run(s, 'x').state;
  const r = viCommand(changed, 'r');
  assert.equal(r.action, undefined);
  assert.equal(r.state.message, '바뀐 내용이 있습니다 — 버리고 다시 읽기는 :r!');
  assert.equal(viCommand(changed, 'e').action, undefined);
  assert.deepEqual(viCommand(changed, 'r!').action, { type: 'reload' });
  assert.deepEqual(viCommand(changed, 'e!').action, { type: 'reload' });
});

test('viReload: the file text becomes the base, cursor on the same line, one u gets the draft back', () => {
  const draft = run(createVi('a\nb\nc\nd'), '2', 'j', 'x').state;
  assert.equal(draft.text, 'a\nb\n\nd');
  const r = viReload(draft, 'A\nB\nC\nD\nE');
  assert.equal(r.text, 'A\nB\nC\nD\nE');
  assert.equal(viDirty(r), false);
  assert.equal(r.mode, 'normal');
  assert.equal(lineOf(r), 2);
  assert.equal(r.message, '다시 읽었습니다');
  const u = run(r, 'u').state;
  assert.equal(u.text, draft.text, 'u: the discarded draft');
  assert.equal(viDirty(u), true);
  const same = viReload(createVi('a'), 'a');
  assert.equal(same.undo.length, 0, 'nothing changed: no undo step');
  assert.equal(same.message, '다시 읽었습니다 — 바뀐 것 없음');
  assert.equal(viReload(run(createVi('a\nb\nc'), 'G').state, 'x').cursor, 0, 'a shorter file: its last line');
  assert.equal(viPending(viReload(run(createVi('a'), '3', 'd').state, 'b')), '', 'a half-typed count is dropped');
});
