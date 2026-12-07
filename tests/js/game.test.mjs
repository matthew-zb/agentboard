// 쉬는 시간 게임 「백로그」 (plan 261207_블록낙하퍼즐 §1·§3·§4·§5): the pure rules — board, the ten
// pieces and turning, a one-cell push off a wall, collisions, clearing lines, score · level ·
// speed, the seeded bag, the states (ready → playing → paused → over), the key map, the work
// signals that pause the game (alertGrew) and the best five scores.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createModalStack } from '../../src/keys.js';
import { PENDING_IDS } from '../../src/commands.js';
import { paletteItems, paletteSearchText, commandLabel, GAME_WORDS } from '../../src/overlay-logic.js';
import { fuzzyRank } from '../../src/fuzzy.js';
import {
  GAME_NAME,
  GAME_TITLE,
  COLS,
  ROWS,
  PIECES,
  TONES,
  pieceCells,
  emptyBoard,
  collides,
  clearLines,
  lineScore,
  levelFor,
  dropInterval,
  drawKind,
  newGame,
  start,
  pause,
  resume,
  restart,
  move,
  rotate,
  softDrop,
  hardDrop,
  tick,
  frame,
  applyAction,
  gameKey,
  alertSignals,
  alertGrew,
  alertLine,
  mergeScores,
  parseScores,
  SCORES_KEY,
  MAX_SCORES,
  focusBlocked,
  FOCUS_BLOCK_TEXT,
  FOCUS_CLOSED_TEXT,
} from '../../src/game-logic.js';

const norm = (cells) => {
  const mx = Math.min(...cells.map(([x]) => x));
  const my = Math.min(...cells.map(([, y]) => y));
  return cells.map(([x, y]) => [x - mx, y - my]).sort((a, b) => a[1] - b[1] || a[0] - b[0]);
};
const byId = (id) => PIECES.findIndex((p) => p.id === id);
const full = (gapCols = []) => Array.from({ length: COLS }, (_, c) => (gapCols.includes(c) ? null : 'idle'));
/** A playing state with the given board and falling piece (no randomness involved). */
function at(board, kind, rot, x, y, extra = {}) {
  const s = start(newGame(1));
  return { ...s, board, piece: { kind, rot, x, y }, ...extra };
}

// ---------------------------------------------------------------- board and pieces (§1)

test('name and board: 「백로그」 on a 12 × 18 board', () => {
  assert.equal(GAME_NAME, '백로그');
  assert.equal(GAME_TITLE, '쉬는 시간: 백로그');
  assert.equal(COLS, 12);
  assert.equal(ROWS, 18);
  const b = emptyBoard();
  assert.equal(b.length, 18);
  assert.ok(b.every((r) => r.length === 12 && r.every((c) => c === null)));
});

test('ten pieces of 3 · 3 · 4 · 4 · 4 · 5 · 5 · 5 · 5 · 5 cells, in the shapes of the plan table', () => {
  assert.equal(PIECES.length, 10);
  assert.deepEqual(
    PIECES.map((p) => p.cells.length),
    [3, 3, 4, 4, 4, 5, 5, 5, 5, 5],
  );
  assert.deepEqual(
    PIECES.map((p) => p.name),
    ['막대3', '꺾쇠', '막대4', '네모', '티', '유', '긴티', '열십', '긴기역', '피'],
  );
  const shape = {
    막대3: [[0, 0], [1, 0], [2, 0]], // 1×3 straight
    꺾쇠: [[0, 0], [1, 0], [1, 1]], // 2×2 less one cell
    막대4: [[0, 0], [1, 0], [2, 0], [3, 0]], // 1×4 straight
    네모: [[0, 0], [1, 0], [0, 1], [1, 1]], // 2×2
    티: [[1, 0], [0, 1], [1, 1], [2, 1]], // the middle sticks out
    유: [[0, 0], [2, 0], [0, 1], [1, 1], [2, 1]], // 3×2 U
    긴티: [[0, 0], [1, 0], [2, 0], [1, 1], [1, 2]], // 3 across + 2 down from the middle
    열십: [[1, 0], [0, 1], [1, 1], [2, 1], [1, 2]], // +
    긴기역: [[0, 0], [0, 1], [0, 2], [0, 3], [1, 3]], // 1×4 + one at the end
    피: [[0, 0], [1, 0], [0, 1], [1, 1], [0, 2]], // 2×2 + one
  };
  for (const p of PIECES) assert.deepEqual(norm(p.cells), norm(shape[p.name]), p.name);
  // only three 4-cell pieces: not the all-four-cell set of seven
  assert.equal(PIECES.filter((p) => p.cells.length === 4).length, 3);
});

