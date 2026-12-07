// 그림·다이어그램 전체 화면 보기 — the viewer's rules (plan 261207_문서미리보기 §2 B, §3 figview-logic):
// fit, zoom steps ×1.25 within 10% .. 800% (diagram) / 400% of the picture's own size, zoom about the
// cursor, the pan limits, keys → actions, n / Shift+n round the figures. No DOM.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  ZOOM_STEP, ZOOM_MIN, ZOOM_MAX, PAN_STEP,
  zoomLimits, fitScale, fitView, zoomAt, zoomTo, clampPan, panBy, panDelta,
  figKeyAction, wheelFactor, cycleIndex, nextBackground, zoomLabel, countLabel, svgSize,
} from '../../src/figview-logic.js';

const near = (a, b, msg) => assert.ok(Math.abs(a - b) < 1e-9, `${msg ?? ''} ${a} ≈ ${b}`);
const box = { w: 1000, h: 800 };
const key = (code, o = {}) => ({ code, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, repeat: false, ...o });

test('limits: ×1.25 a step, 10% floor, 800% for a diagram, 400% of its own size for a picture', () => {
  assert.equal(ZOOM_STEP, 1.25);
  assert.equal(ZOOM_MIN, 0.1);
  assert.deepEqual(ZOOM_MAX, { diagram: 8, image: 4 });
  assert.deepEqual(zoomLimits('diagram', 1), { min: 0.1, max: 8 });
  assert.deepEqual(zoomLimits('image', 0.5), { min: 0.1, max: 4 });
  // a picture far larger than the screen: 「맞춤」 stays reachable below 10%
  assert.deepEqual(zoomLimits('image', 0.04), { min: 0.04, max: 4 });
  assert.deepEqual(zoomLimits('unknown', 1), { min: 0.1, max: 4 }, 'unknown kind → the picture limit');
});

test('fitScale: the whole figure inside the box, either way; bad sizes → 1', () => {
  assert.equal(fitScale({ w: 2000, h: 400 }, box), 0.5); // width decides
  assert.equal(fitScale({ w: 500, h: 1600 }, box), 0.5); // height decides
  assert.equal(fitScale({ w: 250, h: 200 }, box), 4); // small: made bigger to fit
  assert.equal(fitScale({ w: 0, h: 100 }, box), 1);
  assert.equal(fitScale({ w: NaN, h: 100 }, box), 1);
  assert.equal(fitScale({ w: 100, h: 100 }, { w: 0, h: 0 }), 1);
});

test('fitView: fitted, clamped to the kind limit, centred', () => {
  const v = fitView({ w: 2000, h: 400, kind: 'diagram' }, box);
  assert.deepEqual(v, { scale: 0.5, x: 0, y: (800 - 200) / 2 });
  // a tiny picture fits at 400% at most (its own size ×4), centred
  const t = fitView({ w: 50, h: 40, kind: 'image' }, box);
  assert.equal(t.scale, 4);
  assert.deepEqual([t.x, t.y], [(1000 - 200) / 2, (800 - 160) / 2]);
  // the same tiny figure as a diagram may go to 800%
  assert.equal(fitView({ w: 50, h: 40, kind: 'diagram' }, box).scale, 8);
});

test('zoomAt: one step about the cursor — the point under it stays put', () => {
  const fig = { w: 2000, h: 1600, kind: 'diagram' };
  const v0 = fitView(fig, box); // 0.5, x 0, y 0
  const cx = 300;
  const cy = 200;
  const px = (cx - v0.x) / v0.scale; // figure point under the cursor
  const py = (cy - v0.y) / v0.scale;
  const v1 = zoomAt(v0, ZOOM_STEP, cx, cy, fig, box);
  near(v1.scale, 0.625);
  near(v1.x + px * v1.scale, cx, 'x');
  near(v1.y + py * v1.scale, cy, 'y');
  // and back
  const v2 = zoomAt(v1, 1 / ZOOM_STEP, cx, cy, fig, box);
  near(v2.scale, 0.5);
});

