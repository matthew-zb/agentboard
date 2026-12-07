// 그림·다이어그램 전체 화면 보기 — the viewer's rules (plan 261207_문서미리보기_글자크기_전체화면 §2 B, §3).
// figview.js draws; this file only computes. No DOM: unit-tested in Node.
//
// A view is `{scale, x, y}`: the figure drawn at `scale` × its own size (1 = 1:1) with its top-left
// corner at (x, y) in the viewer's stage (px). A figure is `{w, h, kind}`: its own size and
// 'diagram' (a Mermaid SVG, vector) or 'image' (a picture).

/** One zoom step (keys, buttons, a wheel notch). */
export const ZOOM_STEP = 1.25;
/** The smallest zoom (10%) — lower only when 「맞춤」 itself is lower (a huge picture). */
export const ZOOM_MIN = 0.1;
/** The largest zoom: a diagram 800%, a picture 400% of its own size (plan §7: drawing cost). */
export const ZOOM_MAX = Object.freeze({ diagram: 8, image: 4 });
/** One h / j / k / l (arrow) move, px. */
export const PAN_STEP = 60;

/** `{min, max}` zoom of a figure of `kind` whose fitted scale is `fit`. */
export function zoomLimits(kind, fit) {
  const max = kind === 'diagram' ? ZOOM_MAX.diagram : ZOOM_MAX.image;
  const f = Number.isFinite(fit) && fit > 0 ? fit : ZOOM_MIN;
  return { min: Math.min(ZOOM_MIN, f), max };
}

const ok = (n) => Number.isFinite(n) && n > 0;

/** The scale that shows the whole figure inside `box` ({w, h}); 1 when a size is unusable. */
export function fitScale(fig, box) {
  if (!fig || !box || !ok(fig.w) || !ok(fig.h) || !ok(box.w) || !ok(box.h)) return 1;
  return Math.min(box.w / fig.w, box.h / fig.h);
}

const clamp = (n, lo, hi) => Math.min(hi, Math.max(lo, n));
const limitsOf = (fig, box) => zoomLimits(fig && fig.kind, fitScale(fig, box));

/** One axis: a figure side `size` in a box side `room` — centred when it fits, else no gap. */
const axis = (pos, size, room) => (size <= room ? (room - size) / 2 : clamp(pos, room - size, 0));

/** `view` moved so the figure never leaves a gap at an edge it overflows (and is centred where it fits). */
export function clampPan(view, fig, box) {
  return {
    scale: view.scale,
    x: axis(view.x, fig.w * view.scale, box.w),
    y: axis(view.y, fig.h * view.scale, box.h),
  };
}

/** 「맞춤」 (0, and the first view): the whole figure, within the kind's limits, centred. */
export function fitView(fig, box) {
  const { min, max } = limitsOf(fig, box);
  return clampPan({ scale: clamp(fitScale(fig, box), min, max), x: 0, y: 0 }, fig, box);
}

/** Zoom to `scale` (clamped) keeping the figure point under (cx, cy) where it is. */
export function zoomTo(view, scale, cx, cy, fig, box) {
  const { min, max } = limitsOf(fig, box);
  const s = clamp(scale, min, max);
  const px = (cx - view.x) / view.scale;
  const py = (cy - view.y) / view.scale;
  return clampPan({ scale: s, x: cx - px * s, y: cy - py * s }, fig, box);
}

/** One zoom by `factor` (×1.25, ÷1.25, a wheel's) about the cursor (cx, cy). */
export function zoomAt(view, factor, cx, cy, fig, box) {
  return zoomTo(view, view.scale * factor, cx, cy, fig, box);
}

/** Move by (dx, dy) px (a drag, a key), within the limits. */
export function panBy(view, dx, dy, fig, box) {
  return clampPan({ scale: view.scale, x: view.x + dx, y: view.y + dy }, fig, box);
}

