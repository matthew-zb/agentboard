// The list under a tab's 「결정 N」 (plan 261204 탭결정대기표시 §11 G1, teams decision-n2 spec §3):
// one row per waiting question — reason · HH:MM · ✕. A row click focuses the pane that asked, ✕
// clears the question (WsCommand clearAsk). Mouse: the list opens while the pointer is on the
// badge and closes a moment after it has left both the badge and the list. Touch (the phone): a
// tap on the badge opens / closes it (a desktop click on the badge focuses right away — tabs.js).
// Esc or a press outside closes it. It sits on <body> (position: fixed) so the tab bar never
// clips it, and is placed inside the window. One list at a time; it is not an overlay (no modal,
// keys go on as usual — only Esc is taken while it is open).
// No top-level DOM access (Node-importable): the document and window come from configure, else
// the globals at open time.
import { decisionRows } from './decision-logic.js';

/** How long the pointer may be off the badge and the list before the list closes. */
export const HOVER_CLOSE_MS = 250;
/** Gap between the badge and the list, and the margin kept to the window edges (px). */
const GAP = 4;
const EDGE = 8;

const cfg = {
  /** Row click: `onFocus(tabId, ask)`. */
  onFocus() {},
  /** ✕: `onClear(tabId, askId)`. */
  onClear() {},
  /** An overlay (palette, dialog …) is open: Esc is its own, the list just closes. */
  overlayOpen: () => false,
  doc: null,
  win: null,
};

/** `{onFocus(tabId, ask), onClear(tabId, id), overlayOpen(), doc?, win?}` (set by app.js; doc /
 * win by tests). */
export function configureDecisionPop(c) {
  Object.assign(cfg, c);
}

/**
 * Top-left of the list (`size` = its width / height) for a badge at `anchor` (a DOMRect) in a
 * window of `view` (width / height): under the badge, its left edge with the badge's, kept
 * EDGE px inside; above the badge when there is no room below; else pinned to the bottom edge.
 */
export function popPlace(anchor, size, view) {
  const left = Math.max(EDGE, Math.min(anchor.left, view.width - EDGE - size.width));
  let top = anchor.bottom + GAP;
  if (top + size.height > view.height - EDGE) {
    const above = anchor.top - GAP - size.height;
    top = above >= EDGE ? above : Math.max(EDGE, view.height - EDGE - size.height);
  }
  return { left: Math.round(left), top: Math.round(top) };
}

const mk = (doc, tag, cls, text) => {
  const e = doc.createElement(tag);
  e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
};

/**
 * The list element for tab `tabId` (`d` = one entry of decisionsByTab): a head line, then one
 * row per question (decisionRows) — reason (cut; the whole one in the row's tooltip), HH:MM, ✕.
 * A row click → `onFocus(tabId, ask)`; ✕ → `onClear(tabId, id)` only (not the row). Text only
 * through textContent: the reasons come from agents.
 */
export function buildDecisionList(doc, tabId, d, { onFocus, onClear } = {}) {
  const rows = decisionRows(d);
  const root = mk(doc, 'div', 'dec-pop');
  root.dataset.tab = tabId;
  root.appendChild(mk(doc, 'div', 'dec-pop-head', `결정 대기 ${rows.length}건 — 줄: 그 창으로 · ✕: 지우기`));
  for (const r of rows) {
    const row = mk(doc, 'div', 'dec-row');
    row.dataset.id = r.id;
    row.title = r.full;
    const x = mk(doc, 'button', 'dec-clear', '✕');
    x.type = 'button';
    x.tabIndex = -1;
    x.title = '지우기 — 답을 받았거나 필요 없어진 질문';
    x.addEventListener('click', (e) => {
      e.stopPropagation();
      if (onClear) onClear(tabId, r.id);
    });
    row.addEventListener('click', () => {
      if (onFocus) onFocus(tabId, r.ask);
    });
    row.append(mk(doc, 'span', 'dec-reason', r.text), mk(doc, 'span', 'dec-time', r.time), x);
    root.appendChild(row);
  }
  return root;
}

// ---------------------------------------------------------------- the one open list

/** {el, tabId, badge, sig, mode: 'hover' | 'tap', doc, win, timer, off()} or null. */
let state = null;

const sigOf = (d) => JSON.stringify(decisionRows(d).map((r) => [r.id, r.full, r.time]));

/** The tab id whose list is open, or null. */
export function decisionPopTab() {
  return state ? state.tabId : null;
}

/** `t` is the 「결정 N」 badge of `tabId` (or inside it). */
function isBadgeOf(t, tabId) {
  const b = t && typeof t.closest === 'function' ? t.closest('.tab-decision') : null;
  const tab = b && typeof b.closest === 'function' ? b.closest('.tab') : null;
  return !!(tab && tab.dataset && tab.dataset.tab === tabId);
}