test('every piece is one of the four app tones (green · orange · blue · gray)', () => {
  assert.deepEqual(TONES, ['ok', 'warn', 'info', 'idle']);
  for (const p of PIECES) assert.ok(TONES.includes(p.tone), p.name);
  assert.equal(new Set(PIECES.map((p) => p.tone)).size, 4, 'all four tones are used');
});

test('turning keeps the cells, four turns come back, counter-clockwise undoes clockwise', () => {
  for (let k = 0; k < PIECES.length; k++) {
    const r0 = pieceCells(k, 0);
    for (let r = 0; r < 4; r++) {
      const cells = pieceCells(k, r);
      assert.equal(cells.length, r0.length);
      assert.equal(new Set(cells.map(([x, y]) => `${x},${y}`)).size, cells.length, 'no cell twice');
      // the shape is the same piece turned: same cell count, and the box stays square
      for (const [x, y] of cells) assert.ok(x >= 0 && y >= 0 && x < PIECES[k].size && y < PIECES[k].size);
    }
    assert.deepEqual(pieceCells(k, 4), r0);
    assert.deepEqual(pieceCells(k, -1), pieceCells(k, 3));
  }
  // 막대3 turns from across to down
  const bar = byId('i3');
  assert.deepEqual(norm(pieceCells(bar, 1)), [[0, 0], [0, 1], [0, 2]]);
});

test('collides: walls, floor and filled cells; above the top is open', () => {
  const b = emptyBoard();
  const sq = byId('o4');
  assert.equal(collides(b, sq, 0, 0, 0), false);
  assert.equal(collides(b, sq, 0, -1, 0), true, 'left wall');
  assert.equal(collides(b, sq, 0, COLS - 1, 0), true, 'right wall');
  assert.equal(collides(b, sq, 0, 0, ROWS - 1), true, 'floor');
  assert.equal(collides(b, sq, 0, 0, -1), false, 'a row above the board is open');
  b[5][3] = 'ok';
  assert.equal(collides(b, sq, 0, 2, 4), true, 'a filled cell');
  assert.equal(collides(b, sq, 0, 4, 4), false);
});

// ---------------------------------------------------------------- moving and turning

test('move: left / right one cell, stopped by a wall', () => {
  const s = at(emptyBoard(), byId('o4'), 0, 0, 5);
  assert.equal(move(s, -1).piece.x, 0, 'the wall stops it');
  assert.equal(move(s, 1).piece.x, 1);
  const r = at(emptyBoard(), byId('o4'), 0, COLS - 2, 5);
  assert.equal(move(r, 1).piece.x, COLS - 2);
});

test('rotate: against a wall the piece is pushed one cell (left, then right) to fit', () => {
  const bar = byId('i3');
  // standing 막대3 in the first column: across it would stick out on the left → pushed right
  const s = at(emptyBoard(), bar, 1, -1, 5);
  const r = rotate(s, 1);
  assert.equal(r.piece.rot, 2);
  assert.equal(r.piece.x, 0, 'pushed one cell right');
  for (const [x] of pieceCells(bar, 2)) assert.ok(x + r.piece.x >= 0);
  // against the right wall → pushed left
  const t = at(emptyBoard(), bar, 1, COLS - 2, 5);
  const u = rotate(t, -1);
  assert.equal(u.piece.rot, 0);
  assert.equal(u.piece.x, COLS - 3, 'pushed one cell left');
});

test('rotate: no room even after a one-cell push → the piece stays as it was', () => {
  const bar = byId('i3');
  const b = emptyBoard();
  // a one-cell well at column 5: walls of cells on both sides
  for (let y = 0; y < ROWS; y++) {
    b[y][4] = 'idle';
    b[y][6] = 'idle';
  }
  const s = at(b, bar, 1, 4, 5); // standing in column 5
  const r = rotate(s, 1);
  assert.deepEqual(r.piece, s.piece);
});

test('soft drop moves down; on the floor it locks and the next card comes in', () => {
  const sq = byId('o4');
  const s = at(emptyBoard(), sq, 0, 0, 5, { next: byId('i3') });
  assert.equal(softDrop(s).piece.y, 6);
  const floor = at(emptyBoard(), sq, 0, 0, ROWS - 2, { next: byId('i3') });
  const l = softDrop(floor);
  assert.equal(l.board[ROWS - 1][0], PIECES[sq].tone);
  assert.equal(l.board[ROWS - 2][1], PIECES[sq].tone);
  assert.equal(l.piece.kind, byId('i3'), 'the shown next card falls now');
  assert.equal(l.status, 'playing');
});

