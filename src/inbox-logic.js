// Inbox applet pure logic (spec §5, Task 10): ordering, filtering, Korean labels, key → action,
// which actions an item allows. No DOM, no Tauri: unit-tested in Node. inbox.js draws.

const LABELS = { new: '새 항목', in_progress: '진행 중', close_proposed: '종료 제안됨', done: '완료' };

/** Korean label of an item state (unknown states are shown as is). */
export function stateLabel(state) {
  return LABELS[state] || String(state);
}

const ASK_KINDS = { question: '질문', approval: '승인' };

/**
 * The decision an item waits for (plan 261204 탭결정대기표시 §5.1): `{ask, kind}` — the
 * Manager's one-line `ask`, whitespace folded, and `kind` 'approval' or 'question' (askKind; an
 * unknown or missing one is a question) — or null: no ask, a blank one, or an item that is not
 * new / in_progress (a close proposal or done never waits). The tab bar's 「결정 N」 counts these.
 */
export function pendingAsk(it) {
  if (!it || typeof it !== 'object' || typeof it.ask !== 'string') return null;
  if (it.state !== 'new' && it.state !== 'in_progress') return null;
  const ask = it.ask.replace(/\s+/g, ' ').trim();
  if (!ask) return null;
  return { ask, kind: it.askKind === 'approval' ? 'approval' : 'question' };
}

/** 「질문」 / 「승인」 for a pendingAsk kind (anything else is a question). */
export function askKindLabel(kind) {
  return ASK_KINDS[kind] || ASK_KINDS.question;
}

const cmpDesc = (a, b) => (a < b ? 1 : a > b ? -1 : 0);

/**
 * New array: newest first by created time (then id) — nothing else (2026-12-02, inbox 3f1f: a new
 * item comes in on top and an item keeps its place: reading it, a note, a close proposal or a
 * state change never moves it; unread is shown bold, close proposals by their badge and bar).
 */
export function sortItems(items) {
  return [...(items || [])].sort((a, b) => cmpDesc(a.created || '', b.created || '') || cmpDesc(a.id || '', b.id || ''));
}

/** Items the list shows: done ones dropped while `hideDone`, then sorted. */
export function visibleItems(items, { hideDone = true } = {}) {
  return sortItems((items || []).filter((it) => !(hideDone && it.state === 'done')));
}

const KEYS = {
  KeyJ: 'down',
  ArrowDown: 'down',
  KeyK: 'up',
  ArrowUp: 'up',
  Enter: 'open',
  NumpadEnter: 'open',
  Escape: 'back',
  KeyI: 'todo',
  KeyS: 'save',
  KeyU: 'issue',
  KeyC: 'close',
  KeyD: 'delete',
  KeyH: 'toggleDone',
  Space: 'read',
};
const REPEATS = new Set(['down', 'up']);

/**
 * Applet action for a keydown (by `KeyboardEvent.code`, so the Korean layout works), or null.
 * Any Ctrl/Alt/Shift/Meta chord is not an applet key (app shortcuts stay with the key router);
 * IME composition is ignored; a held key repeats only j/k/↑/↓.
 */
export function keyAction(e) {
  if (!e || e.ctrlKey || e.altKey || e.shiftKey || e.metaKey || e.isComposing) return null;
  const a = KEYS[e.code] || null;
  if (a && e.repeat && !REPEATS.has(a)) return null;
  return a;
}

/**
 * Whether `action` is available for `item`: `close` (종료 — 직접 종료, 12-02: no close proposal
 * needed), todo (할일로) / save / issue for any item that is not done (`issue` also needs no
 * linked issue); delete (삭제) and read (읽음 on / off, Space) for any item.
 */
export function canDo(action, item) {
  if (!item) return false;
  const open = item.state !== 'done';
  switch (action) {
    case 'close':
      return open;
    case 'todo':
      return open && !item.ownerMissing;
    case 'save':
      return open;
    case 'issue':
      return open && !item.issue && !item.ownerMissing;
    case 'delete':
    case 'read':
      return true;
    default:
      return false;
  }
}

/** Selection after j/k: the neighbour of `selId` (clamped, no wrap); first item if gone. */
export function moveSelection(list, selId, delta) {
  if (!list || !list.length) return null;
  const i = list.findIndex((it) => it.id === selId);
  if (i < 0) return list[0].id;
  return list[Math.max(0, Math.min(list.length - 1, i + delta))].id;
}

/**
 * Keep `selId` when it is still listed; otherwise the item now at `prevIndex` (its old
 * position, clamped), or the first item without one. Null for an empty list.
 */
export function keepSelection(list, selId, prevIndex = 0) {
  if (!list || !list.length) return null;
  if (list.some((it) => it.id === selId)) return selId;
  const i = Math.max(0, Math.min(list.length - 1, Number.isInteger(prevIndex) ? prevIndex : 0));
  return list[i].id;
}

/**
 * Plain Tab / Shift+Tab inside the applet: swallowed so the browser's focus traversal cannot
 * move DOM focus into a neighbouring terminal (whose prompt would then receive j/i/c…).
 * Chords with Ctrl/Alt/Meta are left to the app key router.
 */
export function isFocusTrapKey(e) {
  return !!e && e.code === 'Tab' && !e.ctrlKey && !e.altKey && !e.metaKey;
}

/**
 * After a re-render replaced the applet's nodes: give focus back to the root when it was inside
 * before (`hadFocus`) and is now on `body`/nowhere — not when the user moved it elsewhere.
 */
