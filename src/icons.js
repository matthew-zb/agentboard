// Line icons for the symbol characters (plan 261206_UI시안 §5 V2). Drawn here for this app (a
// 24 grid, stroke 2, round ends — style.css `.ico`): no icon set, no icon file, nothing to license.
// The models keep their characters (status-logic ⚠ ? ✕ ◌ ● ○, the tab ◆ and ✓N, the sidebar ⏳N,
// the status bar buttons): only the renderers draw an icon for one, with `setIcon`. The character
// stays in the element as visually hidden text (copy, the tests' textContent) and is the icon's
// aria-label; an unknown character — or a document without SVG (the Node tests' fake DOM) — is
// drawn as the character itself, as before.

const SVG_NS = 'http://www.w3.org/2000/svg';

/** Icon name → its shapes ([tag, attributes]); stroke and fill come from `.ico` (style.css). */
export const ICONS = {
  attn: [['path', { d: 'M12 3.8 21 19.5H3z' }], ['path', { d: 'M12 10v4' }], ['circle', { cx: '12', cy: '16.9', r: '.6', fill: 'currentColor' }]],
  ask: [['circle', { cx: '12', cy: '12', r: '8.5' }], ['path', { d: 'M9.6 9.6a2.5 2.5 0 1 1 3.4 2.3c-.7.3-1 .8-1 1.6' }], ['circle', { cx: '12', cy: '16.4', r: '.6', fill: 'currentColor' }]],
  off: [['circle', { cx: '12', cy: '12', r: '8.5' }], ['path', { d: 'm9 9 6 6m0-6-6 6' }]],
  starting: [['circle', { cx: '12', cy: '12', r: '7.5', 'stroke-dasharray': '2.6 3.3' }]],
  busy: [['circle', { cx: '12', cy: '12', r: '5', fill: 'currentColor', stroke: 'none' }]],
  idle: [['circle', { cx: '12', cy: '12', r: '5' }]],
  dispatcher: [['path', { d: 'M12 4.5 19.5 12 12 19.5 4.5 12z', fill: 'currentColor', 'fill-opacity': '.25' }]],
  restart: [['path', { d: 'M19.5 12a7.5 7.5 0 1 1-2.2-5.3' }], ['path', { d: 'M19.5 4.5v4h-4' }]],
  close: [['path', { d: 'm7 7 10 10M17 7 7 17' }]],
  check: [['path', { d: 'm5 12.5 4.5 4.5L19 7.5' }]],
  issues: [['path', { d: 'M3.5 6.5h5.5l2 2h9.5v10h-17z' }]],
  moon: [['path', { d: 'M19.5 14.5A7.5 7.5 0 1 1 9.5 4.5a6 6 0 0 0 10 10z' }]],
  sun: [['circle', { cx: '12', cy: '12', r: '3.8' }], ['path', { d: 'M12 3v2M12 19v2M3 12h2M19 12h2M5.6 5.6 7 7M17 17l1.4 1.4M5.6 18.4 7 17M17 7l1.4-1.4' }]],
  fullscreen: [['path', { d: 'M4.5 9V4.5H9M15 4.5h4.5V9M19.5 15v4.5H15M9 19.5H4.5V15' }]],
  fontSmaller: [['path', { d: 'm3.5 18 4.5-12 4.5 12M5.2 13.5h5.6M15 12h6' }]],
  fontBigger: [['path', { d: 'm3.5 18 4.5-12 4.5 12M5.2 13.5h5.6M15 12h6M18 9v6' }]],
  // the status bar 집중 button: a target before its word (no character of its own)
  focus: [['circle', { cx: '12', cy: '12', r: '7.5' }], ['circle', { cx: '12', cy: '12', r: '2.5' }]],
};

/** Character → icon name. */
export const GLYPHS = {
  '⚠': 'attn',
  '?': 'ask',
  '✕': 'off',
  '◌': 'starting',
  '●': 'busy',
  '○': 'idle',
  '◆': 'dispatcher',
  '⟳': 'restart',
  '✓': 'check',
  '⏳': 'issues',
  '🌙': 'moon',
  '☀': 'sun',
  '⛶': 'fullscreen',
  'A−': 'fontSmaller',
  'A+': 'fontBigger',
};

/** Activity characters → their colour class (style.css .st-*), for places without one (the sidebar). */
export const TONES = { '⚠': 'st-attn', '?': 'st-ask', '✕': 'st-off', '◌': 'st-starting', '●': 'st-busy', '○': 'st-idle' };

/** The icon name of a character, or null. */
export function iconOf(glyph) {
  return typeof glyph === 'string' && Object.hasOwn(GLYPHS, glyph) ? GLYPHS[glyph] : null;
}

/** `text` that starts with a known character → [character, rest]; otherwise null (longest first). */
export function splitGlyph(text) {
  if (typeof text !== 'string') return null;
  const g = Object.keys(GLYPHS)
    .sort((a, b) => b.length - a.length)
    .find((k) => text.startsWith(k));
  return g ? [g, text.slice(g.length)] : null;
}

/**
 * Fill `el` with the icon of `glyph`, then `rest` as text:
 * `<svg class="ico ico-NAME [tone]" role="img" aria-label=glyph>` `<span class="ico-alt">glyph</span>` rest,
 * and `el` gets `data-symbol=glyph`.
 * Unknown `glyph`, or no SVG in `doc`: `el.textContent = glyph + rest` (as before).
 * opts: `name` — draw this icon instead (the close button's ✕ is a plain x, not 꺼짐); `tone` —
 * colour the icon by the character (TONES), for places that have no state class of their own.
 * An empty `glyph` with `opts.name` (the 집중 button): a decorative icon before the visible `rest` —
 * aria-hidden, no hidden character, no data-symbol.
 */
export function setIcon(el, glyph, rest = '', opts = {}, doc = globalThis.document) {
  const name = opts.name || iconOf(glyph);
  // data-symbol: the character for scripts that read the marks (guide shots), icon or not
  if (name && glyph && el.dataset) el.dataset.symbol = glyph;
  if (!name || !ICONS[name] || !doc || typeof doc.createElementNS !== 'function') {
    el.textContent = `${glyph}${rest}`;
    return el;
  }
  const svg = doc.createElementNS(SVG_NS, 'svg');
  const tone = opts.tone && TONES[glyph] ? ` ${TONES[glyph]}` : '';
  svg.setAttribute('class', `ico ico-${name}${tone}`);
  svg.setAttribute('viewBox', '0 0 24 24');
  if (glyph) {
    svg.setAttribute('role', 'img');
    svg.setAttribute('aria-label', glyph);
  } else {
    svg.setAttribute('aria-hidden', 'true');
  }
  for (const [tag, attrs] of ICONS[name]) {
    const shape = doc.createElementNS(SVG_NS, tag);
    for (const [k, v] of Object.entries(attrs)) shape.setAttribute(k, v);
    svg.appendChild(shape);
  }
  el.textContent = '';
  el.append(svg);
  if (glyph) {
    const alt = doc.createElement('span');
    alt.className = 'ico-alt';
    alt.setAttribute('aria-hidden', 'true');
    alt.textContent = glyph;
    el.append(alt);
  }
  if (rest) el.append(rest);
  return el;
}