test('hard drop falls to the bottom and locks at once', () => {
  const sq = byId('o4');
  const s = at(emptyBoard(), sq, 0, 3, 0);
  const d = hardDrop(s);
  assert.equal(d.board[ROWS - 1][3], PIECES[sq].tone);
  assert.equal(d.board[ROWS - 2][4], PIECES[sq].tone);
  assert.equal(d.board[ROWS - 3][3], null);
});

test('tick: down one row while playing, nothing while ready / paused / over', () => {
  const s = at(emptyBoard(), byId('o4'), 0, 3, 2);
  assert.equal(tick(s).piece.y, 3);
  assert.equal(tick({ ...s, status: 'paused' }).piece.y, 2);
  assert.equal(tick({ ...s, status: 'ready' }).piece.y, 2);
  const over = { ...s, status: 'over' };
  assert.deepEqual(tick(over), over);
});

// ---------------------------------------------------------------- lines and score (§5)

test('clearLines: several full rows at once, also apart; rows above come down', () => {
  const b = emptyBoard();
  b[ROWS - 1] = full();
  b[ROWS - 2] = full([0]);
  b[ROWS - 3] = full();
  b[ROWS - 4][7] = 'ok';
  const { board, cleared } = clearLines(b);
  assert.equal(cleared, 2);
  assert.equal(board.length, ROWS);
  assert.equal(board[ROWS - 1][0], null, 'the row with the gap is at the bottom now');
  assert.equal(board[ROWS - 1][1], 'idle');
  assert.equal(board[ROWS - 2][7], 'ok', 'the loose cell came down two rows');
  assert.ok(board[0].every((c) => c === null) && board[1].every((c) => c === null), 'empty rows on top');
  assert.equal(clearLines(emptyBoard()).cleared, 0);
});

test('score: 1 · 2 · 3 · 4 lines = 100 · 300 · 600 · 1000 × level', () => {
  assert.equal(lineScore(0, 1), 0);
  assert.equal(lineScore(1, 1), 100);
  assert.equal(lineScore(2, 1), 300);
  assert.equal(lineScore(3, 1), 600);
  assert.equal(lineScore(4, 1), 1000);
  assert.equal(lineScore(5, 1), 1000, '4 lines or more');
  assert.equal(lineScore(2, 3), 900);
  assert.equal(lineScore(4, 2), 2000);
});

test('level: one more every 10 lines; the drop interval 800 ms × 0.85 per level, at least 80 ms', () => {
  assert.equal(levelFor(0), 1);
  assert.equal(levelFor(9), 1);
  assert.equal(levelFor(10), 2);
  assert.equal(levelFor(19), 2);
  assert.equal(levelFor(20), 3);
  assert.equal(dropInterval(1), 800);
  assert.equal(dropInterval(2), 680);
  assert.equal(dropInterval(3), 578);
  assert.equal(dropInterval(15), 82);
  assert.equal(dropInterval(16), 80);
  assert.equal(dropInterval(40), 80);
  for (let l = 1; l < 20; l++) assert.ok(dropInterval(l + 1) <= dropInterval(l), `level ${l}`);
});

test('dropping 막대3 into a 3-deep well clears 3 lines: 600 points at level 1', () => {
  const b = emptyBoard();
  for (let y = ROWS - 3; y < ROWS; y++) b[y] = full([COLS - 1]);
  const bar = byId('i3');
  // standing 막대3: its cells are in the box's column 1 → x = COLS - 2 puts them in the last column
  const s = at(b, bar, 1, COLS - 2, 0, { next: byId('o4') });
  const d = hardDrop(s);
  assert.equal(d.lines, 3);
  assert.equal(d.score, 600);
  assert.equal(d.level, 1);
  assert.ok(d.board.every((r) => r.every((c) => c === null)), 'the board is empty again');
});

test('four lines at level 3 = 3000; crossing 30 lines raises the level after the score', () => {
  const b = emptyBoard();
  for (let y = ROWS - 4; y < ROWS; y++) b[y] = full([COLS - 1]);
  const bar = byId('i4');
  // standing 막대4: its cells are in the box's column 2
  const s = at(b, bar, 1, COLS - 3, 0, { next: byId('o4'), lines: 28, level: 3, score: 50 });
  const d = hardDrop(s);
  assert.equal(d.lines, 32);
  assert.equal(d.score, 50 + 3000, 'scored at the level the lines were cleared in');
  assert.equal(d.level, 4);
});

