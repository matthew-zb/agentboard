// The mounted inbox applet (2026-12-02, inbox 3f1f): opening an item does not mark it read, Space
// (or the 「읽음」 button) toggles read / unread, and none of it moves the item in the list.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mountInbox, configureInbox } from '../../src/inbox.js';

/** A small DOM: elements with classes, data-*, children, events and `.a.b` / `tag.a[data-x]` selectors. */
function fakeDocument() {
  const doc = { activeElement: null };
  const SEL = /^([a-z]*)((?:\.[\w-]+)*)(?:\[data-([\w-]+)\])?$/;
  const matches = (e, sel) => {
    const m = SEL.exec(sel);
    if (!m || !e.classList) return false;
    if (m[1] && e.tagName !== m[1].toUpperCase()) return false;
    for (const c of m[2].split('.').filter(Boolean)) if (!e.classList.contains(c)) return false;
    return !m[3] || e.dataset[m[3]] !== undefined;
  };
  const tree = (e) => [e, ...(e.children || []).flatMap(tree)];
  const mk = (tag) => {
    const classes = new Set();
    const e = {
      tagName: String(tag).toUpperCase(),
      children: [],
      parent: null,
      listeners: {},
      dataset: {},
      scrollTop: 0,
      _text: null,
      get className() {
        return [...classes].join(' ');
      },
      set className(v) {
        classes.clear();
        for (const c of String(v).split(/\s+/).filter(Boolean)) classes.add(c);
      },
      classList: {
        add: (...c) => c.forEach((x) => classes.add(x)),
        remove: (...c) => c.forEach((x) => classes.delete(x)),
        toggle: (c, on) => ((on ?? !classes.has(c)) ? classes.add(c) : classes.delete(c), classes.has(c)),
        contains: (c) => classes.has(c),
      },
      get textContent() {
        return this._text ?? this.children.map((c) => c.textContent).join('');
      },
      set textContent(v) {
        this._text = String(v);
        this.children = [];
      },
      appendChild(c) {
        c.parent = this;
        this.children.push(c);
        return c;
      },
      append(...cs) {
        for (const c of cs) this.appendChild(typeof c === 'string' ? text(c) : c);
      },
      replaceChildren(...cs) {
        this.children = [];
        this._text = null;
        this.append(...cs);
      },
      remove() {
        if (this.parent) this.parent.children = this.parent.children.filter((c) => c !== this);
      },
      contains(n) {
        return tree(this).includes(n);
      },
      querySelector(sel) {
        return tree(this).slice(1).find((x) => matches(x, sel)) || null;
      },
      closest(sel) {
        for (let x = this; x; x = x.parent) if (matches(x, sel)) return x;
        return null;
      },
      focus() {
        doc.activeElement = this;
      },
      scrollBy() {},
      scrollIntoView() {},
      addEventListener(t, f) {
        (this.listeners[t] ||= []).push(f);
      },
      removeEventListener(t, f) {
        this.listeners[t] = (this.listeners[t] || []).filter((x) => x !== f);
      },
    };
    return e;
  };
  const text = (t) => ({ tagName: '#text', children: [], textContent: String(t) });
  doc.createElement = mk;
  doc.createTextNode = text;
  doc.body = mk('body');
  return doc;
}

const item = (id, created, state, read) => ({
  id,
  ownerName: 'billing',
  title: `제목 ${id}`,
  check: [],
  risk: [],
  source: 'slack',
  refs: [],
  state,
  read,
  issue: null,
  issuePath: null,
  created: `2026-12-02T${created}:00+09:00`,
  timeline: [],
});

/** Fake Tauri over an in-memory inbox: inbox_list, inbox_mark_read / _unread (then inbox-changed). */
function setup(items) {
  const t = { items, calls: [], listeners: {}, version: 1 };
  globalThis.document = fakeDocument();
  t.emit = (ev, payload) => (t.listeners[ev] || []).forEach((cb) => cb({ payload }));
  globalThis.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        t.calls.push([cmd, args]);
        if (cmd === 'inbox_list') return { version: t.version, items: t.items.map((it) => ({ ...it })), unknownOwners: [] };
        if (cmd === 'inbox_mark_read' || cmd === 'inbox_mark_unread') {
          const it = t.items.find((x) => x.id === args.id);
          it.read = cmd === 'inbox_mark_read';
          t.version++;
          setTimeout(() => t.emit('inbox-changed', null), 0);
        }
        return null;
      },
    },
    event: {
      listen: async (ev, cb) => {
        (t.listeners[ev] ||= []).push(cb);
        return () => {
          t.listeners[ev] = t.listeners[ev].filter((x) => x !== cb);
        };
      },
    },
  };
  t.marks = () => t.calls.filter((c) => c[0] === 'inbox_mark_read' || c[0] === 'inbox_mark_unread').map((c) => `${c[0].slice(11)} ${c[1].id}`);
  return t;
}

const settle = async () => {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
};

