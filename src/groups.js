// Group layout rendering, sidebar, status bar text.
// No top-level DOM access: the pure helpers are unit-tested in Node.
import { renderLayout, leafIds, containsLeaf } from './layout.js';
import { renderTabBar } from './tabs.js';
import { paneMark } from './pane.js';
import { boardEntry } from './status-logic.js';
import { tabIssues, issueMark, issueMarkTitle } from './issues-logic.js';
import { setIcon, splitGlyph } from './icons.js';

/** Focus chain: focused group → its active tab → that tab's lastFocusedPaneId. */
export function focusedPaneId(ws) {
  const g = ws && ws.focus && ws.groups[ws.focus.groupId];
  const t = g && ws.tabs[g.activeTabId];
  return t ? t.lastFocusedPaneId : null;
}

/** Groups drawn on screen: only the maximized one, else all in layout order. */
export function visibleGroupIds(ws) {
  if (ws.groupMaximized && containsLeaf(ws.groupLayout, ws.groupMaximized)) return [ws.groupMaximized];
  return leafIds(ws.groupLayout).filter((id) => ws.groups[id]);
}

/** Panes drawn on screen (active tab of each visible group; maximized pane only if set). */
export function visiblePaneIds(ws) {
  const out = [];
  for (const gid of visibleGroupIds(ws)) {
    const tab = ws.tabs[ws.groups[gid].activeTabId];
    if (!tab) continue;
    if (tab.maximizedPaneId && containsLeaf(tab.layout, tab.maximizedPaneId)) out.push(tab.maximizedPaneId);
    else out.push(...leafIds(tab.layout));
  }
  return out;
}

/** Changes exactly when the split DOM must be rebuilt (layouts, active tabs, maximize). */
export function layoutSignature(ws) {
  return JSON.stringify({
    layout: ws.groupLayout,
    max: ws.groupMaximized ?? null,
    groups: visibleGroupIds(ws).map((gid) => {
      const tab = ws.tabs[ws.groups[gid].activeTabId];
      return tab ? [gid, tab.id, tab.layout, tab.maximizedPaneId ?? null] : [gid, null];
    }),
  });
}

/** tabId → groupId. */
export function tabGroups(ws) {
  const m = {};
  for (const g of Object.values(ws.groups)) for (const t of g.tabIds) m[t] = g.id;
  return m;
}

/** Status bar contents: `그룹 › 탭 › 창`, sync flag of the focused tab, config error count. */
export function statusParts(snap) {
  const ws = snap.workspace;
  const g = ws.focus && ws.groups[ws.focus.groupId];
  const t = g && ws.tabs[g.activeTabId];
  const p = t && ws.panes[t.lastFocusedPaneId];
  return {
    path: [g, t, p].filter(Boolean).map((x) => x.name).join(' › '),
    sync: !!(t && t.syncInput),
    errors: snap.errors || 0,
  };
}

/**
 * A pane's 「하는 일」 line in the sidebar (plan 261204 사이드바 하는일 §3), '' for none:
 * (a) the session's terminal title (`board.titles`, Claude Code's topic summary) → (c) for a
 * Manager, its own 진행 todo (owner = its tab's name) → (d) what a team pane was hired for
 * (`note`). Only agent panes — a role pane, or a claude pane the board knows (`board.panes`);
 * shells and document panes get none. A waiting pane keeps its last line (what it finished).
 */
export function paneDoing(ws, paneId, board = null, todos = null) {
  const p = ws.panes[paneId];
  if (!p || (p.kind && p.kind.type === 'applet')) return '';
  if (!p.role && !boardEntry(board, paneId)) return '';
  const titles = board && board.titles && typeof board.titles === 'object' ? board.titles : null;
  const title = titles && typeof titles[paneId] === 'string' ? titles[paneId].trim() : '';
  if (title) return title;
  if (p.role === 'manager' && Array.isArray(todos)) {
    const tab = ws.tabs[p.tab];
    const t = tab && todos.find((x) => x && x.state === 'active' && x.owner === tab.name);
    if (t && t.title) return String(t.title);
  }
  return typeof p.note === 'string' ? p.note : '';
}

