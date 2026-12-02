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

const off = { on: false, port: 47615, localUrl: 'http://127.0.0.1:47615', tsUrl: null, allowedLogins: [], clients: [], inputAt: null, error: null, settingsPath: 'C:\\a\\remote.json' };
const on = { ...off, on: true, tsUrl: 'https://pc.tn.ts.net', allowedLogins: ['me@example.com'], clients: [{ id: 1, login: 'me@example.com', since: '2026-11-30T20:00:00+09:00' }, { id: 2, login: null, since: '2026-11-30T20:01:00+09:00' }], inputAt: '2026-11-30T20:02:00+09:00' };

test('palette: on/off by state, info and token reset always', () => {
  assert.deepEqual(remotePaletteItems(off).map((i) => [i.label, i.hint, i.action.op]), [
    ['원격 접속 켜기', '현재: 꺼짐', 'on'], ['원격 접속 정보', '', 'info'], ['원격 접속 토큰 새로 만들기', '', 'reset'],
  ]);
  assert.deepEqual(remotePaletteItems(on)[0], { label: '원격 접속 끄기', hint: '현재: 켜짐 · 접속 2', action: { type: 'remote', op: 'off' } });
  assert.deepEqual(remotePaletteItems(null), [], 'unknown state (remote browser): nothing');
});

test('status bar: nothing when off; on, count, logins, input for 3 s', () => {
  assert.equal(remoteFlags(off, Date.now()), null);
  const t = Date.parse(on.inputAt);
  assert.deepEqual(remoteFlags({ ...on, clients: [] }, t + 10_000), { text: '원격 켜짐', title: '접속 없음', input: false });
  const f = remoteFlags(on, t + 1000);
  assert.equal(f.text, '원격 2 · 원격 입력 중');
  assert.equal(f.input, true);
  assert.match(f.title, /me@example\.com/);
  assert.match(f.title, /이 PC\(127\.0\.0\.1\)/);
  assert.equal(remoteFlags(on, t + 3001).text, '원격 2');
});

test('info lines name what to fix when Tailscale access cannot work', () => {
  const lines = remoteInfoLines({ ...off, tsUrl: null, allowedLogins: [] });
  assert.ok(lines.some((l) => l.includes('꺼짐')));
  assert.ok(lines.some((l) => l.includes('tsHost') && l.includes('비어')));
  assert.ok(lines.some((l) => l.includes('허용 계정') && l.includes('모두 거부')));
  assert.ok(lines.some((l) => l.includes('C:\\a\\remote.json')));
  const l2 = remoteInfoLines(on);
  assert.ok(l2.some((l) => l.includes('https://pc.tn.ts.net')));
  assert.ok(l2.some((l) => l.includes('http://127.0.0.1:47615')));
  assert.ok(!l2.join('\n').match(/[0-9a-f]{64}/), 'the token is never in these lines');
  assert.ok(remoteInfoLines({ ...off, error: '포트 47615를 열 수 없습니다 — x' }).some((l) => l.includes('포트 47615')));
});

// ---- phone login QR (remote F7)
import { qrPayload } from '../../src/remote-logic.js';

test('QR payload: Tailscale URL + token fragment, none without tsUrl', () => {
  const t = 'b'.repeat(64);
  assert.equal(qrPayload({ tsUrl: 'https://pc.tn.ts.net' }, t), `https://pc.tn.ts.net/#t=${t}`);
  assert.equal(qrPayload({ tsUrl: null }, t), null, 'a phone cannot reach 127.0.0.1');
  assert.equal(qrPayload({ tsUrl: 'https://pc.tn.ts.net' }, ''), null);
  assert.equal(qrPayload(null, t), null);
});

test('QR payload matches the shared login-URL cases (same file as the Rust Slack notice test)', async () => {
  const { readFileSync } = await import('node:fs');
  const v = JSON.parse(readFileSync(new URL('../fixtures/remote-login-url.json', import.meta.url), 'utf8'));
  assert.ok(v.cases.length >= 2);
  for (const c of v.cases) assert.equal(qrPayload({ tsUrl: c.tsUrl }, c.token), c.url, c.tsHost);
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