const PAN = { panLeft: [PAN_STEP, 0], panRight: [-PAN_STEP, 0], panUp: [0, PAN_STEP], panDown: [0, -PAN_STEP] };
/** The move of a pan key: h shows more of the left (the figure moves right), j more below, …. */
export function panDelta(action) {
  return PAN[action] ? [...PAN[action]] : [0, 0];
}

const KEYS = {
  Equal: 'zoomIn',
  NumpadAdd: 'zoomIn',
  Minus: 'zoomOut',
  NumpadSubtract: 'zoomOut',
  Digit0: 'fit',
  Numpad0: 'fit',
  Digit1: 'actual',
  Numpad1: 'actual',
  KeyH: 'panLeft',
  ArrowLeft: 'panLeft',
  KeyL: 'panRight',
  ArrowRight: 'panRight',
  KeyK: 'panUp',
  ArrowUp: 'panUp',
  KeyJ: 'panDown',
  ArrowDown: 'panDown',
  KeyB: 'background',
  KeyN: 'next',
  Escape: 'close',
  KeyV: 'close',
};
const SHIFTED = { Equal: 'zoomIn' /* + */, KeyN: 'prev' };
const REPEATS = new Set(['zoomIn', 'zoomOut', 'panLeft', 'panRight', 'panUp', 'panDown']);

/**
 * The viewer's action for a keydown (by `KeyboardEvent.code`), or null: = (+) / - zoom, 0 fit,
 * 1 1:1, h j k l / arrows move, b background, n / Shift+n next / previous figure, Esc / v close.
 * Chords and IME composition → null; held keys repeat only for zoom and moves.
 */
export function figKeyAction(e) {
  if (!e || e.ctrlKey || e.altKey || e.metaKey || e.isComposing) return null;
  const a = e.shiftKey ? SHIFTED[e.code] || null : KEYS[e.code] || null;
  if (a && e.repeat && !REPEATS.has(a)) return null;
  return a;
}

/**
 * The zoom factor of a wheel event: up = bigger, a mouse notch (100 px) = one step, a trackpad's
 * small moves a part of one; never more than one step per event. Lines count 100/3 px each.
 */
export function wheelFactor(e) {
  if (!e || !Number.isFinite(e.deltaY) || e.deltaY === 0) return 1;
  const px = e.deltaMode === 1 ? (e.deltaY * 100) / 3 : e.deltaMode === 2 ? e.deltaY * 100 : e.deltaY;
  return clamp(ZOOM_STEP ** (-px / 100), 1 / ZOOM_STEP, ZOOM_STEP);
}

/** The figure `delta` away from `i` among `n`, round the ends (n / Shift+n). */
export function cycleIndex(i, n, delta) {
  if (!(n > 0)) return 0;
  return (((i + delta) % n) + n) % n;
}

/** `b`: the backdrop behind the figure, light ↔ dark (transparent pictures, black lines). */
export const nextBackground = (bg) => (bg === 'light' ? 'dark' : 'light');

/** The zoom shown in the head bar: whole percent. */
export const zoomLabel = (scale) => `${Math.round(scale * 100)}%`;
/** `i` (from 0) of `n` figures, as shown: 「2/5」. */
export const countLabel = (i, n) => `${i + 1}/${n}`;

const PX = /^\s*(\d+(?:\.\d+)?)(?:px)?\s*$/;

/**
 * A diagram's own size from its SVG attributes `{viewBox, width, height}` (Mermaid writes
 * `width="100%"` and a viewBox): the viewBox's width and height, else width/height in px; null
 * when neither gives a positive size.
 */
export function svgSize(attrs) {
  if (!attrs) return null;
  const vb = String(attrs.viewBox ?? '').trim().split(/[\s,]+/).map(Number);
  if (vb.length === 4 && vb.every(Number.isFinite) && vb[2] > 0 && vb[3] > 0) return { w: vb[2], h: vb[3] };
  const w = PX.exec(String(attrs.width ?? ''));
  const h = PX.exec(String(attrs.height ?? ''));
  if (w && h && Number(w[1]) > 0 && Number(h[1]) > 0) return { w: Number(w[1]), h: Number(h[1]) };
  return null;
}
