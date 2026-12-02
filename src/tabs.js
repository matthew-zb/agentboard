// Tab bar rendering (one per group). Drag-and-drop itself lives in dnd.js (delegated on #groups).
// No top-level DOM access: the pure helpers are unit-tested in Node.
import { tabActivity } from './status-logic.js';

/**
 * Tab bar for `group`. `tabs` are the group's Tab objects in order. `focused` = this is the
 * focused group; otherwise the bar gets `.dim`.
 * opts: `panes` (Workspace.panes), `board` (board_status(), null before it answers) — the tab's
 * activity icon (status-logic tabActivity) goes before the name and its pane lines into the
 * tooltip; `proposed` (`{[tabName]: n}`, dashboard-logic closeProposedByTab) — `✓N` after the
 * name; `nowMs` (tests); `onSelect(tabId)` (tab click), `onRefocus()` (after a click: DOM focus
 * back to the pane).
 */
export function renderTabBar(group, tabs, focused, opts = {}) {
  const { panes = {}, board = null, proposed = {}, nowMs = Date.now(), onSelect, onRefocus } = opts;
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
