// 쉬는 시간 게임 「백로그」 (plan 261207_블록낙하퍼즐): the rules, no DOM — game.js draws.
// Our own falling-block puzzle (plan §1): a 12 × 18 board, ten pieces of 3 to 5 cells handed out
// from a seeded bag, cells drawn as rounded to-do cards in four app tones; the side shows the next
// card and the score · lines · level only (no hold slot, no landing preview); no logo, no sound.
// Every move returns a new state; the board rows are copied only when they change.
// Unit-tested in Node (tests/js/game.test.mjs).
import { decisionsByTab } from './decision-logic.js';
import { inboxOpenCounts } from './dashboard-logic.js';

export const GAME_NAME = '백로그';
export const GAME_TITLE = `쉬는 시간: ${GAME_NAME}`;
export const COLS = 12;
export const ROWS = 18;

/** The four app tones a card can have: green · orange · blue · gray (`--game-<tone>` tokens). */
export const TONES = ['ok', 'warn', 'info', 'idle'];

/**
 * The ten pieces (plan §1 table). `cells` = [x, y] in a `size` × `size` box: turning happens inside
 * that box, so a piece keeps its place on the board while it turns.
 */
export const PIECES = [
  { id: 'i3', name: '막대3', size: 3, tone: 'info', cells: [[0, 1], [1, 1], [2, 1]] },
  { id: 'v3', name: '꺾쇠', size: 2, tone: 'warn', cells: [[0, 0], [1, 0], [1, 1]] },
  { id: 'i4', name: '막대4', size: 4, tone: 'ok', cells: [[0, 1], [1, 1], [2, 1], [3, 1]] },
  { id: 'o4', name: '네모', size: 2, tone: 'idle', cells: [[0, 0], [1, 0], [0, 1], [1, 1]] },
  { id: 't4', name: '티', size: 3, tone: 'info', cells: [[1, 0], [0, 1], [1, 1], [2, 1]] },
  { id: 'u5', name: '유', size: 3, tone: 'ok', cells: [[0, 0], [2, 0], [0, 1], [1, 1], [2, 1]] },
  { id: 't5', name: '긴티', size: 3, tone: 'warn', cells: [[0, 0], [1, 0], [2, 0], [1, 1], [1, 2]] },
  { id: 'x5', name: '열십', size: 3, tone: 'idle', cells: [[1, 0], [0, 1], [1, 1], [2, 1], [1, 2]] },
  { id: 'l5', name: '긴기역', size: 4, tone: 'ok', cells: [[1, 0], [1, 1], [1, 2], [1, 3], [2, 3]] },
  { id: 'p5', name: '피', size: 3, tone: 'warn', cells: [[0, 0], [1, 0], [0, 1], [1, 1], [0, 2]] },
];

/** Cells of piece `kind` (index into PIECES) after `rot` clockwise quarter turns (any integer). */
export function pieceCells(kind, rot) {
  const p = PIECES[kind];
  const n = p.size;
  const r = ((rot % 4) + 4) % 4;
  return p.cells.map(([x0, y0]) => {
    let x = x0;
    let y = y0;
    for (let i = 0; i < r; i++) [x, y] = [n - 1 - y, x];
    return [x, y];
  });
}

/** ROWS rows of COLS empty cells (null; a filled cell holds its tone). */
export function emptyBoard() {
  return Array.from({ length: ROWS }, () => Array(COLS).fill(null));
}

/** True when piece `kind` turned `rot` at (x, y) leaves the board or hits a filled cell. The rows
 * above the board are open (a piece may turn there right after it comes in). */
export function collides(board, kind, rot, x, y) {
  for (const [cx, cy] of pieceCells(kind, rot)) {
    const bx = cx + x;
    const by = cy + y;
    if (bx < 0 || bx >= COLS || by >= ROWS) return true;
    if (by >= 0 && board[by][bx] !== null) return true;
  }
  return false;
}

/** The board without its full rows, empty rows added on top: `{board, cleared}`. */
export function clearLines(board) {
  const kept = board.filter((row) => row.some((c) => c === null));
  const cleared = ROWS - kept.length;
  if (!cleared) return { board, cleared: 0 };
  return { board: [...Array.from({ length: cleared }, () => Array(COLS).fill(null)), ...kept], cleared };
}

const LINE_POINTS = [0, 100, 300, 600, 1000];

/** Points for clearing `n` lines at once at `level`: 100 · 300 · 600 · 1000 (4 or more) × level. */
export function lineScore(n, level) {
  return LINE_POINTS[Math.min(Math.max(n, 0), 4)] * level;
}

