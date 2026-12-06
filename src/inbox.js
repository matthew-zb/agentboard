// Inbox applet (spec §5, design C): list on the left, detail on the right, keyboard driven.
// Mounted by pane.js into an applet pane (`kind: inbox`) instead of an xterm; one shared store
// (inbox_list + `inbox-changed`) feeds every mounted instance. All item data is rendered with
// textContent / DOM building — never innerHTML (items are written by agents).
// No top-level DOM access: the builders take a `doc` and are unit-tested in Node with a fake one.
import * as api from './api.js';
import { inboxFocusView, FOCUS_HELD_LINE, FOCUS_RELEASE_HINT, FOCUS_HIDDEN_NOTE } from './focus-logic.js';
import {
  stateLabel,
  keyAction,
  canDo,
  moveSelection,
  keepSelection,
  isFocusTrapKey,
  focusLost,
  saveStep,
  parsePaths,
  timelineLabel,
  routeText,
  shortTime,
  ownerLabel,
  markUnknownOwners,
  splitTodoInput,
  closeConfirmText,
  deleteConfirmText,
  inboxKeysHint,
  pendingAsk,
  askKindLabel,
} from './inbox-logic.js';
import { fileModeKey } from './docview-logic.js';
import { CONFIRM_ENDS_TODOS, todosEndedByConfirm } from './todo-logic.js';

// ---------------------------------------------------------------- DOM builders (pure-ish)

function el(doc, tag, cls, text) {
  const e = doc.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = text;
  return e;
}

/**
 * The head line over the whole inbox pane (list and detail — 12-02, like the memo's bar: in the
 * list column the key hint showed 19 of 64 chars at 1920 and narrow panes hid it in the detail
 * view). Same arguments as buildList. It says why items are missing, each reason with its own
 * count (2026-12-01, expense 항목 — 「(숨김 N)」 next to 「h: 완료 보기」 used to count the
 * 집중근무 items too, which `h` never shows): `focusHidden` open items hidden by 집중근무 → a
 * note, no row; `doneHidden` done items hidden by `h` (both from inboxFocusView). `keysHint`
 * (inboxKeysHint) is the view's key hint: its own span before the h hint, so a narrow head cuts
 * the keys (… + title) first and keeps 「h: 완료 보기 (완료 N건)」 (under 520px the CSS puts it
 * on a second line of its own).
 */
export function buildHead(doc, items, { hideDone = true, focusHidden = 0, doneHidden = 0, released = [], keysHint = '' } = {}) {
  const head = el(doc, 'div', 'inbox-head');
  const shownCount = items.length + released.length;
  head.appendChild(el(doc, 'span', 'inbox-count', `인박스 ${shownCount}건`));
  // close proposals no longer float to the top (3f1f): how many are listed, next to the count
  const proposed = [...released, ...items].filter((it) => it.state === 'close_proposed').length;
  if (proposed > 0) head.appendChild(el(doc, 'span', 'inbox-proposed', `종료 제안 ${proposed}건`));
  if (focusHidden > 0) head.appendChild(el(doc, 'span', 'inbox-focus', FOCUS_HIDDEN_NOTE(focusHidden)));
  if (keysHint) {
    const keys = el(doc, 'span', 'inbox-keys', keysHint);
    keys.title = keysHint; // the full text when the head cuts it
    head.appendChild(keys);
  }
  head.appendChild(el(doc, 'span', 'inbox-hint', hideDone ? `h: 완료 보기${doneHidden > 0 ? ` (완료 ${doneHidden}건)` : ''}` : 'h: 완료 숨기기'));
  return head;
}

/**
 * The list column (rows only — the head is buildHead's). `items` are already filtered and
 * sorted (visibleItems). Rows carry `data-id`; classes `unread` (bold), `close-proposed`
 * (highlight), `done`, `sel`. `held` items of 전달 멈춤 → their one line; the released group
 * first; `focusHidden` picks the empty-list words (all from inboxFocusView).
 */
