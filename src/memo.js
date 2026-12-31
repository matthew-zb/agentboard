// Memo applet (spec docs/superpowers/specs/2026-10-26-agentboard-memo-design.md): the body of
// workspaceRoot/MEMO.md — the user's own list of today's work — below the inbox, next to the
// dispatcher. Mounted by pane.js into an applet pane `{type:'applet', kind:'memo'}`.
//
// Read view: the body rendered like a document tab (`deps.render` = docview.js renderMarkdown,
// same sanitizing); the header (writing rules) is never shown. Edit view: a textarea with the
// body only; Ctrl+Enter saves header + edited body (joined by memo-logic.js, in the file's line
// break style), Esc cancels (Y/N when the draft changed; Enter does not answer). MEMO.md is
// polled by the backend (doc_watch, 1 s): the read view re-renders, the edit view only shows a
// notice and keeps the draft — saving then overwrites (last writer wins; the backend keeps one
// backup in .agentboard/memo.bak).
// Keys come from the applet element (bubble phase): app shortcuts (Alt+…) are taken by the key
// router first and keep working while editing (the draft stays in the textarea). In the read
// view f picks a link from a list (12-02) and does what a click does: http(s) only.
// vi editing (spec §8, V3 b — only when config.json "memo": {"vi": true}, read with memo_settings at
// mount and again on `config-reloaded`):
// e opens the editor in normal mode — the textarea read-only, the character under the cursor
// selected as a block cursor, keys run vi-logic.js; i a A o O hand the textarea back for typing
// (IME included) until Esc / Ctrl+[. ":" and "/" open a command line under the editor. Esc in
// normal mode never leaves; :w saves and stays, :wq / ZZ / Ctrl+Enter save and leave, :q!
// leaves (Y/N when changed, Enter ignored), :r / :e read MEMO.md again and keep editing (only
// when nothing changed; :r! / :e! drop the draft — u brings it back). The mode is shown
// (-- NORMAL -- / -- INSERT --) with what is typed so far of a command (a count: 10d).
// No top-level DOM access (Node-importable).
import * as api from './api.js';
import { splitMemo, joinMemo, memoEol, normalizeEol, memoKeyAction, revealScrollTop } from './memo-logic.js';
import { createVi, viKey, viKeyFromEvent, viLeaveInsert, viCommand, viSearch, viReload, viPending } from './vi-logic.js';
import { isFocusTrapKey } from './inbox-logic.js';
import { LINK_SELECTOR, resolveDocLink, linkHref, docLinks, linkChoices } from './docview-logic.js';

const LINE_PX = 40;
export const MEMO_NOTICE = '외부에서 바뀜 — 저장하면 덮어씀(Esc: 취소하고 다시 읽기)';
/** The same notice while vi editing (Esc does not leave normal mode). */
export const MEMO_NOTICE_VI = '외부에서 바뀜 — 저장하면 덮어씀(:r 다시 읽기 · :r! 버리고 다시 읽기)';
export const MEMO_NO_MARKER = '구분 헤딩(## 메모) 없음 — 파일 전체를 보여 주고 편집합니다';

const deps = {
  render: async () => null, // (body, rel, paneId) → {frag, images}: docview.js renderMarkdown
  loadImages: () => {}, // (rel, images, alive): docview.js loadImages
  confirm: async () => false,
  toast: (m) => console.error('[agentboard]', m),
  choose: async () => null, // (title, options) → value | null: the 「링크 열기」 list (f, 12-02)
  vi: null, // tests: a fixed `() => bool`; null = follow memo_settings (spec §8 V3 b)
  measureCaret: null, // tests: (textarea, index) → {top, height} | null; null = measureCaretDom (plan 261209 ①)
};

// The vi cursor's place in the editor (plan 261209 ①): a hidden copy of the text with the
// textarea's font, padding, width and wrapping, the character at the cursor in a span. Long lines
// wrap, so counting line breaks would drift. One copy for all memo panes, emptied after each use.
const MIRROR_STYLE = ['boxSizing', 'paddingTop', 'paddingRight', 'paddingBottom', 'paddingLeft', 'borderTopWidth',
  'borderRightWidth', 'borderBottomWidth', 'borderLeftWidth', 'borderStyle', 'fontFamily', 'fontSize', 'fontWeight',
  'fontStyle', 'lineHeight', 'letterSpacing', 'wordSpacing', 'tabSize', 'textIndent', 'textTransform', 'whiteSpace',
  'wordBreak', 'overflowWrap'];