/** Level for the cleared lines so far: 1, one more every 10 lines. */
export function levelFor(lines) {
  return 1 + Math.floor(lines / 10);
}

/** Milliseconds between two steps down at `level`: 800 × 0.85 per level, never under 80. */
export function dropInterval(level) {
  return Math.max(80, Math.round(800 * 0.85 ** (level - 1)));
}

// ---------------------------------------------------------------- the bag

/** One step of a small seeded generator (mulberry32): `{seed, value}` with value in [0, 1). */
function rand(seed) {
  const a = (seed + 0x6d2b79f5) | 0;
  let t = a;
  t = Math.imul(t ^ (t >>> 15), t | 1);
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
  return { seed: a, value: ((t ^ (t >>> 14)) >>> 0) / 4294967296 };
}

/**
 * The next piece from the bag `{bag, seed}` → `{kind, bag, seed}`. An empty bag is refilled with
 * all ten pieces in a shuffled order, so each round of ten hands every piece once.
 */
export function drawKind({ bag, seed }) {
  let left = bag;
  let s = seed;
  if (!left.length) {
    const order = PIECES.map((_, i) => i);
    for (let i = order.length - 1; i > 0; i--) {
      const r = rand(s);
      s = r.seed;
      const j = Math.floor(r.value * (i + 1));
      [order[i], order[j]] = [order[j], order[i]];
    }
    left = order;
  }
  return { kind: left[0], bag: left.slice(1), seed: s };
}

/** Where a new piece comes in: about the middle, its top cell in the top row. */
function spawn(kind) {
  const p = PIECES[kind];
  const top = Math.min(...pieceCells(kind, 0).map(([, y]) => y));
  return { kind, rot: 0, x: Math.floor((COLS - p.size) / 2), y: -top };
}

// ---------------------------------------------------------------- states

/**
 * A new game, waiting for the start: `{status, board, piece, next, bag, seed, score, lines, level,
 * pausedBy}`. `status` = 'ready' | 'playing' | 'paused' | 'over'; `pausedBy` = 'key' | 'blur' |
 * 'hidden' | 'alert' while paused. `seed` (a number) makes the order of pieces repeatable.
 */
export function newGame(seed = Date.now()) {
  const a = drawKind({ bag: [], seed: seed >>> 0 });
  const b = drawKind(a);
  return {
    status: 'ready',
    board: emptyBoard(),
    piece: spawn(a.kind),
    next: b.kind,
    bag: b.bag,
    seed: b.seed,
    score: 0,
    lines: 0,
    level: 1,
    pausedBy: null,
  };
}

/** ready → playing. */
export function start(s) {
  return s.status === 'ready' ? { ...s, status: 'playing' } : s;
}

/** playing → paused (`reason`: 'key' · 'blur' · 'hidden' · 'alert'); a paused game keeps its first reason. */
export function pause(s, reason = 'key') {
  return s.status === 'playing' ? { ...s, status: 'paused', pausedBy: reason } : s;
}

/** paused → playing. Only the p key calls this: a game never goes on by itself. */
export function resume(s) {
  return s.status === 'paused' ? { ...s, status: 'playing', pausedBy: null } : s;
}

/** over → a new game, already playing. */
export function restart(s, seed = Date.now()) {
  return s.status === 'over' ? start(newGame(seed)) : s;
}

const playing = (s) => s.status === 'playing' && s.piece;

/** Left / right by `dx` when there is room. */
export function move(s, dx) {
  if (!playing(s)) return s;
  const p = s.piece;
  return collides(s.board, p.kind, p.rot, p.x + dx, p.y) ? s : { ...s, piece: { ...p, x: p.x + dx } };
}

/** Turn clockwise (`dir` 1) or the other way (-1); against a wall or a card the piece is pushed
 * one cell left, then one cell right, to fit. No room → no turn. */
export function rotate(s, dir) {
  if (!playing(s)) return s;
  const p = s.piece;
  const rot = (((p.rot + dir) % 4) + 4) % 4;
  for (const dx of [0, -1, 1]) {
    if (!collides(s.board, p.kind, rot, p.x + dx, p.y)) return { ...s, piece: { ...p, rot, x: p.x + dx } };
  }
  return s;
}

