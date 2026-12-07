// 쉬는 시간 게임 「백로그」 (plan 261207_블록낙하퍼즐 §3·§4·§6 3): the overlay over the whole window —
// the board as a grid of card cells, the next card, score · lines · level and one key line. It
// owns the keyboard like the other overlays (no key reaches a terminal; app chords such as
// Ctrl+Alt+… pass to the app), steps on a requestAnimationFrame timer, and pauses by itself when
// the window is left (blur · visibilitychange) or new work comes in (alertGrew) — it goes on with
// p only. Nothing is sent to the backend. Rules in game-logic.js.
// No top-level DOM access (Node-importable).
import { openPanel } from './overlays.js';
import {
  GAME_TITLE,
  COLS,
  ROWS,
  PIECES,
  pieceCells,
  newGame,
  pause,
  tick,
  frame,
  applyAction,
  gameKey,
  dropInterval,
  alertGrew,
  alertLine,
  mergeScores,
  parseScores,
  SCORES_KEY,
} from './game-logic.js';

const cfg = {
  /** router.isAppKey(e): an app chord for the focused pane (passed on to the app). */
  isAppKey: () => false,
};

/** `{isAppKey(e)}` (set by app.js). */
export function configureGame(c) {
  Object.assign(cfg, c);
}

/** The key line under the board (plan §3, M2 a — h j k l are taken too). */
export const GAME_HELP = '←→ 옮기기 · ↓ 내리기 · ↑ / x 돌리기 · z 반대로 · Space 떨어뜨리기 · p 멈춤 · Esc 닫기';

const PAUSE_NOTE = { blur: '창을 떠나서 멈췄습니다', hidden: '창이 가려져서 멈췄습니다', alert: '새 일이 와서 멈췄습니다' };
const NEXT_BOX = 4; // the next card's grid: the widest piece is 4 cells

/**
 * Drop the page selection. Focusing the game box does not move it: it stays in xterm's helper area,
 * and text committed there (an IME, CDP Input.insertText) went into the terminal's textarea and the
 * PTY (12-07 check). With no selection that text has nowhere to go.
 */
const dropSelection = () => {
  const sel = globalThis.getSelection && globalThis.getSelection();
  if (sel && sel.rangeCount) sel.removeAllRanges();
};

let session = null; // {close(), signals(next)} while the game is open

export function gameOpen() {
  return session !== null;
}

/** Close the game if it is open (집중근무 started): it ends like Esc. */
export function closeGame() {
  if (session) session.close();
}

/** The work signals now (alertSignals) — the app calls this on every board / workspace / inbox
 * refresh. A count that went up pauses the game and says where in one line. */
export function gameSignals(next) {
  if (session) session.signals(next);
}

function storage() {
  try {
    return globalThis.localStorage || null;
  } catch (_) {
    return null;
  }
}

function loadScores() {
  try {
    const st = storage();
    return st ? parseScores(st.getItem(SCORES_KEY)) : [];
  } catch (_) {
    return [];
  }
}

/** Keep this game among this device's best five (M4 a): `{list, rank}`. */
function saveScore(s) {
  const r = mergeScores(loadScores(), { score: s.score, lines: s.lines, level: s.level, at: new Date().toISOString() });
  if (r.rank >= 0) {
    try {
      const st = storage();
      if (st) st.setItem(SCORES_KEY, JSON.stringify(r.list));
    } catch (_) {}
  }
  return r;
}

