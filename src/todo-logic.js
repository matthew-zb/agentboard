// 할일 창 순수 로직 (spec docs/superpowers/specs/2026-11-30-agentboard-todo-design.md §6):
// 경과(Rust todo::elapsed_ms와 같은 식, 시작부터)·글자 형식·제목 머리 번호·등록 N일·목록 묶기
// (진행 → 보류 → 대기)와 카드의 진행 할일·머리줄·진행 메모·PR 줄이기·키(카드↔목록)·분 타이머·
// Enter 대상·완료 확인 정책, 할일 칸에서 상태 바꾸기(s/b/c 거르기·확인 문구·버튼·키 안내).
// 상태(2026-12-01 개편): 등록 = 대기. 진행·보류·완료는 dispatcher(사용자 말) 또는 할일 칸 s·b·c(12-02).
// 할일 쓰는 법(12-06): 담당 없는 「개인」 할일, 보류·재개는 알리지 않음, 진행을 끝내면 마지막 보류가 자동 재개.
// No DOM, no Tauri: unit-tested in Node. todo.js draws.
import { stateLabel } from './inbox-logic.js';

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

/** Calendar days between two instants on this machine's dates (DST-safe), never below 0. */
function dayDiff(fromMs, toMs) {
  const day = (v) => {
    const d = new Date(v);
    return Date.UTC(d.getFullYear(), d.getMonth(), d.getDate());
  };
  return Math.max(0, Math.round((day(toMs) - day(fromMs)) / 86400000));
}

/** 등록 `오늘` · `N일` (calendar days on this PC since `added`), `—` without a readable stamp. */
export function addedText(added, nowMs) {
  const at = ms(added);
  if (at == null) return '—';
  const n = dayDiff(at, nowMs);
  return n === 0 ? '오늘' : `${n}일`;
}

// `6. Keep` · `23) LCD` · `c54e-1. keep`: digits, or letters/digits joined by hyphens; then `.`/`)`,
// whitespace and the rest of the title (`1.5V 측정`, `OTA 정리` carry no number)
const TITLE_NO = /^\s*([0-9]+|[A-Za-z0-9]+(?:-[A-Za-z0-9]+)+)[.)]\s+(?=\S)/;

/** The head number of a title (`6번` = the user's 「6번 진행」) and the rest; `no` null without one. */
export function titleNumber(title) {
  const s = String(title ?? '');
  const m = TITLE_NO.exec(s);
  return m ? { no: m[1], rest: s.slice(m[0].length) } : { no: null, rest: s };
}

/**
 * Unfinished todos grouped 진행 → 보류 → 대기 (list order = priority inside a group; any other
 * state counts as 대기), done ones newest end first, the counts of the head line, and `current`:
 * the 진행 todo of the left card (one at a time; with bad data, the first in list order), or null.
 */
export function todoCards(todos) {
  const g = { active: [], held: [], waiting: [] };
  const done = [];
  for (const t of todos || []) {
    if (t.state === 'done') done.push(t);
    else (g[t.state] || g.waiting).push(t);
  }
  done.sort((a, b) => (ms(b.ended) ?? 0) - (ms(a.ended) ?? 0));
  const open = [...g.active, ...g.held, ...g.waiting];
  const counts = { open: open.length, active: g.active.length, held: g.held.length, waiting: g.waiting.length };
  return { current: g.active[0] || null, open, done, counts };
}

/** `할일 5 · 진행 1 · 대기 3 · 보류 1`; '' when nothing is unfinished (the empty text shows instead). */
export function todoHeadline(counts) {
  if (!counts || !counts.open) return '';
  return `할일 ${counts.open} · 진행 ${counts.active} · 대기 ${counts.waiting} · 보류 ${counts.held}`;
}

/** Rust todo_ops::CONFIRM_ENDS_TODOS 와 같이 바꾼다 (인박스 완료 확인창의 「할일 N건도 완료」). */
export const CONFIRM_ENDS_TODOS = true;

