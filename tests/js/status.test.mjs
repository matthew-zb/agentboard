// Tab / pane activity icons (plan 261202 탭상태아이콘 F1): status-logic.js, pure.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { paneActivity, tabActivity, paneLabel } from '../../src/status-logic.js';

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
