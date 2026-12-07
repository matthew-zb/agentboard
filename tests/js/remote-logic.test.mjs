import { test } from 'node:test';
import assert from 'node:assert/strict';
import { fitFontSize, connectionFlag, reconnectEvents } from '../../src/remote-logic.js';

test('font shrinks so the host columns fit, never below the minimum, never above the base', () => {
  // 120 cols at 14px = 1008px wide screen
  assert.equal(fitFontSize({ fontSize: 14, screenWidth: 1008, hostWidth: 1200 }), 14);
  assert.equal(fitFontSize({ fontSize: 14, screenWidth: 1008, hostWidth: 720 }), 10);
  assert.equal(fitFontSize({ fontSize: 14, screenWidth: 1008, hostWidth: 300 }), 9);
  // already shrunk: computed from the current size, grows back up to the base
  assert.equal(fitFontSize({ fontSize: 10, screenWidth: 720, hostWidth: 1200 }), 14);
  assert.equal(fitFontSize({ fontSize: 14, screenWidth: 0, hostWidth: 500 }), 14, 'not measured yet');
});

test('connection flag only while not connected', () => {
  assert.equal(connectionFlag('open'), null);
  assert.equal(connectionFlag('connecting'), '원격 연결 끊김 — 다시 연결 중');
  assert.equal(connectionFlag('closed'), '원격 연결 끊김 — 다시 연결 중');
});

test('reconnect refresh: every list re-reads, each document/memo pane reloads', () => {
  // Real snapshot shape (workspace.rs PaneKind, #[serde(tag = "type")]): `{type: 'terminal'}` |
  // `{type: 'applet', kind: 'doc'|'memo'|'inbox'|…}`; phase-1 panes have no `kind` (terminals).
  const ws = {
    panes: {
      p1: { id: 'p1', kind: { type: 'terminal' } },
      p2: { id: 'p2', kind: { type: 'applet', kind: 'doc' } },
      p3: { id: 'p3', kind: { type: 'applet', kind: 'memo' } },
      p4: { id: 'p4', kind: { type: 'applet', kind: 'inbox' } },
      p5: { id: 'p5' },
    },
  };
  assert.deepEqual(reconnectEvents(ws), [
    ['inbox-changed', null], ['todo-changed', null], ['board-changed', null], ['env-changed', null], ['focus-changed', null],
    ['config-reloaded', null], ['doc-changed', { paneId: 'p2' }], ['doc-changed', { paneId: 'p3' }],
  ]);
  assert.equal(reconnectEvents(null).length, 6);
});

// ---- this PC (remote F6): palette, status bar flag, info lines
import { remotePaletteItems, remoteFlags, remoteInfoLines } from '../../src/remote-logic.js';

const off = { on: false, port: 47615, localUrl: 'http://127.0.0.1:47615', clients: [], inputAt: null, error: null, settingsPath: 'C:\\a\\remote.json' };
const on = { ...off, on: true, clients: [{ id: 1, login: null, since: '2026-11-30T20:00:00+09:00', via: 'tunnel' }, { id: 2, login: null, since: '2026-11-30T20:01:00+09:00', via: 'local' }], inputAt: '2026-11-30T20:02:00+09:00' };

test('palette: on/off by state, info and token reset always', () => {
  assert.deepEqual(remotePaletteItems(off).map((i) => [i.label, i.hint, i.action.op]), [
    ['원격 접속 켜기', '현재: 꺼짐', 'on'], ['원격 접속 정보', '', 'info'], ['원격 접속 토큰 새로 만들기', '', 'reset'],
  ]);
  assert.deepEqual(remotePaletteItems(on)[0], { label: '원격 접속 끄기', hint: '현재: 켜짐 · 접속 2', action: { type: 'remote', op: 'off' } });
  assert.deepEqual(remotePaletteItems(null), [], 'unknown state (remote browser): nothing');
});

test('status bar: nothing when off; on, count, clients, input for 3 s', () => {
  assert.equal(remoteFlags(off, Date.now()), null);
  const t = Date.parse(on.inputAt);
  assert.deepEqual(remoteFlags({ ...on, clients: [] }, t + 10_000), { text: '원격 켜짐', title: '접속 없음', input: false });
  const f = remoteFlags(on, t + 1000);
  assert.equal(f.text, '원격 2 · 원격 입력 중');
  assert.equal(f.input, true);
  assert.match(f.title, /SSH 터널/);
  assert.match(f.title, /이 PC\(127\.0\.0\.1\)/);
  assert.equal(remoteFlags(on, t + 3001).text, '원격 2');
});

