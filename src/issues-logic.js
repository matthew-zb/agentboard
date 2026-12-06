// Sidebar issues (plan 261206 사이드바이슈표시, 안 a): the ⏳N mark of a tab, its issue list
// (issues/README.md rows), the files of one issue and the workspace picker of 「이슈 목록 보기」.
// What the backend reads is data (README text, folder and file names): shown as text only.
// No DOM access: unit-tested in Node.
import { leafIds } from './layout.js';

/** While the sidebar is shown, issue_counts() is asked again this often (plan §I7). */
export const ISSUE_REFRESH_MS = 30_000;
/** An issue's label (its 「이슈」 cell) is cut here; the list's search reads the label. */
export const TITLE_MAX = 80;
const STATUS_HEAD = 24;
export const README_LABEL = '이슈 목록(README)';
export const NO_FILES_NOTICE = '이 이슈 폴더에 볼 문서가 없어 이슈 목록을 엽니다';
export const NO_WORKSPACE_NOTICE = '이슈 목록이 있는 작업공간이 없습니다';
/** Hidden palette search words of 「이슈 목록 보기」 (plan §I6). */
export const ISSUE_WORDS = '이슈 issue issues 목록 사이드바';

const count = (v) => (Number.isInteger(v) && v > 0 ? v : 0);

/**
 * `{open, hold}` of tab `tabId` in issue_counts()'s `{[tabId]: {open, hold}}`, or null: the tab
 * has no readable issues/README.md (not listed) or the entry is not an object.
 */
export function tabIssues(counts, tabId) {
  const c = counts && typeof counts === 'object' ? counts[tabId] : null;
  if (!c || typeof c !== 'object') return null;
  return { open: count(c.open), hold: count(c.hold) };
}

/** The sidebar mark of a tab: `⏳N` for N open issues, '' for none (0, no README). */
export function issueMark(issues) {
  return issues && issues.open > 0 ? `⏳${issues.open}` : '';
}

export function issueMarkTitle(issues) {
  return `진행 중 이슈 ${issues ? issues.open : 0}개 — 눌러서 목록`;
}

function cut(text, max) {
  const chars = [...text];
  return chars.length > max ? `${chars.slice(0, max - 1).join('')}…` : text;
}

const str = (v) => (typeof v === 'string' ? v.trim() : '');

/**
 * choose() options of an issue_list() answer (plan §I4): ⏳ (`state` 'open') first, then ⏸
 * ('hold', hint 「보류」), each in README order; ✅ ('done') and others are left out.
 * label = the 「이슈」 cell (cut at {@link TITLE_MAX}; the folder name when empty), hint = folder
 * name · the start of the 「상태」 cell, value = the folder name (`id`).
 */
export function issueOptions(rows) {
  const list = Array.isArray(rows) ? rows.filter((r) => r && str(r.id)) : [];
  const of = (state) =>
    list
      .filter((r) => r.state === state)
      .map((r) => {
        const id = str(r.id);
        const status = str(r.status);
        const hint = [state === 'hold' ? '보류' : '', id, status ? cut(status, STATUS_HEAD) : ''].filter(Boolean).join(' · ');
        return { label: cut(str(r.title) || id, TITLE_MAX), hint, value: id };
      });
  return [...of('open'), ...of('hold')];
}

/** `file` without the folders above `sub` (`03.산출물/a/b.md` → `a/b.md`), else its name. */
function fileLabel(path, sub) {
  const p = String(path).replace(/\\/g, '/');
  const s = str(sub);
  const at = s ? p.lastIndexOf(`/${s}/`) : -1;
  return at >= 0 ? p.slice(at + s.length + 2) : p.slice(p.lastIndexOf('/') + 1);
}

/**
 * choose() options of an issue_view_files() answer (plan §I5): the first row is always the issue
 * list itself (issues/README.md), then the files in the backend's order (03.산출물 newest first →
 * 02.회의 → 01.입수자료). label = the path under its sub-folder (the backend's `name`, else taken
 * from `path`), hint = the sub-folder.
 */
export function fileOptions(view) {
  const out = [];
  if (view && str(view.readme)) out.push({ label: README_LABEL, hint: 'issues/README.md', value: view.readme });
  const files = view && Array.isArray(view.files) ? view.files : [];
  for (const f of files) {
    if (!f || !str(f.path)) continue;
    out.push({ label: str(f.name) || fileLabel(f.path, f.sub), hint: str(f.sub), value: f.path });
  }
  return out;
}

/** Tab ids in layout order (groups, then each group's tab bar). */
function tabOrder(ws) {
  const out = [];
  for (const gid of leafIds(ws.groupLayout)) {
    const g = ws.groups[gid];
    if (g) for (const tid of g.tabIds) if (ws.tabs[tid]) out.push(tid);
  }
  return out;
}