test('zoomAt: stops at the limits (no change past them)', () => {
  const fig = { w: 100, h: 100, kind: 'diagram' };
  let v = { scale: 7.5, x: 0, y: 0 };
  v = zoomAt(v, ZOOM_STEP, 0, 0, fig, box);
  assert.equal(v.scale, 8);
  assert.equal(zoomAt(v, ZOOM_STEP, 0, 0, fig, box).scale, 8);
  const img = { w: 100, h: 100, kind: 'image' };
  assert.equal(zoomAt({ scale: 3.9, x: 0, y: 0 }, ZOOM_STEP, 0, 0, img, box).scale, 4);
  assert.equal(zoomAt({ scale: 0.11, x: 0, y: 0 }, 1 / ZOOM_STEP, 0, 0, img, box).scale, 0.1);
});

test('zoomTo: 1:1 about the box centre (the 1 key), clamped', () => {
  const fig = { w: 4000, h: 3000, kind: 'image' };
  const v = zoomTo(fitView(fig, box), 1, 500, 400, fig, box);
  assert.equal(v.scale, 1);
  // the figure centre was under the box centre, it still is
  near(v.x + 2000, 500);
  near(v.y + 1500, 400);
});

test('clampPan: a smaller side is centred; a larger side never leaves a gap', () => {
  const fig = { w: 400, h: 2000, kind: 'image' };
  // scale 1: 400 wide (centred), 2000 high (may move between -1200 and 0)
  assert.deepEqual(clampPan({ scale: 1, x: 999, y: 50 }, fig, box), { scale: 1, x: 300, y: 0 });
  assert.deepEqual(clampPan({ scale: 1, x: -5, y: -5000 }, fig, box), { scale: 1, x: 300, y: -1200 });
  assert.deepEqual(clampPan({ scale: 1, x: 0, y: -600 }, fig, box), { scale: 1, x: 300, y: -600 });
});

test('panBy / panDelta: h j k l look left, down, up, right by one step, within the limits', () => {
  assert.equal(PAN_STEP, 60);
  assert.deepEqual(panDelta('panLeft'), [60, 0]);
  assert.deepEqual(panDelta('panRight'), [-60, 0]);
  assert.deepEqual(panDelta('panUp'), [0, 60]);
  assert.deepEqual(panDelta('panDown'), [0, -60]);
  assert.deepEqual(panDelta('zoomIn'), [0, 0]);
  const fig = { w: 3000, h: 3000, kind: 'image' };
  const v = { scale: 1, x: -1000, y: -1000 };
  assert.deepEqual(panBy(v, ...panDelta('panDown'), fig, box), { scale: 1, x: -1000, y: -1060 });
  assert.deepEqual(panBy({ scale: 1, x: -10, y: 0 }, ...panDelta('panLeft'), fig, box), { scale: 1, x: 0, y: 0 }, 'stops at the edge');
});