/** The piece becomes part of the board; full rows go; the next card comes in (no room → over). */
function lock(s) {
  const p = s.piece;
  const board = s.board.map((row) => row.slice());
  const tone = PIECES[p.kind].tone;
  let above = false;
  for (const [cx, cy] of pieceCells(p.kind, p.rot)) {
    const y = cy + p.y;
    if (y < 0) above = true;
    else board[y][cx + p.x] = tone;
  }
  if (above) return { ...s, board, piece: null, status: 'over', pausedBy: null };
  const { board: cleared, cleared: n } = clearLines(board);
  const lines = s.lines + n;
  const score = s.score + lineScore(n, s.level);
  const level = levelFor(lines);
  const piece = spawn(s.next);
  const d = drawKind(s);
  const out = { ...s, board: cleared, lines, score, level, piece, next: d.kind, bag: d.bag, seed: d.seed };
  if (collides(cleared, piece.kind, piece.rot, piece.x, piece.y)) return { ...out, piece: null, status: 'over', pausedBy: null };
  return out;
}

/** One row down; on the floor or a card it locks. */
export function softDrop(s) {
  if (!playing(s)) return s;
  const p = s.piece;
  if (!collides(s.board, p.kind, p.rot, p.x, p.y + 1)) return { ...s, piece: { ...p, y: p.y + 1 } };
  return lock(s);
}

/** Straight down as far as it goes, then lock. */
export function hardDrop(s) {
  if (!playing(s)) return s;
  const p = s.piece;
  let y = p.y;
  while (!collides(s.board, p.kind, p.rot, p.x, y + 1)) y++;
  return lock({ ...s, piece: { ...p, y } });
}

/** The timer's step (every dropInterval(level) ms while playing): the same as a soft drop. */
export function tick(s) {
  return softDrop(s);
}

/** What the board shows: a copy with the falling piece drawn in (nothing marks where it lands). */
export function frame(s) {
  const out = s.board.map((row) => row.slice());
  const p = s.piece;
  if (p) {
    const tone = PIECES[p.kind].tone;
    for (const [cx, cy] of pieceCells(p.kind, p.rot)) {
      const y = cy + p.y;
      if (y >= 0 && y < ROWS) out[y][cx + p.x] = tone;
    }
  }
  return out;
}

/**
 * One key's action (gameKey) on the state. Before the start Space / Enter start; while paused only
 * p (resume) acts — 'close' is game.js's. r starts again after the end only.
 */
export function applyAction(s, action) {
  if (s.status === 'ready') return action === 'drop' || action === 'start' ? start(s) : s;
  if (s.status === 'paused') return action === 'pause' ? resume(s) : s;
  if (s.status === 'over') return action === 'restart' ? restart(s) : s;
  switch (action) {
    case 'left':
      return move(s, -1);
    case 'right':
      return move(s, 1);
    case 'down':
      return softDrop(s);
    case 'cw':
      return rotate(s, 1);
    case 'ccw':
      return rotate(s, -1);
    case 'drop':
      return hardDrop(s);
    case 'pause':
      return pause(s, 'key');
    default:
      return s;
  }
}

// ---------------------------------------------------------------- keys (plan §3, M2 a)