export function buildList(doc, items, { selected = null, held = 0, focusHidden = 0, released = [] } = {}) {
  const root = el(doc, 'div', 'inbox-list');
  const shownCount = items.length + released.length;
  const rows = el(doc, 'div', 'inbox-rows');
  // 전달 멈춤: the items of the mode are one line; after a release they come first as a group
  if (held > 0) rows.appendChild(el(doc, 'div', 'inbox-held', `${FOCUS_HELD_LINE(held)} ${FOCUS_RELEASE_HINT}`));
  if (released.length) rows.appendChild(el(doc, 'div', 'inbox-group', `집중근무 중 들어온 항목 ${released.length}건`));
  if (!shownCount && !held) rows.appendChild(el(doc, 'div', 'inbox-empty', focusHidden ? '보이는 항목이 없습니다' : '처리할 항목이 없습니다'));
  for (const it of [...released, ...items]) {
    const row = el(doc, 'div', 'inbox-row');
    row.dataset.id = it.id;
    row.classList.toggle('unread', !it.read);
    row.classList.toggle('close-proposed', it.state === 'close_proposed');
    row.classList.toggle('done', it.state === 'done');
    row.classList.toggle('sel', it.id === selected);
    // 결정 대기 (plan 261204 탭결정대기표시 §5.5): a mark after the state and the ask on a line
    // of its own (the row wraps); the tab bar's 「결정 N」 counts the same items (pendingAsk)
    const ask = pendingAsk(it);
    row.classList.toggle('asking', !!ask);
    const badge = el(doc, 'span', `inbox-badge st-${it.state}`, stateLabel(it.state));
    const title = el(doc, 'span', 'inbox-title', it.title);
    const meta = el(doc, 'span', 'inbox-meta', `${ownerLabel(it)} · ${shortTime(it.created)}`);
    if (ask) {
      row.append(badge, el(doc, 'span', `inbox-ask-mark ask-${ask.kind}`, `결정·${askKindLabel(ask.kind)}`), title, meta);
      const line = el(doc, 'span', 'inbox-ask', ask.ask);
      line.title = ask.ask; // the whole ask when the row cuts it
      row.appendChild(line);
    } else row.append(badge, title, meta);
    rows.appendChild(row);
  }
  root.appendChild(rows);
  return root;
}

/** Detail buttons; a label may depend on the item (읽음 turns into 안 읽음으로 on a read item). */
const ACTIONS = [
  ['read', (it) => (it.read ? '안 읽음으로 (Space)' : '읽음 (Space)')],
  ['todo', '할일로 (i)'],
  ['save', '자료 저장 (s)'],
  ['issue', '이슈 등록 (u)'],
  ['close', '종료 (c)'],
  ['delete', '삭제 (d)'],
];

function section(doc, title, lines, cls = '') {
  const s = el(doc, 'div', `inbox-sec ${cls}`.trim());
  s.appendChild(el(doc, 'div', 'inbox-sec-title', title));
  const ul = el(doc, 'ul', 'inbox-ul');
  if (!lines.length) ul.appendChild(el(doc, 'li', 'inbox-none', '없음'));
  for (const l of lines) ul.appendChild(el(doc, 'li', '', l));
  s.appendChild(ul);
  return s;
}

function field(doc, label, value) {
  const r = el(doc, 'div', 'inbox-field');
  r.append(el(doc, 'span', 'inbox-label', label), el(doc, 'span', 'inbox-value', value));
  return r;
}

/** Issue files flattened for the list: `[{where: 'input'|'output', name, path, isMd}]`. */
export function flatFiles(files) {
  if (!files) return [];
  const out = [];
  for (const where of ['input', 'output']) for (const f of files[where] || []) out.push({ ...f, where });
  return out;
}

/**
 * Real folder name of issue sub-folder `where` ('input' | 'output') from `inbox_issue_files`
 * (`01.입수자료` / `03.산출물`, or `input` / `output` of an old issue); the new names until known.
 */