let mirror = null;

/** `{top, height}` (px, in the textarea's scroll coordinates) of the character at `index` of
 * textarea `ed`; null without layout (Node tests). */
function measureCaretDom(ed, index) {
  if (typeof getComputedStyle !== 'function' || !ed || !ed.ownerDocument || !ed.ownerDocument.body) return null;
  const doc = ed.ownerDocument;
  const cs = getComputedStyle(ed);
  if (!mirror || !mirror.isConnected) {
    mirror = doc.createElement('div');
    mirror.setAttribute('aria-hidden', 'true');
    doc.body.appendChild(mirror);
  }
  const s = mirror.style;
  for (const p of MIRROR_STYLE) s[p] = cs[p];
  Object.assign(s, { position: 'absolute', visibility: 'hidden', top: '0', left: '-99999px', height: 'auto', overflow: 'hidden' });
  // the text's width = the textarea's without its scrollbar
  s.width = `${ed.clientWidth + (parseFloat(cs.borderLeftWidth) || 0) + (parseFloat(cs.borderRightWidth) || 0)}px`;
  const v = ed.value;
  const cp = v.codePointAt(index);
  const ch = cp === undefined || v[index] === '\n' ? '​' : String.fromCodePoint(cp);
  const mark = doc.createElement('span');
  mark.textContent = ch;
  // the text after the cursor too: it decides where the cursor's word wraps
  mirror.replaceChildren(doc.createTextNode(v.slice(0, index)), mark, doc.createTextNode(v.slice(index + ch.length)));
  // the span's box is the glyphs' (15px at 13px Consolas), centered in the line box (19.5px):
  // report the line box
  const lh = parseFloat(cs.lineHeight);
  const h = mark.offsetHeight;
  const r = lh > h ? { top: mark.offsetTop - (lh - h) / 2, height: lh } : { top: mark.offsetTop, height: h };
  mirror.replaceChildren();
  return r;
}

/** `{render, loadImages, confirm(msg, opts), toast(msg, kind?), choose(title, options)}` (app.js). */
export function configureMemo(d) {
  Object.assign(deps, d);
}

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = text;
  return e;
}

function button(action, label, title) {
  const b = el('button', 'memo-btn', label);
  b.type = 'button';
  b.tabIndex = -1;
  b.dataset.action = action;
  b.title = title;
  return b;
}

/**
 * Mount the memo view for pane `paneId`; returns `{el, focus(), dispose()}` (pane.js mounts it
 * once per pane id and disposes it with the pane).
 */