test('info lines: state, this PC and tunnel addresses, settings file — no Tailscale lines (plan 261207)', () => {
  const lines = remoteInfoLines({ ...off, tunnelUrl: null });
  assert.ok(lines.some((l) => l.includes('꺼짐')));
  assert.ok(lines.some((l) => l.includes('C:\\a\\remote.json')));
  const l2 = remoteInfoLines({ ...on, tunnelUrl: 'http://127.0.0.1:47616' });
  assert.ok(l2.some((l) => l.includes('http://127.0.0.1:47615')));
  assert.ok(l2.some((l) => l.includes('http://127.0.0.1:47616')));
  for (const l of [...lines, ...l2]) assert.ok(!/tailscale|tsHost|허용 계정/i.test(l), l);
  // fields an older backend sent are not shown either
  const old = remoteInfoLines({ ...on, tsUrl: 'https://pc.tn.ts.net', allowedLogins: ['me@example.com'] });
  assert.ok(!/ts\.net|me@example\.com|tailscale/i.test(old.join('\n')), old.join('\n'));
  assert.ok(!l2.join('\n').match(/[0-9a-f]{64}/), 'the token is never in these lines');
  assert.ok(remoteInfoLines({ ...off, error: '포트 47615를 열 수 없습니다 — x' }).some((l) => l.includes('포트 47615')));
});

// ---- 앱 시작 때 원격 켜기 (plan/261204 §4.3, RemoteStatus.startOn): this PC only, older backends have no field
test('palette: start-on entry right after 「원격 접속 정보」, flips the current value', () => {
  const ops = (st) => remotePaletteItems(st).map((i) => i.action.op);
  assert.deepEqual(ops({ ...off, startOn: false }), ['on', 'info', 'startOn', 'reset']);
  assert.deepEqual(remotePaletteItems({ ...off, startOn: false })[2], {
    label: '앱 시작 때 원격 켜기 켜기', hint: '현재: 끔', action: { type: 'remote', op: 'startOn', on: true },
  });
  assert.deepEqual(remotePaletteItems({ ...on, startOn: true })[2], {
    label: '앱 시작 때 원격 켜기 끄기', hint: '현재: 켬', action: { type: 'remote', op: 'startOn', on: false },
  });
  assert.deepEqual(ops(off), ['on', 'info', 'reset'], 'older backend (no startOn): no entry');
  assert.deepEqual(ops(on), ['off', 'info', 'reset']);
  assert.deepEqual(remotePaletteItems(null), [], 'remote browser (never asks): nothing');
});

test('info lines: start-on line after the state/error lines, only when the backend sends it', () => {
  assert.deepEqual(remoteInfoLines({ ...off, startOn: false }).slice(0, 2), ['상태: 꺼짐', '앱 시작 때 자동 켜기: 끔']);
  const err = remoteInfoLines({ ...on, startOn: true, error: '포트 47615를 열 수 없습니다 — x' });
  assert.deepEqual(err.slice(1, 3), ['오류: 포트 47615를 열 수 없습니다 — x', '앱 시작 때 자동 켜기: 켬']);
  assert.ok(!remoteInfoLines(off).some((l) => l.includes('앱 시작 때')), 'older backend: no line');
  assert.ok(!remoteInfoLines(on).some((l) => l.includes('앱 시작 때')));
  const line = remoteInfoLines({ ...on, startOn: true }).find((l) => l.startsWith('앱 시작 때'));
  assert.ok(!/[0-9a-f]{64}/.test(line) && !line.includes('C:\\'), 'no token, no path in the new line');
});

// ---- 터널 (plan/261204 §4.2·§4.3·§6, RemoteStatus.tunnel): older backends have no field
import { tunnelText, remoteSetToast } from '../../src/remote-logic.js';

const T = {
  none: { state: 'none' },
  off: { state: 'off' },
  running: { state: 'running', pid: 4242, since: '2026-12-04T07:40:00+09:00' },
  exited: { state: 'exited', code: 1, at: '2026-12-04T07:41:00+09:00' },
  exitedNoCode: { state: 'exited', code: null, at: '2026-12-04T07:41:00+09:00' },
  error: { state: 'error', message: '같은 프로그램이 이미 돌고 있음 PID 77 — 끄고 다시' },
};