const KEYS = {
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
const REPEATS = new Set(['left', 'right', 'down']);

/**
 * The game's action for a keydown (by `e.code`, so the Korean input mode does not matter), '' for
 * a key the game swallows (it never reaches a terminal), or null to pass the key on to the app —
 * an app chord (`isAppKey(e)`, e.g. Ctrl+Alt+… or F11) the game does not use. A held key repeats
 * only the moves (left · right · down).
 */
export function gameKey(e, isAppKey) {
  const mods = e.ctrlKey || e.altKey || e.metaKey;
  let action = mods ? undefined : KEYS[e.code];
  if (action === 'cw' && e.code === 'KeyK' && e.shiftKey) action = 'ccw';
  if (!action) return isAppKey(e) ? null : '';
  if (e.repeat && !REPEATS.has(action)) return '';
  return action;
}

// ---------------------------------------------------------------- work signals (plan §4)

const KIND_ORDER = ['decision', 'attention', 'proposed', 'inbox'];

/**
 * What the game watches while it is open, per tab: `{[key]: {name, kind, n}}` — attention panes
 * (`attention:<tabId>`), need_user decisions (`decision:<tabId>`, decisionsByTab under the focus
 * rule), and open inbox items by owner: new (`inbox:<owner>`) and close proposals
 * (`proposed:<owner>`). Only counts above zero are listed.
 */
export function alertSignals(ws, inboxItems, focus) {
  const out = {};
  const tabs = ws && ws.tabs ? ws.tabs : {};
  const nameOf = (tid) => (tabs[tid] && tabs[tid].name) || tid;
  for (const [tid, d] of Object.entries(decisionsByTab(ws, focus))) out[`decision:${tid}`] = { name: nameOf(tid), kind: 'decision', n: d.count };
  const flagged = {};
  for (const p of Object.values((ws && ws.panes) || {})) if (p && p.attention && tabs[p.tab]) flagged[p.tab] = (flagged[p.tab] || 0) + 1;
  for (const [tid, n] of Object.entries(flagged)) out[`attention:${tid}`] = { name: nameOf(tid), kind: 'attention', n };
  for (const [owner, c] of Object.entries(inboxOpenCounts(inboxItems, focus))) {
    if (c.closeProposed > 0) out[`proposed:${owner}`] = { name: owner, kind: 'proposed', n: c.closeProposed };
    if (c.new > 0) out[`inbox:${owner}`] = { name: owner, kind: 'inbox', n: c.new };
  }
  return out;
}

/**
 * Did something new come in between two readings of alertSignals? `{name, kind, n}` of the first
 * count that went up (decisions first, then attention, close proposals, new inbox items; `n` = by
 * how much), else null. The first reading (`prev` null) is the baseline: opening the game is no
 * alert, and fewer (an answer, a close) is none either.
 */
export function alertGrew(prev, next) {
  if (!prev || !next) return null;
  const grown = Object.entries(next)
    .map(([key, v]) => ({ ...v, n: v.n - ((prev[key] && prev[key].n) || 0) }))
    .filter((v) => v.n > 0);
  grown.sort((a, b) => KIND_ORDER.indexOf(a.kind) - KIND_ORDER.indexOf(b.kind));
  return grown.length ? { name: grown[0].name, kind: grown[0].kind, n: grown[0].n } : null;
}

const KIND_WORD = { decision: '결정', attention: '주의', proposed: '종료 제안', inbox: '인박스 새 항목' };

/** The one line over the board after an alert paused the game. */
export function alertLine(g) {
  return g ? `${g.name} 에 ${KIND_WORD[g.kind]} ${g.n} · Esc 로 닫고 보기` : '';
}

// ---------------------------------------------------------------- 집중근무 (plan §4, M3 a)

export const FOCUS_BLOCK_TEXT = '집중근무 중에는 쉬는 시간 게임을 열 수 없습니다';
/** The notice when 집중근무 starts while the game is open (it is closed). */
export const FOCUS_CLOSED_TEXT = '집중근무가 시작되어 쉬는 시간 게임을 닫았습니다';

/** True under 집중근무 (focus-logic state mode 'focus'): the game does not open, and closes. */
export function focusBlocked(focus) {
  return !!focus && focus.mode === 'focus';
}

// ---------------------------------------------------------------- best five (plan §5, M4 a)

/** localStorage key of this device's best scores. */
export const SCORES_KEY = 'agentboard.game.scores';
export const MAX_SCORES = 5;

const validScore = (e) =>
  !!e && typeof e === 'object' && [e.score, e.lines, e.level].every((v) => typeof v === 'number' && Number.isFinite(v) && v >= 0) && typeof e.at === 'string';

/**
 * `list` (best first) with `entry` `{score, lines, level, at}` put in: `{list, rank}` — the best
 * MAX_SCORES, `rank` = the entry's place or -1 when it is not among them. An equal score goes after
 * the older ones; a game without points is not kept. `list` itself is not changed.
 */
export function mergeScores(list, entry) {
  if (!validScore(entry) || entry.score <= 0) return { list, rank: -1 };
  const out = list.slice();
  let i = out.findIndex((e) => e.score < entry.score);
  if (i < 0) i = out.length;
  out.splice(i, 0, entry);
  const kept = out.slice(0, MAX_SCORES);
  return i < MAX_SCORES ? { list: kept, rank: i } : { list, rank: -1 };
}

/** The scores saved under SCORES_KEY (JSON text or null), best first; anything unreadable is dropped. */
export function parseScores(text) {
  let raw;
  try {
    raw = JSON.parse(text);
  } catch (_) {
    return [];
  }
  if (!Array.isArray(raw)) return [];
  return raw
    .filter(validScore)
    .map((e) => ({ score: e.score, lines: e.lines, level: e.level, at: e.at }))
    .sort((a, b) => b.score - a.score)
    .slice(0, MAX_SCORES);
}
