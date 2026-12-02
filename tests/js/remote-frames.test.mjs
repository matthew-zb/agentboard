import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { KIND, encodeFrame, decodeFrame } from '../../src/remote-frames.js';

const vectors = JSON.parse(readFileSync(new URL('../fixtures/remote-frames.json', import.meta.url), 'utf8'));
const unhex = (s) => Uint8Array.from(s.match(/../g) || [], (h) => parseInt(h, 16));

test('shared vectors encode and decode (same file as the Rust frames test)', () => {
  for (const c of vectors.valid) {
    const body = unhex(c.body);
    assert.deepEqual(encodeFrame(c.kind, c.pane, c.call, body), unhex(c.hex), c.name);
    const f = decodeFrame(unhex(c.hex));
    assert.deepEqual({ ...f, body: [...f.body] }, { kind: c.kind, pane: c.pane, call: c.call, body: [...body] }, c.name);
  }
  for (const c of vectors.invalid) {
    assert.throws(() => decodeFrame(unhex(c.hex)), (e) => e.code === c.error, c.name);
  }
});

test('decode accepts an ArrayBuffer slice', () => {
  const big = new Uint8Array([9, 9, ...unhex('010270316869')]);
  const f = decodeFrame(big.subarray(2));
  assert.equal(f.pane, 'p1');
  assert.deepEqual([...f.body], [0x68, 0x69]);
  assert.equal(decodeFrame(unhex('010270316869').buffer).pane, 'p1');
});

test('encode refuses bad panes and kinds', () => {
  assert.throws(() => encodeFrame(KIND.OUT, '', null, new Uint8Array()), (e) => e.code === 'pane');
  assert.throws(() => encodeFrame(KIND.OUT, 'a'.repeat(65), null, new Uint8Array()), (e) => e.code === 'pane');
  assert.throws(() => encodeFrame(KIND.OUT, 'p 1', null, new Uint8Array()), (e) => e.code === 'pane');
  assert.throws(() => encodeFrame(7, 'p1', null, new Uint8Array()), (e) => e.code === 'kind');
});

test('encode refuses a call id that does not fit the kind', () => {
  // SNAP/IN/RAW need a u32 call id: a missing one would go out as 0 and its reply would never
  // match the waiting write promise. OUT carries none.
  const body = new Uint8Array([0x68]);
  assert.throws(() => encodeFrame(KIND.IN, 'p1', null, body), (e) => e.code === 'call');
  assert.throws(() => encodeFrame(KIND.IN, 'p1', 1.5, body), (e) => e.code === 'call');
  assert.throws(() => encodeFrame(KIND.IN, 'p1', 2 ** 32, body), (e) => e.code === 'call');
  assert.throws(() => encodeFrame(KIND.OUT, 'p1', 3, body), (e) => e.code === 'call');
  assert.deepEqual([...encodeFrame(KIND.IN, 'p1', 0, body)], [0x11, 2, 0x70, 0x31, 0, 0, 0, 0, 0x68]);
});
