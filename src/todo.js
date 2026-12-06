// 할일 창 (spec 2026-11-30 todo design §6, 2차 개편 contract §11.2, plan 261202 할일목록_상태변경).
// 상태(대기 → 진행 ⇄ 보류 → 완료)는 dispatcher(MCP todo_*, 사용자 말) 또는 이 창의 s·b·c·버튼으로
// 바뀐다 — 확인창(Y만) 뒤 todo_change, 규칙·알림은 todo_* 와 같다(빼기·순서·추가·초기화는 dispatcher만).
// 머리줄 `할일 N · 진행 · 대기 · 보류` + 오른쪽 키 안내, 그 아래 좌우 반: 왼쪽 카드 = 진행 중인 할일
// 하나(경과는 매 분, 상태 버튼), 오른쪽 목록 = 전체 한 줄씩(진행 → 보류 → 대기(흐림) → 완료 접기).
// 칸이 좁으면(< 520px) style.css 의 container query 가 위아래로 쌓는다(JS 분기 없음).
// Mounted by pane.js into an applet pane `{type:'applet', kind:'todo'}` (dispatcher 오른쪽 열,
// 인박스와 메모 사이). todo_list를 todo-changed 때, 진행 메모용 인박스 항목을 inbox-changed 때
// 다시 읽고, 경과 글자는 매 분 정각 타이머로만 고친다(파일·IPC 없음). 키는 애플릿 요소에서
// (bubble, 수식키 없는 것만): 앱 단축키(Alt+h/l 등)가 먼저. 들어오면 목록 쪽. h/← 카드, l/→ 목록,
// Tab 카드↔목록, 목록에서 j/k·↑/↓ 고르기, Enter 그 자리 펼침(카드 쪽이면 목록의 진행 줄을 펼침),
// o 카드의 진행 할일 / 고른 줄의 인박스 항목으로, s 진행(재개)·b 보류·c 완료, z 완료 접기/펴기,
// p 카드·고른 줄의 PR 을 브라우저로(없으면 안내).
// 모든 글자는 textContent로만 넣는다(제목·메모는 Manager가 쓴 글 — innerHTML 금지).
// No top-level DOM access (Node-importable): buildTodo takes a `doc` and is unit-tested in Node.
import * as api from './api.js';
import {
  todoCards,
  elapsedMs,
  formatElapsed,
  clockText,
  localYmd,
  titleNumber,
  addedText,
  todoHeadline,
  latestNote,
  prSegments,
  prUrlOf,
  todoDetail,
  todoKeyAction,
  msToNextMinute,
  todoActionCheck,
  todoConfirmText,
  todoButtons,
  todoKeysHint,
  entersFromOtherPane,
  DONE_TOAST,
  todoOwner,
  isPersonal,
  resumedToast,
  NO_ITEM_TOAST,
} from './todo-logic.js';
import { moveSelection, keepSelection, isFocusTrapKey, focusLost } from './inbox-logic.js';

export const TODO_EMPTY = '할일 없음 — dispatcher에게 말하면 추가합니다';
export const TODO_CARD_EMPTY = '진행 중인 할일 없음 — 목록에서 고르고 s, 또는 dispatcher에게 「N번 처리 시작」';

const deps = {
  openItem: () => {}, // (itemId, fromPane): app.js focuses the inbox applet and opens the item
  openUrl: () => {}, // (url): system browser
  toast: (m) => console.error('[agentboard]', m),
  confirm: async () => false, // (msg, {enterYes}): app.js Y/N dialog → bool
  change: (id, action) => api.todoChange(id, action), // todo_change: {warning, resumed}, rejects with the refusal
};

/** `{openItem(itemId, fromPane), openUrl(url), toast(msg, kind?), confirm(msg, opts)}` (app.js). */
export function configureTodo(d) {
  Object.assign(deps, d);
}

// ---------------------------------------------------------------- DOM builder (pure-ish)

function el(doc, tag, cls, text) {
  const e = doc.createElement(tag);
  if (cls) e.classList.add(...cls.split(' ').filter(Boolean));
  if (text != null) e.textContent = text;
  return e;
}

/** The elapsed text of the card: `2시간 05분` (the minute timer rewrites it; held: `… (멈춤)`). */
function elapsedText(todo, nowMs) {
  return formatElapsed(elapsedMs(todo, nowMs)) + (todo.state === 'held' ? ' (멈춤)' : '');
}

