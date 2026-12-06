import { test } from 'node:test';
import assert from 'node:assert/strict';
import { makeVersionGate } from '../../src/api.js';

test('version gate delivers only newer snapshots', () => {
  const g = makeVersionGate();
  assert.equal(g.accept({ version: 1 }), true);
  assert.equal(g.accept({ version: 3 }), true);
  assert.equal(g.accept({ version: 2 }), false); // stale, arrived late
  assert.equal(g.accept({ version: 3 }), false); // duplicate
  assert.equal(g.accept({ version: 4 }), true);
  assert.equal(g.last, 4);
});

test('version gate rejects malformed snapshots', () => {
  const g = makeVersionGate();
  assert.equal(g.accept(null), false);
  assert.equal(g.accept({}), false);
  assert.equal(g.accept({ version: '5' }), false);
  assert.equal(g.last, 0);
});

test('separate gates are independent', () => {
  const a = makeVersionGate();
  const b = makeVersionGate();
  a.accept({ version: 9 });
  assert.equal(b.accept({ version: 1 }), true);
});

import { readClipboardText, writeClipboardText } from '../../src/api.js';

test('clipboard wrappers go through __TAURI__.clipboardManager', async () => {
  const calls = [];
  globalThis.__TAURI__ = {
    clipboardManager: {
      writeText: async (t) => calls.push(['w', t]),
      readText: async () => '붙여넣기',
    },
  };
  await writeClipboardText('복사');
  assert.equal(await readClipboardText(), '붙여넣기');
  assert.deepEqual(calls, [['w', '복사']]);
  globalThis.__TAURI__.clipboardManager.readText = async () => null;
  assert.equal(await readClipboardText(), '');
  delete globalThis.__TAURI__;
});

// ---- first-use fixes F1: pty_write (user input) / pty_write_raw (terminal replies, binary)
import { write, writeRaw } from '../../src/api.js';

function fakeInvoke() {
  const calls = [];
  globalThis.__TAURI__ = { core: { invoke: async (cmd, args) => calls.push([cmd, args]) } };
  return calls;
}

test('writeRaw sends pty_write_raw { pane, bytes } as a plain number array', async () => {
  const calls = fakeInvoke();
  // a Uint8Array inside the args object would be JSON-serialized as {"0":27,...}, not an array
  await writeRaw('p1', new Uint8Array([0x1b, 0x5b, 0x4d, 0xa0, 0xff]));
  await writeRaw('p2', [0x1b, 0x5b, 0x49]);
  assert.equal(calls.length, 2);
  assert.equal(calls[0][0], 'pty_write_raw');
  assert.equal(Array.isArray(calls[0][1].bytes), true);
  assert.deepEqual(calls[0][1], { pane: 'p1', bytes: [0x1b, 0x5b, 0x4d, 0xa0, 0xff] });
  assert.deepEqual(calls[1], ['pty_write_raw', { pane: 'p2', bytes: [0x1b, 0x5b, 0x49] }]);
  delete globalThis.__TAURI__;
});

test('write keeps sending pty_write { pane, data } (user input contract)', async () => {
  const calls = fakeInvoke();
  await write('p1', '한글 a\r');
  assert.deepEqual(calls, [['pty_write', { pane: 'p1', data: '한글 a\r' }]]);
  delete globalThis.__TAURI__;
});

// ---- 집중근무 (ab-core C3): focus_get / focus_set { mode }
import { focusGet, focusSet } from '../../src/api.js';

test('focusGet / focusSet invoke focus_get and focus_set { mode }', async () => {
  const calls = fakeInvoke();
  await focusGet();
  await focusSet('hold');
  assert.deepEqual(calls, [['focus_get', undefined], ['focus_set', { mode: 'hold' }]]);
  delete globalThis.__TAURI__;
});

// ---- 할일 칸에서 직접 바꾸기 (todo-actions A1): todo_change { id, action }, resolves to
// {warning, resumed} (2026-12-06: resumed = the held todo brought back after the 진행 one ended)
import { todoChange } from '../../src/api.js';

test('todoChange invokes todo_change { id, action } and resolves to {warning, resumed}', async () => {
  const calls = [];
  const reply = (a) => (a === 'done' ? { warning: '경고', resumed: 't3' } : { warning: null, resumed: null });
  globalThis.__TAURI__ = { core: { invoke: async (cmd, args) => (calls.push([cmd, args]), reply(args.action)) } };
  assert.deepEqual(await todoChange('t1', 'start'), { warning: null, resumed: null });
  assert.deepEqual(await todoChange('t1', 'hold'), { warning: null, resumed: null });
  assert.deepEqual(await todoChange('t2', 'done'), { warning: '경고', resumed: 't3' });
  assert.deepEqual(calls, [
    ['todo_change', { id: 't1', action: 'start' }],
    ['todo_change', { id: 't1', action: 'hold' }],
    ['todo_change', { id: 't2', action: 'done' }],
  ]);
  delete globalThis.__TAURI__;
});

