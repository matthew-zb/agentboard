// Tab bar rendering (one per group). Drag-and-drop itself lives in dnd.js (delegated on #groups).
// No top-level DOM access: the pure helpers are unit-tested in Node.
import { tabActivity } from './status-logic.js';
import { setIcon } from './icons.js';

/**
 * Tab bar for `group`. `tabs` are the group's Tab objects in order. `focused` = this is the
 * focused group; otherwise the bar gets `.dim`.
 * opts: `panes` (Workspace.panes), `board` (board_status(), null before it answers) — the tab's
 * activity icon (status-logic tabActivity) goes before the name and its pane lines into the
 * tooltip; `proposed` (`{[tabName]: n}`, dashboard-logic closeProposedByTab) — `✓N` after the
 * name; `decisions` (`{[tabId]: {count, asks}}`, decision-logic decisionsByTab) — 「결정 N」
 * after that, on every tab (the Dispatcher's too); `nowMs` (tests); `onSelect(tabId)` (tab
 * click), `onRefocus()` (after a click: DOM focus back to the pane); for 「결정 N」, instead of
 * selecting the tab: `onDecision(tabId, ask)` (a mouse click: the oldest question, `asks[0]`) and
 * `onDecisionPop(how, badge, tabId, d)` (`how` = 'hover' — the mouse came onto it, 'tap' — a
 * touch tap: the list of its questions, decision-pop.js).
 */
export function renderTabBar(group, tabs, focused, opts = {}) {
  const { panes = {}, board = null, proposed = {}, decisions = {}, nowMs = Date.now(), onSelect, onRefocus, onDecision, onDecisionPop } = opts;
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
      setIcon(icon, '◆');
      icon.title = 'Dispatcher (고정 탭)';
      el.appendChild(icon);
    }
    const act = tabActivity(tab, panes, board, nowMs);
    if (act) {
      const mark = document.createElement('span');
      mark.className = `tab-act act st-${act.cls}`;
      setIcon(mark, act.sym);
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
      setIcon(done, '✓', String(n));
      done.title = `종료 제안 ${n}건 — 인박스에서 c`;
      el.appendChild(done);
    }
    // 「결정 N」 (plan 261204 탭결정대기표시 §11): need_user questions of this tab not cleared yet
    // (Tab.asks) — apart from the activity icon, whose ? goes once the pane is seen. Every tab
    // (G2). The mouse on it lists them; a click goes to the pane of the oldest, a touch tap lists
    // them — and neither selects the tab (stopPropagation).
    const dec = decisions ? decisions[tab.id] : null;
    if (dec && dec.count > 0) {
      const badge = document.createElement('span');
      badge.className = 'tab-decision';
      badge.textContent = `결정 ${dec.count}`;
      badge.title = ''; // not the tab's tooltip over it: the list shows the questions
      let pointer = ''; // of the last press, for a click event without pointerType
      badge.addEventListener('pointerdown', (e) => {
        pointer = e.pointerType || '';
      });
      badge.addEventListener('pointerenter', (e) => {
        if (e.pointerType === 'mouse' && onDecisionPop) onDecisionPop('hover', badge, tab.id, dec);
      });
      badge.addEventListener('click', (e) => {
        e.stopPropagation();
        if (e.button !== 0) return;
        if ((e.pointerType || pointer) === 'touch') {
          if (onDecisionPop) onDecisionPop('tap', badge, tab.id, dec);
          return;
        }
        const first = Array.isArray(dec.asks) ? dec.asks[0] : null;
        if (onDecision && first) onDecision(tab.id, first);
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