test('tunnelText: one phrase per state, null when the backend sends none', () => {
  assert.equal(tunnelText(T.none), '없음');
  assert.equal(tunnelText(T.off), '꺼짐');
  assert.equal(tunnelText(T.running), '켜짐(PID 4242)');
  assert.equal(tunnelText(T.exited), '끝남(코드 1)');
  assert.equal(tunnelText({ ...T.exited, code: 0 }), '끝남(코드 0)');
  assert.equal(tunnelText(T.exitedNoCode), '끝남(코드 없음)');
  assert.equal(tunnelText(T.error), '오류 — 같은 프로그램이 이미 돌고 있음 PID 77 — 끄고 다시');
  assert.equal(tunnelText(undefined), null);
  assert.equal(tunnelText(null), null);
});

test('info lines: tunnel line right before the start-on line, none from an older backend', () => {
  const l = remoteInfoLines({ ...on, startOn: false, tunnel: T.running });
  assert.deepEqual(l.slice(0, 3), ['상태: 켜짐 · 접속 2', '터널: 켜짐(PID 4242)', '앱 시작 때 자동 켜기: 끔']);
  const e = remoteInfoLines({ ...on, error: 'x', tunnel: T.exited });
  assert.deepEqual(e.slice(0, 3), ['상태: 켜짐 · 접속 2', '오류: x', '터널: 끝남(코드 1)']);
  assert.equal(remoteInfoLines({ ...off, tunnel: T.none })[1], '터널: 없음');
  assert.ok(!remoteInfoLines(on).some((l2) => l2.startsWith('터널')), 'older backend: no line');
  const line = remoteInfoLines({ ...on, tunnel: T.running }).find((x) => x.startsWith('터널'));
  assert.ok(!/[0-9a-f]{64}/.test(line) && !line.includes('C:\\'), 'no token, no path');
});

test('status bar: a tunnel that ended or failed while remote is on warns (before 「원격 입력 중」)', () => {
  const t = Date.parse(on.inputAt);
  assert.deepEqual(remoteFlags({ ...on, clients: [], tunnel: T.exited }, t + 10_000), { text: '원격 켜짐 · 터널 끝남(코드 1)', title: '접속 없음', input: false, warn: true });
  assert.equal(remoteFlags({ ...on, tunnel: T.exitedNoCode }, t + 10_000).text, '원격 2 · 터널 끝남(코드 없음)');
  const f = remoteFlags({ ...on, tunnel: T.error }, t + 1000);
  assert.equal(f.text, '원격 2 · 터널 오류 · 원격 입력 중');
  assert.equal(f.warn, true);
  assert.equal(f.input, true);
  for (const tn of [T.none, T.off, T.running, undefined]) {
    const g = remoteFlags({ ...on, tunnel: tn }, t + 10_000);
    assert.equal(g.text, '원격 2', `tunnel ${tn && tn.state}`);
    assert.ok(!g.warn);
  }
  assert.equal(remoteFlags({ ...off, tunnel: T.exited }, t), null, 'off: no flag at all');
});

test('remoteSetToast: on/off result, tunnel trouble is not an info toast', () => {
  const u = on.localUrl;
  assert.deepEqual(remoteSetToast({ ...off, error: '포트 47615를 열 수 없습니다 — x' }), { text: '포트 47615를 열 수 없습니다 — x', kind: '' });
  assert.deepEqual(remoteSetToast({ ...off, tunnel: T.off }), { text: '원격 접속을 껐습니다', kind: 'info' });
  assert.deepEqual(remoteSetToast({ ...on, tunnel: T.error }), { text: `원격 접속을 켰습니다 — ${u} · 터널 오류: ${T.error.message}`, kind: '' });
  assert.deepEqual(remoteSetToast({ ...on, tunnel: T.exited }), { text: `원격 접속을 켰습니다 — ${u} · 터널 끝남(코드 1)`, kind: '' });
  assert.deepEqual(remoteSetToast({ ...on, tunnel: T.running }), { text: `원격 접속을 켰습니다 — ${u} · 터널 켜짐`, kind: 'info' });
  for (const tn of [T.none, T.off, undefined]) {
    assert.deepEqual(remoteSetToast({ ...on, tunnel: tn }), { text: `원격 접속을 켰습니다 — ${u}`, kind: 'info' }, `tunnel ${tn && tn.state}`);
  }
});

