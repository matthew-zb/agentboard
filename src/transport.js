// WebSocket transport for a remote browser (remote spec §6): the same promises as Tauri's
// invoke / Channel / listen, so api.js callers do not change. No top-level window access.
import { KIND, encodeFrame, decodeFrame } from './remote-frames.js';

export const DISCONNECTED = '원격 연결이 끊겼습니다';
export const BACKOFF_MS = [500, 1000, 2000, 4000, 8000, 10000];

export function createWsTransport({
  url,
  WebSocketImpl = globalThis.WebSocket,
  setTimer = (fn, ms) => setTimeout(fn, ms),
  probe = () => fetch('/session', { credentials: 'same-origin', cache: 'no-store' }).then((r) => r.status),
  reload = () => globalThis.location.reload(),
} = {}) {
  let sock = null;
  let state = 'connecting';
  let nextId = 1;
  let instance = null;
  let attempt = 0;
  let helloSeen = false;
  const outbox = []; // JSON texts made while not open; sent after the next hello
  const pending = new Map(); // id -> {resolve, reject}
  const attaches = new Map(); // id -> {pane, onBytes, resolve, reject}
  const live = new Map(); // pane -> onBytes
  const listeners = new Map(); // event -> Set<fn>
  const reconnectFns = new Set();
  const stateFns = new Set();

  const takeId = () => {
    const n = nextId;
    nextId = nextId >= 0xffffffff ? 1 : nextId + 1;
    return n;
  };
  const setState = (s) => {
    if (s === state) return;
    state = s;
    for (const f of [...stateFns]) f(s);
  };
  const emitLocal = (name, payload) => {
    for (const f of [...(listeners.get(name) || [])]) f(payload);
  };

  function open() {
    helloSeen = false;
    setState('connecting');
    const ws = new WebSocketImpl(url);
    ws.binaryType = 'arraybuffer';
    sock = ws;
    ws.onmessage = (ev) => (typeof ev.data === 'string' ? onText(ev.data) : onBinary(ev.data));
    ws.onclose = () => {
      if (sock === ws) onClose();
    };
    ws.onerror = () => {}; // onclose follows
  }

  function onText(text) {
    let m;
    try {
      m = JSON.parse(text);
    } catch {
      return;
    }
    if (m.t === 'hello') onHello(m);
    else if (m.t === 'event') emitLocal(m.name, m.payload);
    else if (m.t === 'reply') {
      const p = pending.get(m.id) || attaches.get(m.id);
      if (!p) return;
      pending.delete(m.id);
      attaches.delete(m.id);
      if (m.ok) p.resolve(m.value === undefined ? null : m.value);
      else p.reject(m.error);
    }
  }

  function onHello(m) {
    helloSeen = true;
    attempt = 0;
    const first = instance === null;
    if (!first && m.instance !== instance) {
      reload(); // the app restarted: versions and sessions started over
      return;
    }
    instance = m.instance;
    setState('open');
    for (const s of outbox.splice(0)) sock.send(s);
    if (!first) for (const f of [...reconnectFns]) f();
  }

  function onBinary(data) {
    let f;
    try {
      f = decodeFrame(new Uint8Array(data));
    } catch {
      return;
    }
    if (f.kind === KIND.SNAP) {
      const a = attaches.get(f.call);
      if (!a) return;
      attaches.delete(f.call);
      live.set(f.pane, a.onBytes);
      a.resolve(f.body);
    } else if (f.kind === KIND.OUT) {
      const fn = live.get(f.pane);
      if (fn) fn(f.body);
    }
  }

  function onClose() {
    sock = null;
    const wasOpen = helloSeen;
    setState('closed');
    for (const p of [...pending.values(), ...attaches.values()]) p.reject(DISCONNECTED);
    pending.clear();
    attaches.clear();
    live.clear();
    outbox.length = 0;
    const delay = BACKOFF_MS[Math.min(attempt, BACKOFF_MS.length - 1)];
    attempt += 1;
    // refused before hello: the session may be gone (remote turned off/on, token reset)
    const check = wasOpen ? Promise.resolve(0) : Promise.resolve().then(probe).catch(() => 0);
    check.then((status) => {
      if (status === 401) reload();
      else setTimer(open, delay);
    });
  }

  function sendText(obj) {
    const s = JSON.stringify(obj);
    if (state === 'open' && sock) sock.send(s);
    else outbox.push(s);
  }

  function invoke(cmd, args = {}) {
    return new Promise((resolve, reject) => {
      const id = takeId();
      pending.set(id, { resolve, reject });
      sendText({ t: 'call', id, cmd, args });
    });
  }

  function attach(pane, onBytes) {
    return new Promise((resolve, reject) => {
      const id = takeId();
      attaches.set(id, { pane, onBytes, resolve, reject });
      sendText({ t: 'call', id, cmd: 'pty_attach', args: { pane } });
    });
  }

  function sendFrame(kind, pane, body) {
    if (state !== 'open' || !sock) return Promise.reject(DISCONNECTED);
    return new Promise((resolve, reject) => {
      const id = takeId();
      pending.set(id, { resolve, reject });
      sock.send(encodeFrame(kind, pane, id, body));
    });
  }

  const write = (pane, str) => sendFrame(KIND.IN, pane, new TextEncoder().encode(str));
  const writeRaw = (pane, bytes) => sendFrame(KIND.RAW, pane, bytes instanceof Uint8Array ? bytes : Uint8Array.from(bytes));

  function listen(event, fn) {
    if (!listeners.has(event)) listeners.set(event, new Set());
    listeners.get(event).add(fn);
    return Promise.resolve(() => listeners.get(event).delete(fn));
  }

  const onReconnect = (fn) => {
    reconnectFns.add(fn);
    return () => reconnectFns.delete(fn);
  };
  const onState = (fn) => {
    stateFns.add(fn);
    return () => stateFns.delete(fn);
  };

  open();
  return { invoke, attach, write, writeRaw, listen, emitLocal, onReconnect, onState, state: () => state };
}