/**
 * The workspace picker of 「이슈 목록 보기」 (plan §I6): tabs with open or held issues, most ⏳
 * first (then most ⏸, then layout order). label = `이름 ⏳N`, hint = 「보류 M」, value = tab id.
 */
export function workspaceOptions(ws, counts) {
  const rows = [];
  tabOrder(ws).forEach((tid, i) => {
    const c = tabIssues(counts, tid);
    if (c && c.open + c.hold > 0) rows.push({ tid, i, c });
  });
  rows.sort((a, b) => b.c.open - a.c.open || b.c.hold - a.c.hold || a.i - b.i);
  return rows.map(({ tid, c }) => {
    const mark = issueMark(c);
    return { label: mark ? `${ws.tabs[tid].name} ${mark}` : ws.tabs[tid].name, hint: c.hold ? `보류 ${c.hold}` : '', value: tid };
  });
}

/**
 * The tab whose issues 「이슈 목록 보기」 lists right away: the focused tab when it has open issues;
 * null → ask with {@link workspaceOptions} (the Dispatcher tab, a tab without README or ⏳).
 */
export function paletteIssueTab(ws, counts) {
  const g = ws && ws.focus && ws.groups[ws.focus.groupId];
  const tid = g && g.activeTabId;
  const c = tid ? tabIssues(counts, tid) : null;
  return c && c.open > 0 ? tid : null;
}

/**
 * WsCommands that show `path` beside tab `tabId`'s Manager pane (else its last focused pane, else
 * its first pane): focus that tab and pane (un-maximizing what would hide it), then
 * OpenPathSplit with `focus: false` — the tab's one preview pane, split off to the right when
 * there is none yet. `[]` when the tab is gone.
 */
export function openIssueCommands(ws, tabId, path) {
  const t = ws && ws.tabs[tabId];
  const g = t && Object.values(ws.groups).find((x) => x.tabIds.includes(tabId));
  if (!g) return [];
  const panes = leafIds(t.layout).filter((id) => ws.panes[id]);
  const pane =
    panes.find((id) => ws.panes[id].role === 'manager') || (ws.panes[t.lastFocusedPaneId] ? t.lastFocusedPaneId : panes[0]);
  if (!pane) return [];
  const out = [];
  if (ws.groupMaximized && ws.groupMaximized !== g.id) out.push({ type: 'setGroupMaximized', group: null });
  if (t.maximizedPaneId && t.maximizedPaneId !== pane) out.push({ type: 'setMaximized', tab: tabId, pane: null });
  out.push({ type: 'setFocus', group: g.id, tab: tabId, pane });
  out.push({ type: 'openPathSplit', pane, path, dir: 'horizontal', focus: false });
  return out;
}

/**
 * The list flow of tab `tabId` (a sidebar ⏳N press, the palette): pick an issue → pick a file
 * (first row = the issue list) → `open(tabId, path)`. An issue with nothing to show opens the issue
 * list at once with {@link NO_FILES_NOTICE}. Esc anywhere ends with null. Resolves the opened path.
 *
 * deps: list(tabId) → rows, viewFiles(tabId, id) → {readme, files}, choose(title, options) →
 * value|null, open(tabId, path), toast(text, kind).
 */
export async function issueFlow(tabId, tabName, d) {
  const options = issueOptions(await d.list(tabId));
  if (!options.length) {
    d.toast(`${tabName} — 진행 중인 이슈가 없습니다`, 'info');
    return null;
  }
  const id = await d.choose(`이슈 — ${tabName} (↑↓ · 글자 · Enter)`, options);
  if (!id) return null;
  const view = await d.viewFiles(tabId, id);
  const files = fileOptions(view);
  if (!files.length) return null;
  let path;
  if (files.length === 1 && str(view.readme)) {
    // only the README row: nothing in the issue folder the preview can show
    d.toast(NO_FILES_NOTICE, 'info');
    path = files[0].value;
  } else {
    path = await d.choose(`${id} — 볼 문서 (↑↓ · 글자 · Enter)`, files);
  }
  if (!path) return null;
  d.open(tabId, path);
  return path;
}

/**
 * 「이슈 목록 보기」 (palette `issues.list`): fresh counts → the focused tab's list when it has open
 * issues, else a workspace picker first ({@link NO_WORKSPACE_NOTICE} when there is none).
 * deps: those of {@link issueFlow} + counts() → issue_counts().
 */
export async function issuesPaletteFlow(ws, d) {
  const counts = await d.counts();
  let tabId = paletteIssueTab(ws, counts);
  if (!tabId) {
    const options = workspaceOptions(ws, counts);
    if (!options.length) {
      d.toast(NO_WORKSPACE_NOTICE, 'info');
      return null;
    }
    tabId = await d.choose('이슈 목록 — 작업공간 고르기 (↑↓ · 글자 · Enter)', options);
    if (!tabId) return null;
  }
  const t = ws.tabs[tabId];
  return t ? issueFlow(tabId, t.name, d) : null;
}
