// Tab / pane activity icons (plan 261202 탭상태아이콘 F1): status-logic.js, pure.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { paneActivity, tabActivity, paneLabel } from '../../src/status-logic.js';
import { renderTabBar } from '../../src/tabs.js';
import { paneHeader, paneMark, statusSymbol, setTermColors, setClaudeThemes } from '../../src/pane.js';
import { sidebarTree, renderGroupChrome } from '../../src/groups.js';
import { hiddenAttentionTabs, attentionGroups } from '../../src/attention-logic.js';
import { dashboardRows, closeProposedByTab } from '../../src/dashboard-logic.js';
import { buildDashboard } from '../../src/dashboard.js';

const NOW = Date.parse('2026-12-02T18:00:00+09:00');
const MIN = 60000;
const run = { state: 'running' };
const role = (r, extra = {}) => ({ id: 'p', name: 'billing', role: r, kind: { type: 'terminal' }, status: run, attention: false, promptWarning: false, ...extra });
const shell = (extra = {}) => ({ id: 's', name: '셸', kind: { type: 'terminal' }, status: run, attention: false, promptWarning: false, ...extra });
const busy = (extra = {}) => ({ idle: false, lastPrompt: null, lastReply: null, updatedAt: NOW - MIN, ...extra });
const idle = (extra = {}) => ({ idle: true, lastPrompt: null, lastReply: null, updatedAt: NOW - 3 * MIN, ...extra });
const pick = (a) => a && { sym: a.sym, cls: a.cls, name: a.name, title: a.title, rank: a.rank };

test('⚠ 확인 필요: attention of kind permission / trust / bell (or no kind — an older backend), or a board error', () => {
  const cases = [
    [{ attention: true, attentionKind: 'permission', attentionReason: '권한 승인 대기' }, busy(), '⚠ 확인 필요 — 권한 승인 대기'],
    [{ attention: true, attentionKind: 'trust', attentionReason: '폴더 신뢰 확인 필요' }, undefined, '⚠ 확인 필요 — 폴더 신뢰 확인 필요'],
    [{ attention: true, attentionKind: 'bell' }, idle(), '⚠ 확인 필요 — 알림(벨)'],
    [{ attention: true, attentionReason: '권한 승인 대기' }, busy(), '⚠ 확인 필요 — 권한 승인 대기'],
    [{}, idle({ error: 'rate_limit' }), '⚠ 확인 필요 — API 오류: rate_limit'],
    [{ attention: true, attentionKind: 'permission', attentionReason: '권한 승인 대기' }, idle({ error: 'server_error' }), '⚠ 확인 필요 — 권한 승인 대기 · API 오류: server_error'],
  ];
  for (const [p, e, title] of cases) {
    assert.deepEqual(pick(paneActivity(role('manager', p), e, NOW)), { sym: '⚠', cls: 'attn', name: '확인 필요', title, rank: 1 }, title);
  }
  assert.equal(paneActivity(role('manager', { attention: true, attentionKind: 'trust' }), undefined, NOW).title, '⚠ 확인 필요', 'no reason text: no dangling dash');
});

test('? 질문 대기: board asking (질문 창 · need_user · MCP 입력), or a question attention before the board says so', () => {
  const ask = (p, e) => pick(paneActivity(role('lead', p), e, NOW));
  assert.deepEqual(ask({}, idle({ asking: '선택지 질문' })), { sym: '?', cls: 'ask', name: '질문 대기', title: '? 질문 대기 — 선택지 질문', rank: 2 });
  assert.equal(ask({}, busy({ asking: 'MCP 입력 요청' })).title, '? 질문 대기 — MCP 입력 요청');
  // need_user: attention (kind question) + asking — the asking text wins; after focus the attention is gone, asking stays
  assert.equal(ask({ attention: true, attentionKind: 'question', attentionReason: '배포 승인?' }, idle({ asking: '배포 승인?' })).title, '? 질문 대기 — 배포 승인?');
  assert.equal(ask({ attention: true, attentionKind: 'question', attentionReason: '배포 승인?' }, idle()).title, '? 질문 대기 — 배포 승인?', 'board not caught up yet');
  assert.equal(ask({ attention: true, attentionKind: 'question' }, undefined).title, '? 질문 대기');
});

test('✕ 꺼짐: exited (code) / failed (message) — role panes and claude panes', () => {
  assert.deepEqual(pick(paneActivity(role('member', { status: { state: 'exited', code: 1 } }), idle(), NOW)), { sym: '✕', cls: 'off', name: '꺼짐', title: '✕ 꺼짐 (코드 1)', rank: 3 });
  assert.equal(paneActivity(role('manager', { status: { state: 'failed', message: 'claude 없음' } }), undefined, NOW).title, '✕ 꺼짐 (실행 실패: claude 없음)');
  assert.equal(paneActivity(role('manager', { status: { state: 'failed' } }), undefined, NOW).title, '✕ 꺼짐 (실행 실패)');
  assert.equal(paneActivity(shell({ status: { state: 'exited', code: 0 } }), idle(), NOW).title, '✕ 꺼짐 (코드 0)', 'claude ran there (board entry)');
});

test('◌ 시작 중: starting, or a running role pane whose SessionStart has not come (no board entry)', () => {
  assert.deepEqual(pick(paneActivity(role('manager', { status: { state: 'starting' } }), undefined, NOW)), { sym: '◌', cls: 'starting', name: '시작 중', title: '◌ 시작 중', rank: 4 });
  assert.equal(paneActivity(role('manager', { status: { state: 'starting' } }), busy(), NOW).sym, '◌', 'a stale entry of the last run');
  assert.equal(paneActivity(role('dispatcher'), undefined, NOW).sym, '◌');
  assert.equal(paneActivity(role('handover'), null, NOW).sym, '◌', 'no board yet');
});

