// 그림·다이어그램 전체 화면 보기 (plan 261207_문서미리보기_글자크기_전체화면 §2 B — B1 a: over the whole
// app window, tab bar and status bar too; B2 a: pictures, Mermaid diagrams, picture files; B3 a: Esc ·
// v · ✕ · a click on the backdrop close it; B4 a: buttons and a one-finger drag, no pinch of our own).
//
// An overlay of overlays.js (`openOverlay`): one at a time, it owns the keyboard (the app's chords do
// not fire underneath) and the focus goes back to the focused pane — the document — when it closes.
// It sits on document.body: the document area has `contain: paint` (style.css .doc-body), so nothing
// inside it can cover the window.
//
// What it shows comes from the document view (docview.js) and nothing is read again: a picture is the
// data:image/ URL the document already holds, only ever in an <img> (an svg file too — its scripts
// never run); a diagram is drawn again from its Mermaid source by `drawDiagram` (mermaid.render under
// a new render id → cleanMermaidSvg), so it stays a vector at any zoom and its ids never clash with
// the document's copy. The rules (fit, zoom steps and limits, pan limits, keys) are figview-logic.js.
// No top-level DOM access (Node-importable).
import { openOverlay } from './overlays.js';
import {
  ZOOM_STEP,
  fitView,
  zoomAt,
  zoomTo,
  clampPan,
  panBy,
  panDelta,
  figKeyAction,
  wheelFactor,
  cycleIndex,
  nextBackground,
  zoomLabel,
  countLabel,
  svgSize,
} from './figview-logic.js';

/** px: a press that moves less is a click (on the backdrop: close), not a drag. */
const DRAG_SLOP = 4;
/** px around the figure when it is fitted. */
const FIT_PAD = 16;

function h(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = text;
  return e;
}

/**
 * Open the viewer on `figs[start]`. `figs`: `{kind: 'image', name, url}` (a data:image/ URL) or
 * `{kind: 'diagram', name, source}` (Mermaid source). `drawDiagram(source)` → a cleaned SVG fragment;
 * `onTheme(cb)` → unsubscribe (the theme changed: a diagram is drawn again in its colours); `theme()`
 * → 'light' | 'dark' (the first backdrop). Resolves (null) when it closes.
 */
