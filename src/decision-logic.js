// 「결정 N」 on a tab (plan 261204 탭결정대기표시 §11, teams decision-n2 spec §3): the need_user
// questions of a tab not cleared yet. The data is `Tab.asks` of the workspace snapshot —
// `[{id, reason, at, pane, from}]`, oldest first (the backend keeps the order and the cap). The
// tab bar draws the count (tabs.js), the list under it is decision-pop.js.
// No DOM, no Tauri: unit-tested in Node.
import { leafIds } from './layout.js';
import { focusCommands } from './overlay-logic.js';
import { shortText } from './dashboard-logic.js';

/** Characters of one reason in the list; the whole reason is the row's tooltip. */
export const ASK_REASON_CHARS = 80;

const held = (focus) => !!focus && (focus.mode === 'focus' || focus.mode === 'hold');

/**
 * The waiting questions per tab id: `{[tabId]: {count, asks}}`, only tabs with some, `asks` in
 * the snapshot's order (oldest first: `asks[0]` is the one a badge click goes to). Every tab
 * counts, the Dispatcher's too (G2). Under 집중근무 / 전달 멈춤 (`focus`, focus-logic.js state)
 * an ask made at or after `focus.since` is left out — the inbox rule — so they all come in at
 * the release. An ask without a readable time is never held back.
 */
export function decisionsByTab(ws, focus = null) {
  const tabs = ws && ws.tabs && typeof ws.tabs === 'object' ? ws.tabs : {};
  const since = held(focus) ? Date.parse(focus.since) : NaN;
  const out = {};
  for (const [tid, t] of Object.entries(tabs)) {
    const list = t && Array.isArray(t.asks) ? t.asks : [];
    const asks = list.filter(
      (a) => a && typeof a === 'object' && typeof a.id === 'string' && a.id !== '' && !(Number.isFinite(since) && Date.parse(a.at) >= since),
    );
    if (asks.length) out[tid] = { count: asks.length, asks };
  }
  return out;
}

/** HH:MM of an ask's `at` (the PC's local RFC3339, read as written — like the inbox times), or ''. */
export function askTime(at) {
  const m = /T(\d\d:\d\d)/.exec(String(at || ''));
  return m ? m[1] : '';
}

/**
 * Rows of the list under a badge (`d` = one entry of decisionsByTab): `{id, text, full, time,
 * ask}` — `full` the reason on one line, `text` that cut to ASK_REASON_CHARS (…), `time` HH:MM,
 * `ask` the entry itself (where a row click goes).
 */
export function decisionRows(d) {
  const asks = d && Array.isArray(d.asks) ? d.asks : [];
  return asks.map((a) => {
    const full = typeof a.reason === 'string' ? a.reason.replace(/\s+/g, ' ').trim() : '';
    return { id: a.id, text: shortText(full, ASK_REASON_CHARS) ?? '(사유 없음)', full, time: askTime(a.at), ask: a };
  });
}

const groupOf = (ws, tabId) =>
  Object.keys(ws.groups).find((gid) => {
    const g = ws.groups[gid];
    return !!g && Array.isArray(g.tabIds) && g.tabIds.includes(tabId);
  }) ?? null;

/**
 * Where a question is answered: `{group, tab, pane}` of the pane that asked (`ask.pane`) — looked
 * for in the badge's tab `tabId` first, then in every other tab — or `{group, tab: tabId, pane:
 * null}` when that pane is gone (the tab alone), or null when the tab is gone too.
 */
export function askTarget(ws, tabId, ask) {
  if (!ws || !ws.tabs || !ws.groups) return null;
  const pane = ask && typeof ask.pane === 'string' && ask.pane ? ask.pane : null;
  if (pane && ws.panes && ws.panes[pane]) {
    for (const tid of [tabId, ...Object.keys(ws.tabs).filter((t) => t !== tabId)]) {
      const t = ws.tabs[tid];
      if (!t || !t.layout || !leafIds(t.layout).includes(pane)) continue;
      const group = groupOf(ws, tid);
      if (group) return { group, tab: tid, pane };
    }
  }
  const group = ws.tabs[tabId] ? groupOf(ws, tabId) : null;
  return group ? { group, tab: tabId, pane: null } : null;
}

/** WsCommands of a badge or row click: focus the asking pane (askTarget, through focusCommands:
 * un-maximizes what would hide it), or just select the tab; [] when the tab is gone. */
export function askFocusCommands(ws, tabId, ask) {
  const t = askTarget(ws, tabId, ask);
  return t ? focusCommands(ws, t.group, t.tab, t.pane) : [];
}

/** The ✕ of a row (G1: the user clears a question the session forgot) — no rights check. */
export function clearAskCommand(tabId, id) {
  return { type: 'clearAsk', tab: tabId, id };
}
