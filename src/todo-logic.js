// 할일 창 순수 로직 (spec docs/superpowers/specs/2026-11-30-agentboard-todo-design.md §6):
// 경과(Rust todo::elapsed_ms와 같은 식)·글자 형식·카드 묶기·진행 메모·PR 줄이기·키·분 타이머·
// Enter 대상. No DOM, no Tauri: unit-tested in Node. todo.js draws.

const MIN = 60000;
const ms = (iso) => {
  const t = Date.parse(iso || '');
  return Number.isFinite(t) ? t : null;
};
const p2 = (n) => String(n).padStart(2, '0');
const oneLine = (s) => String(s ?? '').split(/\s+/).filter(Boolean).join(' ');

/** 경과 = (ended | now) − started − heldMs − (held: now − heldSince), never below 0. */
export function elapsedMs(todo, nowMs) {
  const start = ms(todo && todo.started);
  if (start == null) return 0;
  const end = ms(todo.ended) ?? nowMs;
  const since = ms(todo.heldSince);
  const heldNow = todo.state === 'held' && since != null ? Math.max(0, nowMs - since) : 0;
  return Math.max(0, end - start - (Number(todo.heldMs) || 0) - heldNow);
}

/** `45분` · `2시간 05분` · `1일 3시간` (whole minutes). */
export function formatElapsed(v) {
  const m = Math.floor(Math.max(0, Number(v) || 0) / MIN);
  const d = Math.floor(m / 1440);
  const h = Math.floor((m % 1440) / 60);
  if (d >= 1) return `${d}일 ${h}시간`;
  if (h >= 1) return `${h}시간 ${p2(m % 60)}분`;
  return `${m % 60}분`;
}

/** This machine's local date `YYYY-MM-DD` (what 「오늘」 means). */
export function localYmd(nowMs) {
  const d = new Date(nowMs);
  return `${d.getFullYear()}-${p2(d.getMonth() + 1)}-${p2(d.getDate())}`;
}

/** Stored local time → `09:12` on `todayYmd`, `11-29 16:40` otherwise, '' when malformed. */
export function clockText(iso, todayYmd) {
  const m = /^(\d{4}-(\d\d-\d\d))T(\d\d:\d\d)/.exec(String(iso || ''));
  if (!m) return '';
  return m[1] === todayYmd ? m[3] : `${m[2]} ${m[3]}`;
}

const CIRCLED = [...'①②③④⑤⑥⑦⑧⑨⑩⑪⑫⑬⑭⑮⑯⑰⑱⑲⑳'];
/** Priority number as a circled digit (①…⑳), `(21)` past twenty. */
export function circled(n) {
  return n >= 1 && n <= CIRCLED.length ? CIRCLED[n - 1] : `(${n})`;
}

/** Open (active/held) todos in list order, numbered from 1; done ones, newest end first. */
export function todoCards(todos) {
  const open = [];
  const done = [];
  for (const t of todos || []) (t.state === 'done' ? done : open).push(t);
  done.sort((a, b) => (ms(b.ended) ?? 0) - (ms(a.ended) ?? 0));
  return { open: open.map((todo, i) => ({ todo, n: i + 1 })), done };
}

/**
 * The newest progress note (`inbox_note`, not an app note) on the todo's item written at or after
 * `started`, as one line — or null. The timeline is chronological.
 */
export function latestNote(item, started) {
  const since = ms(started);
  const tl = item && Array.isArray(item.timeline) ? item.timeline : [];
  for (let i = tl.length - 1; i >= 0; i--) {
    const e = tl[i];
    if (!e || !e.kind || e.kind.type !== 'note' || e.who === 'app') continue;
    const at = ms(e.at);
    if (since != null && (at == null || at < since)) return null;
    return { at: e.at, text: oneLine(e.text) };
  }
  return null;
}

const PR = /https?:\/\/[^\s]+?\/pull\/(\d+)(?:[/?#][^\s)\]]*)?/g;

/** Text around PR links: `{text}` pieces and `{pr, url}` links (shown as `PR #n`). */
export function prSegments(text) {
  const s = String(text ?? '');
  const out = [];
  let last = 0;
  for (const m of s.matchAll(PR)) {
    if (m.index > last) out.push({ text: s.slice(last, m.index) });
    out.push({ pr: m[1], url: m[0] });
    last = m.index + m[0].length;
  }
  if (last < s.length) out.push({ text: s.slice(last) });
  return out;
}

const KEYS = { KeyJ: 'down', ArrowDown: 'down', KeyK: 'up', ArrowUp: 'up', Enter: 'open', NumpadEnter: 'open', KeyZ: 'toggleDone' };
const REPEATS = new Set(['down', 'up']);

/** Applet key (by `code`, so the Korean layout works); chords and IME are not ours. */
export function todoKeyAction(e) {
  if (!e || e.ctrlKey || e.altKey || e.shiftKey || e.metaKey || e.isComposing) return null;
  const a = KEYS[e.code] || null;
  if (a && e.repeat && !REPEATS.has(a)) return null;
  return a;
}

/** Delay to the next whole minute (60000 exactly on the minute). */
export function msToNextMinute(nowMs) {
  return MIN - (((nowMs % MIN) + MIN) % MIN);
}

/** SetFocus to the inbox applet in `fromPane`'s tab (else any inbox applet), or null. */
export function inboxJumpCommand(ws, fromPane) {
  if (!ws || !ws.panes) return null;
  const isInbox = (p) => p && p.kind && p.kind.type === 'applet' && p.kind.kind === 'inbox';
  const inboxes = Object.values(ws.panes).filter(isInbox);
  const from = ws.panes[fromPane];
  const p = (from && inboxes.find((x) => x.tab === from.tab)) || inboxes[0];
  if (!p) return null;
  const g = Object.values(ws.groups || {}).find((x) => (x.tabIds || []).includes(p.tab));
  return g ? { type: 'setFocus', group: g.id, tab: p.tab, pane: p.id } : null;
}