/** `6번` in its own (larger) span, or nothing for a title without a head number. */
function numberSpan(doc, no) {
  return no == null ? [] : [el(doc, 'span', 'todo-no', `${no}번`)];
}

/**
 * The state buttons of a todo ({@link todoButtons}): `button.todo-btn` with `data-action`
 * (start | hold | done), tabIndex -1 (the keys stay letter keys); nothing for a done one.
 */
function buttonRow(doc, todo) {
  const btns = todoButtons(todo);
  if (!btns.length) return [];
  const row = el(doc, 'div', 'todo-btns');
  for (const { action, label } of btns) {
    const b = el(doc, 'button', 'todo-btn', label);
    b.type = 'button';
    b.tabIndex = -1;
    b.dataset.action = action;
    row.appendChild(b);
  }
  return [row];
}

/** The card: head (▶ 진행 · 번호 · 종료 제안 · 담당), title, 시작 · 경과, ↳ the latest note, buttons. */
function runningCard(doc, todo, { items, nowMs, today }) {
  const card = el(doc, 'div', 'todo-card active');
  card.dataset.id = todo.id;
  const { no, rest } = titleNumber(todo.title);
  const item = items && items[todo.item];
  // ▶ 진행 · 6번 · 종료 제안 … 담당
  const head = el(doc, 'div', 'todo-head');
  head.append(el(doc, 'span', 'todo-state', '▶ 진행'), ...numberSpan(doc, no));
  if (item && item.state === 'close_proposed') head.appendChild(el(doc, 'span', 'todo-close', '종료 제안'));
  head.appendChild(el(doc, 'span', 'todo-owner', todoOwner(todo)));
  // 제목 without its number (the whole title on hover)
  const title = el(doc, 'div', 'todo-title', rest);
  title.title = String(todo.title ?? '');
  // 시작 09:12 · 경과 2시간 05분
  const time = el(doc, 'div', 'todo-time');
  const elapsed = el(doc, 'span', 'todo-elapsed', elapsedText(todo, nowMs));
  elapsed.dataset.id = todo.id;
  time.append(doc.createTextNode(`시작 ${clockText(todo.started, today)} · 경과 `), elapsed);
  card.append(head, title, time);
  // ↳ 10:30 the owner Manager's latest progress note since the todo started (PR links shortened)
  const note = latestNote(item, todo.started);
  if (note) card.appendChild(noteLine(doc, note, today));
  card.append(...buttonRow(doc, todo));
  return card;
}

/** `↳ 10:30 text` with PR links shortened to `PR #n` (mousedown or p opens the browser). */
function noteLine(doc, note, today) {
  const line = el(doc, 'div', 'todo-note');
  line.appendChild(doc.createTextNode(`↳ ${clockText(note.at, today)} `));
  for (const s of prSegments(note.text)) {
    if (s.pr == null) {
      line.appendChild(el(doc, 'span', '', s.text));
      continue;
    }
    const a = el(doc, 'a', 'todo-pr', `PR #${s.pr}`);
    a.dataset.url = s.url; // no href: the WebView never navigates, mousedown opens the browser
    a.title = `${s.url} (p)`;
    line.appendChild(a);
  }
  return line;
}

/** The opened line's details (K5): label · value lines (지시 wraps; the rest one line, whole on hover), the ↳ note, the buttons. */
function detailBox(doc, detail, today, todo) {
  const box = el(doc, 'div', 'todo-detail');
  for (const l of detail.lines) {
    const r = el(doc, 'div', l.wrap ? 'todo-dl wrap' : 'todo-dl');
    const v = el(doc, 'span', 'todo-dtext', l.text);
    v.title = l.text;
    r.append(el(doc, 'span', 'todo-dlabel', l.label), v);
    box.appendChild(r);
  }
  if (detail.note) box.appendChild(noteLine(doc, detail.note, today));
  box.append(...buttonRow(doc, todo));
  return box;
}

const ROW_ICON = { active: '▶', held: '⏸', waiting: '○', done: '✅' };

/** What follows `번호 제목` on a list line: `· 담당` (「개인」 without one) and the state's own part. */
function rowTail(todo, kind, { nowMs, today }) {
  const owner = ` · ${todoOwner(todo)}`;
  if (kind === 'active') return owner;
  if (kind === 'held') return `${owner} · 보류`;
  if (kind === 'waiting') return `${owner} · 등록 ${addedText(todo.added, nowMs)}`;
  // 완료: 걸린 시간 (— = never started) · 10:40 끝
  const end = clockText(todo.ended, today);
  const took = Number.isFinite(Date.parse(todo.started || '')) ? formatElapsed(elapsedMs(todo, nowMs)) : '—';
  return `${owner} · 걸린 시간 ${took}${end ? ` · ${end} 끝` : ''}`;
}