// ---- 원격 접속 (remote F3): Tauri or the WebSocket transport, remote differences
import * as api from '../../src/api.js';

/** Put a global back as it was (absent stays absent), so other tests see no leftovers. */
function restoreGlobal(key, saved) {
  if (saved === undefined) delete globalThis[key];
  else globalThis[key] = saved;
}

function fakeTransport() {
  const calls = [];
  return {
    calls,
    invoke: (cmd, args) => (calls.push(['invoke', cmd, args]), Promise.resolve({ cmd })),
    attach: (pane) => (calls.push(['attach', pane]), Promise.resolve(new Uint8Array([1]))),
    write: (pane, s) => (calls.push(['write', pane, s]), Promise.resolve(null)),
    writeRaw: (pane, b) => (calls.push(['writeRaw', pane, [...b]]), Promise.resolve(null)),
    listen: (ev, fn) => (calls.push(['listen', ev]), Promise.resolve(() => {})),
    emitLocal: () => {},
    onReconnect: () => () => {},
    onState: () => () => {},
    state: () => 'open',
  };
}

test('without __TAURI__ every call goes to the WebSocket transport', async () => {
  const saved = globalThis.__TAURI__;
  delete globalThis.__TAURI__;
  const t = fakeTransport();
  api._setTransportForTest(t);
  try {
    assert.equal(api.isRemote(), true);
    assert.deepEqual(await api.inboxList(true), { cmd: 'inbox_list' });
    await api.send({ type: 'setFocus', group: 'g1', tab: null, pane: null }).catch(() => {});
    await api.write('p1', 'a');
    await api.writeRaw('p1', [27]);
    assert.deepEqual([...(await api.attach('p1', () => {}))], [1]);
    await api.on('inbox-changed', () => {});
    assert.deepEqual(t.calls.map((c) => c.slice(0, 2)), [
      ['invoke', 'inbox_list'], ['invoke', 'ws_command'], ['write', 'p1'], ['writeRaw', 'p1'], ['attach', 'p1'], ['listen', 'inbox-changed'],
    ]);
  } finally {
    api._setTransportForTest(null);
    restoreGlobal('__TAURI__', saved);
  }
});

test('remote calls without arguments send {} (server contract)', async () => {
  const saved = globalThis.__TAURI__;
  delete globalThis.__TAURI__;
  const t = fakeTransport();
  api._setTransportForTest(t);
  try {
    await api.configErrors();
    await api.snapshot();
    assert.deepEqual(t.calls, [['invoke', 'config_errors', {}], ['invoke', 'ws_snapshot', {}]]);
  } finally {
    api._setTransportForTest(null);
    restoreGlobal('__TAURI__', saved);
  }
});

test('remote differences: no resize, no exit/autostart/path copy, links open in this browser', async () => {
  const saved = globalThis.__TAURI__;
  const savedOpen = globalThis.open;
  delete globalThis.__TAURI__;
  const t = fakeTransport();
  api._setTransportForTest(t);
  const opened = [];
  globalThis.open = (...a) => opened.push(a);
  try {
    await api.resize('p1', 100, 30);
    await assert.rejects(api.appExit(), (e) => e === api.REMOTE_DENIED);
    await assert.rejects(api.autostartSet(true), (e) => e === api.REMOTE_DENIED);
    await assert.rejects(api.inboxAddFiles('i1', ['C:\\x'], 'input'), (e) => e === api.REMOTE_DENIED);
    await api.docOpenUrl('https://example.com/a');
    await assert.rejects(api.docOpenUrl('file:///C:/x'), (e) => e === '열 수 없는 주소입니다');
    assert.deepEqual(opened, [['https://example.com/a', '_blank', 'noopener,noreferrer']]);
    assert.equal(t.calls.length, 0, 'none of these reached the server');
  } finally {
    api._setTransportForTest(null);
    restoreGlobal('__TAURI__', saved);
    restoreGlobal('open', savedOpen);
  }
});

test('with __TAURI__ nothing changes (resize, exit go to invoke)', async () => {
  const saved = globalThis.__TAURI__;
  const seen = [];
  globalThis.__TAURI__ = { core: { invoke: async (n, a) => (seen.push([n, a]), null) }, event: { listen: async () => () => {} } };
  try {
    assert.equal(api.isRemote(), false);
    await api.resize('p1', 100, 30);
    await api.appExit();
    await api.remoteSet(true);
    await api.remoteStartOnSet(1);
    await api.remoteInputLog();
    assert.deepEqual(seen, [
      ['pty_resize', { pane: 'p1', cols: 100, rows: 30 }], ['app_exit', undefined], ['remote_set', { on: true }],
      ['remote_start_on_set', { on: true }], ['remote_input_log', undefined],
    ]);
  } finally {
    restoreGlobal('__TAURI__', saved);
  }
});