// ---------------------------------------------------------------- the bag (§1)

test('bag: each round of ten hands every piece once; the same seed gives the same order', () => {
  let st = { bag: [], seed: 12345 };
  const seq = [];
  for (let i = 0; i < 40; i++) {
    const d = drawKind(st);
    seq.push(d.kind);
    st = d;
  }
  for (let r = 0; r < 4; r++) {
    assert.deepEqual([...seq.slice(r * 10, r * 10 + 10)].sort((a, b) => a - b), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9], `round ${r}`);
  }
  let again = { bag: [], seed: 12345 };
  const seq2 = [];
  for (let i = 0; i < 40; i++) {
    const d = drawKind(again);
    seq2.push(d.kind);
    again = d;
  }
  assert.deepEqual(seq2, seq);
  let other = { bag: [], seed: 777 };
  const seq3 = [];
  for (let i = 0; i < 40; i++) {
    const d = drawKind(other);
    seq3.push(d.kind);
    other = d;
  }
  assert.notDeepEqual(seq3, seq, 'another seed, another order');
});

test('newGame: the first piece and the next card come from the seeded bag', () => {
  let st = { bag: [], seed: 99 };
  const a = drawKind(st);
  const b = drawKind(a);
  const g = newGame(99);
  assert.equal(g.piece.kind, a.kind);
  assert.equal(g.next, b.kind);
  assert.deepEqual(newGame(99), g);
  // the first piece starts in the middle of the top row
  const cells = pieceCells(g.piece.kind, g.piece.rot).map(([x, y]) => [x + g.piece.x, y + g.piece.y]);
  assert.equal(Math.min(...cells.map(([, y]) => y)), 0);
  const xs = cells.map(([x]) => x);
  assert.ok(Math.abs(Math.min(...xs) + Math.max(...xs) - (COLS - 1)) <= 2, 'about the middle');
});

// ---------------------------------------------------------------- states (§6 2)

test('states: ready → playing → paused → playing → over → playing', () => {
  const g = newGame(5);
  assert.equal(g.status, 'ready');
  assert.equal(g.score, 0);
  assert.equal(g.lines, 0);
  assert.equal(g.level, 1);
  assert.equal(pause(g).status, 'ready', 'nothing to pause before the start');
  const p = start(g);
  assert.equal(p.status, 'playing');
  const z = pause(p, 'blur');
  assert.equal(z.status, 'paused');
  assert.equal(z.pausedBy, 'blur');
  assert.equal(pause(z, 'alert').pausedBy, 'blur', 'paused stays paused, the first reason is kept');
  assert.deepEqual(move(z, 1), z, 'no moves while paused');
  assert.deepEqual(hardDrop(z), z);
  const r = resume(z);
  assert.equal(r.status, 'playing');
  assert.equal(r.pausedBy, null);
  // a full board: the next card has no room → over
  const b = emptyBoard();
  for (let y = 2; y < ROWS; y++) b[y] = full([y % COLS]);
  const o = hardDrop(at(b, byId('o4'), 0, 5, 0, { next: byId('o4') }));
  assert.equal(o.status, 'over');
  assert.equal(o.piece, null);
  assert.deepEqual(resume(o), o);
  assert.deepEqual(start(o), o);
  const again = restart(o, 3);
  assert.equal(again.status, 'playing');
  assert.equal(again.score, 0);
  assert.ok(again.board.every((row) => row.every((c) => c === null)));
});

test('applyAction: the keys of the plan table, and p is the only way back from a pause', () => {
  const g = newGame(8);
  assert.equal(applyAction(g, 'left').status, 'ready', 'moves do not start the game');
  assert.equal(applyAction(g, 'drop').status, 'playing', 'Space starts');
  assert.equal(applyAction(g, 'start').status, 'playing', 'Enter starts');
  const p = start(g);
  assert.equal(applyAction(p, 'left').piece.x, p.piece.x - 1);
  assert.equal(applyAction(p, 'right').piece.x, p.piece.x + 1);
  assert.equal(applyAction(p, 'down').piece.y, p.piece.y + 1);
  assert.equal(applyAction(p, 'cw').piece.rot, 1);
  assert.equal(applyAction(p, 'ccw').piece.rot, 3);
  assert.equal(applyAction(p, 'pause').status, 'paused');
  assert.equal(applyAction(p, 'pause').pausedBy, 'key');
  const auto = pause(p, 'hidden');
  for (const a of ['left', 'right', 'down', 'cw', 'ccw', 'drop', 'start', 'restart']) assert.equal(applyAction(auto, a).status, 'paused', a);
  assert.equal(applyAction(auto, 'pause').status, 'playing', 'p resumes');
  assert.equal(applyAction(p, 'restart').status, 'playing');
  assert.deepEqual(applyAction(p, 'restart'), p, 'r restarts only after the end');
});