test('● 동작 중 / ○ 대기: board idle; the tooltip has the last prompt / how long idle and the last reply first line', () => {
  assert.deepEqual(pick(paneActivity(role('manager'), busy({ lastPrompt: '빌드 돌려\n로그도' }), NOW)), { sym: '●', cls: 'busy', name: '동작 중', title: '● 동작 중 · ▶ 빌드 돌려 로그도', rank: 5 });
  assert.equal(paneActivity(role('manager'), busy(), NOW).title, '● 동작 중');
  assert.deepEqual(pick(paneActivity(role('member'), idle({ lastReply: '끝났습니다.\n자세한 것은 …' }), NOW)), { sym: '○', cls: 'idle', name: '대기', title: '○ 대기 · 3분 · ◀ 끝났습니다.', rank: 6 });
  assert.equal(paneActivity(role('member'), idle({ updatedAt: NOW - 20000 }), NOW).title, '○ 대기 · 방금');
  assert.equal(paneActivity(role('member'), idle({ updatedAt: NOW - 125 * MIN }), NOW).title, '○ 대기 · 2시간');
  assert.equal(paneActivity(role('member'), idle({ updatedAt: NOW - 50 * 3600000 }), NOW).title, '○ 대기 · 2일');
  assert.equal(paneActivity(role('member'), idle({ updatedAt: 0 }), NOW).title, '○ 대기', 'no time');
  const long = 'ㄱ'.repeat(100);
  assert.equal(paneActivity(role('manager'), busy({ lastPrompt: long }), NOW).title, `● 동작 중 · ▶ ${'ㄱ'.repeat(40)}…`);
  // claude started in a shell (D3b): the board entry makes it a claude pane
  assert.equal(paneActivity(shell(), busy(), NOW).sym, '●');
  assert.equal(paneActivity(shell(), idle(), NOW).sym, '○');
});

test('no icon: applets and document tabs, shells without claude (unless they rang the bell)', () => {
  assert.equal(paneActivity(role(null, { kind: { type: 'applet', kind: 'inbox' } }), undefined, NOW), null);
  assert.equal(paneActivity({ ...shell(), kind: { type: 'applet', kind: 'doc' }, docPath: 'a.md' }, idle(), NOW), null);
  assert.equal(paneActivity(shell(), undefined, NOW), null);
  assert.equal(paneActivity(shell({ status: { state: 'exited', code: 1 } }), undefined, NOW), null, 'a shell that ended: the header keeps its process state');
  assert.equal(paneActivity(shell({ promptWarning: true }), undefined, NOW), null, 'a prompt warning is not an icon');
  assert.equal(paneActivity(shell({ attention: true }), undefined, NOW).sym, '⚠', 'the bell of a shell still needs the user (the old tab ⚠)');
  assert.equal(paneActivity(null, undefined, NOW), null);
});

test('rank on one pane: ⚠ > ? > ✕ > ◌ > ● > ○', () => {
  const perm = { attention: true, attentionKind: 'permission', attentionReason: '권한 승인 대기' };
  assert.equal(paneActivity(role('manager', perm), busy({ asking: '선택지 질문' }), NOW).sym, '⚠');
  assert.equal(paneActivity(role('manager', { status: { state: 'exited', code: 1 } }), idle({ asking: '질문' }), NOW).sym, '?');
  assert.equal(paneActivity(role('manager', { status: { state: 'exited', code: 1 } }), busy(), NOW).sym, '✕');
  assert.equal(paneActivity(role('manager', { status: { state: 'starting' } }), idle(), NOW).sym, '◌');
});

const leaf = (id) => ({ leaf: id });
const split = (...ids) => ({ dir: 'row', sizes: ids.map(() => 100 / ids.length), children: ids.map(leaf) });

test('labels: Manager / 리드(team) / 팀원(team) mN / dispatcher / handover / a plain pane by name', () => {
  assert.equal(paneLabel(role('manager', { name: 'billing' })), 'Manager');
  assert.equal(paneLabel(role('lead', { name: 'billing-a-lead', team: 'a' })), '리드(a)');
  assert.equal(paneLabel(role('member', { name: 'billing-a-m1', team: 'a' })), '팀원(a) m1');
  assert.equal(paneLabel(role('dispatcher', { name: 'dispatcher' })), 'dispatcher');
  assert.equal(paneLabel(role('handover', { name: 'handover' })), 'handover');
  assert.equal(paneLabel(shell({ name: 'build' })), 'build');
});

test('tab: the most urgent pane gives the icon; one tooltip line per pane in tab order; applets left out', () => {
  const panes = {
    mgr: role('manager', { id: 'mgr', name: 'billing' }),
    lead: role('lead', { id: 'lead', name: 'billing-a-lead', team: 'a', attention: true, attentionKind: 'question', attentionReason: '결정 필요' }),
    m1: role('member', { id: 'm1', name: 'billing-a-m1', team: 'a' }),
    memo: { id: 'memo', name: 'memo', kind: { type: 'applet', kind: 'memo' }, status: run, attention: false },
  };
  const tab = { id: 't', name: 'billing', layout: split('mgr', 'memo', 'lead', 'm1') };
  const board = { panes: { mgr: busy({ lastPrompt: '정산 재실행' }), lead: idle({ asking: '결정 필요' }), m1: idle() }, nightly: null };
  const a = tabActivity(tab, panes, board, NOW);
  assert.deepEqual([a.sym, a.cls, a.name], ['?', 'ask', '질문 대기']);
  assert.deepEqual(a.lines, [
    'Manager  ● 동작 중 · ▶ 정산 재실행',
    '리드(a)  ? 질문 대기 — 결정 필요',
    '팀원(a) m1  ○ 대기 · 3분',
  ]);
  assert.equal(a.title, a.lines.join('\n'));
  // the lead answered: ● (the Manager) wins over ○
  const after = tabActivity(tab, { ...panes, lead: { ...panes.lead, attention: false } }, { panes: { ...board.panes, lead: idle() } }, NOW);
  assert.equal(after.sym, '●');
  // a permission prompt anywhere in the tab: ⚠
  const perm = { ...panes, m1: { ...panes.m1, attention: true, attentionKind: 'permission', attentionReason: '권한 승인 대기' } };
  assert.equal(tabActivity(tab, perm, board, NOW).sym, '⚠');
});

