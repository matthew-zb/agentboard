// Paths written in terminal output → candidates for the preview pane (pure: no DOM, no xterm;
// unit-tested in Node). pathlink.js reads the xterm buffer, asks the backend which candidates
// are real files (`path_probe`), and turns those into links / the 「화면 경로」 list.
//
// Shapes handled (measured in Claude Code output, plan/261204_창분할_경로열기 §4): a bare file
// name (`plan.md`), relative (`docs/a.md`, `.\x.md`), absolute `C:\…` / `C:/…`, MSYS `/c/…`,
// Hangul anywhere in the path, a Hangul particle glued after it (`plan.md를` — Claude prints
// inline code without its backticks), wrapped in backticks / brackets / quotes / `**`, and a
// `:12` / `:12-20` / `:12:3` tail (dropped: no line jump).

/** Extension → viewer kind (docs.rs `view_kind`: md rendered, txt as is, images by bytes). */
export const VIEW_EXTS = {
  md: 'md',
  txt: 'txt',
  png: 'image',
  jpg: 'image',
  jpeg: 'image',
  gif: 'image',
  webp: 'image',
  bmp: 'image',
  ico: 'image',
  svg: 'image',
};

/** `'md' | 'txt' | 'image'` for a path by its extension, or null. */
export function viewKindOf(path) {
  const m = /\.([A-Za-z0-9]+)$/.exec(String(path ?? ''));
  return (m && VIEW_EXTS[m[1].toLowerCase()]) || null;
}

/** Most spellings one `path_probe` call answers (docs.rs PROBE_MAX). */
export const PROBE_MAX = 256;

/** Labels of the kinds (the 「화면 경로」 list hint). */
export const KIND_LABELS = { md: '문서', txt: '글', image: '그림' };

// an extension ends the path unless more name follows (`.mdx`, `.md5`, `.txt.bak`)
const EXT_RE = /\.(md|txt|png|jpe?g|gif|webp|bmp|ico|svg)(?![A-Za-z0-9_]|\.[A-Za-z0-9])/gi;
// `:12`, `:12-20`, `:12~20`, `:12:3` right after the extension
const TAIL_RE = /^:(\d+)(?:[-~]\d+)?(?::\d+)?/;
// characters a written path never contains: the backward scan stops there
const STOP = new Set(['`', '"', "'", '(', ')', '[', ']', '{', '}', '<', '>', '|', '*', ',', ';', '=', '!', '?', '「', '」', '『', '』', '“', '”', '‘', '’']);
const isStop = (c) => c === undefined || STOP.has(c) || /\s/.test(c);
const HANGUL = /[\u1100-\u11ff\u3130-\u318f\uac00-\ud7af]/;

/**
 * Candidates in `text` (one logical terminal line), in order: `{start, end, tries, line}` —
 * `start`/`end` = UTF-16 range of the link (end exclusive, the `:line` tail included), `tries`
 * = spellings to probe, widest first (a narrower one only when the widest has a leading `@`
 * or glued Hangul before an ASCII name, e.g. `파일plan.md`), `line` = the tail's line or null.
 * URLs (`https://…/a.md`) and `~/…` are skipped.
 */
