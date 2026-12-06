// Paths in a terminal → links (Ctrl+click) and the 「화면 경로」 list (`pane.openPath`, Alt+e).
// The xterm side of pathlink-logic.js: reads buffer rows, asks the backend which candidates are
// files the preview can show (`path_probe`, cached briefly) and hands the chosen path to the app
// (OpenPathSplit). Never writes to the PTY. Only real files become links (no dead links).
import * as api from './api.js';
import { findPaths, probeList, pickHits, rowsToText, cellRange, screenChoices, PROBE_MAX } from './pathlink-logic.js';

/** How long a probe answer is reused (a file created meanwhile shows up after this). */
const CACHE_MS = 10_000;
/** Most rows one logical (wrapped) line is read across. */
const MAX_ROWS = 8;
const LINK_TITLE = 'Ctrl+클릭: 옆 미리 보기로 열기 · Alt+e: 화면 경로 목록';

const cache = new Map(); // `${paneId}\0${spelling}` → {hit, at}

/** Map spelling → hit | null for `spellings` in pane `paneId` (cache first, then the backend). */
async function probe(paneId, spellings) {
  const now = Date.now();
  const answers = new Map();
  const ask = [];
  for (const s of spellings) {
    const c = cache.get(`${paneId}\0${s}`);
    if (c && now - c.at < CACHE_MS) answers.set(s, c.hit);
    else ask.push(s);
  }
  if (cache.size > 4000) cache.clear();
  for (let i = 0; i < ask.length; i += PROBE_MAX) {
    const part = ask.slice(i, i + PROBE_MAX);
    let got = null;
    try {
      got = await api.pathProbe(paneId, part);
    } catch (_) {
      got = null; // not cached: asked again next time
    }
    part.forEach((s, k) => {
      const hit = (got && got[k]) || null;
      answers.set(s, hit);
      if (got) cache.set(`${paneId}\0${s}`, { hit, at: Date.now() });
    });
  }
  return answers;
}

function readRow(buf, y, cols) {
  const line = buf.getLine(y);
  const cells = [];
  for (let x = 0; x < cols; x++) {
    const c = line.getCell(x);
    cells.push(c ? { chars: c.getChars(), width: c.getWidth() } : null);
  }
  return { y, cells };
}

/** Rows of the logical line through buffer row `y` (0-based): wrapped rows joined. */
function logicalRows(term, y) {
  const buf = term.buffer.active;
  let top = y;
  while (top > 0 && y - top < MAX_ROWS && buf.getLine(top) && buf.getLine(top).isWrapped) top--;
  const rows = [];
  for (let r = top; r < buf.length && rows.length < MAX_ROWS; r++) {
    const line = buf.getLine(r);
    if (!line || (r > top && !line.isWrapped)) break;
    rows.push(readRow(buf, r, term.cols));
  }
  return rows;
}

/**
 * Register the path link provider on `term` (pane `paneId`). `open(path)` gets the absolute
 * path of a Ctrl+clicked link. Returns xterm's disposable (disposed with the terminal anyway).
 */
export function registerPathLinks(term, paneId, open) {
  return term.registerLinkProvider({
    provideLinks(lineNo, callback) {
      let found, text, pos;
      try {
        ({ text, pos } = rowsToText(logicalRows(term, lineNo - 1)));
        found = findPaths(text);
      } catch (_) {
        found = [];
      }
      if (!found.length) {
        callback(undefined);
        return;
      }
      probe(paneId, probeList(found)).then(
        (answers) => {
          const links = [];
          pickHits(found, answers).forEach((hit, i) => {
            const range = hit && cellRange(found[i], pos);
            if (!range || range.start.y > lineNo || range.end.y < lineNo) return;
            links.push({
              range,
              text: text.slice(found[i].start, found[i].end),
              decorations: { pointerCursor: true, underline: true },
              activate(ev) {
                if (ev && (ev.ctrlKey || ev.metaKey)) open(hit.path); // a plain click selects text
              },
              hover() {
                if (term.element) term.element.title = LINK_TITLE;
              },
              leave() {
                if (term.element) term.element.removeAttribute('title');
              },
            });
          });
          callback(links.length ? links : undefined);
        },
        () => callback(undefined),
      );
    },
  });
}

/**
 * The 「화면 경로」 list of `term` (pane `paneId`): files the preview can show among the paths in
 * the visible rows, newest (bottom) first, one per file — `[{label, hint, value: path}]`.
 */
export async function screenPaths(term, paneId) {
  const buf = term.buffer.active;
  const bottom = buf.viewportY + term.rows - 1;
  const found = [];
  let y = buf.viewportY;
  while (y <= bottom && y < buf.length) {
    const rows = logicalRows(term, y);
    if (!rows.length) break;
    found.push(...findPaths(rowsToText(rows).text));
    y = rows[rows.length - 1].y + 1;
  }
  if (!found.length) return [];
  const answers = await probe(paneId, probeList(found));
  return screenChoices(pickHits(found, answers).map((hit) => ({ hit })));
}
