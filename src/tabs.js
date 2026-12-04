// Tab bar rendering (one per group). Drag-and-drop itself lives in dnd.js (delegated on #groups).
// No top-level DOM access: the pure helpers are unit-tested in Node.
import { tabActivity } from './status-logic.js';
import { shortText } from './dashboard-logic.js';
import { askKindLabel } from './inbox-logic.js';

/** Asks listed in the 「결정 N」 tooltip; more are 「외 n건」. */
export const DECISION_TIP_LINES = 3;
/** Characters of one ask in that tooltip. */
const DECISION_TIP_CHARS = 80;

/**
 * Tooltip of the 「결정 N」 badge (`d` = one entry of dashboard-logic decisionsByTab): the count
 * and what a click does, up to DECISION_TIP_LINES asks as 「질문: …」 / 「승인: …」, then 「외 n건」.
 */
export function decisionTitle(d) {
  const asks = d && Array.isArray(d.asks) ? d.asks : [];
  const count = d && d.count > 0 ? d.count : asks.length;
  const lines = [`결정 대기 ${count}건 — 클릭: 인박스에서 보기`];
  for (const a of asks.slice(0, DECISION_TIP_LINES)) lines.push(`${askKindLabel(a.askKind)}: ${shortText(a.ask, DECISION_TIP_CHARS) ?? ''}`);
  if (count > DECISION_TIP_LINES) lines.push(`외 ${count - DECISION_TIP_LINES}건`);
  return lines.join('\n');
}

/**
 * Tab bar for `group`. `tabs` are the group's Tab objects in order. `focused` = this is the
 * focused group; otherwise the bar gets `.dim`.
 * opts: `panes` (Workspace.panes), `board` (board_status(), null before it answers) — the tab's
 * activity icon (status-logic tabActivity) goes before the name and its pane lines into the
 * tooltip; `proposed` (`{[tabName]: n}`, dashboard-logic closeProposedByTab) — `✓N` after the
 * name; `decisions` (`{[tabName]: {count, asks}}`, dashboard-logic decisionsByTab) — 「결정 N」
 * after that, not on the dispatcher tab; `nowMs` (tests); `onSelect(tabId)` (tab click),
 * `onRefocus()` (after a click: DOM focus back to the pane), `onDecision(tabName, itemId)` (a
 * click on 「결정 N」: the first waiting item — instead of selecting the tab).
 */
export function renderTabBar(group, tabs, focused, opts = {}) {
  const { panes = {}, board = null, proposed = {}, decisions = {}, nowMs = Date.now(), onSelect, onRefocus, onDecision } = opts;
  const bar = document.createElement('div');
  bar.className = focused ? 'tabbar focused' : 'tabbar dim';
  bar.dataset.group = group.id;

  const name = document.createElement('span');
  name.className = 'group-name';
  name.textContent = group.name;
  bar.appendChild(name);

  for (const tab of tabs) {
    const el = document.createElement('div');
    el.className = 'tab';
    el.dataset.tab = tab.id;
    if (tab.id === group.activeTabId) el.classList.add('active');
    if (tab.isDispatcher) {
      el.classList.add('dispatcher');
      const icon = document.createElement('span');
      icon.className = 'tab-icon';
      icon.textContent = '◆';
      icon.title = 'Dispatcher (고정 탭)';
      el.appendChild(icon);
    }
    const act = tabActivity(tab, panes, board, nowMs);
    if (act) {
      const mark = document.createElement('span');
      mark.className = `tab-act act st-${act.cls}`;
      mark.textContent = act.sym;
      el.appendChild(mark);
    }
    const label = document.createElement('span');
    label.className = 'tab-name';
    label.textContent = tab.name;
    el.appendChild(label);
    // ③ the session finished and waits for the user's check: apart from the activity icon (⚠ =
    // the session stopped for the user), so neither Alt+a nor the status bar list counts it
    const n = proposed && proposed[tab.name];
    if (n > 0) {
      const done = document.createElement('span');
      done.className = 'tab-done';
      done.textContent = `✓${n}`;
      done.title = `종료 제안 ${n}건 — 인박스에서 c`;
      el.appendChild(done);
    }
    // 「결정 N」 (plan 261204 탭결정대기표시 §5.5): inbox items of this tab waiting for the user's
    // answer — the inbox, not the pane state (the activity icon). Not on the dispatcher tab: the
    // inbox is there. A click opens the first one in the inbox and stops there (no tab select).
    const dec = !tab.isDispatcher && decisions ? decisions[tab.name] : null;
    if (dec && dec.count > 0) {
      const badge = document.createElement('span');
      badge.className = 'tab-decision';
      badge.textContent = `결정 ${dec.count}`;
      badge.title = decisionTitle(dec);
      badge.addEventListener('click', (e) => {
        e.stopPropagation();
        if (e.button !== 0) return;
        const first = Array.isArray(dec.asks) ? dec.asks[0] : null;
        if (onDecision && first) onDecision(tab.name, first.id);
      });
      el.appendChild(badge);
    }
    const base = tab.dir ? `${tab.name} — ${tab.dir}` : tab.name;
    el.title = act ? [base, ...act.lines].join('\n') : base;
    // draggable: a mousedown preventDefault would suppress the drag, and a command sent on
    // mousedown would re-render (and detach) the tab before dragstart. So select on click; the
    // terminal loses DOM focus on mousedown and gets it back right after.
    el.draggable = true;
    el.addEventListener('click', (e) => {
      if (e.button !== 0) return;
      if (onSelect) onSelect(tab.id);
      if (onRefocus) onRefocus();
    });
    bar.appendChild(el);
  }
  return bar;
}