test('tab: no icon for applet-only or shell-only tabs; a missing board shows role panes as ◌; dead panes ✕', () => {
  const inbox = { id: 'ib', name: 'inbox', kind: { type: 'applet', kind: 'inbox' }, status: run, attention: false };
  const sh = shell({ id: 'sh' });
  assert.equal(tabActivity({ id: 't', name: 'd', layout: leaf('ib') }, { ib: inbox }, null, NOW), null);
  assert.equal(tabActivity({ id: 't', name: 'w', layout: split('sh', 'ib') }, { sh, ib: inbox }, { panes: {} }, NOW), null);
  const mgr = role('manager', { id: 'mgr' });
  assert.equal(tabActivity({ id: 't', name: 'billing', layout: leaf('mgr') }, { mgr }, null, NOW).sym, '◌', 'before board_status answers');
  assert.equal(tabActivity({ id: 't', name: 'billing', layout: leaf('mgr') }, { mgr: { ...mgr, status: { state: 'exited', code: 0 } } }, null, NOW).sym, '✕');
  assert.equal(tabActivity(null, {}, null, NOW), null);
  assert.equal(tabActivity({ id: 't', name: 'x', layout: leaf('gone') }, {}, null, NOW), null, 'a pane missing from the snapshot');
});

test('remote / older snapshot: JSON without attentionKind, asking, error — the same icons as the fields say', () => {
  const ws = JSON.parse(JSON.stringify({
    panes: {
      mgr: { id: 'mgr', name: 'ops', role: 'manager', kind: { type: 'terminal' }, status: { state: 'running' }, attention: true, attentionReason: '권한 승인 대기', promptWarning: false },
      m1: { id: 'm1', name: 'ops-x-m1', role: 'member', team: 'x', kind: { type: 'terminal' }, status: { state: 'running' }, attention: false, promptWarning: false },
    },
  }));
  const board = JSON.parse(JSON.stringify({ panes: { mgr: { idle: false, lastPrompt: null, lastReply: null, contextTokens: null, updatedAt: NOW - MIN, model: null }, m1: { idle: true, lastPrompt: null, lastReply: null, contextTokens: null, updatedAt: NOW - MIN, model: null } }, nightly: null }));
  const a = tabActivity({ id: 't', name: 'ops', layout: split('mgr', 'm1') }, ws.panes, board, NOW);
  assert.equal(a.sym, '⚠', 'attention without a kind counts as ⚠ (what the tab showed before)');
  assert.deepEqual(a.lines, ['Manager  ⚠ 확인 필요 — 권한 승인 대기', '팀원(x) m1  ○ 대기 · 1분']);
});

// ---- F2: where the icons are drawn — tab bar, pane header, sidebar, status bar ⚠/?, dashboard,
// theme tokens, the app.js board cache

/** Minimal document: elements keep children, classes, text, title, listeners. */
function fakeDocument() {
  const mk = (tag) => {
    const classes = new Set();
    return {
      tagName: String(tag).toUpperCase(),
      children: [],
      dataset: {},
      title: '',
      _text: '',
      listeners: {},
      get className() {
        return [...classes].join(' ');
      },
      set className(v) {
        classes.clear();
        String(v).split(/\s+/).filter(Boolean).forEach((c) => classes.add(c));
      },
      classList: {
        add: (...c) => c.forEach((x) => classes.add(x)),
        remove: (...c) => c.forEach((x) => classes.delete(x)),
        toggle: (c, on) => ((on === undefined ? !classes.has(c) : on) ? classes.add(c) : classes.delete(c)),
        contains: (c) => classes.has(c),
      },
      set textContent(v) {
        this._text = String(v);
        this.children = [];
      },
      get textContent() {
        return this._text + this.children.map((c) => c.textContent).join('');
      },
      append(...c) {
        c.forEach((x) => this.children.push(typeof x === 'string' ? { textContent: x, children: [] } : x));
      },
      appendChild(c) {
        this.children.push(c);
        return c;
      },
      addEventListener(t, f) {
        (this.listeners[t] ||= []).push(f);
      },
    };
  };
  return { createElement: mk, createTextNode: (t) => ({ textContent: String(t), children: [] }) };
}
const withDoc = (fn) => {
  globalThis.document = fakeDocument();
  try {
    return fn();
  } finally {
    delete globalThis.document;
  }
};
const tree = (el) => [el, ...(el.children || []).flatMap(tree)];
const byCls = (el, c) => tree(el).filter((e) => e.classList && e.classList.contains(c));

test('statusSymbol (process only, shells): running has no mark, exited ✕ code, starting ◌, failed ✕ 실패', () => {
  assert.deepEqual(statusSymbol({ status: { state: 'running' } }), { symbol: '', label: '', title: '실행 중', cls: 'running' });
  assert.deepEqual(statusSymbol({ status: { state: 'exited', code: 3 } }), { symbol: '✕', label: '✕ 3', title: '종료됨 (코드 3)', cls: 'exited' });
  assert.equal(statusSymbol({ status: { state: 'starting' } }).label, '◌');
  assert.equal(statusSymbol({ status: { state: 'failed' } }).label, '✕ 실패');
});

test('paneMark: the activity for agent panes (✕ keeps its code), the process state for shells and applets', () => {
  assert.deepEqual(paneMark(role('manager'), busy({ lastPrompt: '빌드' }), NOW), { symbol: '●', label: '●', title: '● 동작 중 · ▶ 빌드', cls: 'act st-busy' });
  assert.deepEqual(paneMark(role('member', { status: { state: 'exited', code: 1 } }), idle(), NOW), { symbol: '✕', label: '✕ 1', title: '✕ 꺼짐 (코드 1)', cls: 'act st-off' });
  assert.equal(paneMark(role('member', { status: { state: 'failed' } }), undefined, NOW).label, '✕ 실패');
  assert.deepEqual(paneMark(shell(), undefined, NOW), { symbol: '', label: '', title: '실행 중', cls: 'running' });
  assert.equal(paneMark(shell({ status: { state: 'exited', code: 0 } }), undefined, NOW).label, '✕ 0');
  assert.equal(paneMark({ ...shell(), kind: { type: 'applet', kind: 'inbox' } }, undefined, NOW).label, '');
});