export function focusLost(hadFocus, active, root, body) {
  if (!hadFocus) return false;
  if (!active || active === body) return true;
  return false;
}

const KEYS_ITEM = 'Space 읽음 · c 종료 · d 삭제 · i 할일로 · s 자료 · u 이슈';

/**
 * The head line's key hint (2026-12-02, 「memo 처럼」 like `memo-hint`): what the keys do in the
 * current view — the list, the detail (「Tab 파일」 only when the item has issue files to step
 * into) or the issue-file list. Same words as the README key table.
 */
export function inboxKeysHint({ view = 'list', fileMode = false, hasFiles = false } = {}) {
  if (view !== 'detail') return `j/k 이동 · Enter 열기 · ${KEYS_ITEM}`;
  if (fileMode) return 'j/k 이동 · Enter 문서 탭(.md) · Esc/Tab 나가기';
  return `j/k 스크롤 · Esc 목록 · ${KEYS_ITEM}${hasFiles ? ' · Tab 파일' : ''}`;
}

/** `s`: 'save' when the item has an issue folder, 'needIssue' when it must be requested first. */
export function saveStep(item) {
  if (!canDo('save', item)) return null;
  return item.issue ? 'save' : 'needIssue';
}

/** Paths typed/pasted one per line; surrounding quotes (Explorer "경로로 복사") removed. */
export function parsePaths(text) {
  const out = [];
  for (const raw of String(text ?? '').split(/\r?\n|\r/)) {
    let p = raw.trim();
    if (p.length >= 2 && ((p[0] === '"' && p.endsWith('"')) || (p[0] === "'" && p.endsWith("'")))) p = p.slice(1, -1).trim();
    if (p && !out.includes(p)) out.push(p);
  }
  return out;
}

const TIMELINE = {
  posted: '등록',
  note: '메모',
  instruction: '지시',
  todo_requested: '할일 추가 요청',
  todo: '할일',
  files_added: '자료 저장',
  issue_linked: '이슈 연결',
  issue_requested: '이슈 등록 요청',
  close_proposed: '종료 제안',
  reopened: '다시 진행',
  done: '완료',
  deleted: '삭제',
};

/** Korean label of a timeline entry kind (`{type, …}`). */
export function timelineLabel(kind) {
  const t = kind && kind.type;
  return TIMELINE[t] || String(t);
}

/**
 * Items whose owner tab no longer exists (R29: ownership is the tab name; `unknownOwners`
 * from inbox_list) get `ownerMissing: true` — copies, the input is not changed.
 */
export function markUnknownOwners(items, unknownOwners) {
  if (!Array.isArray(unknownOwners) || !unknownOwners.length) return items;
  const gone = new Set(unknownOwners);
  return items.map((it) => (gone.has(it.ownerName) ? { ...it, ownerMissing: true } : it));
}

/** 담당: the owner tab's name, or `담당 없음(이름)` when that tab is gone. */
export function ownerLabel(item) {
  return item.ownerMissing ? `담당 없음(${item.ownerName})` : item.ownerName;
}

/** `source` of items the dispatcher's todo_add made (Rust inbox::TODO_SOURCE). */
export const TODO_SOURCE = 'dispatcher — 사용자 지시(할일)';

/** 「할일로 (i)」 input: first line = 할일 제목 (empty → the item's title), the rest = 지시 ('' allowed). */
export function splitTodoInput(raw, itemTitle) {
  const lines = String(raw ?? '').split(/\r\n|\r|\n/);
  const first = (lines.shift() || '').trim();
  return { title: first || String(itemTitle ?? '').trim(), text: lines.join('\n').trim() };
}

/**
 * 「종료 (c)」 dialog. `endedTodos` = the item's unfinished todos the close also ends (todo-logic
 * todosEndedByConfirm — 0 when the policy is off, null when todo_list was unreadable). `state` =
 * the item's state: before a close proposal (new / in_progress) the second line says so (12-02).
 */
export function closeConfirmText(title, endedTodos, state) {
  const n = Number(endedTodos) || 0;
  const early = state === 'new' || state === 'in_progress' ? '종료 제안 전입니다 — 그래도 종료합니다.\n' : '';
  return `'${title}' 항목을 완료로 바꿀까요?\n${early}${n > 0 ? `끝나지 않은 할일 ${n}건도 완료됩니다.\n` : ''}담당 Manager에게 알립니다.`;
}

/**
 * 「삭제 (d)」 dialog (12-02: the record goes for good, no archive copy). `open` = the item is not
 * done — its todos leave too and the owner Manager is told.
 */
export function deleteConfirmText(title, open) {
  return (
    `'${title}' 항목을 삭제할까요?\n기록이 완전히 지워지고 되돌릴 수 없습니다.` +
    (open ? '\n연결된 할일도 함께 빠지고 담당 Manager에게 알립니다.' : '')
  );
}

/** 경로: how the item reached its owner. */
export function routeText(item) {
  if (item.source === 'app') return `앱 → ${ownerLabel(item)}`;
  if (item.source === TODO_SOURCE) return `dispatcher → ${ownerLabel(item)}`;
  return `handover → dispatcher → ${ownerLabel(item)}`;
}

/** `2026-10-25T14:03:07+09:00` → `10-25 14:03` (local time as stored). */
export function shortTime(at) {
  const m = /^\d{4}-(\d\d-\d\d)T(\d\d:\d\d)/.exec(String(at || ''));
  return m ? `${m[1]} ${m[2]}` : '';
}