export function findPaths(text) {
  const s = String(text ?? '');
  const out = [];
  EXT_RE.lastIndex = 0;
  let m;
  while ((m = EXT_RE.exec(s))) {
    const dot = m.index;
    const extEnd = dot + m[0].length;
    let start = dot;
    while (start > 0) {
      const c = s[start - 1];
      if (isStop(c)) break;
      if (c === ':') {
        // a drive (`C:\`, `C:/`) at the start of a word is part of the path; any other `:` ends it
        const d = s[start - 2];
        const sep = s[start] === '\\' || s[start] === '/';
        const wordStart = start - 2 === 0 || !/[A-Za-z0-9_]/.test(s[start - 3] ?? '');
        if (d && /[A-Za-z]/.test(d) && sep && wordStart) start -= 2;
        break;
      }
      start--;
    }
    if (start === dot) continue; // `.md` alone: no name
    const raw = s.slice(start, extEnd);
    if (raw.startsWith('//') || raw.startsWith('\\\\') || raw.startsWith('~')) continue; // URL, UNC, home
    const tail = TAIL_RE.exec(s.slice(extEnd));
    const tries = [raw];
    const add = (t) => {
      if (t && t !== raw && !tries.includes(t) && !t.startsWith('.' + m[1])) tries.push(t);
    };
    if (raw.startsWith('@')) add(raw.slice(1));
    const firstSep = raw.search(/[\\/]/);
    const head = firstSep < 0 ? raw : raw.slice(0, firstSep);
    // glued Hangul before an ASCII name: `파일plan.md` → also `plan.md`
    for (let i = head.length - 1; i > 0; i--) {
      if (HANGUL.test(head[i - 1]) && /[A-Za-z0-9_.]/.test(head[i])) {
        add(raw.slice(i));
        break;
      }
    }
    out.push({ start, end: extEnd + (tail ? tail[0].length : 0), tries, line: tail ? Number(tail[1]) : null });
  }
  return dropContained(out);
}

/** Drop a candidate whose range lies inside another's (`docs.md/inner.md` keeps the longer). */
function dropContained(list) {
  return list.filter((a, i) => !list.some((b, j) => j !== i && b.start <= a.start && a.end <= b.end && b.end - b.start > a.end - a.start));
}

/** Every spelling to probe for `found` (findPaths results), flattened in order, deduplicated. */
export function probeList(found) {
  const out = [];
  for (const f of found) for (const t of f.tries) if (!out.includes(t)) out.push(t);
  return out;
}

/**
 * Hit per candidate: the first of its `tries` the backend answered (`answers` = map spelling →
 * `{path, rel, kind}` | null). Same order as `found`; null when none is a real file.
 */
export function pickHits(found, answers) {
  return found.map((f) => {
    for (const t of f.tries) {
      const h = answers.get(t);
      if (h) return h;
    }
    return null;
  });
}

/**
 * One logical line from terminal rows: `rows` = `[{y, cells: [{chars, width}]}]` (a wrapped
 * row continues the one before). Returns `{text, pos}` where `pos[i] = {x, y, w}` is the cell
 * of UTF-16 unit `i` (both units of a surrogate pair point at the same cell). Width-0 cells (the
 * right half of a wide character) are skipped; an empty cell reads as a space.
 */
export function rowsToText(rows) {
  let text = '';
  const pos = [];
  for (const r of rows) {
    r.cells.forEach((c, x) => {
      if (!c || c.width === 0) return;
      const ch = c.chars || ' ';
      text += ch;
      for (let k = 0; k < ch.length; k++) pos.push({ x, y: r.y, w: c.width || 1 });
    });
  }
  return { text, pos };
}

/**
 * xterm link range (1-based, end inclusive) of candidate `f` in a line built by rowsToText.
 * Null when the range falls outside `pos`.
 */
export function cellRange(f, pos) {
  const a = pos[f.start];
  const b = pos[f.end - 1];
  if (!a || !b) return null;
  return { start: { x: a.x + 1, y: a.y + 1 }, end: { x: b.x + b.w, y: b.y + 1 } };
}

/**
 * Choices for the 「화면 경로」 list: `items` = `[{hit}]` in screen order (top to bottom),
 * newest (bottom) first, one per file. `{label: rel, hint: kind label, value: path}`.
 */
export function screenChoices(items) {
  const seen = new Set();
  const out = [];
  for (let i = items.length - 1; i >= 0; i--) {
    const h = items[i] && items[i].hit;
    if (!h || seen.has(h.path.toLowerCase())) continue;
    seen.add(h.path.toLowerCase());
    out.push({ label: h.rel, hint: KIND_LABELS[h.kind] || '', value: h.path });
  }
  return out;
}
