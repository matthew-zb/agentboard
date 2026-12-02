// Binary terminal frames of the remote WebSocket (remote spec §6.3). Mirrors
// src-tauri/src/remote/frames.rs; both are checked against tests/fixtures/remote-frames.json.
export const KIND = Object.freeze({ OUT: 0x01, SNAP: 0x02, IN: 0x11, RAW: 0x12 });
export const PANE_MAX = 64;

const hasCall = (k) => k === KIND.SNAP || k === KIND.IN || k === KIND.RAW;
const known = (k) => k === KIND.OUT || hasCall(k);
const graphic = (c) => c > 0x20 && c < 0x7f;

function fail(code) {
  const e = new Error(`frame: ${code}`);
  e.code = code;
  return e;
}

export function encodeFrame(kind, pane, call, body = new Uint8Array(0)) {
  if (!known(kind)) throw fail('kind');
  const p = new TextEncoder().encode(pane);
  if (p.length === 0 || p.length > PANE_MAX || !p.every(graphic)) throw fail('pane');
  const withCall = hasCall(kind);
  // SNAP/IN/RAW carry a u32 call id (a missing one must not go out as 0 — its reply would never
  // match); OUT carries none.
  if (withCall ? !(Number.isInteger(call) && call >= 0 && call <= 0xffffffff) : call != null) {
    throw fail('call');
  }
  const out = new Uint8Array(2 + p.length + (withCall ? 4 : 0) + body.length);
  out[0] = kind;
  out[1] = p.length;
  out.set(p, 2);
  let o = 2 + p.length;
  if (withCall) {
    new DataView(out.buffer).setUint32(o, call >>> 0, false);
    o += 4;
  }
  out.set(body, o);
  return out;
}

export function decodeFrame(input) {
  const buf = input instanceof Uint8Array ? input : new Uint8Array(input);
  if (buf.length < 1) throw fail('short');
  const kind = buf[0];
  if (!known(kind)) throw fail('kind');
  if (buf.length < 2) throw fail('short');
  const n = buf[1];
  if (n === 0 || n > PANE_MAX) throw fail('pane');
  if (buf.length < 2 + n) throw fail('short');
  const p = buf.subarray(2, 2 + n);
  if (!p.every(graphic)) throw fail('pane');
  const pane = String.fromCharCode(...p);
  let o = 2 + n;
  let call = null;
  if (hasCall(kind)) {
    if (buf.length < o + 4) throw fail('short');
    call = new DataView(buf.buffer, buf.byteOffset + o, 4).getUint32(0, false);
    o += 4;
  }
  return { kind, pane, call, body: buf.slice(o) };
}