test('remoteSetToast: on with an error (tunnel-only port not opened) still says remote is on', () => {
  const u = on.localUrl;
  const e = '터널 전용 포트 50000를 열 수 없습니다 — x';
  assert.deepEqual(remoteSetToast({ ...on, error: e }), { text: `원격 접속을 켰습니다 — ${u} · ${e}`, kind: '' });
  const bad = 'tunnelPort 47615 는 쓸 수 없습니다 — 1024~65535 이고 port 와 달라야 합니다';
  assert.deepEqual(remoteSetToast({ ...on, error: bad, tunnel: T.running }), { text: `원격 접속을 켰습니다 — ${u} · ${bad}`, kind: '' });
  assert.deepEqual(remoteSetToast({ ...off, error: e }), { text: e, kind: '' }, 'off with an error: as before');
});

import { remoteStartOnToast } from '../../src/remote-logic.js';

test('remoteStartOnToast: says what happens at the next app start', () => {
  assert.deepEqual(remoteStartOnToast({ ...off, startOn: true }), { text: '앱을 시작할 때 원격 접속을 켭니다', kind: 'info' });
  assert.deepEqual(remoteStartOnToast({ ...on, startOn: false }), { text: '앱을 시작할 때 원격 접속을 켜지 않습니다', kind: 'info' });
});

// ---- 터널 전용 포트 — 출처 표시 (plan/261204 §4.4): ClientInfo.via, tunnelUrl, inputFrom
import { clientName } from '../../src/remote-logic.js';

test('clientName: by where the client came in; a source this build does not know (an old "tailnet") as written', () => {
  assert.equal(clientName({ via: 'tunnel', login: null }), 'SSH 터널');
  assert.equal(clientName({ via: 'tunnel', login: 'x@example.com' }), 'SSH 터널');
  assert.equal(clientName({ via: 'local', login: null }), '이 PC(127.0.0.1)');
  assert.equal(clientName({ via: 'tailnet', login: 'me@example.com' }), 'tailnet', 'Tailscale was removed (plan 261207)');
  assert.equal(clientName({ via: 'tailnet', login: null }), 'tailnet');
  assert.equal(clientName({ login: 'me@example.com' }), '이 PC(127.0.0.1)', 'no via: this PC (a login came only from Tailscale)');
  assert.equal(clientName({ login: null }), '이 PC(127.0.0.1)');
  assert.equal(clientName(null), '이 PC(127.0.0.1)');
});

const viaClients = [
  { id: 1, login: null, since: '2026-12-04T07:40:00+09:00', via: 'tunnel' },
  { id: 2, login: null, since: '2026-12-04T07:41:00+09:00', via: 'local' },
];

test('status bar title and info lines name each client the same way', () => {
  const st = { ...on, clients: viaClients };
  assert.equal(remoteFlags(st, Date.parse(on.inputAt) + 10_000).title, 'SSH 터널 · 07:40\n이 PC(127.0.0.1) · 07:41');
  assert.deepEqual(remoteInfoLines(st).filter((l) => l.startsWith('접속:')), [
    '접속: SSH 터널 · 2026-12-04T07:40:00+09:00', '접속: 이 PC(127.0.0.1) · 2026-12-04T07:41:00+09:00',
  ]);
});

test('info lines: tunnel-only address right after this PC address; none from an older backend', () => {
  const l = remoteInfoLines({ ...on, tunnelUrl: 'http://127.0.0.1:50000' });
  const i = l.indexOf('이 PC 주소: http://127.0.0.1:47615');
  assert.equal(l[i + 1], '터널 전용 주소: http://127.0.0.1:50000 (SSH 포워딩으로 온 기기용)');
  const n = remoteInfoLines({ ...off, tunnelUrl: null });
  assert.equal(n[n.indexOf('이 PC 주소: http://127.0.0.1:47615') + 1], '터널 전용 포트: 없음');
  assert.ok(!remoteInfoLines(on).some((x) => x.startsWith('터널 전용')), 'field missing: no line');
});