/**
 * One list line: `▶ 6번 제목 · 담당` · `⏸ … · 담당 · 보류` · `○ … · 담당 · 등록 오늘|N일` (dimmed) ·
 * `✅ … · 담당 · 걸린 시간 … · 10:40 끝`; an unfinished one whose inbox item is close_proposed gets
 * ` · 종료 제안` (warn, like the card) before the owner. No note, no timer; hover = the line with the
 * whole title. The selected line while the list has the keys opens in place (K5, `open`; unless
 * folded with Enter — `opened` false): the line in `.todo-line`, then `.todo-detail`
 * ({@link todoDetail}) with the state buttons.
 */
function listRow(doc, todo, { items, selected, nowMs, today, focus, itemsReady, opened }) {
  const kind = Object.hasOwn(ROW_ICON, todo.state) ? todo.state : 'waiting'; // as todoCards groups
  const row = el(doc, 'div', `todo-row ${kind}`);
  row.classList.toggle('sel', todo.id === selected);
  row.dataset.id = todo.id;
  const { no, rest } = titleNumber(todo.title);
  const tail = rowTail(todo, kind, { nowMs, today });
  const item = items && items[todo.item];
  const proposed = kind !== 'done' && !!item && item.state === 'close_proposed';
  const mark = proposed ? [' · ', el(doc, 'span', 'todo-close', '종료 제안')] : [];
  const parts = [`${ROW_ICON[kind]} `, ...numberSpan(doc, no), `${no == null ? '' : ' '}${rest}`, ...mark, tail];
  const hover = `${ROW_ICON[kind]} ${todo.title ?? ''}${proposed ? ' · 종료 제안' : ''}${tail}`;
  if (focus !== 'list' || todo.id !== selected || !opened) {
    row.append(...parts);
    row.title = hover;
    return row;
  }
  row.classList.add('open');
  const line = el(doc, 'div', 'todo-line');
  line.append(...parts);
  line.title = hover;
  row.append(line, detailBox(doc, todoDetail(todo, item, { today, itemsReady }), today, todo));
  return row;
}

/**
 * The todo view: `할일 없음 …` alone while there is no todo at all; else the head line — the
 * counts `할일 N · 진행 a · 대기 b · 보류 c` (`.todo-count`, only while something is unfinished)
 * and on the right the key hint of the `focus` side (`.todo-keys`, like the memo's; title = the
 * whole hint) — then two sides (`.todo-split`, side by side or stacked by the container query): the
 * card side — the one 진행 todo as a card with its buttons, else `TODO_CARD_EMPTY` — and the list
 * side — every todo one line each, 진행 → 보류 → 대기 (list order inside a group; `할일 없음 …` when
 * none), then `완료한 업무 (N) ▸|▾` and — when `showDone` — the done lines, newest end first. Rows
 * carry `data-id` and `active|held|waiting|done` + `sel`; the side named by `focus` gets `focus`;
 * the selected line opens while the list has the keys and `open` (Enter folds it).
 */
export function buildTodo(doc, { todos = [], items = {}, selected = null, showDone = false, nowMs = Date.now(), today = '', error = null, focus = null, itemsReady = true, open: opened = true } = {}) {
  const root = el(doc, 'div', 'todo');
  const { current, open, done, counts } = todoCards(todos);
  if (open.length || done.length) {
    const summary = el(doc, 'div', 'todo-summary');
    const head = todoHeadline(counts);
    if (head) summary.appendChild(el(doc, 'span', 'todo-count', head));
    const keys = el(doc, 'span', 'todo-keys', todoKeysHint(focus));
    keys.title = keys.textContent;
    summary.appendChild(keys);
    root.appendChild(summary);
  }
  if (error) root.appendChild(el(doc, 'div', 'todo-error', `할일 목록을 읽을 수 없습니다: ${error}`));
  // no todo at all: just the one line (no halves, no empty card)
  if (!open.length && !done.length) {
    root.appendChild(el(doc, 'div', 'todo-empty', TODO_EMPTY));
    return root;
  }
  const ctx = { items, selected, nowMs, today, focus, itemsReady, opened };
  const cardSide = el(doc, 'div', 'todo-side todo-cardside');
  cardSide.appendChild(current ? runningCard(doc, current, ctx) : el(doc, 'div', 'todo-card-empty', TODO_CARD_EMPTY));
  const listSide = el(doc, 'div', 'todo-side todo-listside');
  for (const t of open) listSide.appendChild(listRow(doc, t, ctx));
  if (!open.length) listSide.appendChild(el(doc, 'div', 'todo-empty', TODO_EMPTY));
  if (done.length) {
    listSide.appendChild(el(doc, 'div', 'todo-done-toggle', `완료한 업무 (${done.length}) ${showDone ? '▾' : '▸'}`));
    if (showDone) for (const t of done) listSide.appendChild(listRow(doc, t, ctx));
  }
  cardSide.classList.toggle('focus', focus === 'card');
  listSide.classList.toggle('focus', focus === 'list');
  const split = el(doc, 'div', 'todo-split');
  split.append(cardSide, listSide);
  root.appendChild(split);
  return root;
}

