import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createWsTransport, DISCONNECTED, BACKOFF_MS } from '../../src/transport.js';
import { KIND, encodeFrame, decodeFrame } from '../../src/remote-frames.js';

/** A WebSocket stand-in: the test plays the server. */
function harness({ probeStatus = 0 } = {}) {
  const sockets = [];
  class FakeWS {
    constructor(url) {
      this.url = url;
      this.sent = [];
      sockets.push(this);
    }
    send(d) {
      this.sent.push(d);
    }
    // server side
    text(obj) {
      this.onmessage({ data: JSON.stringify(obj) });
    }
    bin(u8) {
      this.onmessage({ data: u8.buffer.slice(u8.byteOffset, u8.byteOffset + u8.byteLength) });
    }
    drop() {
      this.onclose({ code: 1006 });
    }
    calls() {
      return this.sent.filter((d) => typeof d === 'string').map((d) => JSON.parse(d));
    }
  }
  const timers = [];
  const reloads = [];
  const probes = [];
  const t = createWsTransport({
    url: 'ws://127.0.0.1:47615/ws',
    WebSocketImpl: FakeWS,
    setTimer: (fn, ms) => timers.push({ fn, ms }),
    probe: () => {
      probes.push(1);
      return Promise.resolve(probeStatus);
    },
    reload: () => reloads.push(1),
  });
  return { t, sockets, timers, reloads, probes, last: () => sockets[sockets.length - 1] };
}
const tick = () => new Promise((r) => setImmediate(r));

test('calls made before hello are sent after it; replies resolve and reject like invoke', async () => {
  const h = harness();
  const p1 = h.t.invoke('ws_snapshot');
  const p2 = h.t.invoke('config_reload');
  assert.equal(h.last().sent.length, 0, 'queued until hello');
  h.last().text({ t: 'hello', instance: 'a1', login: null });
  const [c1, c2] = h.last().calls();
  assert.deepEqual(c1, { t: 'call', id: c1.id, cmd: 'ws_snapshot', args: {} });
  h.last().text({ t: 'reply', id: c1.id, ok: true, value: { version: 3 } });
  h.last().text({ t: 'reply', id: c2.id, ok: false, error: ['a:1:1 — x'] });
  assert.deepEqual(await p1, { version: 3 });
  await assert.rejects(p2, (e) => Array.isArray(e) && e[0] === 'a:1:1 — x');
  assert.equal(h.t.state(), 'open');
});

test('events reach listeners until unlisten', async () => {
  const h = harness();
  h.last().text({ t: 'hello', instance: 'a1' });
  const got = [];
  const un = await h.t.listen('inbox-changed', (p) => got.push(p));
  h.last().text({ t: 'event', name: 'inbox-changed', payload: { version: 1 } });
  un();
  h.last().text({ t: 'event', name: 'inbox-changed', payload: { version: 2 } });
  assert.deepEqual(got, [{ version: 1 }]);
});

test('attach resolves with SNAP; later OUT frames go to onBytes; other panes are ignored', async () => {
  const h = harness();
  h.last().text({ t: 'hello', instance: 'a1' });
  const bytes = [];
  const p = h.t.attach('p3', (b) => bytes.push([...b]));
  const call = h.last().calls().at(-1);
  assert.equal(call.cmd, 'pty_attach');
  assert.deepEqual(call.args, { pane: 'p3' });
  h.last().bin(encodeFrame(KIND.SNAP, 'p3', call.id, new Uint8Array([65])));
  assert.deepEqual([...(await p)], [65]);
  h.last().bin(encodeFrame(KIND.OUT, 'p3', null, new Uint8Array([66])));
  h.last().bin(encodeFrame(KIND.OUT, 'p9', null, new Uint8Array([67])));
  assert.deepEqual(bytes, [[66]]);
});

test('write sends an IN frame and resolves on its reply; writeRaw sends RAW', async () => {
  const h = harness();
  h.last().text({ t: 'hello', instance: 'a1' });
  const w = h.t.write('p1', '한');
  const f = decodeFrame(h.last().sent.at(-1));
  assert.equal(f.kind, KIND.IN);
  assert.deepEqual([...f.body], [0xed, 0x95, 0x9c]);
  h.last().text({ t: 'reply', id: f.call, ok: true, value: null });
  assert.equal(await w, null);
  const r = h.t.writeRaw('p1', [0x1b, 0x5b]);
  const g = decodeFrame(h.last().sent.at(-1));
  assert.equal(g.kind, KIND.RAW);
  h.last().text({ t: 'reply', id: g.call, ok: false, error: 'unknown pane p1' });
  await assert.rejects(r, (e) => e === 'unknown pane p1');
});

test('a drop rejects everything pending, backs off, and a same-instance hello fires onReconnect', async () => {
  const h = harness();
  h.last().text({ t: 'hello', instance: 'a1' });
  const states = [];
  h.t.onState((s) => states.push(s));
  let reconnected = 0;
  h.t.onReconnect(() => reconnected++);
  const pending = h.t.invoke('inbox_list', { showDone: true });
  const att = h.t.attach('p1', () => {});
  h.last().drop();
  await assert.rejects(pending, (e) => e === DISCONNECTED);
  await assert.rejects(att, (e) => e === DISCONNECTED);
  await assert.rejects(h.t.write('p1', 'x'), (e) => e === DISCONNECTED, 'keys are not queued while disconnected');
  await tick();
  assert.equal(h.timers.at(-1).ms, BACKOFF_MS[0]);
  assert.equal(h.probes.length, 0, 'it was open: no session probe');
  h.timers.at(-1).fn(); // reconnect
  h.last().drop(); // fails before hello
  await tick();
  assert.equal(h.probes.length, 1);
  assert.equal(h.timers.at(-1).ms, BACKOFF_MS[1]);
  h.timers.at(-1).fn();
  h.last().text({ t: 'hello', instance: 'a1' });
  assert.equal(reconnected, 1);
  assert.deepEqual(states, ['closed', 'connecting', 'closed', 'connecting', 'open']);
  h.last().drop();
  await tick();
  assert.equal(h.timers.at(-1).ms, BACKOFF_MS[0], 'backoff resets after a hello');
});

test('another instance after reconnect reloads the page; a refused upgrade with 401 reloads too', async () => {
  const h = harness();
  h.last().text({ t: 'hello', instance: 'a1' });
  let reconnected = 0;
  h.t.onReconnect(() => reconnected++);
  h.last().drop();
  await tick();
  h.timers.at(-1).fn();
  h.last().text({ t: 'hello', instance: 'b2' });
  assert.equal(h.reloads.length, 1);
  assert.equal(reconnected, 0);

  const g = harness({ probeStatus: 401 });
  g.last().drop(); // never opened
  await tick();
  assert.equal(g.reloads.length, 1);
  assert.equal(g.timers.length, 0);
});

test('call ids are positive and never reused while pending', () => {
  const h = harness();
  h.last().text({ t: 'hello', instance: 'a1' });
  for (let i = 0; i < 5; i++) h.t.invoke('x');
  const ids = h.last().calls().map((c) => c.id);
  assert.equal(new Set(ids).size, 5);
  assert.ok(ids.every((n) => n >= 1));
});