test('pane header: the mark first; the separate ⚠ only for a prompt warning (no second ⚠ for attention)', () => {
  withDoc(() => {
    const head = (p, e) => {
      const h = paneHeader(p, e, NOW);
      const st = byCls(h, 'pane-status')[0];
      const warn = byCls(h, 'pane-warn')[0];
      return { text: st.textContent, cls: st.className, title: st.title, warn: warn ? warn.title : null };
    };
    assert.deepEqual(head(role('manager'), busy({ lastPrompt: '빌드' })), { text: '●', cls: 'pane-status act st-busy', title: '● 동작 중 · ▶ 빌드', warn: null });
    const perm = head(role('manager', { attention: true, attentionKind: 'permission', attentionReason: '권한 승인 대기' }), busy());
    assert.deepEqual(perm, { text: '⚠', cls: 'pane-status act st-attn', title: '⚠ 확인 필요 — 권한 승인 대기', warn: null });
    const pw = head(role('manager', { promptWarning: true, attention: true, attentionKind: 'bell' }), busy());
    assert.equal(pw.text, '⚠');
    assert.match(pw.warn, /^프롬프트 경고/);
    assert.ok(!pw.warn.includes('주의'), 'the attention is in the mark already');
    assert.deepEqual(head(shell(), undefined), { text: '', cls: 'pane-status running', title: '실행 중', warn: null });
    assert.equal(head(shell({ status: { state: 'exited', code: 0 } }), undefined).text, '✕ 0');
    assert.deepEqual(head(shell({ attention: true }), undefined).warn, null, 'a shell bell: ⚠ in the mark only');
    assert.match(head(shell({ promptWarning: true }), undefined).warn, /^프롬프트 경고/);
  });
});

test('pane header ◐: a Claude pane started with the other theme, before ⟳, on this PC only (plan 261207 A)', () => {
  withDoc(() => {
    globalThis.__TAURI__ = { core: { invoke: async () => null } }; // this PC (api.isRemote() false)
    try {
      setTermColors({}, 'light');
      setClaudeThemes({ p: 'dark', q: 'light' });
      const head = (p) => paneHeader(p, idle(), NOW);
      const markOf = (h) => byCls(h, 'pane-theme-mark')[0];
      const h = head(role('member', { id: 'p' }));
      const m = markOf(h);
      assert.equal(m.textContent, '◐ 어두운 Claude');
      assert.match(m.title, /⟳ 다시 띄우면 지금 테마로/);
      const kids = h.children;
      const at = (c) => kids.findIndex((k) => k.classList && k.classList.contains(c));
      assert.ok(at('spacer') < at('pane-theme-mark') && at('pane-theme-mark') < at('restart'), 'after the spacer, right before ⟳');
      assert.equal(markOf(head(role('member', { id: 'q' }))), undefined, 'started light on a light terminal');
      assert.equal(markOf(head(shell({ id: 'sh' }))), undefined, 'a shell: no Claude theme');
      setTermColors({}, 'dark');
      assert.equal(markOf(head(role('member', { id: 'q' }))).textContent, '◐ 밝은 Claude', 'back to dark: the pane started light');
      assert.equal(markOf(head(role('member', { id: 'p' }))), undefined);
      delete globalThis.__TAURI__;
      assert.equal(markOf(head(role('member', { id: 'q' }))), undefined, 'a remote browser: its theme is its own');
    } finally {
      delete globalThis.__TAURI__;
      setTermColors({}, 'dark');
      setClaudeThemes({});
    }
  });
});

test('tab bar: the activity icon before the name (after ◆), the pane lines in the tab tooltip; no ⚠ badge any more', () => {
  const panes = {
    mgr: role('manager', { id: 'mgr', name: 'billing' }),
    memo: { id: 'memo', name: 'memo', kind: { type: 'applet', kind: 'memo' }, status: run, attention: false },
    d: role('dispatcher', { id: 'd', name: 'dispatcher' }),
    sh: shell({ id: 'sh' }),
    pw: shell({ id: 'pw', promptWarning: true }),
    bell: shell({ id: 'bell', attention: true }),
  };
  const tabs = [
    { id: 't1', name: 'billing', dir: 'C:\\w\\billing', layout: split('mgr', 'memo') },
    { id: 't2', name: 'dispatcher', isDispatcher: true, layout: leaf('d') },
    { id: 't3', name: 'sh', layout: leaf('sh') },
    { id: 't4', name: 'pw', layout: leaf('pw') },
    { id: 't5', name: 'bell', layout: leaf('bell') },
  ];
  const board = { panes: { mgr: busy({ lastPrompt: '정산' }), d: idle({ updatedAt: 0 }) } };
  withDoc(() => {
    const bar = renderTabBar({ id: 'g', name: 'work', activeTabId: 't1' }, tabs, true, { panes, board, nowMs: NOW });
    const tabEls = bar.children.filter((c) => c.classList.contains('tab'));
    const parts = (t) => t.children.map((c) => [c.className, c.textContent]);
    assert.deepEqual(parts(tabEls[0]), [['tab-act act st-busy', '●'], ['tab-name', 'billing']]);
    assert.equal(tabEls[0].title, 'billing — C:\\w\\billing\nManager  ● 동작 중 · ▶ 정산');
    assert.deepEqual(parts(tabEls[1]), [['tab-icon', '◆'], ['tab-act act st-idle', '○'], ['tab-name', 'dispatcher']]);
    assert.equal(tabEls[1].title, 'dispatcher\ndispatcher  ○ 대기');
    assert.deepEqual(parts(tabEls[2]), [['tab-name', 'sh']], 'a shell: no icon');
    assert.equal(tabEls[2].title, 'sh');
    assert.deepEqual(parts(tabEls[3]), [['tab-name', 'pw']], 'a prompt warning stays in the pane header only');
    assert.deepEqual(parts(tabEls[4])[0], ['tab-act act st-attn', '⚠'], 'a shell bell still marks its tab');
    assert.equal(byCls(bar, 'tab-badge').length, 0);
    // no board yet: role panes are ◌
    const early = renderTabBar({ id: 'g', name: 'work', activeTabId: 't1' }, tabs.slice(0, 1), true, { panes, nowMs: NOW });
    assert.equal(byCls(early, 'tab-act')[0].textContent, '◌');
  });
});