const nodes = (e) => [e, ...(e.children || []).flatMap(nodes)];
const rows = (m) => nodes(m.el).filter((e) => e.classList && e.classList.contains('inbox-row'));
const order = (m) => rows(m).map((r) => r.dataset.id);
const bold = (m) => rows(m).filter((r) => r.classList.contains('unread')).map((r) => r.dataset.id);

function press(m, code) {
  const ev = { code, target: m.el, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, isComposing: false, repeat: false, defaultPrevented: false };
  ev.preventDefault = () => (ev.defaultPrevented = true);
  ev.stopPropagation = () => {};
  for (const f of m.el.listeners.keydown || []) f(ev);
  return ev;
}

function mouse(m, target) {
  const ev = { target, button: 0, defaultPrevented: false };
  ev.preventDefault = () => (ev.defaultPrevented = true);
  for (const f of m.el.listeners.mousedown || []) f(ev);
}

test('opening an item never marks it read; Space and the 읽음 button toggle it; the order never moves', async () => {
  const t = setup([item('c', '10:00', 'new', false), item('a', '12:00', 'new', false), item('b', '11:00', 'close_proposed', false)]);
  const m = mountInbox();
  await settle();
  assert.deepEqual(order(m), ['a', 'b', 'c'], 'newest first');
  assert.deepEqual(bold(m), ['a', 'b', 'c']);
  // Enter opens the selected (first) item: still bold, nothing marked
  press(m, 'Enter');
  await settle();
  assert.ok(m.el.classList.contains('view-detail'));
  assert.deepEqual(t.marks(), []);
  assert.deepEqual(bold(m), ['a', 'b', 'c']);
  // Space: read — the bold goes, the place stays
  assert.ok(press(m, 'Space').defaultPrevented);
  await settle();
  assert.deepEqual(t.marks(), ['read a']);
  assert.deepEqual(bold(m), ['b', 'c']);
  assert.deepEqual(order(m), ['a', 'b', 'c']);
  // Space again: unread (a mistaken Space is undone the same way)
  press(m, 'Space');
  await settle();
  assert.deepEqual(t.marks(), ['read a', 'unread a']);
  assert.deepEqual(bold(m), ['a', 'b', 'c']);
  // a click on a row opens it: not read either
  mouse(m, rows(m).find((r) => r.dataset.id === 'c'));
  await settle();
  assert.equal(nodes(m.el).find((e) => e.classList && e.classList.contains('inbox-detail')).dataset.id, 'c');
  assert.deepEqual(t.marks(), ['read a', 'unread a']);
  // the detail's 「읽음 (Space)」 button
  const btn = () => nodes(m.el).find((e) => e.dataset && e.dataset.action === 'read');
  assert.equal(btn().textContent, '읽음 (Space)');
  mouse(m, btn());
  await settle();
  assert.deepEqual(t.marks(), ['read a', 'unread a', 'read c']);
  assert.equal(btn().textContent, '안 읽음으로 (Space)');
  assert.deepEqual(order(m), ['a', 'b', 'c'], 'still where it was');
  // in the list (Esc), Space acts on the selected row; j moves without marking anything
  press(m, 'Escape');
  press(m, 'KeyK');
  press(m, 'Space');
  await settle();
  assert.deepEqual(t.marks(), ['read a', 'unread a', 'read c', 'read b']);
  assert.deepEqual(bold(m), ['a']);
  assert.deepEqual(order(m), ['a', 'b', 'c']);
  // a new item comes in on top
  t.items.push(item('d', '13:00', 'new', false));
  t.version++;
  t.emit('inbox-changed', null);
  await settle();
  assert.deepEqual(order(m), ['d', 'a', 'b', 'c']);
  m.dispose();
  delete globalThis.document;
  delete globalThis.__TAURI__;
});

test('c (종료) on any open item (12-02): a new item asks with 「종료 제안 전」 and closes; a done one says 이미 완료', async () => {
  const t = setup([item('a', '12:00', 'new', true), item('b', '11:00', 'done', true)]);
  const asked = [];
  const toasts = [];
  configureInbox({
    confirm: async (msg, opts) => (asked.push([msg, opts]), true),
    toast: (msg) => toasts.push(msg),
  });
  const m = mountInbox();
  await settle();
  assert.deepEqual(order(m), ['a'], 'done hidden by default');
  press(m, 'KeyC');
  await settle();
  assert.equal(asked.length, 1);
  assert.ok(asked[0][0].includes('\n종료 제안 전입니다 — 그래도 종료합니다.\n'), asked[0][0]);
  assert.equal(asked[0][1].enterYes, false, 'Enter is not yes — Y only');
  assert.deepEqual(t.calls.filter((c) => c[0] === 'inbox_confirm_done').map((c) => c[1].id), ['a']);
  assert.ok(toasts.includes('완료로 바꿨습니다'), toasts.join(' / '));
  // a done item: refused in the applet with the same words as the backend, nothing asked
  press(m, 'KeyH');
  await settle();
  press(m, 'KeyJ');
  await settle();
  press(m, 'KeyC');
  await settle();
  assert.equal(asked.length, 1);
  assert.equal(toasts.at(-1), '이미 완료된 항목입니다');
  assert.equal(t.calls.filter((c) => c[0] === 'inbox_confirm_done').length, 1);
  m.dispose();
  configureInbox({ confirm: async () => false, toast: (msg) => console.error('[agentboard]', msg) });
  delete globalThis.document;
  delete globalThis.__TAURI__;
});