test('frame: the board with the falling piece drawn in, no landing preview', () => {
  const sq = byId('o4');
  const s = at(emptyBoard(), sq, 0, 3, 2);
  const f = frame(s);
  assert.equal(f[2][3], 'idle');
  assert.equal(f[3][4], 'idle');
  const filled = f.flat().filter(Boolean).length;
  assert.equal(filled, 4, 'only the piece itself — nothing marks where it will land');
  assert.equal(s.board[2][3], null, 'the board itself is untouched');
});

// ---------------------------------------------------------------- keys (§3, M2 a)

const ev = (code, mods = {}) => ({ code, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, repeat: false, ...mods });

test('gameKey: arrows + letters, and h j k l too (M2 a)', () => {
  const app = () => false;
  const want = {
    ArrowLeft: 'left',
    KeyH: 'left',
    ArrowRight: 'right',
    KeyL: 'right',
    ArrowDown: 'down',
    KeyJ: 'down',
    ArrowUp: 'cw',
    KeyX: 'cw',
    KeyK: 'cw',
    KeyZ: 'ccw',
    Space: 'drop',
    KeyP: 'pause',
    KeyR: 'restart',
    Escape: 'close',
    Enter: 'start',
    NumpadEnter: 'start',
  };
  for (const [code, action] of Object.entries(want)) assert.equal(gameKey(ev(code), app), action, code);
  assert.equal(gameKey(ev('KeyK', { shiftKey: true }), app), 'ccw', 'Shift+k turns the other way');
  assert.equal(gameKey(ev('KeyQ'), app), '', 'other keys are swallowed');
  assert.equal(gameKey(ev('KeyA', { ctrlKey: true }), app), '', 'a Ctrl chord that is not the app’s is swallowed');
});

test('gameKey: app chords (Ctrl+Alt+…, F11) go to the app — null passes the key on', () => {
  const appKeys = new Set(['KeyI', 'F11']);
  const isApp = (e) => appKeys.has(e.code) && (e.code === 'F11' || (e.ctrlKey && e.altKey));
  assert.equal(gameKey(ev('KeyI', { ctrlKey: true, altKey: true }), isApp), null);
  assert.equal(gameKey(ev('F11'), isApp), null);
  // a plain game key wins even if the user bound it in the app
  assert.equal(gameKey(ev('KeyP'), () => true), 'pause');
});

test('gameKey: a held key repeats only moving (left · right · down)', () => {
  const app = () => false;
  for (const code of ['ArrowLeft', 'ArrowRight', 'ArrowDown', 'KeyH', 'KeyL', 'KeyJ']) assert.notEqual(gameKey(ev(code, { repeat: true }), app), '', code);
  for (const code of ['ArrowUp', 'KeyZ', 'Space', 'KeyP', 'KeyR', 'Escape']) assert.equal(gameKey(ev(code, { repeat: true }), app), '', code);
});

// ---------------------------------------------------------------- work signals (§4)

const leaf = (id) => ({ leaf: id });
function ws({ attention = [], asks = {} } = {}) {
  const tabs = {
    t1: { id: 't1', name: 'billing', layout: { split: 'horizontal', children: [leaf('p1'), leaf('p2')] }, asks: asks.t1 || [] },
    t2: { id: 't2', name: 'ops', layout: leaf('p3'), asks: asks.t2 || [] },
  };
  const panes = {
    p1: { id: 'p1', tab: 't1', name: 'a', attention: attention.includes('p1') },
    p2: { id: 'p2', tab: 't1', name: 'b', attention: attention.includes('p2') },
    p3: { id: 'p3', tab: 't2', name: 'c', attention: attention.includes('p3') },
  };
  return { groupLayout: leaf('g1'), groups: { g1: { id: 'g1', name: 'g', tabIds: ['t1', 't2'], activeTabId: 't1' } }, tabs, panes };
}
const ask = (id) => ({ id, reason: '물음', at: '2026-12-07T15:00:00+09:00', pane: 'p1', from: 'x' });
const item = (id, owner, state = 'new') => ({ id, ownerName: owner, state, created: '2026-12-07T15:00:00+09:00', read: false });

