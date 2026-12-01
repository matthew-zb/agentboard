// 할일 창 (spec 2026-11-30 todo design §6): 보기 전용 카드. 조작은 dispatcher의 MCP 도구로만 —
// 상태(대기 → 진행 ⇄ 보류 → 완료)는 사용자 말을 들은 dispatcher만 바꾸므로 여기엔 시작 키·버튼이
// 없다. 머리줄 `할일 N · 진행 · 대기 · 보류`, 카드는 진행 → 보류 → 대기 묶음(제목 머리 번호 `6번`).
// Mounted by pane.js into an applet pane `{type:'applet', kind:'todo'}` (dispatcher 오른쪽 열,
// 인박스와 메모 사이). todo_list를 todo-changed 때, 진행 메모용 인박스 항목을 inbox-changed 때
// 다시 읽고, 경과 글자는 매 분 정각 타이머로만 고친다(파일·IPC 없음). 키는 애플릿 요소에서
// (bubble): 앱 단축키가 먼저. j/k·↑/↓ 카드 고르기, Enter 연결된 인박스 항목으로, z 완료 접기/펴기.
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
  todoKeyAction,
  msToNextMinute,
} from './todo-logic.js';
import { moveSelection, keepSelection, isFocusTrapKey, focusLost } from './inbox-logic.js';

export const TODO_EMPTY = '할일 없음 — dispatcher에게 말하면 추가합니다';

const deps = {
  openItem: () => {}, // (itemId, fromPane): app.js focuses the inbox applet and opens the item
  openUrl: () => {}, // (url): system browser
  toast: (m) => console.error('[agentboard]', m),
};

/** `{openItem(itemId, fromPane), openUrl(url), toast(msg, kind?)}` (app.js). */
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

/** The elapsed text of a card: `2시간 05분`, held ones `… (멈춤)` (the minute timer rewrites it). */
function elapsedText(todo, nowMs) {
  return formatElapsed(elapsedMs(todo, nowMs)) + (todo.state === 'held' ? ' (멈춤)' : '');
}

/** `6번` in its own (larger) span, or nothing for a title without a head number. */
function numberSpan(doc, no) {
  return no == null ? [] : [el(doc, 'span', 'todo-no', `${no}번`)];
}

function cardEl(doc, todo, cls, selected) {
  const card = el(doc, 'div', `todo-card ${cls}`);
  card.classList.toggle('sel', todo.id === selected);
  card.dataset.id = todo.id;
  return card;
}

/** 진행 / 보류: head (state · 번호 · 종료 제안 · 담당), title, 시작 · 경과, ↳ the latest note. */
function runningCard(doc, todo, { items, selected, nowMs, today }) {
  const held = todo.state === 'held';
  const card = cardEl(doc, todo, held ? 'held' : 'active', selected);
  const { no, rest } = titleNumber(todo.title);
  const item = items && items[todo.item];
  // ▶ 진행 · 6번 · 종료 제안 … 담당
  const head = el(doc, 'div', 'todo-head');
  head.append(el(doc, 'span', 'todo-state', held ? '⏸ 보류' : '▶ 진행'), ...numberSpan(doc, no));
  if (item && item.state === 'close_proposed') head.appendChild(el(doc, 'span', 'todo-close', '종료 제안'));
  head.appendChild(el(doc, 'span', 'todo-owner', todo.owner));
  // 제목 without its number (one line, the whole title on hover)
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
  if (note) {
    const line = el(doc, 'div', 'todo-note');
    line.appendChild(doc.createTextNode(`↳ ${clockText(note.at, today)} `));
    for (const s of prSegments(note.text)) {
      if (s.pr == null) {
        line.appendChild(el(doc, 'span', '', s.text));
        continue;
      }
      const a = el(doc, 'a', 'todo-pr', `PR #${s.pr}`);
      a.dataset.url = s.url; // no href: the WebView never navigates, mousedown opens the browser
      a.title = s.url;
      line.appendChild(a);
    }
    card.appendChild(line);
  }
  return card;
}

/** 대기: one dimmed line `○ 6번 제목 · 등록 오늘|N일` — no note (nothing has started). */
function waitingCard(doc, todo, { selected, nowMs }) {
  const card = cardEl(doc, todo, 'waiting', selected);
  const { no, rest } = titleNumber(todo.title);
  card.append('○ ', ...numberSpan(doc, no), `${no == null ? '' : ' '}${rest} · 등록 ${addedText(todo.added, nowMs)}`);
  card.title = String(todo.title ?? '');
  return card;
}