// 머리줄 단축키 표시 (2026-12-02 todo-actions §9): the head's span.inbox-keys follows the view
test('the head line key hint follows the view: list → Enter detail → Tab file list → Esc back', async () => {
  const LIST = 'j/k 이동 · Enter 열기 · Space 읽음 · c 종료 · d 삭제 · i 할일로 · s 자료 · u 이슈';
  const DETAIL = 'j/k 스크롤 · Esc 목록 · Space 읽음 · c 종료 · d 삭제 · i 할일로 · s 자료 · u 이슈';
  const FILES = 'j/k 이동 · Enter 문서 탭(.md) · Esc/Tab 나가기';
  const t = setup([item('a', '12:00', 'new', true), { ...item('b', '11:00', 'in_progress', true), issue: 'b', issuePath: 'C:\\w\\issues\\b' }]);
  const plain = globalThis.__TAURI__.core.invoke;
  globalThis.__TAURI__.core.invoke = async (cmd, args) => {
    if (cmd !== 'inbox_issue_files') return plain(cmd, args);
    t.calls.push([cmd, args]);
    return { input: [{ name: 'a.md', path: 'C:\\w\\issues\\b\\input\\a.md', isMd: true }], output: [] };
  };
  const m = mountInbox();
  await settle();
  const keys = () => nodes(m.el).find((e) => e.classList && e.classList.contains('inbox-keys'));
  const hint = () => nodes(m.el).find((e) => e.classList && e.classList.contains('inbox-hint'));
  assert.equal(keys().textContent, LIST);
  assert.equal(keys().title, LIST);
  assert.equal(hint().textContent, 'h: 완료 보기', 'the h hint stays');
  // the head spans the inbox (12-02): a child of the applet root, above the list | detail body
  const byClass = (c) => nodes(m.el).find((e) => e.classList && e.classList.contains(c));
  const head = byClass('inbox-head');
  assert.equal(head.parent, m.el, 'the head is a child of the applet root');
  assert.equal(byClass('inbox-list').parent, byClass('inbox-body'), 'the list column is in the body');
  assert.equal(byClass('inbox-detail').parent, byClass('inbox-body'), 'the detail column is in the body');
  assert.equal(keys().closest('.inbox-list'), null, 'the keys are not in the list column');
  press(m, 'Enter');
  await settle();
  assert.equal(keys().textContent, DETAIL, 'no issue: no Tab 파일');
  assert.equal(keys().title, DETAIL);
  // detail view: the head (count · keys · h) is still drawn — narrow panes hide only the list column
  assert.ok(m.el.classList.contains('view-detail'));
  assert.equal(byClass('inbox-head').parent, m.el);
  assert.equal(keys().closest('.inbox-list'), null);
  assert.equal(byClass('inbox-count').textContent, '인박스 2건');
  assert.equal(hint().textContent, 'h: 완료 보기');
  press(m, 'Escape');
  await settle();
  assert.equal(keys().textContent, LIST);
  // an item with issue files: the detail adds 「Tab 파일」, Tab shows the file list's keys
  press(m, 'KeyJ');
  press(m, 'Enter');
  await settle();
  assert.equal(keys().textContent, `${DETAIL} · Tab 파일`);
  press(m, 'Tab');
  await settle();
  assert.equal(keys().textContent, FILES);
  press(m, 'Escape'); // leaves the file list, stays in the detail
  await settle();
  assert.equal(keys().textContent, `${DETAIL} · Tab 파일`);
  press(m, 'Escape');
  await settle();
  assert.equal(keys().textContent, LIST);
  assert.ok(t.calls.some((c) => c[0] === 'inbox_issue_files'));
  m.dispose();
  delete globalThis.document;
  delete globalThis.__TAURI__;
});

test('d (삭제): the dialog says it cannot be undone (Y only), then 「삭제했습니다」 (12-02)', async () => {
  const t = setup([item('a', '12:00', 'new', true)]);
  const asked = [];
  const toasts = [];
  configureInbox({
    confirm: async (msg, opts) => (asked.push([msg, opts]), true),
    toast: (msg) => toasts.push(msg),
  });
  const m = mountInbox();
  await settle();
  press(m, 'KeyD');
  await settle();
  assert.equal(asked.length, 1);
  assert.ok(asked[0][0].includes('되돌릴 수 없습니다') && !asked[0][0].includes('보관'), asked[0][0]);
  assert.equal(asked[0][1].enterYes, false, 'Enter is not yes — Y only');
  assert.deepEqual(t.calls.filter((c) => c[0] === 'inbox_delete').map((c) => c[1].id), ['a']);
  assert.deepEqual(toasts, ['삭제했습니다']);
  m.dispose();
  configureInbox({ confirm: async () => false, toast: (msg) => console.error('[agentboard]', msg) });
  delete globalThis.document;
  delete globalThis.__TAURI__;
});