test('alertSignals: attention panes and decisions per tab, new and close-proposed inbox items per owner', () => {
  const s = alertSignals(ws({ attention: ['p1', 'p2'], asks: { t2: [ask('a1')] } }), [item('i1', 'billing'), item('i2', 'ops', 'close_proposed'), item('i3', 'ops', 'in_progress'), item('i4', 'ops', 'done')], null);
  assert.deepEqual(s, {
    'decision:t2': { name: 'ops', kind: 'decision', n: 1 },
    'attention:t1': { name: 'billing', kind: 'attention', n: 2 },
    'proposed:ops': { name: 'ops', kind: 'proposed', n: 1 },
    'inbox:billing': { name: 'billing', kind: 'inbox', n: 1 },
  });
  assert.deepEqual(alertSignals(null, null, null), {});
});

test('alertGrew: the first reading is the baseline; only a count that went up pauses the game', () => {
  const base = alertSignals(ws(), [], null);
  assert.equal(alertGrew(null, base), null, 'opening the game is not an alert');
  assert.equal(alertGrew(base, base), null);
  const asked = alertSignals(ws({ asks: { t1: [ask('a1')] } }), [], null);
  assert.deepEqual(alertGrew(base, asked), { name: 'billing', kind: 'decision', n: 1 });
  assert.equal(alertGrew(asked, base), null, 'answered: fewer is no alert');
  const flagged = alertSignals(ws({ attention: ['p3'] }), [], null);
  assert.deepEqual(alertGrew(base, flagged), { name: 'ops', kind: 'attention', n: 1 });
  const inbox = alertSignals(ws(), [item('i1', 'ops')], null);
  assert.deepEqual(alertGrew(base, inbox), { name: 'ops', kind: 'inbox', n: 1 });
  // one tab is answered while another asks: the total stays, the new one still counts
  const swap = alertSignals(ws({ asks: { t2: [ask('a2')] } }), [], null);
  assert.deepEqual(alertGrew(asked, swap), { name: 'ops', kind: 'decision', n: 1 });
  // two more decisions on the same tab
  const two = alertSignals(ws({ asks: { t1: [ask('a1'), ask('a2'), ask('a3')] } }), [], null);
  assert.deepEqual(alertGrew(asked, two), { name: 'billing', kind: 'decision', n: 2 });
});

test('alertLine: one line naming the tab, with how to leave', () => {
  assert.equal(alertLine({ name: 'billing', kind: 'decision', n: 1 }), 'billing 에 결정 1 · Esc 로 닫고 보기');
  assert.equal(alertLine({ name: 'ops', kind: 'attention', n: 2 }), 'ops 에 주의 2 · Esc 로 닫고 보기');
  assert.equal(alertLine({ name: 'ops', kind: 'inbox', n: 1 }), 'ops 에 인박스 새 항목 1 · Esc 로 닫고 보기');
  assert.equal(alertLine({ name: 'ops', kind: 'proposed', n: 1 }), 'ops 에 종료 제안 1 · Esc 로 닫고 보기');
  assert.equal(alertLine(null), '');
});

// ---------------------------------------------------------------- 집중근무 (M3 a)

test('focusBlocked: 집중근무 keeps the game shut; other modes and an unknown state do not', () => {
  assert.equal(focusBlocked({ mode: 'focus', since: '2026-12-07T15:00:00+09:00' }), true);
  assert.equal(focusBlocked({ mode: 'hold' }), false);
  assert.equal(focusBlocked({ mode: 'normal' }), false);
  assert.equal(focusBlocked(null), false);
  assert.equal(FOCUS_BLOCK_TEXT, '집중근무 중에는 쉬는 시간 게임을 열 수 없습니다');
});

// ---------------------------------------------------------------- best five (M4 a)

const sc = (score, at = '2026-12-07T15:00:00.000Z') => ({ score, lines: Math.floor(score / 100), level: 1, at });

test('mergeScores: the best five, highest first; an equal score keeps the older one ahead', () => {
  assert.equal(SCORES_KEY, 'agentboard.game.scores');
  assert.equal(MAX_SCORES, 5);
  let r = mergeScores([], sc(300));
  assert.deepEqual(r, { list: [sc(300)], rank: 0 });
  let list = [sc(900), sc(700), sc(500), sc(300), sc(100)];
  r = mergeScores(list, sc(600));
  assert.deepEqual(r.list.map((e) => e.score), [900, 700, 600, 500, 300]);
  assert.equal(r.rank, 2);
  r = mergeScores(list, sc(50));
  assert.deepEqual(r.list, list, 'not good enough: the list stays');
  assert.equal(r.rank, -1);
  r = mergeScores(list, sc(500, '2026-12-08T00:00:00.000Z'));
  assert.equal(r.rank, 3, 'after the older 500');
  assert.deepEqual(mergeScores(list, sc(0)), { list, rank: -1 }, 'a game with no points is not kept');
  assert.equal(list.length, 5, 'the input list is not changed');
});