function place() {
  const { el, badge, win } = state;
  const a = badge.getBoundingClientRect();
  const r = el.getBoundingClientRect();
  const p = popPlace(a, { width: r.width, height: r.height }, { width: win.innerWidth, height: win.innerHeight });
  el.style.left = `${p.left}px`;
  el.style.top = `${p.top}px`;
}

function build(doc, tabId, d) {
  const el = buildDecisionList(doc, tabId, d, {
    onFocus: (tid, ask) => cfg.onFocus(tid, ask),
    onClear: (tid, id) => cfg.onClear(tid, id),
  });
  el.addEventListener('mousedown', (e) => e.preventDefault()); // the terminal keeps DOM focus
  return el;
}

function cancelClose() {
  if (state && state.timer) {
    state.win.clearTimeout(state.timer);
    state.timer = null;
  }
}

function scheduleClose() {
  if (!state || state.timer) return;
  state.timer = state.win.setTimeout(closeDecisionPop, HOVER_CLOSE_MS);
}

function open(badge, tabId, d, mode) {
  closeDecisionPop();
  const doc = cfg.doc || globalThis.document;
  const win = cfg.win || globalThis.window;
  const el = build(doc, tabId, d);
  doc.body.appendChild(el);
  state = { el, tabId, badge, sig: sigOf(d), mode, doc, win, timer: null, off: null };
  place();
  // a mouse-opened list follows the pointer (re-drawn badges get no enter / leave of their own)
  const onMove = (e) => {
    if (!state || state.mode !== 'hover' || e.pointerType !== 'mouse') return;
    if (state.el.contains(e.target) || isBadgeOf(e.target, state.tabId)) cancelClose();
    else scheduleClose();
  };
  // a press outside the list closes it; on a 「결정 N」 badge that badge decides (tap / click)
  const onDown = (e) => {
    if (!state || state.el.contains(e.target)) return;
    const t = e.target;
    if (t && typeof t.closest === 'function' && t.closest('.tab-decision')) return;
    closeDecisionPop();
  };
  // Esc closes it and goes nowhere else (not to the terminal, not to the key router) — unless an
  // overlay is open over it: that Esc is the overlay's
  const onKey = (e) => {
    if (e.key !== 'Escape' || !state) return;
    if (cfg.overlayOpen()) {
      closeDecisionPop();
      return;
    }
    e.preventDefault();
    e.stopPropagation();
    closeDecisionPop();
  };
  const onGone = () => closeDecisionPop();
  doc.addEventListener('pointermove', onMove, true);
  doc.addEventListener('pointerdown', onDown, true);
  win.addEventListener('keydown', onKey, true);
  win.addEventListener('resize', onGone);
  win.addEventListener('blur', onGone);
  state.off = () => {
    doc.removeEventListener('pointermove', onMove, true);
    doc.removeEventListener('pointerdown', onDown, true);
    win.removeEventListener('keydown', onKey, true);
    win.removeEventListener('resize', onGone);
    win.removeEventListener('blur', onGone);
  };
}

/** Close the open list, if any. */
export function closeDecisionPop() {
  if (!state) return;
  const s = state;
  state = null;
  if (s.timer) s.win.clearTimeout(s.timer);
  if (s.off) s.off();
  s.el.remove();
}

/** The mouse is on tab `tabId`'s badge: open its list (or keep the open one and follow the badge). */
export function hoverDecisionPop(badge, tabId, d) {
  if (state && state.tabId === tabId) {
    cancelClose();
    state.badge = badge;
    return;
  }
  open(badge, tabId, d, 'hover');
}

/** A tap (touch) on tab `tabId`'s badge: open its list, or close it when it is the open one. */
export function tapDecisionPop(badge, tabId, d) {
  if (state && state.tabId === tabId) closeDecisionPop();
  else open(badge, tabId, d, 'tap');
}

/**
 * After a tab bar redraw (`decisions` = decisionsByTab of the new snapshot): the open list
 * follows its tab's new badge and shows the new rows; it closes when the tab has no question
 * left or its badge is not on screen.
 */
export function refreshDecisionPop(decisions) {
  if (!state) return;
  const d = decisions ? decisions[state.tabId] : null;
  const badge = d ? [...state.doc.querySelectorAll('.tab-decision')].find((b) => isBadgeOf(b, state.tabId)) : null;
  if (!badge) {
    closeDecisionPop();
    return;
  }
  state.badge = badge;
  const sig = sigOf(d);
  if (sig !== state.sig) {
    const el = build(state.doc, state.tabId, d);
    state.el.replaceWith(el);
    state.el = el;
    state.sig = sig;
  }
  place();
}