test('inboxUpload posts the bytes with the item headers', async () => {
  const req = [];
  const fetchImpl = async (url, init) => (req.push([url, init]), { ok: true, status: 200, json: async () => ({ file: 'C:/i/input/a b.md', warning: null }) });
  const file = { name: 'a b.md', size: 3, arrayBuffer: async () => new Uint8Array([1, 2, 3]).buffer };
  const r = await api.inboxUpload('20261130-1-ab', file, 'input', fetchImpl);
  assert.deepEqual(r, { file: 'C:/i/input/a b.md', warning: null });
  const [url, init] = req[0];
  assert.equal(url, '/upload');
  assert.equal(init.method, 'POST');
  assert.equal(init.headers['X-AB-Item'], '20261130-1-ab');
  assert.equal(init.headers['X-AB-Target'], 'input');
  assert.equal(init.headers['X-AB-Name'], 'a%20b.md');
  const fail = async () => ({ ok: false, status: 413, json: async () => ({ error: '파일이 너무 큽니다' }) });
  await assert.rejects(api.inboxUpload('x', file, 'input', fail), (e) => e === '파일이 너무 큽니다');
  const big = { ...file, size: 26_214_401 };
  await assert.rejects(api.inboxUpload('x', big, 'input', fetchImpl), (e) => String(e).includes('25MB'));
});

test('wsUrl follows the page scheme', () => {
  assert.equal(api.wsUrl({ protocol: 'https:', host: 'pc.tn.ts.net' }), 'wss://pc.tn.ts.net/ws');
  assert.equal(api.wsUrl({ protocol: 'http:', host: '127.0.0.1:47615' }), 'ws://127.0.0.1:47615/ws');
});

// ---- status bar ⛶ / F11 (plan/261202_상태바버튼 Task 4): client side only, no RPC
test('fullscreen on this PC: the Tauri window (isFullscreen → setFullscreen), no invoke', async () => {
  const saved = globalThis.__TAURI__;
  const seen = [];
  let full = false;
  const win = {
    isFullscreen: async () => (seen.push(['is']), full),
    setFullscreen: async (v) => (seen.push(['set', v]), (full = v)),
  };
  globalThis.__TAURI__ = { core: { invoke: async (n) => (seen.push(['invoke', n]), null) }, window: { getCurrentWindow: () => win } };
  try {
    assert.equal(await api.isFullscreen(), false);
    assert.equal(await api.fullscreenToggle(), true);
    assert.equal(await api.isFullscreen(), true);
    assert.equal(await api.fullscreenToggle(), false);
    assert.deepEqual(seen, [['is'], ['is'], ['set', true], ['is'], ['is'], ['set', false]]);
  } finally {
    restoreGlobal('__TAURI__', saved);
  }
});

test('fullscreen in a remote browser: the Fullscreen API, nothing reaches the server', async () => {
  const saved = globalThis.__TAURI__;
  const savedDoc = globalThis.document;
  delete globalThis.__TAURI__;
  const t = fakeTransport();
  api._setTransportForTest(t);
  const seen = [];
  const doc = {
    fullscreenElement: null,
    documentElement: { requestFullscreen: async () => (seen.push('request'), (doc.fullscreenElement = doc.documentElement)) },
    exitFullscreen: async () => (seen.push('exit'), (doc.fullscreenElement = null)),
  };
  globalThis.document = doc;
  try {
    assert.equal(await api.isFullscreen(), false);
    assert.equal(await api.fullscreenToggle(), true);
    assert.equal(await api.isFullscreen(), true);
    assert.equal(await api.fullscreenToggle(), false);
    assert.deepEqual(seen, ['request', 'exit']);
    // no Fullscreen API (iPhone Safari): a readable error for the toast, state unchanged
    globalThis.document = { fullscreenElement: null, documentElement: {} };
    await assert.rejects(api.fullscreenToggle(), (e) => e.message === api.FULLSCREEN_UNSUPPORTED);
    assert.equal(await api.isFullscreen(), false);
    // the browser refuses (headless Chrome: "not granted"): a readable error
    globalThis.document = { fullscreenElement: null, documentElement: { requestFullscreen: () => Promise.reject(new TypeError('not granted')) } };
    await assert.rejects(api.fullscreenToggle(), (e) => e.message === api.FULLSCREEN_REFUSED);
    assert.equal(t.calls.length, 0, 'no RPC');
  } finally {
    api._setTransportForTest(null);
    restoreGlobal('__TAURI__', saved);
    restoreGlobal('document', savedDoc);
  }
});
