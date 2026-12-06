// Sidebar 「하는 일」 (plan 261204 사이드바 하는일 §3): one dim line under an agent pane's name —
// (a) the session's terminal title (board_status `titles`) → (c) the Manager's 진행 todo →
// (d) what a team pane was hired for (`note`). Shells and documents get none.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { sidebarTree, renderSidebar, paneDoing } from '../../src/groups.js';

const leaf = (id) => ({ leaf: id });
const split = (...ids) => ({ split: 'vertical', sizes: ids.map(() => 100 / ids.length), children: ids.map(leaf) });
const run = { state: 'running' };
const term = { type: 'terminal' };
const pane = (id, extra = {}) => ({ id, name: id, tab: 't', kind: term, status: run, attention: false, promptWarning: false, ...extra });
const entry = { idle: true, lastPrompt: null, lastReply: null, updatedAt: 0 };
const todo = (title, state, owner = 'billing') => ({ id: title, title, text: '', owner, item: '', state });

function workspace() {
  return {
    groupLayout: leaf('g'),
    groups: { g: { id: 'g', name: 'work', tabIds: ['t'], activeTabId: 't' } },
    tabs: { t: { id: 't', name: 'billing', role: 'manager', layout: split('mgr', 'lead', 'm1', 'plain', 'sh', 'doc') } },
    panes: {
      mgr: pane('mgr', { name: 'Manager', role: 'manager', sessionName: 'billing' }),
      lead: pane('lead', { role: 'lead', team: 'a', sessionName: 'billing-a-lead', note: '팀 a — 결제 오류 회신' }),
      m1: pane('m1', { role: 'member', team: 'a', sessionName: 'billing-a-m1', note: '회신 초안 작성 담당' }),
      plain: pane('plain', { name: 'claude' }),
      sh: pane('sh', { name: '셸' }),
      doc: pane('doc', { name: 'plan.md', kind: { type: 'applet', kind: 'doc' }, docPath: 'C:/w/plan.md' }),
    },
    focus: { groupId: 'g' },
  };
}

test('(a) the terminal title first, for role panes and for claude panes with a board entry', () => {
  const ws = workspace();
  const board = {
    panes: { mgr: entry, plain: entry },
    titles: { mgr: '오늘 할 일 정리', lead: '회신 검토', plain: '사이드바 작업 요약 표시의 장점', sh: '셸 제목은 안 씀', doc: 'x' },
  };
  const todos = [todo('결제 오류 회신', 'active')];
  const d = (id) => paneDoing(ws, id, board, todos);
  assert.equal(d('mgr'), '오늘 할 일 정리', 'the title beats the 진행 todo');
  assert.equal(d('lead'), '회신 검토', 'a role pane without a board entry yet still shows its title');
  assert.equal(d('plain'), '사이드바 작업 요약 표시의 장점');
  assert.equal(d('sh'), '', 'a shell (no role, no board entry): none, whatever its title');
  assert.equal(d('doc'), '', 'a document: none');
});

test('(c) a Manager without a title: its own 진행 todo (owner = the tab name)', () => {
  const ws = workspace();
  const board = { panes: { mgr: entry }, titles: {} };
  const d = (todos) => paneDoing(ws, 'mgr', board, todos);
  assert.equal(d([todo('대기 건', 'waiting'), todo('결제 오류 회신', 'active'), todo('끝난 건', 'done')]), '결제 오류 회신');
  assert.equal(d([todo('다른 Manager 건', 'active', 'ops')]), '', "another Manager's todo");
  assert.equal(d([todo('보류 건', 'held'), todo('대기 건', 'waiting')]), '', 'only 진행 counts');
  assert.equal(d(null), '', 'todo_list not read yet');
  assert.equal(paneDoing(ws, 'lead', { panes: {}, titles: {} }, [todo('결제 오류 회신', 'active')]), '팀 a — 결제 오류 회신', 'a lead is no Manager: its note');
});

test('(d) a team pane without a title: what it was hired for', () => {
  const ws = workspace();
  assert.equal(paneDoing(ws, 'm1', null, null), '회신 초안 작성 담당', 'before board_status answers');
  assert.equal(paneDoing(ws, 'lead', { panes: {}, titles: {} }, []), '팀 a — 결제 오류 회신');
  assert.equal(paneDoing(ws, 'mgr', null, null), '', 'a Manager has no note');
  assert.equal(paneDoing(ws, 'nope', null, null), '', 'an unknown pane');
});