/** How many todos the inbox 완료 확인 of `itemId` also ends: its unfinished ones (대기 포함). */
export function todosEndedByConfirm(todos, itemId, endsTodos = CONFIRM_ENDS_TODOS) {
  if (!endsTodos || !Array.isArray(todos)) return 0;
  return todos.filter((t) => t && t.item === itemId && t.state !== 'done').length;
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

/**
 * The PR that `p` opens for a todo: the first PR link of the note shown for it — the newest note on
 * its inbox item written at or after `since` (the card: the todo's start; the list: null = any). Null
 * without one.
 */
export function prUrlOf(todo, item, since = todo && todo.started) {
  if (!todo) return null;
  const note = latestNote(item, since);
  const link = note && prSegments(note.text).find((s) => s.pr != null);
  return link ? link.url : null;
}

/** The owner shown for a todo added without one (Rust `Todo::is_personal`). */
export const PERSONAL = '개인';

/** A todo with no owner (empty or blank) is the user's own: no inbox item, nobody told. */
export const isPersonal = (todo) => !String((todo && todo.owner) ?? '').trim();

/** What the owner spots show: the owner, or 「개인」. */
export const todoOwner = (todo) => (isPersonal(todo) ? PERSONAL : String(todo.owner));

/** The toast of o on a personal todo (it has no inbox item to go to). */
export const NO_ITEM_TOAST = '개인 할일에는 인박스 항목이 없습니다';

const TODO_STATE = { waiting: '대기', active: '진행', held: '보류', done: '완료' };
/** Korean label of a todo state (any other state counts as 대기, as todoCards groups it). */
export const todoStateLabel = (state) => TODO_STATE[state] || TODO_STATE.waiting;

export const DETAIL_NO_TEXT = '없음 — 인박스 항목을 보세요';

/**
 * What the selected list line shows when it opens (K5): `지시` (the whole text, its lines kept),
 * `담당` (「개인」 without an owner), `상태`, `등록` (time only today), `시작` (once started), `인박스`
 * (title · state; the item gone → 찾을 수 없음(삭제됨), the inbox not read yet → 읽는 중…, a personal
 * todo → 없음(개인 할일)), and the item's newest progress note at any time (since = null: also
 * before the start — the same note whose PR `p` opens).
 */
export function todoDetail(todo, item, { today = '', itemsReady = true } = {}) {
  const text = String(todo.text ?? '').replace(/\s+$/, '');
  const lines = [
    { label: '지시', text: text.trim() ? text : DETAIL_NO_TEXT, wrap: true }, // the rest: one line each
    { label: '담당', text: todoOwner(todo) },
    { label: '상태', text: todoStateLabel(todo.state) },
    { label: '등록', text: clockText(todo.added, today) || '—' },
  ];
  const started = clockText(todo.started, today);
  if (started) lines.push({ label: '시작', text: started });
  const where = item
    ? `${item.title ?? ''} · ${stateLabel(item.state)}`
    : isPersonal(todo) ? '없음(개인 할일)' : itemsReady ? '찾을 수 없음(삭제됨)' : '읽는 중…';
  lines.push({ label: '인박스', text: where });
  return { lines, note: item ? latestNote(item, null) : null };
}

// j/k move in the list, h/l (←/→) pick the card or the list, Tab swaps them, p opens the PR, Enter
// opens in place, o goes to the inbox item; s/b/c start (or resume) / hold / finish a todo after a Y/N
// dialog — the same todo_ops rules as the dispatcher's todo_* (remove · move · add stay the dispatcher's)
const KEYS = {
  KeyJ: 'down', ArrowDown: 'down', KeyK: 'up', ArrowUp: 'up',
  KeyH: 'card', ArrowLeft: 'card', KeyL: 'list', ArrowRight: 'list', Tab: 'swap',
  Enter: 'open', NumpadEnter: 'open', KeyZ: 'toggleDone', KeyP: 'pr',
  KeyS: 'start', KeyB: 'hold', KeyC: 'done', KeyO: 'inbox',
};
const REPEATS = new Set(['down', 'up', 'card', 'list']);

/**
 * Applet key (by `code`, so the Korean layout works); chords (Alt+h/l = the app's pane focus,
 * Shift+Tab, …) and IME are not ours.
 */
export function todoKeyAction(e) {
  if (!e || e.ctrlKey || e.altKey || e.shiftKey || e.metaKey || e.isComposing) return null;
  const a = KEYS[e.code] || null;
  if (a && e.repeat && !REPEATS.has(a)) return null;
  return a;
}

// ---------------------------------------------------------------- changing a todo from the applet
// (plan 261202 할일목록_상태변경 §5~§9): checks before any IPC, the Y/N dialog text, buttons, key hints

/** `6번 『Keep-alive 점검』` or `『OTA 정리』` (a title without a head number). */
function todoName(todo) {
  const { no, rest } = titleNumber(todo.title);
  return no == null ? `『${rest}』` : `${no}번 『${rest}』`;
}

/**
 * Whether s / b / c (`action` = 'start' | 'hold' | 'done') may go on `todo` — judged from the list
 * on screen, no IPC. `{ok: true, call}` names the todo_change step ('start' from 대기, 'resume' from
 * 보류, 'hold', 'done'); `{ok: false, msg}` is the info toast and no dialog opens. `card`: the keys
 * are on the card side (its todo is the 진행 one, null without one). Core still decides (a race,
 * the owner Manager gone, …) and its refusal is toasted as it comes.
 */
export function todoActionCheck(todos, todo, action, { card = false } = {}) {
  if (!todo) return { ok: false, msg: card ? '진행 중인 할일이 없습니다 — 목록(l)에서 고르세요' : '고른 할일이 없습니다' };
  if (todo.state === 'done') return { ok: false, msg: '이미 완료된 할일입니다' };
  if (action === 'hold') return todo.state === 'active' ? { ok: true, call: 'hold' } : { ok: false, msg: '진행 중인 할일만 보류할 수 있습니다' };
  if (action === 'done') return { ok: true, call: 'done' };
  // start: one 진행 at a time
  if (todo.state === 'active') return { ok: false, msg: '이미 진행 중인 할일입니다' };
  const busy = (todos || []).find((t) => t && t.id !== todo.id && t.state === 'active');
  if (busy) {
    const { no } = titleNumber(busy.title);
    const who = no == null ? `『${busy.title ?? ''}』이` : `${no}번이`;
    return { ok: false, msg: `${who} 진행 중입니다 — 먼저 보류(b)하거나 완료(c)하세요` };
  }
  return { ok: true, call: todo.state === 'held' ? 'resume' : 'start' };
}

/** The second line of every dialog of a personal todo: nobody to tell, no inbox item. */
export const PERSONAL_LINE = '개인 할일 — 알릴 곳이 없습니다.';

/**
 * The Y/N dialog of `call` (from {@link todoActionCheck}): `6번 『제목』 — …?` and what happens, one
 * per line. Start and done tell the owner Manager; hold and resume tell nobody (2026-12-06 — the
 * user's own record, the Manager keeps working); a personal todo has nobody to tell.
 */
export function todoConfirmText(todo, call) {
  const head = `${todoName(todo)} — `;
  const ask = { start: '처리 시작할까요?', resume: '다시 진행할까요?', hold: '보류할까요?' }[call] || '완료할까요?';
  const early = call === 'done' && todoStateLabel(todo.state) === '대기' ? '시작 전인 할일입니다 — 그래도 완료합니다.\n' : '';
  if (isPersonal(todo)) return `${head}${ask}\n${early}${PERSONAL_LINE}`;
  const owner = `담당 Manager(${todo.owner ?? ''})`;
  if (call === 'start') return `${head}${ask}\n${owner}에게 보냅니다. 인박스 항목이 진행 중으로 바뀝니다.`;
  if (call === 'resume' || call === 'hold') return `${head}${ask}\n알리지 않습니다 — 기록만 바꾸고 ${owner}는 하던 일을 계속합니다.`;
  return `${head}${ask}\n${early}${owner}에게 알립니다. 인박스 항목은 그대로입니다(항목 종료는 인박스 c).`;
}

/**
 * The toast after c when the app brought a held todo back (`resumed` = its id, 자동 재개):
 * `6번을 이어서 진행합니다` · `『제목』을 이어서 진행합니다` (no head number) · `보류했던 할일을 이어서
 * 진행합니다` (not in `todos`, the list on screen).
 */
export function resumedToast(todos, id) {
  const t = (todos || []).find((x) => x && x.id === id);
  if (!t) return '보류했던 할일을 이어서 진행합니다';
  const { no, rest } = titleNumber(t.title);
  return `${no == null ? `『${rest}』` : `${no}번`}을 이어서 진행합니다`;
}

const BTN = { start: '진행 (s)', hold: '보류 (b)', done: '완료 (c)' };

/** The buttons under the card / an opened line: 대기·보류 진행+완료, 진행 보류+완료, 완료 none. */
export function todoButtons(todo) {
  if (!todo || todo.state === 'done') return [];
  const first = todo.state === 'active' ? 'hold' : 'start';
  return [first, 'done'].map((action) => ({ action, label: BTN[action] }));
}

const HINT_TAIL = 'Enter 펼침 · s 진행 · b 보류 · c 완료 · o 인박스 · p PR · z 완료 목록';

/** The head line's key hint (like the memo's), per side; anything but 'card' gets the list one. */
export function todoKeysHint(side) {
  return side === 'card' ? `l 목록 · ${HINT_TAIL}` : `h 카드 · j/k 고르기 · ${HINT_TAIL}`;
}

/**
 * Focus arrives from another pane: `active` (the DOM focus before the applet takes it) sits in a
 * `.pane` that is not the applet's own. Body / none (a dialog or the palette closed) and the
 * applet's own pane are not — the side must not jump then. Only `closest` is used.
 */
export function entersFromOtherPane(active, root) {
  const paneOf = (n) => (n && typeof n.closest === 'function' ? n.closest('.pane') : null);
  const from = paneOf(active);
  return !!from && from !== paneOf(root);
}

/** The info toast after todo_change succeeds, by call. */
export const DONE_TOAST = { start: '시작했습니다', resume: '다시 진행합니다', hold: '보류했습니다', done: '완료했습니다' };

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
