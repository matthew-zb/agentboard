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