test('sidebar: the same marks as the headers (activity for agent panes, nothing for a running shell)', () => {
  const ws = {
    groupLayout: leaf('g'),
    groups: { g: { id: 'g', name: 'work', tabIds: ['t'], activeTabId: 't' } },
    tabs: { t: { id: 't', name: 'billing', layout: split('mgr', 'sh', 'old') } },
    panes: { mgr: role('manager', { id: 'mgr' }), sh: shell({ id: 'sh' }), old: shell({ id: 'old', name: 'old', status: { state: 'exited', code: 2 } }) },
    focus: { groupId: 'g' },
  };
  const marks = (board) => sidebarTree(ws, board)[0].tabs[0].panes.map((p) => p.symbol);
  assert.deepEqual(marks({ panes: { mgr: busy() } }), ['●', '', '✕']);
  assert.deepEqual(marks(null), ['◌', '', '✕'], 'before board_status answers');
  assert.deepEqual(marks(undefined), ['◌', '', '✕']);
});

test('status bar list: ⚠ and ? entries apart (kind from attentionKind), ⚠ first', () => {
  const pane = (id, extra = {}) => ({ id, name: id, attention: false, promptWarning: false, ...extra });
  const ws = {
    groupLayout: { split: 'horizontal', sizes: [50, 50], children: [leaf('g1'), leaf('g2')] },
    groups: { g1: { id: 'g1', name: 'main', tabIds: ['t1'], activeTabId: 't1' }, g2: { id: 'g2', name: 'side', tabIds: ['t2', 't3', 't4'], activeTabId: 't2' } },
    tabs: {
      t1: { id: 't1', name: 'd', layout: leaf('p1') },
      t2: { id: 't2', name: 'api', layout: leaf('p2') },
      t3: { id: 't3', name: 'ops', layout: split('p3', 'p4') },
      t4: { id: 't4', name: 'web', layout: leaf('p5') },
    },
    panes: {
      p1: pane('p1'),
      p2: pane('p2', { attention: true, attentionKind: 'question', attentionReason: '배포할까요' }),
      p3: pane('p3', { attention: true, attentionKind: 'question', attentionReason: '질문' }),
      p4: pane('p4', { attention: true, attentionKind: 'permission', attentionReason: '권한 승인 대기' }),
      p5: pane('p5', { attention: true }),
    },
    focus: { groupId: 'g1' },
    groupMaximized: 'g1',
  };
  const entries = hiddenAttentionTabs(ws);
  assert.deepEqual(entries.map((e) => [e.name, e.kind]), [['api', 'question'], ['ops', 'attention'], ['web', 'attention']]);
  assert.equal(entries[1].pane, 'p4', 'the jump goes to the ⚠ pane of a mixed tab');
  assert.equal(entries[1].reason, '권한 승인 대기');
  const g = attentionGroups(entries);
  assert.deepEqual(g.map((x) => [x.sym, x.cls, x.entries.map((e) => e.name)]), [['⚠', 'st-attn', ['ops', 'web']], ['?', 'st-ask', ['api']]]);
  assert.deepEqual(attentionGroups([]), []);
  assert.deepEqual(attentionGroups(entries.slice(0, 1)).map((x) => x.sym), ['?']);
});

test('dashboard rows: the same mark as the pane header (activity), ✕ with its code; a question reason with ?', () => {
  const snap = {
    workspace: {
      groupLayout: leaf('g'),
      groups: { g: { id: 'g', name: 'work', tabIds: ['t'], activeTabId: 't' } },
      tabs: { t: { id: 't', name: 'billing', role: 'manager', layout: split('m', 'l', 'x') } },
      panes: {
        m: role('manager', { id: 'm', tab: 't', name: 'billing' }),
        l: role('lead', { id: 'l', tab: 't', name: 'billing-a-lead', team: 'a', attention: true, attentionKind: 'question', attentionReason: '결정' }),
        x: role('member', { id: 'x', tab: 't', name: 'billing-a-m1', team: 'a', status: { state: 'exited', code: 1 } }),
      },
    },
  };
  const board = { panes: { m: busy(), l: idle({ asking: '결정' }) } };
  const rows = dashboardRows(snap, { board })[0].rows;
  assert.deepEqual(rows.map((r) => r.activity && r.activity.sym), ['●', '?', '✕']);
  withDoc(() => {
    const el = buildDashboard(document, dashboardRows(snap, { board }));
    assert.deepEqual(byCls(el, 'dash-status').map((s) => [s.textContent, s.className]), [
      ['●', 'dash-status act st-busy'],
      ['?', 'dash-status act st-ask'],
      ['✕ 1', 'dash-status act st-off'],
    ]);
    assert.deepEqual(byCls(el, 'dash-warn').map((s) => s.textContent), ['? 결정']);
  });
});

test('style.css: activity colours are theme tokens (dark and light), one class per state; the old tab badge is gone', () => {
  const css = readFileSync(new URL('../../src/style.css', import.meta.url), 'utf8');
  const block = (sel) => {
    const at = css.indexOf(`${sel} {`);
    assert.ok(at >= 0, sel);
    return css.slice(at, css.indexOf('}', at));
  };
  for (const t of ['--st-attn', '--st-ask', '--st-off', '--st-wait', '--st-busy']) {
    assert.match(block(':root'), new RegExp(`${t}:`), `dark ${t}`);
    assert.match(block(':root[data-theme="light"]'), new RegExp(`${t}:`), `light ${t}`);
  }
  for (const [cls, tok] of [['attn', 'attn'], ['ask', 'ask'], ['off', 'off'], ['starting', 'wait'], ['busy', 'busy'], ['idle', 'wait']]) {
    assert.match(css, new RegExp(`\\.st-${cls}[^{]*\\{[^}]*var\\(--st-${tok}\\)`), `.st-${cls}`);
  }
  assert.ok(!css.includes('.tab-badge'), 'the old tab ⚠ badge rule is gone');
});

