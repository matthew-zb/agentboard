// Sidebar issues (plan 261206 사이드바이슈표시, 안 a): `⏳N` after a tab's name (open issues of its
// issues/README.md list), a press → that tab's issue list → the issue's files (the issue list
// first) → the tab's Manager pane shows the file in its preview pane; palette 「이슈 목록 보기」.
// The backend is faked: issue_counts / issue_list / issue_view_files answers in the spec's shape.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { sidebarTree, renderSidebar } from '../../src/groups.js';
import {
  tabIssues,
  issueMark,
  issueOptions,
  fileOptions,
  workspaceOptions,
  paletteIssueTab,
  openIssueCommands,
  issueFlow,
  issuesPaletteFlow,
  README_LABEL,
  NO_FILES_NOTICE,
  NO_WORKSPACE_NOTICE,
  TITLE_MAX,
  ISSUE_REFRESH_MS,
} from '../../src/issues-logic.js';
import { paletteItems, paletteSearchText } from '../../src/overlay-logic.js';
import { PENDING_IDS } from '../../src/commands.js';
import * as api from '../../src/api.js';

const leaf = (id) => ({ leaf: id });
const split = (...ids) => ({ split: 'horizontal', sizes: ids.map(() => 100 / ids.length), children: ids.map(leaf) });
const run = { state: 'running' };
const term = { type: 'terminal' };
const pane = (id, tab, extra = {}) => ({ id, name: id, tab, kind: term, status: run, attention: false, promptWarning: false, ...extra });

// three tabs: two Manager workspaces (billing, docs) and the Dispatcher; values made up
function workspace() {
  return {
    groupLayout: { split: 'horizontal', sizes: [50, 50], children: [leaf('g1'), leaf('g2')] },
    groups: {
      g1: { id: 'g1', name: 'main', tabIds: ['d', 'b'], activeTabId: 'd' },
      g2: { id: 'g2', name: 'side', tabIds: ['c'], activeTabId: 'c' },
    },
    tabs: {
      d: { id: 'd', name: 'Dispatcher', isDispatcher: true, layout: leaf('dp'), lastFocusedPaneId: 'dp' },
      b: { id: 'b', name: 'billing', role: 'manager', layout: split('bm', 'bl'), lastFocusedPaneId: 'bl' },
      c: { id: 'c', name: 'docs', role: 'manager', layout: split('cs', 'cm'), lastFocusedPaneId: 'cs' },
    },
    panes: {
      dp: pane('dp', 'd', { role: 'dispatcher' }),
      bm: pane('bm', 'b', { name: 'Manager', role: 'manager' }),
      bl: pane('bl', 'b', { role: 'lead', team: 'a' }),
      cs: pane('cs', 'c', { name: '셸' }),
      cm: pane('cm', 'c', { name: 'Manager', role: 'manager' }),
    },
    focus: { groupId: 'g1' },
  };
}

const COUNTS = { b: { open: 28, hold: 2 }, c: { open: 0, hold: 0 } };

const ROWS = [
  { id: '260101_old', title: '끝난 일', status: '✅ 완료', state: 'done' },
  { id: '260608_login', title: '로그인 실패 회신', status: '⏳ 진행 — 업체 회신 대기', state: 'open' },
  { id: 'TICKET-12', title: '보류된 펌웨어 확인', status: '⏸ 보류 (부품)', state: 'hold' },
  { id: '260610_wifi', title: '와이파이 끊김', status: '⏳ 분석', state: 'open' },
  { id: '260611_misc', title: '상태 칸이 이상한 줄', status: '?', state: 'other' },
];

const VIEW = {
  readme: 'W:/root/billing/issues/README.md',
  files: [
    { path: 'W:/root/billing/issues/260608_login/03.산출물/261203_회신.md', sub: '03.산출물' },
    { path: 'W:/root/billing/issues/260608_login/03.산출물/분석/로그.txt', sub: '03.산출물' },
    { path: 'W:\\root\\billing\\issues\\260608_login\\01.입수자료\\사진.png', sub: '01.입수자료' },
  ],
};

// ---------------------------------------------------------------- the count and the tree