test('figKeyAction: zoom, fit, 1:1, pan, background, next / previous, close', () => {
  const cases = [
    ['Equal', {}, 'zoomIn'], ['Equal', { shiftKey: true }, 'zoomIn'], ['NumpadAdd', {}, 'zoomIn'],
    ['Minus', {}, 'zoomOut'], ['NumpadSubtract', {}, 'zoomOut'],
    ['Digit0', {}, 'fit'], ['Numpad0', {}, 'fit'],
    ['Digit1', {}, 'actual'], ['Numpad1', {}, 'actual'],
    ['KeyH', {}, 'panLeft'], ['ArrowLeft', {}, 'panLeft'],
    ['KeyL', {}, 'panRight'], ['ArrowRight', {}, 'panRight'],
    ['KeyK', {}, 'panUp'], ['ArrowUp', {}, 'panUp'],
    ['KeyJ', {}, 'panDown'], ['ArrowDown', {}, 'panDown'],
    ['KeyB', {}, 'background'],
    ['KeyN', {}, 'next'], ['KeyN', { shiftKey: true }, 'prev'],
    ['Escape', {}, 'close'], ['KeyV', {}, 'close'],
  ];
  for (const [code, o, want] of cases) assert.equal(figKeyAction(key(code, o)), want, `${code} ${JSON.stringify(o)}`);
  for (const code of ['Equal', 'KeyN', 'Escape', 'KeyJ']) {
    assert.equal(figKeyAction(key(code, { ctrlKey: true })), null, `Ctrl+${code}`);
    assert.equal(figKeyAction(key(code, { altKey: true })), null, `Alt+${code}`);
  }
  assert.equal(figKeyAction(key('KeyJ', { isComposing: true })), null);
  assert.equal(figKeyAction(key('KeyX')), null);
  assert.equal(figKeyAction(key('KeyH', { shiftKey: true })), null);
  assert.equal(figKeyAction(null), null);
});

test('figKeyAction: held zoom and pan keys repeat; the rest act once', () => {
  for (const code of ['Equal', 'Minus', 'KeyH', 'KeyJ', 'ArrowLeft']) assert.ok(figKeyAction(key(code, { repeat: true })), code);
  for (const code of ['Digit0', 'Digit1', 'KeyB', 'KeyN', 'Escape', 'KeyV']) assert.equal(figKeyAction(key(code, { repeat: true })), null, code);
});

test('wheelFactor: a wheel notch = one step (up = bigger); small trackpad moves less; never past one step', () => {
  near(wheelFactor({ deltaY: -100, deltaMode: 0 }), 1.25);
  near(wheelFactor({ deltaY: 100, deltaMode: 0 }), 1 / 1.25);
  near(wheelFactor({ deltaY: -400, deltaMode: 0 }), 1.25, 'capped');
  const small = wheelFactor({ deltaY: -10, deltaMode: 0 });
  assert.ok(small > 1 && small < 1.25, String(small));
  near(wheelFactor({ deltaY: -3, deltaMode: 1 }), 1.25, 'lines');
  assert.equal(wheelFactor({ deltaY: 0, deltaMode: 0 }), 1);
  assert.equal(wheelFactor(null), 1);
});

test('cycleIndex: n / Shift+n go round', () => {
  assert.equal(cycleIndex(0, 5, 1), 1);
  assert.equal(cycleIndex(4, 5, 1), 0);
  assert.equal(cycleIndex(0, 5, -1), 4);
  assert.equal(cycleIndex(0, 1, 1), 0);
  assert.equal(cycleIndex(0, 0, 1), 0);
});

test('nextBackground: b flips light ↔ dark', () => {
  assert.equal(nextBackground('dark'), 'light');
  assert.equal(nextBackground('light'), 'dark');
  assert.equal(nextBackground(undefined), 'light');
});

test('labels: the zoom in whole percent, the place among the figures', () => {
  assert.equal(zoomLabel(1), '100%');
  assert.equal(zoomLabel(0.625), '63%');
  assert.equal(zoomLabel(8), '800%');
  assert.equal(countLabel(1, 5), '2/5');
  assert.equal(countLabel(0, 1), '1/1');
});

test('svgSize: from the viewBox, else width/height in px; unusable → null', () => {
  assert.deepEqual(svgSize({ viewBox: '0 0 812.5 600', width: '100%' }), { w: 812.5, h: 600 });
  assert.deepEqual(svgSize({ viewBox: '-8 -8 316,216' }), { w: 316, h: 216 });
  assert.deepEqual(svgSize({ viewBox: null, width: '300', height: '150px' }), { w: 300, h: 150 });
  assert.equal(svgSize({ viewBox: '0 0 0 10' }), null);
  assert.equal(svgSize({ viewBox: 'junk', width: '100%' }), null);
  assert.equal(svgSize({}), null);
  assert.equal(svgSize(null), null);
});