test('app.js: one board cache — board-changed → board_status (once more after, if asked meanwhile); headers, tab bars and sidebar get it', () => {
  const src = readFileSync(new URL('../../src/app.js', import.meta.url), 'utf8');
  assert.match(src, /api\.on\('board-changed', refreshBoard\)/);
  const at = src.indexOf('function refreshBoard()');
  assert.ok(at > 0, 'refreshBoard');
  const body = src.slice(at, src.indexOf('\n}\n', at));
  assert.match(body, /\.boardStatus\(\)/);
  assert.match(body, /boardAgain = true/, 'a request while one is in flight runs once more after');
  assert.match(body, /renderMarks\(\)/);
  assert.match(src, /syncPane\(pane, \{[^}]*entry: boardEntryOf\(pane\.id\)/);
  assert.match(src, /renderGroupChrome\(groupsEl, ws, \{[^}]*\bboard\b/);
  assert.match(src, /renderSidebar\(\$\('sidebar-tree'\), ws, \{[^}]*\bboard\b/);
});

// ---- F3 (③): 종료 제안 ✓N after the tab name — the inbox's open close proposals per owner tab

const SINCE = '2026-12-02T10:00:00+09:00';
const PROPOSALS = [
  { id: 'a', ownerName: 'billing', state: 'close_proposed', read: true, created: '2026-12-02T09:00:00+09:00' }, // before the mode
  { id: 'b', ownerName: 'billing', state: 'close_proposed', read: false, created: '2026-12-02T10:10:00+09:00' }, // during
  { id: 'c', ownerName: 'billing', state: 'new', read: false, created: '2026-12-02T09:30:00+09:00' },
  { id: 'd', ownerName: 'api', state: 'in_progress', read: true, created: '2026-12-02T09:00:00+09:00' },
  { id: 'e', ownerName: 'ops', state: 'done', read: true, created: '2026-12-02T09:00:00+09:00' },
  { id: 'f', ownerName: 'ops', state: 'close_proposed', read: true, created: '2026-12-02T10:20:00+09:00' }, // during
];

test('closeProposedByTab: open close proposals per owner tab name, only tabs that have some; the 집중근무 / 전달 멈춤 rule of the inbox', () => {
  assert.deepEqual(closeProposedByTab(PROPOSALS), { billing: 2, ops: 1 });
  for (const mode of ['focus', 'hold']) {
    assert.deepEqual(closeProposedByTab(PROPOSALS, { mode, since: SINCE }), { billing: 1 }, `${mode}: what came during the mode is not counted`);
  }
  assert.deepEqual(closeProposedByTab(PROPOSALS, { mode: 'normal', since: null, released: { from: SINCE, to: '2026-12-02T11:00:00+09:00' } }), { billing: 2, ops: 1 }, 'released: counted again');
  assert.deepEqual(closeProposedByTab(null), {});
  assert.deepEqual(closeProposedByTab([{ id: 'x', state: 'close_proposed', created: SINCE }]), {}, 'no owner');
});

test('tab bar: ✓N after the tab name (apart from the activity icon), tooltip 「종료 제안 N건 — 인박스에서 c」; nothing at 0', () => {
  const panes = { mgr: role('manager', { id: 'mgr' }), sh: shell({ id: 'sh' }) };
  const tabs = [
    { id: 't1', name: 'billing', layout: leaf('mgr') },
    { id: 't2', name: 'api', layout: leaf('sh') },
    { id: 't3', name: 'ops', layout: leaf('sh') },
  ];
  withDoc(() => {
    const bar = renderTabBar({ id: 'g', name: 'work', activeTabId: 't1' }, tabs, true, {
      panes,
      board: { panes: { mgr: idle() } },
      proposed: { billing: 2, ops: 0 },
      nowMs: NOW,
    });
    const tabEls = bar.children.filter((c) => c.classList.contains('tab'));
    const parts = (t) => t.children.map((c) => [c.className, c.textContent]);
    assert.deepEqual(parts(tabEls[0]), [['tab-act act st-idle', '○'], ['tab-name', 'billing'], ['tab-done', '✓2']]);
    assert.equal(byCls(tabEls[0], 'tab-done')[0].title, '종료 제안 2건 — 인박스에서 c');
    assert.deepEqual(parts(tabEls[1]), [['tab-name', 'api']]);
    assert.deepEqual(parts(tabEls[2]), [['tab-name', 'ops']], '0: nothing');
    // no inbox read yet
    const none = renderTabBar({ id: 'g', name: 'work', activeTabId: 't1' }, tabs, true, { panes, nowMs: NOW });
    assert.equal(byCls(none, 'tab-done').length, 0);
  });
});

test('renderGroupChrome hands the board and the close proposals to every tab bar', () => {
  const ws = {
    groupLayout: leaf('g'),
    groups: { g: { id: 'g', name: 'work', tabIds: ['t'], activeTabId: 't' } },
    tabs: { t: { id: 't', name: 'billing', layout: leaf('mgr') } },
    panes: { mgr: role('manager', { id: 'mgr' }) },
    focus: { groupId: 'g' },
  };
  const slot = {
    replaceChildren(...c) {
      this.kids = c;
    },
  };
  const groupEl = { dataset: { group: 'g' }, classList: { toggle() {} }, querySelector: () => slot };
  withDoc(() => {
    renderGroupChrome({ querySelectorAll: () => [groupEl] }, ws, { board: { panes: { mgr: busy() } }, proposed: { billing: 1 }, onSelectTab() {}, onRefocus() {} });
    const tab = slot.kids[0].children.find((c) => c.classList.contains('tab'));
    assert.deepEqual(tab.children.map((c) => c.textContent), ['●', 'billing', '✓1']);
  });
});

// ---- 결정 N (plan 261204 탭결정대기표시 §11): need_user questions not cleared yet (Tab.asks)

const ask = (id, reason, pane = 'mgr', at = '2026-12-06T09:10:00+09:00') => ({ id, reason, at, pane, from: 'billing' });
// decision-logic decisionsByTab: keyed by tab id
const DECISIONS = {
  t1: { count: 2, asks: [ask('q1', '배포 A안 / B안?'), ask('q2', 'PR 머지 승인')] },
  t2: { count: 1, asks: [ask('q3', '키 교체', 'sh')] },
  t3: { count: 0, asks: [] },
  t4: { count: 1, asks: [ask('q4', '설치 시점?', 'd')] },
};
const decisionTabs = () => [
  { id: 't1', name: 'billing', layout: leaf('mgr') },
  { id: 't2', name: 'api', layout: leaf('sh') },
  { id: 't3', name: 'ops', layout: leaf('sh') },
  { id: 't4', name: 'dispatcher', isDispatcher: true, layout: leaf('d') },
];
const decisionPanes = () => ({ mgr: role('manager', { id: 'mgr' }), sh: shell({ id: 'sh' }), d: role('dispatcher', { id: 'd', name: 'dispatcher' }) });
// an event from `target` up through `path` (target first) until stopPropagation, like the DOM
const fire = (path, type, init = {}) => {
  let stopped = false;
  const ev = { type, button: 0, ...init, stopPropagation: () => (stopped = true) };
  for (const el of path) {
    for (const f of el.listeners[type] || []) f(ev);
    if (stopped) break;
  }
  return stopped;
};

test('tab bar: 「결정 N」 after the name and ✓N on every tab with questions (the Dispatcher too), by tab id; none at 0; no tab tooltip over it', () => {
  withDoc(() => {
    const bar = renderTabBar({ id: 'g', name: 'work', activeTabId: 't1' }, decisionTabs(), true, {
      panes: decisionPanes(),
      board: { panes: { mgr: idle() } },
      proposed: { billing: 1 },
      decisions: DECISIONS,
      nowMs: NOW,
    });
    const tabEls = bar.children.filter((c) => c.classList.contains('tab'));
    const parts = (t) => t.children.map((c) => [c.className, c.textContent]);
    assert.deepEqual(parts(tabEls[0]), [['tab-act act st-idle', '○'], ['tab-name', 'billing'], ['tab-done', '✓1'], ['tab-decision', '결정 2']]);
    assert.equal(byCls(tabEls[0], 'tab-decision')[0].title, '', 'an empty title: the tab tooltip does not cover the list');
    assert.deepEqual(parts(tabEls[1]), [['tab-name', 'api'], ['tab-decision', '결정 1']]);
    assert.equal(byCls(tabEls[2], 'tab-decision').length, 0, '0: nothing');
    assert.equal(byCls(tabEls[3], 'tab-decision')[0].textContent, '결정 1', 'G2: the Dispatcher tab has it too');
    // keyed by tab id, not by name
    const byName = renderTabBar({ id: 'g', name: 'work', activeTabId: 't1' }, decisionTabs(), true, { panes: decisionPanes(), decisions: { billing: DECISIONS.t1 }, nowMs: NOW });
    assert.equal(byCls(byName, 'tab-decision').length, 0);
    // no snapshot data yet
    const none = renderTabBar({ id: 'g', name: 'work', activeTabId: 't1' }, decisionTabs(), true, { panes: decisionPanes(), nowMs: NOW });
    assert.equal(byCls(none, 'tab-decision').length, 0);
  });
});

test('tab bar: a mouse click on 「결정 N」 → onDecision(tab id, oldest ask) only (no tab select); the mouse on it → the list; a touch tap → the list, not the focus', () => {
  const calls = [];
  withDoc(() => {
    const bar = renderTabBar({ id: 'g', name: 'work', activeTabId: 't2' }, decisionTabs(), true, {
      panes: decisionPanes(),
      decisions: DECISIONS,
      nowMs: NOW,
      onSelect: (id) => calls.push(['select', id]),
      onRefocus: () => calls.push(['refocus']),
      onDecision: (tabId, a) => calls.push(['focus', tabId, a.id]),
      onDecisionPop: (how, b, tabId, d) => calls.push([how, b.className, tabId, d.count]),
    });
    const tabEl = bar.children.find((c) => c.dataset && c.dataset.tab === 't1');
    const badge = byCls(tabEl, 'tab-decision')[0];
    assert.equal(fire([badge, tabEl], 'mousedown'), false, 'mousedown: nothing of its own (the drag starts as before)');
    assert.deepEqual(calls, []);
    // the mouse
    fire([badge], 'pointerenter', { pointerType: 'mouse' });
    assert.deepEqual(calls, [['hover', 'tab-decision', 't1', 2]]);
    fire([badge], 'pointerenter', { pointerType: 'touch' });
    assert.equal(calls.length, 1, 'a finger has no hover');
    fire([badge, tabEl], 'pointerdown', { pointerType: 'mouse' });
    assert.equal(fire([badge, tabEl, bar], 'click', { pointerType: 'mouse' }), true, 'the click stops at the badge');
    assert.deepEqual(calls.slice(1), [['focus', 't1', 'q1']], 'the oldest question (asks[0])');
    assert.equal(fire([badge, tabEl], 'click', { button: 2, pointerType: 'mouse' }), true, 'not the main button: nothing, still not a tab select');
    assert.equal(calls.length, 2);
    // touch: the list, not the focus — also when the click event has no pointerType (the press had it)
    fire([badge, tabEl], 'click', { pointerType: 'touch' });
    fire([badge, tabEl], 'pointerdown', { pointerType: 'touch' });
    fire([badge, tabEl], 'click');
    assert.deepEqual(calls.slice(2), [
      ['tap', 'tab-decision', 't1', 2],
      ['tap', 'tab-decision', 't1', 2],
    ]);
    assert.equal(tabEl.draggable, true);
    // the rest of the tab selects as before
    fire([byCls(tabEl, 'tab-name')[0], tabEl], 'click');
    assert.deepEqual(calls.slice(4), [['select', 't1'], ['refocus']]);
  });
});

test('renderGroupChrome hands the decisions, onDecision and onDecisionPop to every tab bar', () => {
  const ws = {
    groupLayout: leaf('g'),
    groups: { g: { id: 'g', name: 'work', tabIds: ['t'], activeTabId: 't' } },
    tabs: { t: { id: 't', name: 'billing', layout: leaf('mgr') } },
    panes: { mgr: role('manager', { id: 'mgr' }) },
    focus: { groupId: 'g' },
  };
  const slot = {
    replaceChildren(...c) {
      this.kids = c;
    },
  };
  const groupEl = { dataset: { group: 'g' }, classList: { toggle() {} }, querySelector: () => slot };
  const got = [];
  withDoc(() => {
    renderGroupChrome({ querySelectorAll: () => [groupEl] }, ws, {
      board: null,
      decisions: { t: DECISIONS.t1 },
      onSelectTab() {},
      onRefocus() {},
      onDecision: (tabId, a) => got.push(['focus', tabId, a.id]),
      onDecisionPop: (how, b, tabId) => got.push([how, tabId]),
    });
    const tab = slot.kids[0].children.find((c) => c.classList.contains('tab'));
    const badge = byCls(tab, 'tab-decision')[0];
    assert.equal(badge.textContent, '결정 2');
    fire([badge], 'pointerenter', { pointerType: 'mouse' });
    fire([badge, tab], 'click', { pointerType: 'mouse' });
    assert.deepEqual(got, [['hover', 't'], ['focus', 't', 'q1']]);
  });
});

test('app.js: tab bars get decisionsByTab(snapshot, focus state); a badge click / list row focuses the asking pane (queued); ✕ sends clearAsk; the open list follows each redraw', () => {
  const src = readFileSync(new URL('../../src/app.js', import.meta.url), 'utf8');
  assert.match(src, /from '\.\/decision-logic\.js'/);
  assert.doesNotMatch(src, /decisionsByTab\(inboxItems/, 'not the inbox any more');
  const chrome = src.slice(src.indexOf('function renderChrome('), src.indexOf('\n}\n', src.indexOf('function renderChrome(')));
  assert.match(chrome, /const decisions = decisionsByTab\(ws, focusSync\.state\)/);
  assert.match(chrome, /renderGroupChrome\(groupsEl, ws, \{[^}]*\bdecisions,/);
  assert.match(chrome, /onDecision: focusAsk/);
  assert.match(chrome, /onDecisionPop: \(how, badge, tabId, d\) => \(how === 'tap' \? tapDecisionPop : hoverDecisionPop\)\(badge, tabId, d\)/);
  assert.match(chrome, /refreshDecisionPop\(decisions\)/);
  const at = src.indexOf('function focusAsk(');
  assert.ok(at > 0, 'focusAsk');
  const body = src.slice(at, src.indexOf('\n}\n', at));
  assert.match(body, /closeDecisionPop\(\)/);
  assert.match(body, /enqueue\(/, 'a user action, queued like keys');
  // planned against the snapshot current when it runs, not the drawn one
  assert.match(body, /askFocusCommands\(current\.workspace, tabId, ask\)/);
  const cfg = src.slice(src.indexOf('configureDecisionPop({'), src.indexOf('});', src.indexOf('configureDecisionPop({')));
  assert.match(cfg, /onFocus: focusAsk/);
  assert.match(cfg, /onClear: \(tabId, id\) => enqueue\(\(\) => execute\(\[clearAskCommand\(tabId, id\)\]\)\)/);
  assert.match(cfg, /overlayOpen/);
  assert.doesNotMatch(src, /isRemote\(\)[^\n]*[Dd]ecision/, 'the phone draws the same badge');
});

test('style.css: 「결정 N」 has theme tokens and never shrinks; its list is fixed on top, inside the window, with a tappable ✕ on the phone', () => {
  const css = readFileSync(new URL('../../src/style.css', import.meta.url), 'utf8');
  const rule = (sel, from = css) => {
    const m = new RegExp(`(?:^|\\n)\\s*${sel.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\s*\\{([^}]*)\\}`).exec(from);
    assert.ok(m, sel);
    return m[1];
  };
  const badge = rule('.tab-decision');
  assert.match(badge, /background:\s*var\(--badge-ask\)/);
  assert.match(badge, /color:\s*var\(--badge-ask-text\)/);
  assert.match(badge, /flex-shrink:\s*0/);
  const pop = rule('.dec-pop');
  assert.match(pop, /position:\s*fixed/);
  assert.match(pop, /z-index:\s*\d+/);
  assert.match(pop, /max-width:\s*min\([^;]*100vw/, 'never wider than the phone');
  assert.match(pop, /overflow:\s*auto/);
  assert.match(rule('.dec-reason'), /overflow-wrap:\s*anywhere/);
  // the phone (≤600px): a full tab bar shrinks the tabs, the name gives way (…), the marks stay
  const phone = css.slice(css.indexOf('@media (max-width: 600px)'));
  // a set min-width (not auto) lets it shrink below its content — but never below a 36px tap
  // target (plan 261206_UI시안 V6: the icons are narrower than the old characters were)
  const tabMin = /min-width:\s*(\d+)px/.exec(rule('.tab', phone));
  assert.ok(tabMin && Number(tabMin[1]) >= 36, `the phone tab min-width: ${tabMin && tabMin[0]}`);
  assert.match(rule('.tab-name', phone), /text-overflow:\s*ellipsis/);
  assert.match(phone, /\.tab-icon, \.tab-act\s*\{\s*flex-shrink:\s*0/);
  assert.match(rule('.dec-clear', phone), /width:\s*3\dpx/);
  assert.match(css, /\.tab-done\s*\{[^}]*flex-shrink:\s*0/);
});

test('app.js: inbox-changed → inbox_list (one read at a time, once more after); tab bars get the proposals with the focus state; a focus change redraws them', () => {
  const src = readFileSync(new URL('../../src/app.js', import.meta.url), 'utf8');
  assert.match(src, /api\.on\('inbox-changed', refreshProposals\)/);
  const at = src.indexOf('function refreshProposals()');
  assert.ok(at > 0, 'refreshProposals');
  const body = src.slice(at, src.indexOf('\n}\n', at));
  assert.match(body, /\.inboxList\(/);
  assert.match(body, /proposalsAgain = true/);
  assert.match(body, /renderChrome\(/);
  assert.match(src, /closeProposedByTab\(inboxItems, focusSync\.state\)/);
  assert.match(src, /renderGroupChrome\(groupsEl, ws, \{[^}]*\bproposed\b/);
  const apply = src.slice(src.indexOf('makeFocusSync({'), src.indexOf('});', src.indexOf('makeFocusSync({')));
  assert.match(apply, /renderChrome\(/, 'a focus change redraws ✓N');
});

test('style.css: ✓N has its own rule with a theme token', () => {
  const css = readFileSync(new URL('../../src/style.css', import.meta.url), 'utf8');
  assert.match(css, /\.tab-done\s*\{[^}]*var\(--[\w-]+\)/);
});

test("app.js: the terminal bell's setAttention carries kind 'bell' (Pane.attentionKind, C3 wire)", () => {
  const src = readFileSync(new URL('../../src/app.js', import.meta.url), 'utf8');
  assert.match(src, /sendCmd\(\{ type: 'setAttention', pane: paneId, on: true, kind: 'bell' \}\)/);
});