export function issueDirName(files, where) {
  const name = files && (where === 'input' ? files.inputDir : files.outputDir);
  return name || (where === 'input' ? '01.입수자료' : '03.산출물');
}

/** Folder holding saved file `path` (its parent's name), else `fallback`. */
const savedFolder = (path, fallback) => (typeof path === 'string' && path.split(/[\\/]/).slice(-2, -1)[0]) || fallback;

/**
 * The detail column for `item` (null → a hint): 제목·담당·출처·경로·확인할 것·리스크·타임라인·
 * 이슈 폴더 (with its input/output files when `files` is given: `.md` rows open a document tab;
 * `fileSel` = selected row index while `fileMode`), then the action buttons (`data-action`,
 * disabled unless canDo).
 */
export function buildDetail(doc, item, { focused = false, files = null, fileSel = -1, fileMode = false } = {}) {
  const root = el(doc, 'div', 'inbox-detail');
  root.classList.toggle('active', !!focused);
  if (!item) {
    root.appendChild(el(doc, 'div', 'inbox-empty', '항목을 선택하세요 (j/k: 이동, Enter: 상세)'));
    return root;
  }
  const head = el(doc, 'div', 'inbox-dhead');
  head.append(el(doc, 'span', `inbox-badge st-${item.state}`, stateLabel(item.state)), el(doc, 'span', 'inbox-dtitle', item.title));
  root.appendChild(head);
  const ask = pendingAsk(item);
  if (ask) {
    const f = field(doc, '결정 대기', `${askKindLabel(ask.kind)}: ${ask.ask}`);
    f.classList.add('inbox-ask-field');
    root.appendChild(f);
  }
  root.append(
    field(doc, '담당', ownerLabel(item)),
    field(doc, '출처', [item.source === 'app' ? '앱' : item.source, shortTime(item.created)].filter(Boolean).join(' · ')),
    field(doc, '경로', routeText(item)),
  );
  root.appendChild(section(doc, '확인할 것', item.check || []));
  root.appendChild(section(doc, '리스크 포인트', item.risk || [], 'risk'));
  if (item.refs && item.refs.length) root.appendChild(section(doc, '참고', item.refs));
  // Task 14: the issue folder's input/output file list (Tab → list, Enter on .md → document tab).
  const issue = el(doc, 'div', 'inbox-sec inbox-issue');
  issue.appendChild(el(doc, 'div', 'inbox-sec-title', '이슈 폴더'));
  issue.appendChild(
    el(doc, 'div', 'inbox-path', item.issue ? item.issuePath || item.issue : '없음 — u: 담당 Manager에게 이슈 등록 요청'),
  );
  if (item.issue && files) {
    const flat = flatFiles(files);
    issue.classList.toggle('file-mode', !!fileMode);
    let i = 0;
    for (const where of ['input', 'output']) {
      const list = files[where] || [];
      const box = el(doc, 'div', 'inbox-files');
      box.appendChild(el(doc, 'div', 'inbox-files-title', `${issueDirName(files, where)}/ (${list.length})`));
      const ul = el(doc, 'ul', 'inbox-ul');
      if (!list.length) ul.appendChild(el(doc, 'li', 'inbox-none', '없음'));
      for (const f of list) {
        const li = el(doc, 'li', 'inbox-file', f.name);
        li.dataset.index = String(i);
        li.title = f.path;
        li.classList.toggle('md', !!f.isMd);
        li.classList.toggle('sel', !!fileMode && i === fileSel);
        ul.appendChild(li);
        i++;
      }
      box.appendChild(ul);
      issue.appendChild(box);
    }
    if (flat.length) {
      issue.appendChild(
        el(doc, 'div', 'inbox-hint', fileMode ? 'j/k: 이동 · Enter: 문서 탭으로 열기(.md) · Esc/Tab: 나가기' : 'Tab: 파일 목록 (.md는 Enter로 문서 탭)'),
      );
    }
  }
  root.appendChild(issue);

  const tl = el(doc, 'div', 'inbox-sec inbox-timeline');
  tl.appendChild(el(doc, 'div', 'inbox-sec-title', '타임라인'));
  const ul = el(doc, 'ul', 'inbox-ul');
  for (const en of item.timeline || []) {
    const li = el(doc, 'li', `tl-${(en.kind && en.kind.type) || 'x'}`);
    li.append(
      el(doc, 'span', 'tl-time', shortTime(en.at)),
      el(doc, 'span', 'tl-who', en.who === 'user' ? '나' : en.who === 'app' ? '앱' : en.who),
      el(doc, 'span', 'tl-kind', timelineLabel(en.kind)),
    );
    if (en.text) li.appendChild(el(doc, 'span', 'tl-text', en.text));
    ul.appendChild(li);
  }
  tl.appendChild(ul);
  root.appendChild(tl);

  const btns = el(doc, 'div', 'inbox-btns');
  for (const [action, label] of ACTIONS) {
    const b = el(doc, 'button', 'inbox-btn', typeof label === 'function' ? label(item) : label);
    b.type = 'button';
    b.tabIndex = -1;
    b.dataset.action = action;
    b.disabled = !canDo(action, item);
    btns.appendChild(b);
  }
  root.appendChild(btns);
  return root;
}