test('tabIssues: the tab entry of issue_counts(), null when the tab is not listed', () => {
  assert.deepEqual(tabIssues(COUNTS, 'b'), { open: 28, hold: 2 });
  assert.equal(tabIssues(COUNTS, 'd'), null, 'no README → not listed');
  assert.equal(tabIssues(null, 'b'), null);
  assert.deepEqual(tabIssues({ x: { open: -1, hold: 'many' } }, 'x'), { open: 0, hold: 0 }, 'odd numbers read as 0');
  assert.equal(issueMark({ open: 28, hold: 2 }), '⏳28');
  assert.equal(issueMark({ open: 0, hold: 2 }), '', 'held only: no mark (the count is ⏳ only)');
  assert.equal(issueMark(null), '');
});

test('sidebarTree: each tab carries its issues ({open, hold} or null)', () => {
  const tree = sidebarTree(workspace(), null, null, COUNTS);
  const tabs = Object.fromEntries(tree.flatMap((g) => g.tabs).map((t) => [t.id, t.issues]));
  assert.deepEqual(tabs, { d: null, b: { open: 28, hold: 2 }, c: { open: 0, hold: 0 } });
  // without counts (sidebar never shown, an older backend): all null
  assert.ok(sidebarTree(workspace()).flatMap((g) => g.tabs).every((t) => t.issues === null));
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

test('renderSidebar: ⏳N after the tab name only when issues are open (0 and null show nothing)', () => {
  globalThis.document = fakeDocument();
  try {
    const host = { replaceChildren(c) { this.child = c; } };
    renderSidebar(host, workspace(), { issues: COUNTS, onSelect() {}, onIssues() {} });
    const els = all(host.child);
    const marks = els.filter((e) => e.className === 'tree-issues');
    assert.deepEqual(marks.map((e) => [e.textContent, e.title]), [['⏳28', '진행 중 이슈 28개 — 눌러서 목록']]);
    const billing = els.find((e) => e.className.startsWith('tree-tab') && e.textContent === 'billing');
    assert.equal(billing.children[0], marks[0], 'inside the tab line, right after the name');
    // no counts at all → no mark anywhere
    renderSidebar(host, workspace(), { onSelect() {} });
    assert.equal(all(host.child).filter((e) => e.className === 'tree-issues').length, 0);
  } finally {
    delete globalThis.document;
  }
});

test('renderSidebar: pressing ⏳N opens the list and does not select the tab', () => {
  globalThis.document = fakeDocument();
  try {
    const host = { replaceChildren(c) { this.child = c; } };
    const picked = [];
    const lists = [];
    renderSidebar(host, workspace(), { issues: COUNTS, onSelect: (...a) => picked.push(a), onIssues: (t) => lists.push(t) });
    const els = all(host.child);
    const mark = els.find((e) => e.className === 'tree-issues');
    let stopped = false;
    let prevented = false;
    mark.listeners.mousedown[0]({ preventDefault: () => (prevented = true), stopPropagation: () => (stopped = true) });
    assert.deepEqual(lists, ['b']);
    assert.ok(stopped, 'stopPropagation: the tab line under it must not select the tab');
    assert.ok(prevented, 'preventDefault: the terminal keeps the DOM focus');
    assert.deepEqual(picked, []);
    // the tab line itself still selects the tab
    const billing = els.find((e) => e.className.startsWith('tree-tab') && e.textContent === 'billing');
    billing.listeners.mousedown[0]({ preventDefault() {} });
    assert.deepEqual(picked, [['g1', 'b', null]]);
  } finally {
    delete globalThis.document;
  }
});

test('the mark is inline in the tab line (sidebar spans are blocks), names stay text only', () => {
  const css = readFileSync(new URL('../../src/style.css', import.meta.url), 'utf8');
  const rule = /#sidebar-tree \.tree-issues\s*\{([^}]*)\}/.exec(css);
  assert.ok(rule, '#sidebar-tree .tree-issues rule');
  assert.match(rule[1], /display:\s*inline/);
  assert.match(rule[1], /cursor:\s*pointer/);
  const src = readFileSync(new URL('../../src/groups.js', import.meta.url), 'utf8');
  assert.doesNotMatch(src, /innerHTML/, 'README text and names are data: textContent only');
});

// ---------------------------------------------------------------- the lists

test('issueOptions: ⏳ first, then ⏸ (hint 보류), each in README order; ✅ and others left out', () => {
  const opts = issueOptions(ROWS);
  assert.deepEqual(opts.map((o) => o.value), ['260608_login', '260610_wifi', 'TICKET-12']);
  assert.deepEqual(opts[0], { label: '로그인 실패 회신', hint: '260608_login · ⏳ 진행 — 업체 회신 대기', value: '260608_login' });
  assert.equal(opts[2].hint, '보류 · TICKET-12 · ⏸ 보류 (부품)');
  assert.deepEqual(issueOptions(null), []);
  assert.deepEqual(issueOptions([{ id: '', title: 'x', state: 'open' }, null]), [], 'rows without a folder name are skipped');
});

test('issueOptions: the label is the 이슈 cell cut at 80 (the list search reads labels), else the folder name', () => {
  const long = '가'.repeat(120);
  const [a, b] = issueOptions([
    { id: '260612_long', title: long, status: '⏳', state: 'open' },
    { id: '260613_untitled', title: '', status: '⏳', state: 'open' },
  ]);
  assert.equal([...a.label].length, TITLE_MAX);
  assert.ok(a.label.endsWith('…'));
  assert.equal(b.label, '260613_untitled');
});

test('fileOptions: the issue list (README) first, then the files in the backend order', () => {
  const opts = fileOptions(VIEW);
  assert.deepEqual(opts[0], { label: README_LABEL, hint: 'issues/README.md', value: VIEW.readme });
  assert.deepEqual(
    opts.slice(1).map((o) => [o.label, o.hint, o.value]),
    [
      ['261203_회신.md', '03.산출물', VIEW.files[0].path],
      ['분석/로그.txt', '03.산출물', VIEW.files[1].path],
      ['사진.png', '01.입수자료', VIEW.files[2].path],
    ],
  );
  assert.deepEqual(fileOptions({ readme: VIEW.readme, files: [] }).map((o) => o.label), [README_LABEL]);
  // the backend's `name` (path under the sub-folder, `/` separators) is the label when given
  const named = fileOptions({ readme: VIEW.readme, files: [{ ...VIEW.files[1], name: '분석/로그.txt' }, { path: 'W:/x/03.산출물/a.md', sub: '03.산출물', name: 'a.md' }] });
  assert.deepEqual(named.slice(1).map((o) => o.label), ['분석/로그.txt', 'a.md']);
});

test('workspaceOptions: tabs with open or held issues, most ⏳ first', () => {
  const ws = workspace();
  const counts = { b: { open: 3, hold: 0 }, c: { open: 28, hold: 2 }, d: { open: 0, hold: 0 } };
  assert.deepEqual(workspaceOptions(ws, counts), [
    { label: 'docs ⏳28', hint: '보류 2', value: 'c' },
    { label: 'billing ⏳3', hint: '', value: 'b' },
  ]);
  // held only: listed after the open ones, without a ⏳ mark
  assert.deepEqual(workspaceOptions(ws, { b: { open: 0, hold: 1 }, c: { open: 1, hold: 0 } }).map((o) => o.label), ['docs ⏳1', 'billing']);
  assert.deepEqual(workspaceOptions(ws, {}), []);
});

test('paletteIssueTab: the focused tab when it has open issues, else null (ask first)', () => {
  const ws = workspace();
  assert.equal(paletteIssueTab(ws, COUNTS), null, 'the Dispatcher tab has no README');
  ws.groups.g1.activeTabId = 'b';
  assert.equal(paletteIssueTab(ws, COUNTS), 'b');
  ws.focus.groupId = 'g2';
  assert.equal(paletteIssueTab(ws, COUNTS), null, 'docs: README but nothing open');
});

// ---------------------------------------------------------------- opening

test('openIssueCommands: focus the tab on its Manager pane, then the preview on the right (focus stays)', () => {
  const ws = workspace();
  const p = VIEW.files[0].path;
  assert.deepEqual(openIssueCommands(ws, 'b', p), [
    { type: 'setFocus', group: 'g1', tab: 'b', pane: 'bm' },
    { type: 'openPathSplit', pane: 'bm', path: p, dir: 'horizontal', focus: false },
  ]);
  // the Manager pane is found even when another pane was focused last
  assert.equal(openIssueCommands(ws, 'c', p)[0].pane, 'cm');
  // no Manager pane → the tab's last focused pane
  ws.panes.bm.role = undefined;
  assert.equal(openIssueCommands(ws, 'b', p)[0].pane, 'bl');
  assert.deepEqual(openIssueCommands(ws, 'gone', p), []);
});

test('openIssueCommands: un-maximizes what would hide the Manager pane', () => {
  const ws = workspace();
  ws.groupMaximized = 'g2';
  ws.tabs.b.maximizedPaneId = 'bl';
  const cmds = openIssueCommands(ws, 'b', 'W:/x.md');
  assert.deepEqual(cmds.slice(0, 2), [
    { type: 'setGroupMaximized', group: null },
    { type: 'setMaximized', tab: 'b', pane: null },
  ]);
});

/** Fake deps: canned answers, the chooser answers in order and records what it was shown. */
function deps({ rows = ROWS, view = VIEW, counts = COUNTS, answers = [] } = {}) {
  const log = { choose: [], toast: [], open: [], list: [], view: [] };
  const queue = [...answers];
  return {
    log,
    list: async (t) => (log.list.push(t), rows),
    viewFiles: async (t, id) => (log.view.push([t, id]), view),
    counts: async () => counts,
    choose: async (title, options) => {
      log.choose.push({ title, options });
      const a = queue.shift();
      return typeof a === 'function' ? a(options) : a ?? null;
    },
    toast: (text, kind) => log.toast.push([text, kind]),
    open: (t, path) => log.open.push([t, path]),
  };
}

test('issueFlow: issue → file (README first row) → open in that tab', async () => {
  const d = deps({ answers: ['260608_login', (opts) => opts[1].value] });
  const path = await issueFlow('b', 'billing', d);
  assert.equal(path, VIEW.files[0].path);
  assert.deepEqual(d.log.list, ['b']);
  assert.deepEqual(d.log.view, [['b', '260608_login']]);
  assert.equal(d.log.choose.length, 2);
  assert.equal(d.log.choose[1].options[0].label, README_LABEL, 'the file list starts with the issue list');
  assert.deepEqual(d.log.open, [['b', VIEW.files[0].path]]);
});

test('issueFlow: an issue folder with nothing to show opens the README at once, with the notice', async () => {
  const d = deps({ view: { readme: VIEW.readme, files: [] }, answers: ['TICKET-12'] });
  assert.equal(await issueFlow('b', 'billing', d), VIEW.readme);
  assert.equal(d.log.choose.length, 1, 'no second chooser');
  assert.deepEqual(d.log.toast, [[NO_FILES_NOTICE, 'info']]);
  assert.deepEqual(d.log.open, [['b', VIEW.readme]]);
});

test('issueFlow: Esc at either step opens nothing; no open issue → a notice', async () => {
  let d = deps({ answers: [null] });
  assert.equal(await issueFlow('b', 'billing', d), null);
  assert.deepEqual(d.log.open, []);
  d = deps({ answers: ['260608_login', null] });
  assert.equal(await issueFlow('b', 'billing', d), null);
  assert.deepEqual(d.log.open, []);
  d = deps({ rows: [ROWS[0]] });
  assert.equal(await issueFlow('b', 'billing', d), null);
  assert.equal(d.log.choose.length, 0);
  assert.equal(d.log.toast.length, 1);
});

test('issueFlow: a refused list rejects (the app toasts the Korean message)', async () => {
  const d = deps();
  d.list = async () => {
    throw new Error('issues/README.md 를 읽지 못했습니다');
  };
  await assert.rejects(issueFlow('b', 'billing', d), /README/);
});

test('issuesPaletteFlow: a tab without open issues asks for the workspace first', async () => {
  const d = deps({ answers: ['b', '260610_wifi', (opts) => opts[0].value] });
  const path = await issuesPaletteFlow(workspace(), d); // focused = Dispatcher
  assert.equal(path, VIEW.readme);
  assert.deepEqual(d.log.choose[0].options, [{ label: 'billing ⏳28', hint: '보류 2', value: 'b' }]);
  assert.deepEqual(d.log.open, [['b', VIEW.readme]]);
});

test('issuesPaletteFlow: the focused tab with open issues lists at once; none anywhere → notice', async () => {
  const ws = workspace();
  ws.groups.g1.activeTabId = 'b';
  let d = deps({ answers: [null] });
  await issuesPaletteFlow(ws, d);
  assert.match(d.log.choose[0].title, /billing/, 'straight to billing’s issue list');
  d = deps({ counts: {} });
  assert.equal(await issuesPaletteFlow(workspace(), d), null);
  assert.deepEqual(d.log.toast, [[NO_WORKSPACE_NOTICE, 'info']]);
});

// ---------------------------------------------------------------- palette · api · app wiring

test('palette: 「이슈 목록 보기」 with hidden words, no default key; listed once even when bound', () => {
  const ws = workspace();
  const items = paletteItems(ws, {});
  const it = items.filter((i) => i.action.id === 'issues.list');
  assert.equal(it.length, 1);
  assert.equal(it[0].label, '이슈 목록 보기');
  for (const w of ['이슈', 'issue', 'issues', '목록', '사이드바']) assert.ok(paletteSearchText(it[0]).includes(w), w);
  const bound = paletteItems(ws, { bindings: { 'issues.list': 'Ctrl+Alt+u' } }).filter((i) => i.action.id === 'issues.list');
  assert.equal(bound.length, 1, 'the binding loop skips it (NOT_LISTED)');
  assert.equal(bound[0].hint, 'Ctrl+Alt+u');
  assert.equal(paletteItems(ws, { has: (id) => id !== 'issues.list' }).filter((i) => i.action.id === 'issues.list').length, 0);
  const defaults = JSON.parse(readFileSync(new URL('../../src-tauri/defaults/keybindings.json', import.meta.url), 'utf8'));
  assert.equal(defaults['issues.list'], null, 'bindable from keybindings.json, no default key');
  assert.ok(PENDING_IDS.includes('issues.list'));
});

test('api: issue_counts / issue_list / issue_view_files in the spec shape', async () => {
  const calls = [];
  globalThis.__TAURI__ = { core: { invoke: async (name, args) => (calls.push([name, args]), null) } };
  try {
    await api.issueCounts();
    await api.issueList('b');
    await api.issueViewFiles('b', '260608_login');
  } finally {
    delete globalThis.__TAURI__;
  }
  assert.deepEqual(calls, [
    ['issue_counts', undefined],
    ['issue_list', { tabId: 'b' }],
    ['issue_view_files', { tabId: 'b', id: '260608_login' }],
  ]);
});

test('app.js: counts read only while the sidebar is shown — on show, every 30 s, after inbox changes', () => {
  const src = readFileSync(new URL('../../src/app.js', import.meta.url), 'utf8');
  assert.equal(ISSUE_REFRESH_MS, 30_000);
  const at = src.indexOf('function refreshIssues()');
  assert.ok(at > 0, 'refreshIssues');
  const body = src.slice(at, src.indexOf('\n}\n', at));
  assert.match(body, /if \(!sidebarShown\(\)\) return;/, 'hidden: never asked');
  assert.match(body, /\.issueCounts\(\)/);
  assert.match(body, /issuesAgain = true/, 'one read at a time, once more after');
  const set = src.slice(src.indexOf('function setSidebar('), src.indexOf('\n}\n', src.indexOf('function setSidebar(')));
  assert.match(set, /clearInterval\(issuesTimer\)/);
  assert.match(set, /setInterval\(refreshIssues, ISSUE_REFRESH_MS\)/);
  assert.match(src, /case 'sidebar':\n\s*setSidebar\(\);/, 'the palette toggle goes through setSidebar');
  assert.doesNotMatch(src.replace(/function setSidebar[\s\S]*?\n}\n/, ''), /toggleSidebar\(/, 'no other toggle bypasses the timer');
  assert.match(src, /api\.on\('inbox-changed', refreshIssues\)/);
  assert.match(src, /renderSidebar\(\$\('sidebar-tree'\), ws, \{[^}]*\bissues: issueCounts\b[^}]*\bonIssues: openIssueList\b/);
  assert.match(src, /registerCommand\('issues\.list'/);
});