test('parseScores: what localStorage holds, read safely', () => {
  assert.deepEqual(parseScores(null), []);
  assert.deepEqual(parseScores('not json'), []);
  assert.deepEqual(parseScores('{"a":1}'), []);
  const good = [sc(500), sc(900)];
  assert.deepEqual(parseScores(JSON.stringify([...good, { score: 'x' }, null, 5])), [sc(900), sc(500)]);
  const many = Array.from({ length: 8 }, (_, i) => sc((i + 1) * 100));
  assert.deepEqual(
    parseScores(JSON.stringify(many)).map((e) => e.score),
    [800, 700, 600, 500, 400],
  );
});

// ---------------------------------------------------------------- the overlay (game.js, P4)

const src = (rel) => readFileSync(new URL(`../../${rel}`, import.meta.url), 'utf8').replace(/\r\n/g, '\n');

test('keys while the game is open: game keys and stray chords are consumed, app chords reach the app', () => {
  // the game sits on the key router's modal stack like every overlay (overlays.js openPanel)
  const stack = createModalStack();
  const isApp = (e) => e.ctrlKey && e.altKey && e.code === 'KeyI';
  stack.push((e) => (gameKey(e, isApp) === null ? null : true));
  for (const e of [ev('KeyA'), ev('KeyJ'), ev('Space'), ev('Enter'), ev('Digit1'), ev('KeyV', { ctrlKey: true }), ev('KeyC', { ctrlKey: true }), ev('Tab')]) {
    assert.deepEqual(stack.handle(e), { handled: true, consumed: true }, `${e.code}: never reaches a terminal`);
  }
  assert.deepEqual(stack.handle(ev('KeyI', { ctrlKey: true, altKey: true })), { handled: false, consumed: false }, 'the app command runs');
});

test('game.js: opening drops the page selection, so IME / inserted text cannot reach a terminal underneath', () => {
  // 12-07 check (headless Chromium, CDP Input.insertText): with DOM focus on the game box the
  // selection stayed in xterm's helper area and the text went into its textarea (input event there)
  // — the PTY got it. With the selection removed nothing was inserted anywhere.
  const g = src('src/game.js');
  const open = g.slice(g.indexOf('export function openGame('));
  assert.ok(open.includes('    render();\n    box.focus({ preventScroll: true });\n    dropSelection();\n    return {'), 'the selection is dropped right after the box takes the focus');
  const keep = open.slice(open.indexOf('const keepFocus = (e) => {'));
  assert.ok(keep.slice(0, keep.indexOf('\n    };\n')).includes('dropSelection();'), 'and again whenever the focus is pulled back');
  assert.match(g, /const dropSelection = \(\) => \{\n {2}const sel = globalThis\.getSelection && globalThis\.getSelection\(\);\n {2}if \(sel && sel\.rangeCount\) sel\.removeAllRanges\(\);\n\};/);
});