/** 완료: one line `✅ 6번 제목 · 담당 · 걸린 시간 2시간 05분|— · 10:40 끝` (— = never started). */
function doneCard(doc, todo, { selected, nowMs, today }) {
  const card = cardEl(doc, todo, 'done', selected);
  const { no, rest } = titleNumber(todo.title);
  const end = clockText(todo.ended, today);
  const took = Number.isFinite(Date.parse(todo.started || '')) ? formatElapsed(elapsedMs(todo, nowMs)) : '—';
  const tail = ` · ${todo.owner} · 걸린 시간 ${took}${end ? ` · ${end} 끝` : ''}`;
  card.append('✅ ', ...numberSpan(doc, no), `${no == null ? '' : ' '}${rest}${tail}`);
  card.title = `✅ ${todo.title ?? ''}${tail}`;
  return card;
}

/**
 * The todo view: the head line `할일 N · 진행 a · 대기 b · 보류 c` (only while something is
 * unfinished, else `할일 없음 …`), the unfinished cards grouped 진행 → 보류 → 대기 (list order
 * inside a group), then `완료한 업무 (N) ▸|▾` and — when `showDone` — one-line done cards, newest
 * end first. Cards carry `data-id`; classes `active|held|waiting|done` and `sel`.
 */
export function buildTodo(doc, { todos = [], items = {}, selected = null, showDone = false, nowMs = Date.now(), today = '', error = null } = {}) {
  const root = el(doc, 'div', 'todo');
  const { open, done, counts } = todoCards(todos);
  const head = todoHeadline(counts);
  if (head) root.appendChild(el(doc, 'div', 'todo-summary', head));
  if (error) root.appendChild(el(doc, 'div', 'todo-error', `할일 목록을 읽을 수 없습니다: ${error}`));
  const ctx = { items, selected, nowMs, today };
  for (const t of open) root.appendChild(t.state === 'active' || t.state === 'held' ? runningCard(doc, t, ctx) : waitingCard(doc, t, ctx));
  if (!open.length) root.appendChild(el(doc, 'div', 'todo-empty', TODO_EMPTY));
  if (done.length) {
    root.appendChild(el(doc, 'div', 'todo-done-toggle', `완료한 업무 (${done.length}) ${showDone ? '▾' : '▸'}`));
    if (showDone) for (const t of done) root.appendChild(doneCard(doc, t, ctx));
  }
  return root;
}

// ---------------------------------------------------------------- mounted applet

const SHOW_DONE_KEY = 'agentboard.todo.showDone';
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
  };

  // what j/k walk over: 진행 → 보류 → 대기, then (unfolded) done cards — the drawn order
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
    const scroll = root.scrollTop;
    const view = buildTodo(document, {
      todos: st.todos,
      items: st.items,
      selected: st.sel,
      showDone: st.showDone,
      nowMs: Date.now(),
      today: st.today,
      error: st.error,
    });
    root.replaceChildren(view);
    root.scrollTop = scroll;
    // replaced nodes may have held focus: keep the applet's keys alive
    if (focusLost(hadFocus, document.activeElement, root, document.body)) root.focus({ preventScroll: true });
    const card = root.querySelector('.todo-card.sel');
    if (card && card.scrollIntoView) card.scrollIntoView({ block: 'nearest' });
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

  const actions = {
    down: () => select(moveSelection(selectable(), st.sel, 1)),
    up: () => select(moveSelection(selectable(), st.sel, -1)),
    open: () => {
      const t = selected();
      if (t) deps.openItem(t.item, paneId);
    },
    toggleDone,
  };

  const onKey = (e) => {
    if (e.defaultPrevented) return; // the app key router / an overlay owns it
    if (isFocusTrapKey(e)) {
      e.preventDefault(); // focus never wanders into a neighbouring terminal
      return;
    }
    const a = todoKeyAction(e);
    if (!a) return;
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
    const toggle = t && t.closest ? t.closest('.todo-done-toggle') : null;
    if (toggle && root.contains(toggle)) {
      if (e.button === 0) toggleDone();
      return;
    }
    const card = t && t.closest ? t.closest('.todo-card[data-id]') : null;
    if (card && root.contains(card)) select(card.dataset.id); // selection only (focus goes to the root)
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