test('status bar: 「원격 입력 중」 names where the last remote input came from', () => {
  const t = Date.parse(on.inputAt);
  assert.equal(remoteFlags({ ...on, inputFrom: { via: 'tunnel', login: null } }, t + 1000).text, '원격 2 · 원격 입력 중 · SSH 터널');
  assert.equal(remoteFlags({ ...on, inputFrom: { via: 'local', login: null }, tunnel: { state: 'error', message: 'x' } }, t + 1000).text, '원격 2 · 터널 오류 · 원격 입력 중 · 이 PC(127.0.0.1)');
  assert.equal(remoteFlags({ ...on, inputFrom: null }, t + 1000).text, '원격 2 · 원격 입력 중');
  assert.equal(remoteFlags({ ...on, inputFrom: { via: 'tunnel', login: null } }, t + 3001).text, '원격 2', 'after 3 s: no input words, no source');
});

// ---- 입력 기록 보기 (plan/261204 §4.5): remote_input_log entries, newest first
import { inputLogLines } from '../../src/remote-logic.js';

const entry = (o) => ({
  first: '2026-12-04T07:41:00+09:00', last: '2026-12-04T07:41:00+09:00', source: 'app', login: null,
  pane: null, paneName: null, kind: 'input', command: null, count: 1, ...o,
});

test('inputLogLines: head line, then one line per entry (time span, source, pane, kind)', () => {
  const lines = inputLogLines([
    entry({ last: '2026-12-04T07:43:10+09:00', source: 'tunnel', pane: 'p3', paneName: '작업 1/manager', count: 12 }),
    entry({ first: '2026-12-04T07:44:00+09:00', last: '2026-12-04T07:44:00+09:00', source: 'local', pane: 'p9', paneName: '인박스', kind: 'command', command: 'inbox_confirm_done' }),
    entry({ source: 'tunnel', pane: 'p7', kind: 'command', command: 'todo_set', count: 3 }),
    entry({ first: '2026-12-04T07:45:05+09:00', last: '2026-12-04T07:45:50+09:00', source: 'app', count: 2 }),
  ]);
  assert.deepEqual(lines, [
    '최근 입력',
    '07:41~07:43 · SSH 터널 · 작업 1/manager · 입력 12회',
    '07:44 · 이 PC(127.0.0.1) · 인박스 · 명령:inbox_confirm_done',
    '07:41 · SSH 터널 · p7 · 명령:todo_set 3회',
    '07:45 · 앱 창 · 입력 2회',
  ]);
});

test('inputLogLines: an old "tailnet" source (Tailscale removed, plan 261207 §4.3) shows as written, no error', () => {
  const lines = inputLogLines([entry({ source: 'tailnet', login: 'me@example.com', pane: 'p7', kind: 'command', command: 'todo_set', count: 3 })]);
  assert.deepEqual(lines, ['최근 입력', '07:41 · tailnet · p7 · 명령:todo_set 3회']);
});

test('inputLogLines: empty → one line; at most n entries (default 20), in the given order', () => {
  assert.deepEqual(inputLogLines([]), ['최근 입력: 없음']);
  const many = Array.from({ length: 25 }, (_, i) => entry({ paneName: `창 ${i}` }));
  const d = inputLogLines(many);
  assert.equal(d.length, 21);
  assert.equal(d[1], '07:41 · 앱 창 · 창 0 · 입력 1회');
  assert.equal(d[20], '07:41 · 앱 창 · 창 19 · 입력 1회');
  assert.equal(inputLogLines(many, 3).length, 4);
});

test('inputLogLines: only the known fields reach the lines (no input text, no arguments)', () => {
  const mark = 'MARK-q7z9';
  const lines = inputLogLines([
    entry({ text: mark, data: mark, args: { x: mark } }),
    entry({ kind: 'command', command: 'inbox_confirm_done', input: mark, params: [mark] }),
  ]);
  assert.ok(!lines.join('\n').includes(mark));
});

// ---- phone login QR (remote F7)
import { qrPayload } from '../../src/remote-logic.js';

test('QR payload: SSH tunnel address + token fragment (plan 261207 B1), none without tunnelUrl', () => {
  const t = 'b'.repeat(64);
  assert.equal(qrPayload({ tunnelUrl: 'http://127.0.0.1:47616' }, t), `http://127.0.0.1:47616/#t=${t}`);
  assert.equal(qrPayload({ tunnelUrl: null }, t), null, 'no tunnel port: no QR');
  assert.equal(qrPayload({ localUrl: 'http://127.0.0.1:47615' }, t), null, "never this PC's own port");
  assert.equal(qrPayload({ tsUrl: 'https://pc.tn.ts.net' }, t), null, 'never the old Tailscale address');
  assert.equal(qrPayload({ tunnelUrl: 'http://127.0.0.1:47616' }, ''), null);
  assert.equal(qrPayload(null, t), null);
});