/**
 * Sidebar model: groups (layout order) > tabs > panes (layout order), with focus marks. A pane's
 * `symbol` is the one its header shows (paneMark with its `board` entry; '' for a running shell);
 * `doing` its 「하는 일」 line ({@link paneDoing}; `todos` = todo_list's `todos`). A tab's `issues` is
 * its `{open, hold}` in `issues` (issue_counts(): `{[tabId]: {open, hold}}`), null when not listed
 * (no readable issues/README.md — plan 261206 사이드바이슈표시 §I1).
 */
export function sidebarTree(ws, board = null, todos = null, issues = null) {
  const fg = ws.focus && ws.focus.groupId;
  return leafIds(ws.groupLayout)
    .filter((gid) => ws.groups[gid])
    .map((gid) => {
      const g = ws.groups[gid];
      return {
        id: gid,
        name: g.name,
        focused: gid === fg,
        tabs: g.tabIds
          .filter((tid) => ws.tabs[tid])
          .map((tid) => {
            const t = ws.tabs[tid];
            return {
              id: tid,
              name: t.name,
              active: tid === g.activeTabId,
              issues: tabIssues(issues, tid),
              panes: leafIds(t.layout)
                .filter((pid) => ws.panes[pid])
                .map((pid) => ({
                  id: pid,
                  name: ws.panes[pid].name,
                  symbol: paneMark(ws.panes[pid], boardEntry(board, pid)).symbol,
                  doing: paneDoing(ws, pid, board, todos),
                })),
            };
          }),
      };
    });
}

/**
 * Build the group split DOM. Each group: `.group[data-group]` > `.tabbar-slot` + `.group-body`
 * (the active tab's pane layout). Tab bars are filled by renderGroupChrome.
 * ctx: `renderPane(paneId) -> HTMLElement`, `onSizes(tabId|null, path, sizes)`.
 */
export function renderGroups(ws, ctx) {
  const root = renderLayout(
    ws.groupLayout,
    (gid) => renderGroup(ws, gid, ctx),
    (path, sizes) => ctx.onSizes(null, path, sizes),
    ws.groupMaximized ?? null,
  );
  root.classList.add('groups-root');
  return root;
}

function renderGroup(ws, gid, ctx) {
  const g = ws.groups[gid];
  const el = document.createElement('div');
  el.className = 'group';
  el.dataset.group = gid;
  const slot = document.createElement('div');
  slot.className = 'tabbar-slot';
  const body = document.createElement('div');
  body.className = 'group-body';
  el.append(slot, body);
  const tab = g && ws.tabs[g.activeTabId];
  if (tab) {
    body.appendChild(
      renderLayout(tab.layout, ctx.renderPane, (path, sizes) => ctx.onSizes(tab.id, path, sizes), tab.maximizedPaneId ?? null),
    );
  }
  return el;
}

/**
 * Refresh tab bars and focused/dim classes of every `.group` under `rootEl`.
 * ctx: `board` (board_status() or null, for the tab icons), `proposed` (`{[tabName]: n}`, the
 * ✓N close proposals), `decisions` (`{[tabId]: {count, asks}}`, 「결정 N」), `onSelectTab(groupId,
 * tabId)`, `onRefocus()`, `onDecision(tabId, ask)` / `onDecisionPop(how, badge, tabId, d)` (a
 * 「결정 N」 click / its list — tabs.js renderTabBar).
 */