// ---------------------------------------------------------------- shared store

const store = { items: [], version: -1, views: new Set(), unlisten: null, seq: 0, error: null, focus: null };

/** 집중근무 / 전달 멈춤 state (focus-logic.js shape; null = unknown / normal): the list follows it. */
export function setInboxFocus(focus) {
  store.focus = focus || null;
  for (const v of store.views) v.render();
}

function refresh() {
  const seq = ++store.seq;
  return api.inboxList(true).then(
    (r) => {
      // versions only grow within a run: an older answer arriving late is dropped
      if (seq !== store.seq && r.version < store.version) return;
      store.version = r.version;
      store.items = markUnknownOwners(Array.isArray(r.items) ? r.items : [], r.unknownOwners);
      store.error = null;
      for (const v of store.views) v.render();
    },
    (err) => {
      if (seq !== store.seq) return; // a newer request already answered
      store.error = String(err);
      for (const v of store.views) v.render();
    },
  );
}

function subscribe(view) {
  store.views.add(view);
  if (store.views.size === 1 && !store.unlisten) {
    store.unlisten = api.on('inbox-changed', () => refresh());
  }
  refresh();
}

/** Open item `id` in every mounted inbox view (todo card Enter). False when none lists it. */
export function revealInboxItem(id) {
  let shown = false;
  for (const v of store.views) shown = v.reveal(id) || shown;
  return shown;
}

function unsubscribe(view) {
  store.views.delete(view);
  if (store.views.size === 0 && store.unlisten) {
    const u = store.unlisten;
    store.unlisten = null;
    Promise.resolve(u).then((f) => typeof f === 'function' && f(), () => {});
  }
}

// ---------------------------------------------------------------- mounted applet

const deps = {
  toast: (m) => console.error('[agentboard]', m),
  confirm: async () => false,
  promptText: async () => null,
  choose: async () => null,
  onOpenFile: () => {},
  pickFiles: async () => [],
};

/**
 * `{toast(msg, kind?), confirm(msg, opts), promptText(title, opts), choose(title, options),
 * onOpenFile(path), pickFiles() -> File[]}` (app.js; onOpenFile sends OpenDoc for a `.md` issue
 * file; pickFiles = the browser file picker, used by 「자료 저장」 in a remote browser).
 */
export function configureInbox(d) {
  Object.assign(deps, d);
}