test('QR payload matches the shared login-URL cases (same file as the Rust Slack notice test)', async () => {
  const { readFileSync } = await import('node:fs');
  const v = JSON.parse(readFileSync(new URL('../fixtures/remote-login-url.json', import.meta.url), 'utf8'));
  assert.ok(v.cases.length >= 2);
  for (const c of v.cases) assert.equal(qrPayload({ tunnelUrl: c.tunnelUrl }, c.token), c.url, String(c.tunnelPort));
});

import { remoteNoticeToast } from '../../src/remote-logic.js';

test('Slack notice toast: success is info, failures use the default (error) kind', () => {
  assert.deepEqual(remoteNoticeToast({ ok: true, text: '슬랙으로 로그인 QR 을 보냈습니다' }), { text: '슬랙으로 로그인 QR 을 보냈습니다', kind: 'info' });
  assert.deepEqual(remoteNoticeToast({ ok: false, text: '슬랙 알림 실패: holla 종료 코드 1' }), { text: '슬랙 알림 실패: holla 종료 코드 1', kind: '' });
  assert.deepEqual(remoteNoticeToast({ ok: false, text: '슬랙 알림 설정 오류: workspace 는 …' }), { text: '슬랙 알림 설정 오류: workspace 는 …', kind: '' });
  assert.equal(remoteNoticeToast(null), null);
  assert.equal(remoteNoticeToast({ ok: true }), null, 'no text, no toast');
});

// ---- status bar buttons (plan/261202_상태바버튼 Task 3): remote font = fit + (pref − 14)
import { remoteFontSize } from '../../src/remote-logic.js';

test('remoteFontSize: the fitted size shifted by (pref − 14), kept in 6..32', () => {
  // fits at 9 (phone) → pref 15 draws 10 (scrolls sideways)
  assert.equal(remoteFontSize({ fontSize: 14, screenWidth: 1400, hostWidth: 360, pref: 15 }), 10);
  // wide browser: fit = base 14 → pref 14 keeps 14, pref 12 draws 12
  assert.equal(remoteFontSize({ fontSize: 14, screenWidth: 800, hostWidth: 1200, pref: 14 }), 14);
  assert.equal(remoteFontSize({ fontSize: 14, screenWidth: 800, hostWidth: 1200, pref: 12 }), 12);
  // the current font is already shifted: the fitted part is measured from it, not stacked again
  assert.equal(remoteFontSize({ fontSize: 10, screenWidth: 1000, hostWidth: 360, pref: 15 }), 10);
  assert.equal(remoteFontSize({ fontSize: 14, screenWidth: 0, hostWidth: 0, pref: 30 }), 30);
});

test('remoteFontSize: repeated measuring (fitRemote) settles on fit + shift and stays there', () => {
  // the drawn screen is 100px wide per 1px of font (120 cols ≈ 1400px at 14px)
  const settle = (hostWidth, pref, start = 14) => {
    const seen = [];
    let cur = start;
    for (let i = 0; i < 6; i++) {
      cur = remoteFontSize({ fontSize: cur, screenWidth: 100 * cur, hostWidth, pref });
      seen.push(cur);
    }
    return seen;
  };
  // fit 12 (not clamped): pref 13 → 11, pref 16 → 14, every step the same value
  assert.deepEqual(settle(1200, 13), [11, 11, 11, 11, 11, 11]);
  assert.deepEqual(settle(1200, 16), [14, 14, 14, 14, 14, 14]);
  // from an already shifted size (after A+ / A−) the result does not drift
  assert.deepEqual(settle(1200, 13, 15), [11, 11, 11, 11, 11, 11]);
  // phone (fit clamped at 9): pref 15 → 10; pref 8 → 6 floor
  assert.deepEqual(settle(360, 15), [10, 10, 10, 10, 10, 10]);
  assert.deepEqual(settle(360, 8), [6, 6, 6, 6, 6, 6]);
  // not measured yet: base 14 + shift, whatever is drawn now
  assert.equal(remoteFontSize({ fontSize: 30, screenWidth: 0, hostWidth: 500, pref: 30 }), 30);
});