test('sidebarTree carries `doing` beside name and symbol', () => {
  const ws = workspace();
  const board = { panes: { mgr: { ...entry, idle: false } }, titles: { mgr: '오늘 할 일 정리' } };
  const panes = sidebarTree(ws, board, [])[0].tabs[0].panes;
  assert.deepEqual(
    panes.map((p) => [p.name, p.symbol, p.doing]),
    [
      ['Manager', '●', '오늘 할 일 정리'],
      ['lead', '◌', '팀 a — 결제 오류 회신'],
      ['m1', '◌', '회신 초안 작성 담당'],
      ['claude', '', ''],
      ['셸', '', ''],
      ['plan.md', '', ''],
    ],
  );
  assert.equal(sidebarTree(ws)[0].tabs[0].panes[2].doing, '회신 초안 작성 담당', 'board and todos optional');
});

/** Minimal document for renderSidebar: elements keep children, class, text, title, listeners. */
function fakeDocument() {
  const mk = (tag) => ({
    tagName: String(tag).toUpperCase(),
    children: [],
    className: '',
    title: '',
    textContent: '',
    listeners: {},
    get firstChild() {
      return this.children[0];
    },
    appendChild(c) {
      this.children.push(c);
      return c;
    },
    addEventListener(t, f) {
      (this.listeners[t] ||= []).push(f);
    },
  });
  return { createElement: mk };
}
const all = (el) => [el, ...(el.children || []).flatMap(all)];

test('renderSidebar: a dim line under the pane name (full text in its title), none for shells; it selects the pane too', () => {
  globalThis.document = fakeDocument();
  try {
    const ws = workspace();
    const long = '가'.repeat(150);
    const board = { panes: { mgr: entry }, titles: { mgr: long } };
    const host = { replaceChildren(c) { this.child = c; } };
    const picked = [];
    renderSidebar(host, ws, { board, todos: [], onSelect: (g, t, p) => picked.push([g, t, p]) });
    const els = all(host.child);
    const names = els.filter((e) => e.className.startsWith('tree-pane')).map((e) => e.textContent);
    assert.deepEqual(names, ['○ Manager', '◌ lead', '◌ m1', 'claude', '셸', 'plan.md'], 'the name line is unchanged');
    const doing = els.filter((e) => e.className === 'tree-doing');
    assert.deepEqual(doing.map((e) => [e.textContent, e.title]), [
      [long, long],
      ['팀 a — 결제 오류 회신', '팀 a — 결제 오류 회신'],
      ['회신 초안 작성 담당', '회신 초안 작성 담당'],
    ]);
    const li = els.find((e) => e.tagName === 'LI' && e.children[0].textContent === '◌ m1');
    assert.equal(li.children[1], doing[2], 'the line sits in the pane item, right under its name');
    doing[2].listeners.mousedown[0]({ preventDefault() {} });
    assert.deepEqual(picked, [['g', 't', 'm1']]);
  } finally {
    delete globalThis.document;
  }
});

test('the 「…」 cut is CSS (one line, ellipsis), dim and indented', () => {
  const css = readFileSync(new URL('../../src/style.css', import.meta.url), 'utf8');
  const rule = /\.tree-doing\s*\{([^}]*)\}/.exec(css);
  assert.ok(rule, '.tree-doing rule');
  for (const p of [/white-space:\s*nowrap/, /overflow:\s*hidden/, /text-overflow:\s*ellipsis/, /color:\s*var\(--muted\)/, /padding-left:/]) {
    assert.match(rule[1], p);
  }
});

test('app.js: todo_list cached and re-read on todo-changed (one read at a time), passed to the sidebar', () => {
  const src = readFileSync(new URL('../../src/app.js', import.meta.url), 'utf8');
  assert.match(src, /api\.on\('todo-changed', refreshTodos\)/);
  const at = src.indexOf('function refreshTodos()');
  assert.ok(at > 0, 'refreshTodos');
  const body = src.slice(at, src.indexOf('\n}\n', at));
  assert.match(body, /\.todoList\(\)/);
  assert.match(body, /todosAgain = true/, 'a request while one is in flight runs once more after');
  assert.match(body, /renderChrome\(/);
  assert.match(src, /renderSidebar\(\$\('sidebar-tree'\), ws, \{[^}]*\bboard\b[^}]*\btodos\b/);
});
