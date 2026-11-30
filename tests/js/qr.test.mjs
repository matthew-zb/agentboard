import { test } from 'node:test';
import assert from 'node:assert/strict';
import { qrSvg } from '../../src/qr.js';

test('qrSvg draws a square module matrix as one SVG path, deterministically', () => {
  const text = `https://pc.tn.ts.net/#t=${'c'.repeat(64)}`;
  const svg = qrSvg(text);
  const m = /^<svg [^>]*viewBox="0 0 (\d+) \1"[^>]*>.*<\/svg>$/s.exec(svg);
  assert.ok(m, svg.slice(0, 120));
  assert.ok(Number(m[1]) >= 21 + 8, 'version ≥ 1 plus a 4-module quiet zone each side');
  assert.equal((svg.match(/<path /g) || []).length, 1);
  assert.equal(qrSvg(text), svg);
  assert.ok(!svg.includes(text), 'the token is not in the markup as text');
});

test('qrSvg markup is built from the matrix only (safe for innerHTML)', () => {
  // Whatever the text, the markup holds only fixed tags and path commands with numbers.
  const svg = qrSvg('<script>alert(1)</script>"&\'');
  const body = svg.replace(/^<svg [^>]*>/, '').replace(/<\/svg>$/, '');
  assert.match(body, /^<rect width="\d+" height="\d+" fill="#fff"\/><path d="[Mhvz0-9 -]*" fill="#000"\/>$/);
});