// ---------------------------------------------------------------- mounted applet

const SHOW_DONE_KEY = 'agentboard.todo.showDone';
// what a state button's data-action may name (the key actions s / b / c)
const BUTTON_ACTIONS = { start: true, hold: true, done: true };
// scrolled parts whose position survives a redraw (the split stacks and scrolls when narrow)
const SCROLLERS = ['.todo-split', '.todo-cardside', '.todo-listside'];
function loadShowDone() {
  try {
    return globalThis.localStorage ? localStorage.getItem(SHOW_DONE_KEY) === '1' : false;
  } catch (_) {
    return false;
  }
}
function saveShowDone(v) {
  try {
    if (globalThis.localStorage) localStorage.setItem(SHOW_DONE_KEY, v ? '1' : '0');
  } catch (_) {
    /* per-viewer convenience only */
  }
}

/**
 * Mount a todo applet; returns `{el, focus(), dispose()}`. The element is created once and moved
 * by the layout (parking ↔ split), so listeners are attached once; `dispose` (pane closed) removes
 * them, the event subscriptions and the minute timer.
 */
export function mountTodo(paneId) {
  const root = document.createElement('div');
  root.className = 'todo-applet';
  root.tabIndex = -1; // keydown target while the applet pane is focused
  const st = {
    todos: [],
    items: {},
    sel: null,
    selIndex: 0,
    showDone: loadShowDone(),
    error: null,
    disposed: false,
    timer: null,
    today: localYmd(Date.now()),
    version: -1,
    seq: 0,
    itemsVersion: -1,
    itemsSeq: 0,
    side: 'list', // where the keys are: 'card' (the 진행 todo) | 'list' — the list first (plan 261202 §8)
    open: true, // the selected list line opened (Enter folds / unfolds it; j/k keep it)
    busy: false, // a Y/N dialog flow is running (one at a time)
  };

  // what j/k walk over on the list side: 진행 → 보류 → 대기, then (unfolded) done rows — the drawn order
  const selectable = () => {
    const c = todoCards(st.todos);
    return [...c.open, ...(st.showDone ? c.done : [])];
  };
  const selected = () => st.todos.find((t) => t.id === st.sel) || null;

  const render = () => {
    if (st.disposed) return;
    const list = selectable();
    st.sel = keepSelection(list, st.sel, st.selIndex);
    st.selIndex = list.findIndex((t) => t.id === st.sel);
    const hadFocus = root.contains(document.activeElement);
    const scrolls = [root, ...SCROLLERS.map((q) => root.querySelector(q))].map((n) => (n && n.scrollTop) || 0);
    const view = buildTodo(document, {
      todos: st.todos,
      items: st.items,
      selected: st.sel,
      showDone: st.showDone,
      nowMs: Date.now(),
      today: st.today,
      error: st.error,
      focus: st.side,
      itemsReady: st.itemsVersion >= 0, // before inbox_list answers: 「읽는 중…」, not 「삭제됨」
      open: st.open,
    });
    root.replaceChildren(view);
    [root, ...SCROLLERS.map((q) => root.querySelector(q))].forEach((n, i) => n && (n.scrollTop = scrolls[i]));
    // replaced nodes may have held focus: keep the applet's keys alive
    if (focusLost(hadFocus, document.activeElement, root, document.body)) root.focus({ preventScroll: true });
    const shown = root.querySelector(st.side === 'list' ? '.todo-row.sel' : '.todo-cardside');
    if (shown && shown.scrollIntoView) shown.scrollIntoView({ block: 'nearest' });
  };

  /** Minute tick: only the elapsed texts change (no file, no IPC). */
  const updateElapsed = () => {
    const now = Date.now();
    const byId = new Map(st.todos.map((t) => [t.id, t]));
    for (const s of root.querySelectorAll('.todo-elapsed[data-id]')) {
      const t = byId.get(s.dataset.id);
      if (t) s.textContent = elapsedText(t, now);
    }
  };

  const loadTodos = () => {
    const seq = ++st.seq;
    return api.todoList().then(
      (r) => {
        if (st.disposed) return;
        // versions only grow within a run: an older answer arriving late is dropped
        if (seq !== st.seq && r.version < st.version) return;
        st.version = r.version;
        st.todos = Array.isArray(r.todos) ? r.todos : [];
        st.error = null;
        render();
      },
      (err) => {
        if (st.disposed || seq !== st.seq) return; // a newer request already answered
        st.error = String(err);
        render();
      },
    );
  };

  // inbox items, only for the ↳ progress-note line: a failure just leaves that line out
  const loadItems = () => {
    const seq = ++st.itemsSeq;
    return api.inboxList(true).then(
      (r) => {
        if (st.disposed) return;
        if (seq !== st.itemsSeq && r.version < st.itemsVersion) return;
        st.itemsVersion = r.version;
        const items = Array.isArray(r.items) ? r.items : [];
        st.items = Object.fromEntries(items.map((i) => [i.id, i]));
        render();
      },
      () => {},
    );
  };

  const select = (id) => {
    if (id == null || id === st.sel) return;
    st.sel = id;
    render();
  };

  const toggleDone = () => {
    st.showDone = !st.showDone;
    saveShowDone(st.showDone);
    render();
  };

  const toSide = (side) => {
    if (side === st.side) return;
    st.side = side;
    render();
  };

  // j/k on the card side only step over to the list (the selection stays where it was)
  const move = (step) => (st.side === 'list' ? select(moveSelection(selectable(), st.sel, step)) : toSide('list'));

  // the todo the keys / buttons act on: the card's 진행 one, or the selected line
  const target = () => (st.side === 'card' ? todoCards(st.todos).current : selected());

  /** One dialog flow at a time (like the inbox); a rejection (core's refusal) is toasted as it comes. */
  const flow = async (fn) => {
    if (st.busy) return;
    st.busy = true;
    try {
      await fn();
    } catch (err) {
      deps.toast(err);
    } finally {
      st.busy = false;
    }
  };

  /**
   * s / b / c and the buttons (`action` = start | hold | done): check against the list on screen
   * (info toast, no dialog), then Y/N (Y only: Enter does not answer) → todo_change (core picks
   * start / resume and still decides) → the success toast, `N번을 이어서 진행합니다` when finishing
   * the 진행 one brought a held one back (`resumed`, 자동 재개), and the warning when the owner
   * Manager could not be told.
   */
  const change = (action) => {
    if (st.busy) return;
    const card = st.side === 'card';
    const t = target();
    const c = todoActionCheck(st.todos, t, action, { card });
    if (!c.ok) {
      deps.toast(c.msg, 'info');
      return;
    }
    flow(async () => {
      if (!(await deps.confirm(todoConfirmText(t, c.call), { enterYes: false }))) return;
      const before = st.todos; // the resumed one's title, as it was on screen
      const r = (await deps.change(t.id, action)) || {};
      deps.toast(DONE_TOAST[c.call], 'info');
      if (r.resumed) deps.toast(resumedToast(before, r.resumed), 'info');
      if (r.warning) deps.toast(r.warning);
    });
  };

  const actions = {
    down: () => move(1),
    up: () => move(-1),
    card: () => toSide('card'),
    list: () => toSide('list'),
    swap: () => toSide(st.side === 'card' ? 'list' : 'card'),
    // Enter stays in the pane: on the card, to the list with the 진행 line selected and open (no
    // 진행 one: just the list, its line open); on the list, fold / unfold the selected line
    open: () => {
      if (st.side === 'card') {
        const cur = todoCards(st.todos).current;
        if (cur) st.sel = cur.id;
        st.side = 'list';
        st.open = true;
      } else st.open = !st.open;
      render();
    },
    // o: the card's 진행 todo (nothing without one) or the selected line → its inbox item (a
    // personal todo has none: a toast)
    inbox: () => {
      const t = target();
      if (t && isPersonal(t)) deps.toast(NO_ITEM_TOAST, 'info');
      else if (t) deps.openItem(t.item, paneId);
    },
    start: () => change('start'),
    hold: () => change('hold'),
    done: () => change('done'),
    // p: the PR of the note shown for the card's 진행 todo / the selected line (K4)
    pr: () => {
      const card = st.side === 'card';
      const t = target();
      if (!t) return;
      const url = prUrlOf(t, st.items[t.item], card ? t.started : null);
      if (url) deps.openUrl(url);
      else deps.toast('이 할일에는 PR 이 없습니다', 'info');
    },
    toggleDone,
  };

  const onKey = (e) => {
    if (e.defaultPrevented) return; // the app key router / an overlay owns it
    const a = todoKeyAction(e);
    if (!a) {
      if (isFocusTrapKey(e)) e.preventDefault(); // Shift+Tab, a held Tab: focus stays in the applet
      return;
    }
    e.preventDefault();
    e.stopPropagation();
    actions[a]();
  };

  const onMouse = (e) => {
    const t = e.target;
    const pr = t && t.closest ? t.closest('a.todo-pr') : null;
    if (pr && root.contains(pr)) {
      e.preventDefault(); // keep DOM focus where it is
      if (e.button === 0 && pr.dataset.url) deps.openUrl(pr.dataset.url);
      return;
    }
    // a state button: pick its side (and line), then the same way as the key (check → Y/N)
    const btn = t && t.closest ? t.closest('button[data-action]') : null;
    if (btn && root.contains(btn)) {
      e.preventDefault(); // the button never takes DOM focus
      if (e.button !== 0 || !Object.hasOwn(BUTTON_ACTIONS, btn.dataset.action)) return;
      // from another pane: the keys (and the dialog's way back) belong to the applet now
      if (!root.contains(document.activeElement)) root.focus({ preventScroll: true });
      const row = btn.closest('.todo-row[data-id]');
      st.side = row ? 'list' : 'card';
      if (row) st.sel = row.dataset.id;
      render();
      change(btn.dataset.action);
      return;
    }
    const toggle = t && t.closest ? t.closest('.todo-done-toggle') : null;
    if (toggle && root.contains(toggle)) {
      if (e.button !== 0) return;
      st.side = 'list';
      toggleDone();
      return;
    }
    // a click picks the side (and a row): selection only, DOM focus goes to the root
    const row = t && t.closest ? t.closest('.todo-row[data-id]') : null;
    const side = t && t.closest ? t.closest('.todo-side') : null;
    if (!side || !root.contains(side)) return;
    const next = side.classList.contains('todo-cardside') ? 'card' : 'list';
    if (next === st.side && (!row || row.dataset.id === st.sel)) return;
    st.side = next;
    if (row) st.sel = row.dataset.id;
    render();
  };

  const tick = () => {
    if (st.disposed) return;
    const today = localYmd(Date.now());
    if (today !== st.today) {
      st.today = today; // 시작 09:12 → 시작 11-29 09:12 after midnight
      render();
    } else updateElapsed();
    st.timer = setTimeout(tick, msToNextMinute(Date.now()));
  };

  root.addEventListener('keydown', onKey);
  root.addEventListener('mousedown', onMouse);
  const unTodos = api.on('todo-changed', () => {
    if (!st.disposed) loadTodos();
  });
  const unItems = api.on('inbox-changed', () => {
    if (!st.disposed) loadItems();
  });
  render();
  loadTodos();
  loadItems();
  st.timer = setTimeout(tick, msToNextMinute(Date.now()));

  return {
    el: root,
    focus() {
      // arriving from another pane: the keys start on the list with its line open (§8); back from
      // a dialog / the palette (focus on body or nowhere) the side stays where the user left it
      if (entersFromOtherPane(document.activeElement, root) && (st.side !== 'list' || !st.open)) {
        st.side = 'list';
        st.open = true;
        render();
      }
      if (!root.contains(document.activeElement)) root.focus({ preventScroll: true });
    },
    dispose() {
      if (st.disposed) return;
      st.disposed = true;
      clearTimeout(st.timer);
      st.timer = null;
      root.removeEventListener('keydown', onKey);
      root.removeEventListener('mousedown', onMouse);
      for (const u of [unTodos, unItems]) Promise.resolve(u).then((f) => typeof f === 'function' && f(), () => {});
      root.remove();
    },
  };
}