const HIDE_KEY = 'agentboard.inbox.hideDone';
function loadHideDone() {
  try {
    return globalThis.localStorage ? localStorage.getItem(HIDE_KEY) !== '0' : true;
  } catch (_) {
    return true;
  }
}
function saveHideDone(v) {
  try {
    if (globalThis.localStorage) localStorage.setItem(HIDE_KEY, v ? '1' : '0');
  } catch (_) {
    /* per-viewer convenience only */
  }
}

const editable = (t) => !!t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.isContentEditable);

/**
 * Mount an inbox applet; returns `{el, focus(), dispose()}`. The element is created once and
 * moved by the layout (parking ↔ split), so listeners are attached once; `dispose` (pane closed)
 * removes them and drops the store subscription.
 */
export function mountInbox() {
  const root = document.createElement('div');
  root.className = 'inbox view-list';
  root.tabIndex = -1; // keydown target while the applet pane is focused
  const st = { sel: null, selIndex: 0, view: 'list', hideDone: loadHideDone(), busy: false, disposed: false };
  // issue files of the item in the detail view (Task 14): fetched per item and inbox version
  const fl = { id: null, version: -1, files: null, mode: false, sel: 0, seq: 0 };

  const fetchFiles = (item, force = false) => {
    if (!item || !item.issue) return;
    if (!force && fl.id === item.id && fl.version === store.version) return;
    const seq = ++fl.seq;
    if (fl.id !== item.id) {
      fl.files = null;
      fl.mode = false;
      fl.sel = 0;
    }
    fl.id = item.id;
    fl.version = store.version;
    api.inboxIssueFiles(item.id).then(
      (files) => {
        if (seq !== fl.seq || st.disposed) return;
        fl.files = files;
        const n = flatFiles(files).length;
        if (fl.sel >= n) fl.sel = Math.max(0, n - 1);
        if (!n) fl.mode = false;
        view.render();
      },
      (err) => {
        if (seq !== fl.seq || st.disposed) return;
        fl.files = null;
        fl.mode = false;
        deps.toast(err);
      },
    );
  };

  // the focus state decides what is listed: hidden (집중근무), one held line (전달 멈춤) or the
  // released group first; selection moves over the released group and then the rest
  const focusView = () => inboxFocusView(store.items, store.focus, { hideDone: st.hideDone });
  const list = () => {
    const v = focusView();
    return [...v.released, ...v.rest];
  };
  const selected = () => store.items.find((it) => it.id === st.sel) || null;

  const view = {
    render() {
      if (st.disposed) return;
      const items = list();
      const sel = keepSelection(items, st.sel, st.selIndex);
      if (st.sel !== null && sel !== st.sel && st.view === 'detail') st.view = 'list'; // its item left the list: no silent switch
      st.sel = sel;
      st.selIndex = items.findIndex((it) => it.id === sel);
      const item = selected();
      const hadFocus = root.contains(document.activeElement);
      const oldDetail = root.querySelector('.inbox-detail');
      const keepScroll = oldDetail && oldDetail.dataset.id === (item && item.id) ? oldDetail.scrollTop : 0;
      const oldRows = root.querySelector('.inbox-rows');
      const rowsScroll = oldRows ? oldRows.scrollTop : 0;
      const showFiles = st.view === 'detail' && item && item.issue && fl.id === item.id;
      if (!showFiles) fl.mode = false;
      const fv = focusView();
      const opts = {
        selected: st.sel,
        hideDone: st.hideDone,
        held: fv.held,
        focusHidden: fv.hidden,
        doneHidden: fv.doneHidden,
        released: fv.released,
        // Tab steps into the files only when they are listed (onKey's condition)
        keysHint: inboxKeysHint({ view: st.view, fileMode: fl.mode, hasFiles: !!showFiles && flatFiles(fl.files).length > 0 }),
      };
      const l = buildList(document, fv.rest, opts);
      const d = buildDetail(document, item, {
        focused: st.view === 'detail',
        files: showFiles ? fl.files : null,
        fileSel: fl.sel,
        fileMode: fl.mode,
      });
      d.dataset.id = item ? item.id : '';
      // [head over the whole pane] / [list | detail]: the head stays when a narrow pane shows
      // only one column
      const body = el(document, 'div', 'inbox-body');
      body.append(l, d);
      const parts = [buildHead(document, fv.rest, opts), body];
      if (store.error) parts.unshift(el(document, 'div', 'inbox-error', `인박스를 읽을 수 없습니다: ${store.error}`));
      root.replaceChildren(...parts);
      d.scrollTop = keepScroll;
      const rows = l.querySelector('.inbox-rows');
      if (rows) rows.scrollTop = rowsScroll;
      // replaced nodes may have held focus (a focusable scroller): keep the applet's keys alive
      if (focusLost(hadFocus, document.activeElement, root, document.body)) root.focus({ preventScroll: true });
      root.classList.toggle('view-list', st.view === 'list');
      root.classList.toggle('view-detail', st.view === 'detail');
      const row = l.querySelector('.inbox-row.sel');
      if (row && row.scrollIntoView) row.scrollIntoView({ block: 'nearest' });
      const frow = fl.mode ? d.querySelector('.inbox-file.sel') : null;
      if (frow && frow.scrollIntoView) frow.scrollIntoView({ block: 'nearest' });
      // after the paint: fetch (or refresh after an inbox change) the shown item's files
      if (st.view === 'detail' && item && item.issue) fetchFiles(item);
    },
    /** todo Enter: select `id` and open its detail; false when the list does not show it. */
    reveal(id) {
      if (st.disposed || !list().some((it) => it.id === id)) return false;
      st.sel = id;
      st.view = 'detail';
      view.render();
      return true;
    },
  };

  const openFile = (f) => {
    if (!f) return;
    if (!f.isMd) {
      deps.toast(`.md 파일만 문서 탭으로 열 수 있습니다 — ${f.path}`, 'info');
      return;
    }
    deps.onOpenFile(f.path);
  };

  /** Issue-file list mode (Task 14): j/k/Enter/Esc/Tab; false = not a list key. */
  const fileKey = (e) => {
    const k = fileModeKey(e);
    if (!k) return false;
    const list = flatFiles(fl.files);
    if (k === 'leave') fl.mode = false;
    else if (k === 'down') fl.sel = Math.min(list.length - 1, fl.sel + 1);
    else if (k === 'up') fl.sel = Math.max(0, fl.sel - 1);
    else if (k === 'open') openFile(list[fl.sel]);
    view.render();
    return true;
  };

  /** 읽음 on / off (Space, the 읽음 button): only the user's own say turns the bold off — opening
   * an item does not (3f1f). The list order does not depend on it (sortItems). */
  const toggleRead = (item) => {
    if (!item) return;
    (item.read ? api.inboxMarkUnread(item.id) : api.inboxMarkRead(item.id)).catch((e) => deps.toast(e));
  };

  /** One dialog flow at a time; errors are toasted. */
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

  const requestIssue = async (item) => {
    await api.inboxRequestIssue(item.id);
    deps.toast('이슈 등록 요청을 dispatcher에게 보냈습니다', 'info');
  };

  const actions = {
    down: () => (st.view === 'detail' ? scrollDetail(1) : select(moveSelection(list(), st.sel, 1))),
    up: () => (st.view === 'detail' ? scrollDetail(-1) : select(moveSelection(list(), st.sel, -1))),
    open: () => {
      const item = selected();
      if (!item) return;
      st.view = 'detail';
      view.render();
    },
    read: () => toggleRead(selected()),
    back: () => {
      if (st.view === 'list') return false; // Esc in the list: not ours
      st.view = 'list';
      view.render();
      return true;
    },
    toggleDone: () => {
      st.hideDone = !st.hideDone;
      saveHideDone(st.hideDone);
      view.render();
    },
    todo: () =>
      withItem('todo', '완료된 항목은 할일로 보낼 수 없습니다', (item) =>
        flow(async () => {
          const raw = await deps.promptText(`할일로 — ${item.title} (${item.ownerName})`, {
            placeholder: '첫 줄: 할일 제목(비우면 항목 제목)\n다음 줄부터: 지시',
            hint: 'Enter: 줄 바꿈 · Ctrl+Enter: dispatcher에게 할일 추가 요청 · Esc: 취소',
          });
          if (raw == null || !raw.trim()) return;
          const { title, text } = splitTodoInput(raw, item.title);
          await api.inboxTodoRequest(item.id, title, text);
          deps.toast('할일 추가 요청을 dispatcher에게 보냈습니다', 'info');
        }),
      ),
    issue: () =>
      withItem('issue', selected() && selected().issue ? '이미 이슈가 연결된 항목입니다' : '완료된 항목입니다', (item) =>
        flow(async () => {
          if (!(await deps.confirm(`'${item.title}' 항목의 이슈 등록을 담당 Manager에게 요청할까요?`))) return;
          await requestIssue(item);
        }),
      ),
    save: () =>
      withItem('save', '완료된 항목에는 자료를 저장할 수 없습니다', (item) =>
        flow(async () => {
          if (saveStep(item) === 'needIssue') {
            const ok = await deps.confirm('이슈 폴더가 없습니다 — 이슈를 먼저 등록해야 합니다.\n담당 Manager에게 이슈 등록을 요청할까요?');
            if (ok) await requestIssue(item);
            return;
          }
          // the issue's real sub-folder names (an old issue keeps input/output), when listed
          const known = fl.id === item.id ? fl.files : null;
          const places = [
            { label: `${issueDirName(known, 'input')} — 입력 자료`, value: 'input' },
            { label: `${issueDirName(known, 'output')} — 산출물`, value: 'output' },
          ];
          if (api.isRemote()) {
            // remote (spec §10.3): no paths on this PC to copy from — upload picked files instead
            const files = await deps.pickFiles();
            if (!files.length) return;
            const target = await deps.choose(`저장 위치 — 파일 ${files.length}개`, places);
            if (!target) return;
            let n = 0;
            let last = null;
            for (const f of files) {
              const r = await api.inboxUpload(item.id, f, target);
              n += 1;
              if (r && r.file) last = r.file;
              if (r && r.warning) deps.toast(r.warning);
            }
            deps.toast(`${n}개 파일을 ${savedFolder(last, issueDirName(known, target))}에 올렸습니다`, 'info');
            return;
          }
          const text = await deps.promptText(`자료 저장 — ${item.title}: 파일 경로를 한 줄에 하나씩`, {
            placeholder: 'C:\\자료\\보고서.md',
            hint: '복사만 합니다(원본 유지) · Ctrl+Enter: 다음 · Esc: 취소',
          });
          const paths = parsePaths(text);
          if (!paths.length) return;
          const target = await deps.choose(`저장 위치 — 파일 ${paths.length}개`, places);
          if (!target) return;
          const r = await api.inboxAddFiles(item.id, paths, target);
          const n = r && Array.isArray(r.files) ? r.files.length : 0;
          const where = savedFolder(n ? r.files[0] : null, issueDirName(known, target));
          deps.toast(`${n}개 파일을 ${where}에 저장했습니다`, 'info');
          if (r && r.warning) deps.toast(r.warning);
        }),
      ),
    close: () =>
      withItem('close', '이미 완료된 항목입니다', (item) =>
        flow(async () => {
          // the confirm also ends the item's unfinished todos (policy ②): say how many — read
          // fresh (todo_list, remote rpc too); unreadable → the dialog without that line
          const ended = CONFIRM_ENDS_TODOS
            ? await api.todoList().then((r) => todosEndedByConfirm(r && r.todos, item.id), () => null)
            : 0;
          const ok = await deps.confirm(closeConfirmText(item.title, ended, item.state), { enterYes: false });
          if (!ok) return;
          const warning = await api.inboxConfirmDone(item.id);
          deps.toast('완료로 바꿨습니다', 'info');
          if (warning) deps.toast(warning);
        }),
      ),
    delete: () =>
      withItem('delete', '', (item) =>
        flow(async () => {
          const msg = deleteConfirmText(item.title, item.state !== 'done');
          if (!(await deps.confirm(msg, { enterYes: false }))) return;
          const warnings = await api.inboxDelete(item.id);
          deps.toast('삭제했습니다', 'info');
          for (const w of warnings || []) deps.toast(w);
        }),
      ),
  };

  function withItem(action, why, fn) {
    const item = selected();
    if (!item) return;
    if (!canDo(action, item)) {
      const lost = item.ownerMissing && (action === 'todo' || action === 'issue');
      deps.toast(lost ? `담당 탭 '${item.ownerName}'이(가) 없는 항목입니다 — 보낼 Manager가 없습니다` : why);
      return;
    }
    fn(item);
  }

  function select(id) {
    if (id == null || id === st.sel) return;
    st.sel = id;
    view.render();
  }

  function scrollDetail(dir) {
    const d = root.querySelector('.inbox-detail');
    if (d) d.scrollBy(0, dir * 40);
  }

  const onKey = (e) => {
    if (e.defaultPrevented || editable(e.target)) return; // the app key router / an input owns it
    if (st.view === 'detail' && fl.mode && fileKey(e)) {
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    const files = flatFiles(fl.files);
    if (isFocusTrapKey(e) && st.view === 'detail' && files.length && fl.id === st.sel) {
      e.preventDefault(); // Tab steps into the issue-file list
      const md = files.findIndex((f) => f.isMd);
      fl.mode = true;
      fl.sel = md >= 0 ? md : 0;
      fetchFiles(selected(), true); // fresh list (agents may have written files meanwhile)
      view.render();
      return;
    }
    if (isFocusTrapKey(e)) {
      e.preventDefault(); // no focus traversal into a neighbouring terminal (Task 14 may give Tab a job)
      return;
    }
    const a = keyAction(e);
    if (!a) return;
    const r = actions[a]();
    if (r === false) return;
    e.preventDefault();
    e.stopPropagation();
  };

  const onMouse = (e) => {
    const t = e.target;
    const frow = t && t.closest ? t.closest('.inbox-file[data-index]') : null;
    if (frow) {
      e.preventDefault(); // keep DOM focus on the applet
      fl.mode = true;
      fl.sel = Number(frow.dataset.index);
      view.render();
      return;
    }
    const btn = t && t.closest ? t.closest('button[data-action]') : null;
    if (btn) {
      e.preventDefault(); // keep DOM focus on the applet
      if (!btn.disabled) actions[btn.dataset.action]();
      return;
    }
    const row = t && t.closest ? t.closest('.inbox-row[data-id]') : null;
    if (row) {
      st.sel = row.dataset.id;
      st.view = 'detail';
      view.render();
    }
  };

  const onDbl = (e) => {
    const frow = e.target && e.target.closest ? e.target.closest('.inbox-file[data-index]') : null;
    if (frow) openFile(flatFiles(fl.files)[Number(frow.dataset.index)]);
  };

  root.addEventListener('keydown', onKey);
  root.addEventListener('mousedown', onMouse);
  root.addEventListener('dblclick', onDbl);
  subscribe(view);
  view.render();

  return {
    el: root,
    focus() {
      if (!root.contains(document.activeElement)) root.focus({ preventScroll: true });
    },
    dispose() {
      if (st.disposed) return;
      st.disposed = true;
      root.removeEventListener('keydown', onKey);
      root.removeEventListener('mousedown', onMouse);
      root.removeEventListener('dblclick', onDbl);
      unsubscribe(view);
      root.remove();
    },
  };
}