test('game.js: the overlays.js frame, the key map, a timer, and pausing by itself', () => {
  const g = src('src/game.js');
  assert.match(g, /import \{ openPanel \} from '\.\/overlays\.js';/);
  assert.match(src('src/overlays.js'), /export function openPanel\(cls, build\)/);
  assert.match(g, /gameKey\(e, cfg\.isAppKey\)/);
  assert.match(g, /if \(action === null\) return null;/);
  assert.match(g, /requestAnimationFrame\(step\)/);
  assert.match(g, /window\.addEventListener\('blur', onBlur\)/);
  assert.match(g, /document\.addEventListener\('visibilitychange', onVisible\)/);
  assert.match(g, /pause\(s, 'alert'\)/);
  assert.ok(!/\bresume\(/.test(g), 'game.js never resumes by itself — only p (applyAction) does');
  assert.ok(!/Audio|\.play\(|<svg|<img/i.test(g), 'no sound, no logo picture');
  assert.ok(!/api\./.test(g), 'nothing goes to the backend');
  assert.match(g, /SCORES_KEY/);
});

test('style.css: the game colours are tokens in both themes, four card tones', () => {
  const css = src('src/style.css');
  const block = (sel) => {
    const i = css.indexOf(`${sel} {`);
    return css.slice(i, css.indexOf('}', i));
  };
  const names = ['--game-board', '--game-empty', '--game-veil'];
  for (const t of TONES) names.push(`--game-${t}`, `--game-${t}-fill`);
  for (const sel of [':root', ':root[data-theme="light"]']) {
    for (const n of names) assert.ok(block(sel).includes(`${n}:`), `${sel} ${n}`);
  }
  for (const t of TONES) {
    const rule = css.slice(css.indexOf(`.game-cell.t-${t} {`));
    assert.ok(rule.slice(0, rule.indexOf('}')).includes(`var(--game-${t}-fill)`), t);
  }
  assert.match(css, /\.game-grid \{[^}]*repeat\(12, var\(--game-cell\)\)/);
});

// ---------------------------------------------------------------- the palette and the app (P5)

const defaults = JSON.parse(src('src-tauri/defaults/keybindings.json'));
const paletteWs = () => ({
  groupLayout: leaf('g1'),
  groups: { g1: { id: 'g1', name: 'control', tabIds: ['t1'], activeTabId: 't1' } },
  tabs: { t1: { id: 't1', name: 'dispatcher', isDispatcher: true, layout: leaf('p1'), lastFocusedPaneId: 'p1', maximizedPaneId: null } },
  panes: { p1: { id: 'p1', tab: 't1', name: 'main' } },
  focus: { groupId: 'g1' },
  lastLocation: null,
  groupMaximized: null,
});

test('app.game: no default key (palette only), a pending id app.js registers, labelled 「쉬는 시간: 백로그」', () => {
  assert.ok(Object.hasOwn(defaults, 'app.game'), 'a config keybindings entry can bind it');
  assert.equal(defaults['app.game'], null);
  assert.ok(PENDING_IDS.includes('app.game'));
  assert.equal(commandLabel('app.game'), GAME_TITLE);
});

test('palette: one 「쉬는 시간: 백로그」 entry, found by 게임 · 휴식 · game too; none without a handler (remote)', () => {
  const bindings = Object.fromEntries(Object.entries(defaults).filter(([, v]) => v != null));
  const items = paletteItems(paletteWs(), { bindings, has: () => true });
  const game = items.filter((i) => i.action.id === 'app.game');
  assert.deepEqual(game, [{ label: '쉬는 시간: 백로그', keys: GAME_WORDS, action: { type: 'command', id: 'app.game' } }]);
  const texts = items.map(paletteSearchText);
  for (const q of ['쉬는 시간', '백로그', '게임', '휴식', 'game']) {
    assert.ok(fuzzyRank(texts, q).map((i) => items[i].action.id).includes('app.game'), q);
  }
  // a remote browser never registers the command: not listed
  assert.equal(paletteItems(paletteWs(), { bindings, has: (id) => id !== 'app.game' }).filter((i) => i.action.id === 'app.game').length, 0);
  // a key the user bound shows as its hint
  assert.deepEqual(paletteItems(paletteWs(), { bindings: { ...bindings, 'app.game': 'Ctrl+Alt+b' }, has: () => true }).filter((i) => i.action.id === 'app.game').map((i) => i.hint), ['Ctrl+Alt+b']);
});

test('app.js: registered on this PC only, blocked under 집중근무, fed the work signals, closed when 집중근무 starts', () => {
  const app = src('src/app.js');
  assert.ok(app.includes("if (!api.isRemote()) registerCommand('app.game', () => openBreakGame());"));
  const open = app.slice(app.indexOf('function openBreakGame()'));
  const body = open.slice(0, open.indexOf('\n}\n'));
  assert.ok(body.indexOf('focusBlocked(focusSync.state)') < body.indexOf('openGame('), 'the 집중근무 check comes first');
  assert.ok(body.includes('toast(FOCUS_BLOCK_TEXT'));
  assert.ok(body.includes('openGame({ signals: workSignals(current.workspace) })'), 'the signals at opening are the baseline');
  const chrome = app.slice(app.indexOf('function renderChrome(ws)'));
  assert.ok(chrome.slice(0, chrome.indexOf('\n}\n')).includes('if (gameOpen()) gameSignals(workSignals(ws));'));
  const sync = app.slice(app.indexOf('const focusSync = makeFocusSync('));
  assert.ok(sync.slice(0, sync.indexOf('\n});\n')).includes('if (focusBlocked(state) && gameOpen()) {'));
  assert.ok(app.includes('configureGame({ isAppKey: (e) => router.isAppKey(e) });'));
  assert.equal(FOCUS_CLOSED_TEXT, '집중근무가 시작되어 쉬는 시간 게임을 닫았습니다');
});