export function openFigureViewer(figs, start, { drawDiagram, onTheme = () => () => {}, theme = () => 'dark' } = {}) {
  const list = Array.isArray(figs) ? figs.filter(Boolean) : [];
  if (!list.length) return Promise.resolve(null);
  return openOverlay((finish, onCleanup) => {
    const root = h('div', 'fig-view');
    root.tabIndex = -1;
    root.setAttribute('role', 'dialog');
    root.setAttribute('aria-label', '그림 전체 화면');
    const bar = h('div', 'fig-bar');
    const nameEl = h('span', 'fig-name');
    const zoomEl = h('span', 'fig-zoom');
    const nav = h('span', 'fig-nav');
    const countEl = h('span', 'fig-count');
    const tools = h('span', 'fig-tools');
    const hint = h('span', 'fig-hint', '휠: 확대 · 끌기: 이동 · h j k l · b: 바탕 · Esc: 닫기');
    const stage = h('div', 'fig-stage');
    const item = h('div', 'fig-item');
    const msg = h('div', 'fig-msg hidden');

    let i = Math.min(Math.max(0, Math.trunc(Number(start)) || 0), list.length - 1);
    let fig = null; // {w, h, kind} of what is shown, once it is ready
    let view = null; // {scale, x, y}
    let fitted = true; // a resize fits again until the reader zooms
    let bg = theme() === 'light' ? 'light' : 'dark';
    let gen = 0; // a slower diagram drawing never replaces a newer figure
    let closed = false;

    const button = (text, title, run, cls = '') => {
      const b = h('button', `fig-btn${cls ? ` ${cls}` : ''}`, text);
      b.type = 'button';
      b.tabIndex = -1;
      b.title = title;
      b.setAttribute('aria-label', title);
      b.addEventListener('mousedown', (e) => e.preventDefault()); // the viewer keeps the keys
      b.addEventListener('click', (e) => {
        e.stopPropagation();
        run();
      });
      return b;
    };
    const box = () => ({ w: stage.clientWidth, h: stage.clientHeight });
    const fitNow = () => {
      const b = box();
      const inner = { w: Math.max(1, b.w - 2 * FIT_PAD), h: Math.max(1, b.h - 2 * FIT_PAD) };
      return clampPan(fitView(fig, inner), fig, b);
    };
    const paint = () => {
      if (!fig || !view) {
        zoomEl.textContent = '';
        return;
      }
      // the size itself changes (not a scale transform): an SVG is drawn again at that size, sharp
      item.style.width = `${fig.w * view.scale}px`;
      item.style.height = `${fig.h * view.scale}px`;
      item.style.transform = `translate(${view.x}px, ${view.y}px)`;
      zoomEl.textContent = zoomLabel(view.scale);
    };
    const setMsg = (text) => {
      msg.textContent = text || '';
      msg.classList.toggle('hidden', !text);
    };
    const ready = (size, keep) => {
      fig = size;
      setMsg('');
      if (keep && keep.fig.w === size.w && keep.fig.h === size.h) {
        view = clampPan(keep.view, fig, box());
        fitted = keep.fitted;
      } else {
        view = fitNow();
        fitted = true;
      }
      paint();
    };

    /** Show figure `idx`; `keep`: the same figure drawn again (theme) keeps its zoom and place. */
    function show(idx, { keep = false } = {}) {
      const g = ++gen;
      const kept = keep && fig && view ? { fig, view, fitted } : null;
      i = idx;
      const f = list[i];
      nameEl.textContent = f.name || '';
      nameEl.title = f.name || '';
      countEl.textContent = countLabel(i, list.length);
      fig = null;
      view = null;
      item.replaceChildren();
      item.removeAttribute('style');
      paint();
      if (f.kind === 'diagram') {
        setMsg('그리는 중…');
        Promise.resolve()
          .then(() => drawDiagram(f.source))
          .then((frag) => {
            if (g !== gen || closed) return;
            const svg = frag && frag.querySelector ? frag.querySelector('svg') : null;
            if (!svg) throw new Error('다이어그램을 그리지 못했습니다');
            const size = svgSize({ viewBox: svg.getAttribute('viewBox'), width: svg.getAttribute('width'), height: svg.getAttribute('height') }) || { w: 800, h: 600 };
            svg.setAttribute('width', '100%');
            svg.setAttribute('height', '100%');
            svg.style.maxWidth = 'none'; // Mermaid caps it at its own width
            item.replaceChildren(frag);
            ready({ w: size.w, h: size.h, kind: 'diagram' }, kept);
          })
          .catch((err) => {
            if (g === gen && !closed) setMsg(`Mermaid 오류: ${(err && err.message) || err}`);
          });
        return;
      }
      const url = typeof f.url === 'string' && /^data:image\//.test(f.url) ? f.url : '';
      if (!url) {
        setMsg('그림을 표시할 수 없습니다');
        return;
      }
      setMsg('');
      const img = h('img', 'fig-img');
      img.alt = f.name || '';
      img.draggable = false;
      img.addEventListener('load', () => {
        if (g === gen && !closed) ready({ w: img.naturalWidth || 300, h: img.naturalHeight || 150, kind: 'image' }, kept);
      });
      img.addEventListener('error', () => {
        if (g === gen && !closed) setMsg('그림을 표시할 수 없습니다');
      });
      item.replaceChildren(img);
      img.src = url;
    }

    const zoomBy = (factor) => {
      if (!fig || !view) return;
      const b = box();
      view = zoomAt(view, factor, b.w / 2, b.h / 2, fig, b);
      fitted = false;
      paint();
    };
    const fit = () => {
      if (!fig) return;
      view = fitNow();
      fitted = true;
      paint();
    };
    const actual = () => {
      if (!fig || !view) return;
      const b = box();
      view = zoomTo(view, 1, b.w / 2, b.h / 2, fig, b);
      fitted = false;
      paint();
    };
    const pan = (a) => {
      if (!fig || !view) return;
      view = panBy(view, ...panDelta(a), fig, box());
      paint();
    };
    const go = (delta) => {
      if (list.length > 1) show(cycleIndex(i, list.length, delta));
    };
    const toggleBg = () => {
      bg = nextBackground(bg);
      stage.dataset.bg = bg;
    };

    // head bar: 이름 · 배율 · ◀ 2/5 ▶ · − 맞춤 1:1 + · ✕
    nav.append(button('◀', '이전 그림 (Shift+n)', () => go(-1)), countEl, button('▶', '다음 그림 (n)', () => go(1)));
    nav.classList.toggle('hidden', list.length < 2);
    tools.append(
      button('−', '작게 (-)', () => zoomBy(1 / ZOOM_STEP)),
      button('맞춤', '화면에 맞춤 (0)', fit),
      button('1:1', '원래 크기 (1)', actual),
      button('+', '크게 (= 또는 +)', () => zoomBy(ZOOM_STEP)),
    );
    bar.append(nameEl, zoomEl, nav, tools, hint, button('✕', '닫기 (Esc · v)', () => finish(null), 'close'));
    stage.dataset.bg = bg;
    stage.append(item, msg);
    root.append(bar, stage);

    // wheel = zoom about the cursor
    const onWheel = (e) => {
      e.preventDefault();
      if (!fig || !view) return;
      const r = stage.getBoundingClientRect();
      view = zoomAt(view, wheelFactor(e), e.clientX - r.left, e.clientY - r.top, fig, box());
      fitted = false;
      paint();
    };
    // a drag (mouse, one finger) moves it; a press without moving on the backdrop closes (on its
    // click, so the click never reaches what is under the viewer)
    let drag = null;
    let lastPress = null; // the press that ended last: {moved, onFigure}
    const onDown = (e) => {
      if (drag || (e.pointerType === 'mouse' && e.button !== 0)) return;
      drag = { id: e.pointerId, x: e.clientX, y: e.clientY, sx: e.clientX, sy: e.clientY, moved: false, onFigure: item.contains(e.target) };
      try {
        stage.setPointerCapture(e.pointerId);
      } catch (_) {}
      stage.classList.add('dragging');
      e.preventDefault(); // no text selection, no native picture drag
    };
    const onMove = (e) => {
      if (!drag || e.pointerId !== drag.id) return;
      const dx = e.clientX - drag.x;
      const dy = e.clientY - drag.y;
      drag.x = e.clientX;
      drag.y = e.clientY;
      if (!drag.moved && Math.hypot(e.clientX - drag.sx, e.clientY - drag.sy) > DRAG_SLOP) drag.moved = true;
      if (drag.moved && fig && view) {
        view = panBy(view, dx, dy, fig, box());
        paint();
      }
    };
    const onUp = (e, cancelled) => {
      if (!drag || e.pointerId !== drag.id) return;
      const d = drag;
      drag = null;
      stage.classList.remove('dragging');
      try {
        stage.releasePointerCapture(e.pointerId);
      } catch (_) {}
      lastPress = cancelled ? null : { moved: d.moved, onFigure: d.onFigure };
    };
    const onClick = () => {
      const p = lastPress;
      lastPress = null;
      if (p && !p.moved && !p.onFigure) finish(null);
    };
    stage.addEventListener('wheel', onWheel, { passive: false });
    stage.addEventListener('pointerdown', onDown);
    stage.addEventListener('pointermove', onMove);
    stage.addEventListener('pointerup', (e) => onUp(e, false));
    stage.addEventListener('pointercancel', (e) => onUp(e, true));
    stage.addEventListener('click', onClick);
    root.addEventListener('contextmenu', (e) => e.preventDefault());

    // the window resized: fitted again until the reader zoomed, else kept inside the limits
    const ro =
      typeof ResizeObserver === 'function'
        ? new ResizeObserver(() => {
            if (!fig || !view) return;
            view = fitted ? fitNow() : clampPan(view, fig, box());
            paint();
          })
        : null;
    // ☀/🌙: the backdrop follows, a diagram is drawn again in the new colours (zoom and place kept)
    const offTheme = onTheme(() => {
      bg = theme() === 'light' ? 'light' : 'dark';
      stage.dataset.bg = bg;
      if (list[i].kind === 'diagram') show(i, { keep: true });
    });
    onCleanup(() => {
      closed = true;
      gen++;
      if (ro) ro.disconnect();
      if (typeof offTheme === 'function') offTheme();
      root.remove();
    });

    document.body.appendChild(root);
    root.focus({ preventScroll: true });
    if (ro) ro.observe(stage);
    show(i);

    const actions = {
      zoomIn: () => zoomBy(ZOOM_STEP),
      zoomOut: () => zoomBy(1 / ZOOM_STEP),
      fit,
      actual,
      panLeft: () => pan('panLeft'),
      panRight: () => pan('panRight'),
      panUp: () => pan('panUp'),
      panDown: () => pan('panDown'),
      background: toggleBg,
      next: () => go(1),
      prev: () => go(-1),
      close: () => finish(null),
    };
    return {
      cancelValue: null,
      onKey(e) {
        if (document.activeElement !== root) root.focus({ preventScroll: true });
        const a = figKeyAction(e);
        if (a) actions[a]();
        return true; // every key stays here (no app chord, nothing reaches the pane underneath)
      },
    };
  });
}