const pad = (n) => String(n).padStart(2, '0');
function whenText(at) {
  const d = new Date(at);
  return Number.isNaN(d.getTime()) ? '' : `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function h(tag, cls, text) {
  const el = document.createElement(tag);
  if (cls) el.className = cls;
  if (text != null) el.textContent = text;
  return el;
}

/**
 * Open the game (a new board, waiting for Space). `signals` = the work signals at opening, the
 * baseline for alertGrew. Resolves when it closes (Esc, closeGame, another overlay).
 */
export function openGame({ signals = null } = {}) {
  if (session) return Promise.resolve(null);
  return openPanel('game-box', (box, finish, onCleanup) => {
    let s = newGame();
    let prev = signals;
    let alert = '';
    let result = null; // {list, rank} once the game ended and the score was kept
    let saved = false;

    const head = h('div', 'game-head');
    const alertEl = h('div', 'game-alert');
    head.append(h('div', 'game-title', GAME_TITLE), alertEl);
    const well = h('div', 'game-well');
    const grid = h('div', 'game-grid');
    const cells = [];
    for (let i = 0; i < ROWS * COLS; i++) cells.push(grid.appendChild(h('div', 'game-cell')));
    const veil = h('div', 'game-veil');
    well.append(grid, veil);
    const side = h('div', 'game-side');
    const nextGrid = h('div', 'game-next');
    const nextCells = [];
    for (let i = 0; i < NEXT_BOX * NEXT_BOX; i++) nextCells.push(nextGrid.appendChild(h('div', 'game-cell')));
    const stat = (label) => {
      const row = h('div', 'game-stat');
      const v = h('span', 'game-stat-value', '0');
      row.append(h('span', 'game-stat-label', label), v);
      side.appendChild(row);
      return v;
    };
    side.append(h('div', 'game-stat-label', '다음'), nextGrid);
    const scoreEl = stat('점수');
    const linesEl = stat('줄');
    const levelEl = stat('단계');
    const main = h('div', 'game-main');
    main.append(well, side);
    box.append(head, main, h('div', 'game-help', GAME_HELP));

    const paintCell = (el, tone) => {
      const cls = tone ? `game-cell t-${tone}` : 'game-cell';
      if (el.className !== cls) el.className = cls;
    };
    const paintVeil = () => {
      veil.replaceChildren();
      veil.hidden = s.status === 'playing';
      if (s.status === 'ready') {
        veil.append(h('div', 'game-veil-title', 'Space: 시작'));
      } else if (s.status === 'paused') {
        veil.append(h('div', 'game-veil-title', '멈춤 — p: 이어 하기'));
        if (PAUSE_NOTE[s.pausedBy]) veil.append(h('div', 'game-veil-note', PAUSE_NOTE[s.pausedBy]));
      } else if (s.status === 'over') {
        veil.append(h('div', 'game-veil-title', `끝 — ${s.score}점`));
        const list = result ? result.list : loadScores();
        if (list.length) {
          const ol = h('ol', 'game-scores');
          list.forEach((e, i) => {
            const li = h('li', result && result.rank === i ? 'mine' : '', `${e.score}점 · ${e.lines}줄 · ${e.level}단계 · ${whenText(e.at)}`);
            ol.appendChild(li);
          });
          veil.append(h('div', 'game-veil-note', '이 기기 최고 기록'), ol);
        }
        veil.append(h('div', 'game-veil-note', 'r: 다시 · Esc: 닫기'));
      }
    };
    const render = () => {
      const f = frame(s);
      for (let y = 0; y < ROWS; y++) for (let x = 0; x < COLS; x++) paintCell(cells[y * COLS + x], f[y][x]);
      const kind = s.next;
      const nc = pieceCells(kind, 0);
      const minX = Math.min(...nc.map(([x]) => x));
      const minY = Math.min(...nc.map(([, y]) => y));
      const w = Math.max(...nc.map(([x]) => x)) - minX + 1;
      const hgt = Math.max(...nc.map(([, y]) => y)) - minY + 1;
      const ox = Math.floor((NEXT_BOX - w) / 2) - minX;
      const oy = Math.floor((NEXT_BOX - hgt) / 2) - minY;
      const on = new Set(nc.map(([x, y]) => (y + oy) * NEXT_BOX + x + ox));
      nextCells.forEach((el, i) => paintCell(el, on.has(i) ? PIECES[kind].tone : null));
      scoreEl.textContent = String(s.score);
      linesEl.textContent = String(s.lines);
      levelEl.textContent = String(s.level);
      alertEl.textContent = alert;
      alertEl.hidden = !alert;
      paintVeil();
    };
    const set = (next) => {
      if (next === s) return;
      const was = s.status;
      s = next;
      if (was === 'over' && s.status !== 'over') {
        // r: a new game
        result = null;
        saved = false;
      }
      if (was === 'paused' && s.status === 'playing') alert = ''; // seen: p went on
      if (was !== 'over' && s.status === 'over') {
        result = saveScore(s);
        saved = true;
      }
      render();
    };

    // timer: one step every dropInterval(level) ms while playing
    let raf = 0;
    let last = 0;
    let acc = 0;
    const step = (t) => {
      raf = requestAnimationFrame(step);
      const dt = last ? Math.min(t - last, 250) : 0;
      last = t;
      if (s.status !== 'playing') {
        acc = 0;
        return;
      }
      acc += dt;
      const iv = dropInterval(s.level);
      if (acc < iv) return;
      acc = Math.min(acc - iv, iv);
      set(tick(s));
    };
    raf = requestAnimationFrame(step);

    // pause by itself when the window is left
    const onBlur = () => set(pause(s, 'blur'));
    const onVisible = () => {
      if (document.hidden) set(pause(s, 'hidden'));
    };
    // DOM focus stays in the game: no key or IME text can reach a terminal underneath
    const keepFocus = (e) => {
      if (!box.contains(e.target)) {
        box.focus({ preventScroll: true });
        dropSelection();
      }
    };
    window.addEventListener('blur', onBlur);
    document.addEventListener('visibilitychange', onVisible);
    document.addEventListener('focusin', keepFocus, true);

    session = {
      close: () => finish(null),
      signals(next) {
        const g = alertGrew(prev, next);
        prev = next;
        if (!g) return;
        alert = alertLine(g);
        if (s.status === 'playing') set(pause(s, 'alert'));
        else render();
      },
    };
    onCleanup(() => {
      cancelAnimationFrame(raf);
      window.removeEventListener('blur', onBlur);
      document.removeEventListener('visibilitychange', onVisible);
      document.removeEventListener('focusin', keepFocus, true);
      // closing ends the game (plan §5): its score still counts
      if (!saved && (s.status === 'playing' || s.status === 'paused')) saveScore(s);
      session = null;
    });

    render();
    box.focus({ preventScroll: true });
    dropSelection();
    return {
      cancelValue: null,
      onKey(e) {
        if (document.activeElement !== box) box.focus({ preventScroll: true });
        const action = gameKey(e, cfg.isAppKey);
        if (action === null) return null; // an app chord: the app runs it
        if (action === 'close') finish(null);
        else if (action) set(applyAction(s, action));
        return true;
      },
    };
  });
}