export function renderGroupChrome(rootEl, ws, ctx) {
  const fg = ws.focus && ws.focus.groupId;
  for (const el of rootEl.querySelectorAll('.group[data-group]')) {
    const g = ws.groups[el.dataset.group];
    if (!g) continue;
    const focused = g.id === fg;
    el.classList.toggle('focused', focused);
    el.classList.toggle('dim', !focused);
    const tabs = g.tabIds.map((t) => ws.tabs[t]).filter(Boolean);
    const bar = renderTabBar(g, tabs, focused, {
      panes: ws.panes,
      board: ctx.board ?? null,
      proposed: ctx.proposed ?? {},
      decisions: ctx.decisions ?? {},
      onSelect: (tid) => ctx.onSelectTab(g.id, tid),
      onRefocus: ctx.onRefocus,
      onDecision: ctx.onDecision,
      onDecisionPop: ctx.onDecisionPop,
    });
    el.querySelector('.tabbar-slot').replaceChildren(bar);
  }
}

/**
 * Fill `#sidebar` with the group > tab > pane tree. ctx: `board` (board_status() or null, for the
 * pane marks and titles), `todos` (todo_list's todos or null), `issues` (issue_counts() or null),
 * `onSelect(groupId, tabId, paneId|null)`, `onIssues(tabId)`. An agent pane's 「하는 일」 is a dim
 * line under its name (cut with 「…」 by CSS, the whole text in its title). A tab with open issues
 * shows `⏳N` after its name; pressing it opens that tab's issue list instead of selecting the tab.
 */
export function renderSidebar(el, ws, ctx) {
  const ul = document.createElement('ul');
  ul.className = 'tree';
  for (const g of sidebarTree(ws, ctx.board ?? null, ctx.todos ?? null, ctx.issues ?? null)) {
    const gl = item(ul, 'tree-group', g.name, g.focused);
    const tul = document.createElement('ul');
    gl.appendChild(tul);
    for (const t of g.tabs) {
      const tl = item(tul, 'tree-tab', t.name, t.active);
      tl.firstChild.addEventListener('mousedown', (e) => {
        e.preventDefault();
        ctx.onSelect(g.id, t.id, null);
      });
      const mark = issueMark(t.issues);
      if (mark) {
        const n = document.createElement('span');
        n.className = 'tree-issues';
        const parts = splitGlyph(mark);
        if (parts) setIcon(n, parts[0], parts[1]);
        else n.textContent = mark;
        n.title = issueMarkTitle(t.issues);
        n.addEventListener('mousedown', (e) => {
          e.preventDefault();
          e.stopPropagation(); // the list, not the tab selection
          if (ctx.onIssues) ctx.onIssues(t.id);
        });
        tl.firstChild.appendChild(n);
      }
      const pul = document.createElement('ul');
      tl.appendChild(pul);
      for (const p of t.panes) {
        const pl = item(pul, 'tree-pane', p.name, false);
        // the mark as an icon coloured by its state (icons.js TONES), the name after it
        if (p.symbol) setIcon(pl.firstChild, p.symbol, ` ${p.name}`, { tone: true });
        const select = (e) => {
          e.preventDefault();
          ctx.onSelect(g.id, t.id, p.id);
        };
        pl.firstChild.addEventListener('mousedown', select);
        if (p.doing) {
          const d = document.createElement('span');
          d.className = 'tree-doing';
          d.textContent = p.doing;
          d.title = p.doing;
          d.addEventListener('mousedown', select);
          pl.appendChild(d);
        }
      }
    }
  }
  el.replaceChildren(ul);
}

function item(parent, cls, text, mark) {
  const li = document.createElement('li');
  const span = document.createElement('span');
  span.className = mark ? `${cls} mark` : cls;
  span.textContent = text;
  li.appendChild(span);
  parent.appendChild(li);
  return li;
}

/** Show/hide `#sidebar` (hidden by default). `force` true/false sets; omitted toggles. Returns visibility. */
export function toggleSidebar(force) {
  const el = document.getElementById('sidebar');
  if (!el) return false;
  const show = force === undefined ? el.classList.contains('hidden') : !!force;
  el.classList.toggle('hidden', !show);
  return show;
}