export function mountMemo(paneId) {
  const root = el('div', 'memo');
  root.tabIndex = -1;
  const bar = el('div', 'memo-bar');
  const hint = el('span', 'memo-hint');
  const btns = el('span', 'memo-btns');
  bar.append(el('span', 'memo-title', '메모'), hint, btns);
  const warn = el('div', 'memo-warn hidden', MEMO_NO_MARKER);
  const notice = el('div', 'memo-notice hidden', MEMO_NOTICE);
  const view = el('div', 'memo-body');
  const content = el('div', 'memo-content markdown-body');
  const editor = el('textarea', 'memo-edit');
  editor.spellcheck = false;
  view.appendChild(content);
  // vi: mode / message line and the ":" "/" command line (shown only while vi editing)
  const viBar = el('div', 'memo-vi hidden');
  const viMode = el('span', 'memo-vi-mode');
  const viPrefix = el('span', 'memo-vi-prefix');
  const cmdline = el('input', 'memo-cmdline hidden');
  cmdline.type = 'text';
  cmdline.spellcheck = false;
  viBar.append(viMode, viPrefix, cmdline);
  root.append(bar, warn, notice, view, viBar);

  const st = {
    disposed: false,
    mode: 'read', // 'read' | 'edit'
    shown: 'read', // what `view` holds
    path: 'MEMO.md',
    text: null, // MEMO.md as last read or saved
    latest: null, // splitMemo(text)
    memo: null, // the split the read view shows
    base: null, // the split the current edit started from (its header is saved back)
    external: false, // MEMO.md changed while editing
    reading: false,
    readAgain: false, // a change / reload request during a read or save: read once more after
    force: false,
    saving: false,
    asking: false,
    watching: false,
    gen: 0, // render generation: an older render never overwrites a newer one
    vi: null, // vi-logic state while vi editing (null: plain editor)
    viCmd: null, // ':' | '/' while the command line is open
  };

  function show() {
    const editing = st.mode === 'edit';
    root.classList.toggle('editing', editing);
    warn.classList.toggle('hidden', !st.memo || st.memo.marker);
    notice.classList.toggle('hidden', !(editing && st.external));
    notice.textContent = st.vi ? MEMO_NOTICE_VI : MEMO_NOTICE;
    viBar.classList.toggle('hidden', !(editing && st.vi));
    hint.textContent = !editing ? 'e 편집 · r 다시 읽기 · f 링크' : st.vi ? ':w 저장 · :wq 저장하고 닫기 · :q! 버리기 · :r 다시 읽기' : 'Ctrl+Enter 저장 · Esc 취소';
    btns.replaceChildren(
      ...(editing
        ? [button('save', '저장', 'Ctrl+Enter'), button('cancel', '취소', 'Esc')]
        : [button('edit', '편집', 'e')]),
    );
    if (st.shown !== st.mode) {
      view.replaceChildren(editing ? editor : content);
      st.shown = st.mode;
    }
  }

  async function renderRead() {
    const gen = ++st.gen;
    const body = st.memo ? st.memo.body : '';
    if (!body.trim()) {
      content.replaceChildren(el('div', 'memo-empty', '메모가 비어 있습니다 — e: 편집'));
      return;
    }
    let r;
    try {
      r = await deps.render(body, st.path, paneId);
    } catch (err) {
      if (gen === st.gen && !st.disposed) content.replaceChildren(el('div', 'memo-error', `메모를 표시할 수 없습니다: ${err}`));
      return;
    }
    if (gen !== st.gen || st.disposed || !r) return;
    content.replaceChildren(r.frag);
    deps.loadImages(st.path, r.images || [], () => gen === st.gen && !st.disposed);
  }

  /** memo_read (one at a time). A change re-renders the read view; while editing it only raises
   * the notice. `force` (r): re-render even when the text did not change. */
  async function read({ force = false } = {}) {
    if (st.disposed) return;
    if (force) st.force = true;
    if (st.reading || st.saving) {
      st.readAgain = true;
      return;
    }
    st.reading = true;
    let r;
    try {
      r = await api.memoRead();
    } catch (err) {
      st.reading = false;
      if (st.disposed) return;
      if (st.text == null) {
        content.replaceChildren(el('div', 'memo-error', `메모를 읽을 수 없습니다: ${err}`), el('div', 'memo-empty', 'r: 다시 읽기'));
      } else {
        deps.toast(err);
      }
      readMore();
      return;
    }
    st.reading = false;
    if (st.disposed) return;
    const first = st.text == null;
    const text = String((r && r.text) ?? '');
    if (r && r.path) st.path = r.path;
    if (!st.watching) {
      st.watching = true;
      api.docWatch(paneId, st.path).catch((e) => deps.toast(e));
    }
    const changed = text !== st.text;
    st.text = text;
    st.latest = splitMemo(text);
    const forced = st.force;
    st.force = false;
    if (st.mode === 'edit') {
      if (changed && !first) {
        st.external = true;
        show();
      }
    } else if (changed || first || forced) {
      st.memo = st.latest;
      show();
      renderRead();
    }
    readMore();
  }

  function readMore() {
    if (st.readAgain && !st.disposed && !st.reading && !st.saving) {
      st.readAgain = false;
      read();
    }
  }

  function edit() {
    if (!st.memo || st.mode === 'edit') return;
    st.mode = 'edit';
    st.base = st.memo;
    st.external = false;
    editor.value = st.base.body;
    st.vi = viOn() ? createVi(normalizeEol(st.base.body, '\n')) : null;
    show();
    editor.focus({ preventScroll: true });
    if (st.vi) {
      paintVi(); // normal mode at the top, read-only
      return;
    }
    const n = editor.value.length;
    editor.setSelectionRange(n, n); // cursor at the end
    editor.scrollTop = editor.scrollHeight;
  }

  // ---- vi (spec §8)

  /** Mirror the vi state into the textarea: text, read-only outside insert mode, the cursor (a
   * one-character selection in normal mode), and the mode / message line. */
  function paintVi() {
    const v = st.vi;
    if (!v) return;
    if (editor.value !== v.text) editor.value = v.text;
    editor.readOnly = v.mode !== 'insert';
    const c = v.cursor;
    if (v.mode === 'insert') editor.setSelectionRange(c, c);
    else {
      const cp = v.text.codePointAt(c);
      const w = cp === undefined || v.text[c] === '\n' ? 0 : cp > 0xffff ? 2 : 1;
      editor.setSelectionRange(c, c + w);
    }
    revealCursor(c);
    const typed = viPending(v);
    viMode.textContent = `${v.mode === 'insert' ? '-- INSERT --' : '-- NORMAL --'}${typed ? ` ${typed}` : ''}${v.message ? `  ${v.message}` : ''}`;
  }

  /** Scroll the editor so the vi cursor at `index` shows with one line to spare (plan 261209 ①):
   * WebView2 does not scroll a textarea to a selection set by code. */
  function revealCursor(index) {
    const r = (deps.measureCaret || measureCaretDom)(editor, index);
    if (!r) return;
    const top = revealScrollTop(editor.scrollTop, editor.clientHeight || 0, r.top, r.height, r.height);
    if (top !== editor.scrollTop) editor.scrollTop = top;
  }

  const viewRows = () => Math.max(2, Math.floor((editor.clientHeight || 0) / 20)) || 10;

  function openCmd(kind) {
    st.viCmd = kind;
    viPrefix.textContent = kind;
    cmdline.value = '';
    cmdline.classList.remove('hidden');
    cmdline.focus({ preventScroll: true });
  }

  function closeCmd() {
    st.viCmd = null;
    viPrefix.textContent = '';
    cmdline.classList.add('hidden');
    if (st.mode === 'edit') editor.focus({ preventScroll: true });
  }

  function viAction(a) {
    if (!a) return;
    if (a.type === 'prompt') openCmd(a.kind);
    else if (a.type === 'save') save({ stay: true });
    else if (a.type === 'saveQuit') save();
    else if (a.type === 'quit') a.force ? cancel() : leaveEdit();
    else if (a.type === 'reload') reloadEdit();
  }

  /** vi :r / :e (viCommand checked the draft; :r! / :e! drop it): MEMO.md as it is on disk now
   * replaces the editor text and becomes the base whose header a save writes back; editing goes
   * on. Keys pressed while the file is read win: an edit or insert mode by then keeps the draft. */
  async function reloadEdit() {
    if (st.mode !== 'edit' || !st.vi) return;
    if (st.saving) {
      st.vi = { ...st.vi, message: '저장하는 중입니다 — 끝난 뒤 다시 :r' };
      paintVi();
      return;
    }
    const before = st.vi;
    let r;
    try {
      r = await api.memoRead();
    } catch (err) {
      deps.toast(err);
      return;
    }
    if (st.disposed || st.mode !== 'edit' || !st.vi || st.vi.mode !== 'normal' || st.vi.text !== before.text) return;
    const text = String((r && r.text) ?? '');
    if (r && r.path) st.path = r.path;
    st.text = text;
    st.latest = splitMemo(text);
    st.base = st.latest;
    st.external = false;
    st.vi = viReload(st.vi, normalizeEol(st.base.body, '\n'));
    show();
    paintVi();
  }

  function submitCmd() {
    const kind = st.viCmd;
    const line = cmdline.value;
    closeCmd();
    const r = kind === '/' ? viSearch(st.vi, line) : viCommand(st.vi, line);
    st.vi = r.state;
    paintVi();
    viAction(r.action);
  }

  /** A keydown while vi editing (after the app router; bubble phase on the applet). */
  function onViKey(e) {
    if (e.target === cmdline) {
      if (e.isComposing) return; // Enter / Esc finish a Hangul composition first
      if (e.code === 'Enter' || e.code === 'NumpadEnter') {
        e.preventDefault();
        e.stopPropagation();
        submitCmd();
      } else if (e.code === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        closeCmd();
      }
      return; // typing into the command line
    }
    const v = st.vi;
    const k = viKeyFromEvent(e, v.mode);
    if (!k) {
      // normal mode: nothing else may act on the (read-only) textarea; insert mode: typing
      if (v.mode === 'normal' && !e.ctrlKey && !e.altKey && !e.metaKey) e.preventDefault();
      return;
    }
    e.preventDefault();
    e.stopPropagation();
    if (k === 'C-Enter') {
      if (v.mode === 'insert') st.vi = viLeaveInsert(v, editor.value, editor.selectionStart ?? editor.value.length);
      save();
      return;
    }
    if (v.mode === 'insert') {
      st.vi = viLeaveInsert(v, editor.value, editor.selectionStart ?? editor.value.length); // Esc / Ctrl+[
      paintVi();
      return;
    }
    const r = viKey(v, k, { rows: viewRows() });
    st.vi = r.state;
    paintVi();
    viAction(r.action);
  }

  const dirty = () => normalizeEol(editor.value, '\n') !== normalizeEol(st.base.body, '\n');

  function leaveEdit() {
    const hadFocus = root.contains(document.activeElement);
    st.mode = 'read';
    st.external = false;
    st.base = null;
    st.vi = null;
    st.viCmd = null;
    editor.readOnly = false;
    cmdline.classList.add('hidden');
    st.memo = st.latest || st.memo;
    show();
    renderRead();
    if (hadFocus) root.focus({ preventScroll: true }); // the editor left the document
  }

  /** Save header + edited body. `stay` (vi :w): keep editing — the saved text becomes the base. */
  async function save({ stay = false } = {}) {
    if (st.mode !== 'edit' || st.saving) return;
    const base = st.base;
    const text = joinMemo(base.header, normalizeEol(editor.value, memoEol(base.header + base.body)), base.marker);
    st.saving = true;
    try {
      await api.memoSave(text);
    } catch (err) {
      st.saving = false;
      deps.toast(err); // stay in the editor with the draft
      readMore();
      return;
    }
    st.saving = false;
    if (st.disposed) return;
    st.text = text;
    st.latest = splitMemo(text);
    if (stay && st.mode === 'edit') {
      st.base = st.latest;
      st.external = false;
      if (st.vi) st.vi = { ...st.vi, base: st.vi.text, message: '저장했습니다' };
      show();
      paintVi();
    } else {
      leaveEdit();
    }
    readMore();
  }

  async function cancel() {
    if (st.mode !== 'edit' || st.asking) return;
    if (dirty()) {
      st.asking = true;
      let ok = false;
      try {
        ok = await deps.confirm('편집한 메모를 버릴까요?\n저장하지 않은 내용은 사라집니다.', { enterYes: false });
      } finally {
        st.asking = false;
      }
      if (st.disposed || st.mode !== 'edit') return;
      if (!ok) {
        editor.focus({ preventScroll: true });
        return;
      }
    }
    const external = st.external;
    leaveEdit();
    if (external) read({ force: true }); // "Esc: 취소하고 다시 읽기"
  }

  const actions = {
    edit,
    reload: () => read({ force: true }),
    scrollDown: () => view.scrollBy(0, LINE_PX),
    scrollUp: () => view.scrollBy(0, -LINE_PX),
    top: () => {
      view.scrollTop = 0;
    },
    bottom: () => {
      view.scrollTop = view.scrollHeight;
    },
    save,
    cancel,
    links,
  };

  /** f (read view): the memo's links in a list; the chosen one goes where a click would. */
  async function links() {
    if (st.mode !== 'read' || st.asking) return;
    const choices = linkChoices(docLinks(content));
    if (!choices.length) {
      deps.toast('메모에 링크가 없습니다', 'info');
      return;
    }
    st.asking = true;
    let href = null;
    try {
      href = await deps.choose('링크 열기 — ↑↓ · Enter · Esc', choices);
    } finally {
      st.asking = false;
    }
    if (href != null && !st.disposed && !followLink(href)) deps.toast('메모에서는 http/https 링크만 엽니다', 'info');
  }

  /** A memo link (click or f): http(s) → the system browser (true); anything else is not opened. */
  function followLink(href) {
    const r = resolveDocLink(st.path, href);
    if (r.type === 'external') api.docOpenUrl(r.url).catch((err) => deps.toast(err));
    return r.type === 'external';
  }

  const onKey = (e) => {
    if (e.defaultPrevented) return; // the app key router / an overlay owns it
    if (isFocusTrapKey(e)) {
      e.preventDefault(); // focus never wanders into a neighbouring terminal
      return;
    }
    if (st.mode === 'edit' && st.vi) {
      onViKey(e);
      return;
    }
    const a = memoKeyAction(e, st.mode);
    if (!a) return; // in the editor: typing
    e.preventDefault();
    e.stopPropagation();
    actions[a]();
  };

  const onMouse = (e) => {
    const b = e.target && e.target.closest ? e.target.closest('button[data-action]') : null;
    if (!b || !root.contains(b)) return;
    e.preventDefault(); // keep DOM focus where it is (the editor keeps its draft and cursor)
    actions[b.dataset.action]();
  };

  // links in the rendered body never navigate the WebView: http(s) → system browser, else nothing
  const onClick = (e) => {
    const a = e.target && e.target.closest ? e.target.closest(LINK_SELECTOR) : null;
    if (!a || !content.contains(a)) return;
    e.preventDefault();
    if (e.type !== 'click' || e.button !== 0) return;
    followLink(linkHref(a));
  };
  const onDbl = (e) => {
    if (st.mode === 'read' && content.contains(e.target)) edit();
  };
  const onDrag = (e) => e.preventDefault();

  root.addEventListener('keydown', onKey);
  root.addEventListener('mousedown', onMouse);
  root.addEventListener('click', onClick);
  root.addEventListener('auxclick', onClick);
  root.addEventListener('dblclick', onDbl);
  root.addEventListener('dragstart', onDrag);
  // memo.vi (config.json): read at mount and after every settings reload; applies to the next edit
  let viSetting = false;
  const loadSettings = () =>
    api.memoSettings().then(
      (r) => {
        if (!st.disposed) viSetting = !!(r && r.vi);
      },
      () => {}, // unknown: plain editing
    );
  const viOn = () => (typeof deps.vi === 'function' ? !!deps.vi() : viSetting);
  const unlistenCfg = api.on('config-reloaded', () => {
    if (!st.disposed) loadSettings();
  });
  loadSettings();
  const unlisten = api.on('doc-changed', (p) => {
    if (p && p.paneId === paneId && !st.disposed) read();
  });

  show();
  read();

  return {
    el: root,
    focus() {
      if (st.mode === 'edit') {
        const target = st.viCmd ? cmdline : editor;
        if (document.activeElement !== target) target.focus({ preventScroll: true });
        return;
      }
      if (!root.contains(document.activeElement)) root.focus({ preventScroll: true });
    },
    dispose() {
      if (st.disposed) return;
      st.disposed = true;
      st.gen++;
      root.removeEventListener('keydown', onKey);
      root.removeEventListener('mousedown', onMouse);
      root.removeEventListener('click', onClick);
      root.removeEventListener('auxclick', onClick);
      root.removeEventListener('dblclick', onDbl);
      root.removeEventListener('dragstart', onDrag);
      for (const u of [unlisten, unlistenCfg]) Promise.resolve(u).then((f) => typeof f === 'function' && f(), () => {});
      api.docUnwatch(paneId).catch(() => {});
      root.remove();
    },
  };
}
