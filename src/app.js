// Bootstrap: receive snapshots → render → apply DOM focus.
import * as api from './api.js';
import {
  configurePanes,
  getPane,
  hasPane,
  syncPane,
  disposePane,
  knownPaneIds,
  staleIds,
  setPaneVisible,
  fitPane,
  restartPane,
  syncTargets,
  pasteText,
  setTermFontSize,
  setClaudeThemes,
  refreshHeader,
} from './pane.js';
import { boardEntry } from './status-logic.js';
import { setIcon } from './icons.js';
import { closeProposedByTab } from './dashboard-logic.js';
import { decisionsByTab, askFocusCommands, clearAskCommand } from './decision-logic.js';
import { configureDecisionPop, hoverDecisionPop, tapDecisionPop, refreshDecisionPop, closeDecisionPop } from './decision-pop.js';
import {
  renderGroups,
  renderGroupChrome,
  renderSidebar,
  layoutSignature,
  visiblePaneIds,
  focusedPaneId,
  tabGroups,
  statusParts,
  visibleGroupIds,
  toggleSidebar,
} from './groups.js';
import { buildKeymap, installKeyRouter } from './keys.js';
import { planCommand, registerCommand, runCommand, hasCommand, CORE_IDS } from './commands.js';
import {
  applyFocus,
  requestFocus,
  settleFocus,
  flash,
  focusLocation,
  stepAttention,
  currentRef,
  shouldFlagBell,
} from './focus.js';
import { leafIds } from './layout.js';
import { installDnd } from './dnd.js';
import {
  configureOverlays,
  overlayOpen,
  closeOverlays,
  pickNumber,
  palette,
  prompt,
  confirm,
  showErrors,
  toast,
  newTabWizard,
  promptText,
  choose,
  pickDoc,
  pickFiles,
  remoteInfo,
} from './overlays.js';
import { mountInbox, configureInbox, setInboxFocus, revealInboxItem } from './inbox.js';
import { mountTodo, configureTodo } from './todo.js';
import { inboxJumpCommand } from './todo-logic.js';
import { mountDoc, configureDocView, renderMarkdown, loadImages, setDocFont, openDocFigures } from './docview.js';
import { openManual } from './manual-logic.js';
import { screenPaths } from './pathlink.js';
import { mountMemo, configureMemo } from './memo.js';
import { mountDashboard, configureDashboard, updateDashboard, setDashboardFocus } from './dashboard.js';
import { configureCopyMode, toggleCopyMode, copyActive, pruneCopySessions } from './copy-ui.js';
import { configureGame, openGame, gameOpen, gameSignals, closeGame } from './game.js';
import { alertSignals, focusBlocked, FOCUS_BLOCK_TEXT, FOCUS_CLOSED_TEXT } from './game-logic.js';
import { pickCommands, paletteItems, missingDirsFlow, closeFlow, envStatusFlag, reloadFlow, closeTabInfo, closeTabFlow, appletTarget, focusCommands } from './overlay-logic.js';
import { hiddenAttentionTabs, statusEntryText, attentionGroups } from './attention-logic.js';
import { focusFlag, makeFocusSync } from './focus-logic.js';
import {
  connectionFlag, reconnectEvents, remoteFlags, remoteInfoLines, inputLogLines, remoteNoticeToast, remoteSetToast, remoteStartOnToast, qrPayload, INPUT_SHOW_MS,
} from './remote-logic.js';
import {
  THEME_KEY,
  FONT_KEY,
  DOC_FONT_KEY,
  DOC_FONT,
  readPrefs,
  writePref,
  nextTheme,
  stepFont,
  focusMenuOptions,
  statusButtons,
  termThemeOf,
  mismatchedClaude,
  claudeThemeFlag,
  claudeRestartFlow,
} from './ui-prefs-logic.js';
import { applyTheme } from './theme.js';
import { startClock } from './clock.js';
import { ISSUE_REFRESH_MS, issueFlow, issuesPaletteFlow, openIssueCommands } from './issues-logic.js';

const $ = (id) => document.getElementById(id);

// Remote browser (remote spec §10): `remote` class for its styles; a phone login QR that landed
// on an existing session leaves no token in the address bar (spec §5.2).
if (api.isRemote()) {
  document.documentElement.classList.add('remote');
  if (globalThis.location.hash.startsWith('#t=')) history.replaceState(null, '', location.pathname + location.search);
}
let remoteConn = 'connecting'; // remote only: transport state for the status bar flag
// This PC only (spec §9.2): RemoteStatus for the palette and the status bar; null = unknown
// (never asked in a remote browser, or a backend without remote_*) → no entries, no flag.
let remoteStatus = null;
let remoteInputTimer = null; // the one timer that clears 「원격 입력 중」

let current = null; // last rendered Snapshot
let builtSig = null; // layoutSignature of the split DOM currently mounted
let configErrorLines = [];
let bindings = {}; // id → key string (palette hints)
let renderedLoc = null; // focusLocation of the last render (overlays close when it changes)

/** Send a WsCommand; render its snapshot (null = a newer one was already rendered). */
function sendCmd(cmd) {
  return api.send(cmd).then(
    (snap) => {
      if (snap) render(snap);
      return snap;
    },
    (err) => {
      showError(err);
      throw err;
    },
  );
}

const quiet = (p) => p.catch(() => {});

/** Every command / IPC error is shown as a 3s toast above the status bar. */
function showError(err) {
  console.error('[agentboard]', err);
  toast(err);
}

function setFocus(group, tab, pane) {
  quiet(execute([{ type: 'setFocus', group, tab, pane }]));
}

/**
 * Run WsCommands in order (stops at the first error). A SetFocus is tracked as a pending user
 * focus request so a background snapshot cannot pull DOM focus back meanwhile. RestartPane goes
 * through pane.js (re-attach marking). Flashes the focused pane when the tab/group changed.
 * Resolves true when every command succeeded (errors were already toasted).
 */
async function execute(cmds) {
  const before = current && focusLocation(current.workspace);
  for (const cmd of cmds) {
    if (cmd.type === 'restartPane') {
      await restartPane(cmd.pane); // never rejects; errors are toasted by sendCmd
      continue;
    }
    const isFocus = cmd.type === 'setFocus';
    if (isFocus) requestFocus(cmd);
    try {
      await sendCmd(cmd);
    } catch (_) {
      if (isFocus) settleFocus(current);
      return false; // sendCmd already showed the error
    }
    if (isFocus) settleFocus(current);
  }
  const ws = current && current.workspace;
  if (ws && focusLocation(ws) !== before) {
    requestAnimationFrame(() => flash(focusedPaneId(current.workspace)));
  }
  return true;
}

// Key commands run one after another, each planned against the snapshot the previous one
// produced (fast repeated Alt+l moves twice, not to the same target twice).
let queue = Promise.resolve();
let queued = 0;
const MAX_QUEUED = 8;
function enqueue(fn) {
  if (queued >= MAX_QUEUED) return; // a held key outran the backend: drop repeats
  queued++;
  queue = queue.then(fn).catch(() => {}).finally(() => queued--);
}

/** On-screen rects of visible panes and groups (DOM order irrelevant). */
function geometry() {
  const rects = (sel, key) =>
    [...document.querySelectorAll(sel)]
      .filter((el) => !el.closest('#parking'))
      .map((el) => {
        const b = el.getBoundingClientRect();
        return { id: el.dataset[key], left: b.left, top: b.top, right: b.right, bottom: b.bottom };
      })
      .filter((r) => r.right > r.left && r.bottom > r.top);
  return { paneRects: rects('#groups .pane[data-pane]', 'pane'), groupRects: rects('#groups .group[data-group]', 'group') };
}

for (const id of CORE_IDS) {
  registerCommand(id, () =>
    enqueue(() => {
      const cmds = current && planCommand(id, current.workspace, geometry());
      return cmds && cmds.length ? execute(cmds) : undefined;
    }),
  );
}

// ---------------------------------------------------------------- overlays (Task 13)

/** Visible `.pane` / `.group` elements of `ids`, in that order, as picker targets. */
function domTargets(ids, kind) {
  return ids
    .map((id) => ({ id, el: document.querySelector(`#groups .${kind}[data-${kind}="${CSS.escape(id)}"]`) }))
    .filter((t) => t.el && !t.el.closest('#parking'));
}

/**
 * Number pickers: 'pane' (pane.pick → SetFocus), 'moveTo' (tab.moveTo: number/hjkl → MoveTab;
 * `\` / `-` → SplitGroupWith of the focused group, like group.splitRight/Down), 'merge'
 * (group.mergeInto → MergeGroup into the picked group).
 */
async function pick(kind) {
  if (!current || overlayOpen()) return;
  const ws = current.workspace;
  const targets = kind === 'pane' ? domTargets(visiblePaneIds(ws), 'pane') : domTargets(visibleGroupIds(ws), 'group');
  if (!targets.length) return;
  const res = await pickNumber(targets, { allowHjkl: true, extraKeys: kind === 'moveTo' ? ['\\', '-'] : [] });
  if (!res) return;
  enqueue(() => {
    const cmds = current && pickCommands(kind, current.workspace, res, geometry());
    return cmds && cmds.length ? execute(cmds) : undefined;
  });
}

async function openPalette() {
  if (!current || overlayOpen()) return;
  // login autostart state for its entry (unknown → no entry; remote: never — this PC only)
  const autostart = api.isRemote() ? null : await api.autostartGet().catch(() => null);
  if (!current || overlayOpen()) return;
  const items = paletteItems(current.workspace, { bindings, has: hasCommand, autostart, focus: focusSync.state, remote: remoteStatus });
  return palette(items.map((it) => ({ label: it.label, hint: it.hint, keys: it.keys, run: () => runPaletteAction(it.action) })));
}

/** Palette "로그인 시 자동 실행 켜기/끄기" (HKCU Run value). */
function setAutostart(on) {
  return api.autostartSet(on).then(
    (now) => toast(now ? '로그인 시 자동 실행을 켰습니다' : '로그인 시 자동 실행을 껐습니다', 'info'),
    showError,
  );
}

// ---------------------------------------------------------------- 원격 접속 (this PC, spec §9)

function setRemote(s) {
  remoteStatus = s;
  renderRemoteFlag();
}

/** Redraw the status bar for the remote flag. While 「원격 입력 중」 shows, one timer redraws it
 * when it expires; a newer input (remote-status) replaces that timer. */
function renderRemoteFlag() {
  clearTimeout(remoteInputTimer);
  remoteInputTimer = null;
  if (current) renderStatus(current);
  const f = remoteFlags(remoteStatus, Date.now());
  if (f && f.input) {
    const left = Date.parse(remoteStatus.inputAt) + INPUT_SHOW_MS - Date.now();
    remoteInputTimer = setTimeout(renderRemoteFlag, Math.max(0, left) + 50);
  }
}

async function showRemoteInfo() {
  // 「최근 입력」 (plan/261204 §4.5) shows whether remote is on or off; a backend without
  // remote_input_log (older build) or a failed read → the info without those lines
  const [st, log] = await Promise.all([api.remoteGet(), api.remoteInputLog().catch(() => null)]);
  setRemote(st);
  const lines = remoteInfoLines(st);
  return remoteInfo(Array.isArray(log) ? [...lines, ...inputLogLines(log)] : lines, {
    reveal: () => api.remoteToken(),
    copy: (t) => api.writeClipboardText(t),
    // phone-login QR (spec §5.2): only with the SSH tunnel port (plan 261207 B1); the encoder loads on first use
    qr: async (token) => {
      const text = qrPayload(st, token);
      if (!text) return null;
      const { qrSvg } = await import('./qr.js');
      return qrSvg(text);
    },
  });
}

/** Palette 「원격 접속 켜기/끄기 · 정보 · 앱 시작 때 원격 켜기 · 토큰 새로 만들기」 (`on`: startOn only). */
async function remoteAction(op, on) {
  try {
    if (op === 'on' || op === 'off') {
      const st = await api.remoteSet(op === 'on');
      setRemote(st);
      const t = remoteSetToast(st);
      toast(t.text, t.kind);
    } else if (op === 'startOn') {
      const st = await api.remoteStartOnSet(on);
      setRemote(st);
      const t = remoteStartOnToast(st);
      toast(t.text, t.kind);
    } else if (op === 'info') {
      await showRemoteInfo();
    } else if (op === 'reset') {
      if (!(await confirm('원격 접속 토큰을 새로 만들까요?\n접속 중인 기기는 모두 끊기고 토큰을 다시 넣어야 합니다.', { enterYes: false }))) return;
      await api.remoteTokenReset();
      toast('새 토큰을 만들었습니다 — 「원격 접속 정보」에서 확인', 'info');
    }
  } catch (err) {
    showError(err);
  }
}

function runPaletteAction(a) {
  switch (a.type) {
    case 'command':
      return runCommand(a.id, { id: a.id, event: null, snapshot: current });
    case 'ws':
      return enqueue(() => execute(a.cmds));
    case 'rename':
      return renameTab(a.tab);
    case 'errors':
      return openErrors();
    case 'sidebar':
      setSidebar();
      return undefined;
    case 'openDoc':
      return openDocPicker();
    case 'autostart':
      return setAutostart(a.on);
    case 'reloadConfig':
      return reloadSettings();
    case 'focus':
      // the status bar and the inbox follow the focus-changed event (one state in the backend)
      return api.focusSet(a.mode).catch(showError);
    case 'closeTab':
      return closeCurrentTab(a.tab);
    case 'remote':
      return remoteAction(a.op, a.on);
    default:
      return undefined;
  }
}

// ---------------------------------------------------------------- closing a tab (④ RF1)

/** Palette "현재 탭 닫기": Y/N (Enter ignored), then CloseTab sent directly — not through
 * sendCmd, whose error toast is too short for a refusal: the reason (open inbox items, running
 * teams) goes to the error panel. Manager / handover tabs also leave config.json (backend). */
function closeCurrentTab(tabId) {
  const info = current && closeTabInfo(current.workspace, tabId);
  return closeTabFlow(info, {
    confirm,
    close: (tab) =>
      api.send({ type: 'closeTab', tab }).then((snap) => {
        if (snap) render(snap);
      }),
    showErrors,
  });
}

// ---------------------------------------------------------------- settings reload

/** Key settings (keybindings.json, defaults merged) → the router's keymap and palette hints. */
function applyKeybindings(b) {
  bindings = b || {};
  router.setKeymap(buildKeymap(bindings));
  if (current) renderStatus(current); // the status buttons' titles show the keys
}

function loadKeybindings() {
  return api.keybindings().then(applyKeybindings, showError);
}

/** Palette "설정 다시 읽기": config_reload (no pane restarts) → report toast + fresh keymap;
 * a refused reload opens the error panel. */
function reloadSettings() {
  return reloadFlow({
    reload: () => api.configReload(),
    keybindings: () => api.keybindings(),
    setKeymap: applyKeybindings,
    toast,
    showErrors,
  }).finally(refreshConfigErrors);
}

// ---------------------------------------------------------------- document tabs (Task 14)

/** OpenDoc (user action: the new or existing document tab takes the focus). */
function openDoc(path) {
  enqueue(() => execute([{ type: 'openDoc', path, group: null }]));
}

/**
 * 「문서 열기」 (Ctrl+Alt+p, palette): opens at once (「목록을 읽는 중…」 while doc_list walks the
 * tab folder and workspaceRoot), for the focused tab → pick or type a path → OpenDoc.
 */
async function openDocPicker() {
  if (overlayOpen()) return;
  const ws = current && current.workspace;
  const g = ws && ws.focus && ws.groups[ws.focus.groupId];
  const tab = (g && g.activeTabId) || null;
  const path = await pickDoc({
    load: () => api.docList(tab),
    complete: (text) => api.docComplete(tab, text),
  });
  if (path) openDoc(path);
}

async function renameTab(tabId) {
  const tab = current && current.workspace.tabs[tabId];
  if (!tab) return;
  const name = await prompt(`탭 이름 바꾸기: ${tab.name}`, tab.name);
  if (name == null || name.trim() === tab.name) return;
  enqueue(() => execute([{ type: 'renameTab', tab: tabId, name: name.trim() }]));
}

function openErrors() {
  return api.configErrors().then((lines) => {
    configErrorLines = lines;
    return showErrors(lines);
  }, showError);
}

// ---------------------------------------------------------------- attention (Task 15)

let attentionState = { origin: null, landed: null }; // Alt+a round (see stepAttention)
const bellInFlight = new Set(); // panes with a setAttention not yet answered

/** Terminal bell: flag the pane. Never moves focus. */
function onBell(paneId) {
  const ws = current && current.workspace;
  if (bellInFlight.has(paneId) || !shouldFlagBell(ws, paneId, document.hasFocus())) return;
  bellInFlight.add(paneId);
  quiet(sendCmd({ type: 'setAttention', pane: paneId, on: true, kind: 'bell' }).finally(() => bellInFlight.delete(paneId)));
}

registerCommand('pane.nextAttention', () =>
  enqueue(() => {
    const ws = current && current.workspace;
    if (!ws) return undefined;
    const r = stepAttention(ws, attentionState);
    attentionState = r.state;
    if (!r.target) return undefined;
    return execute([{ type: 'setFocus', group: r.target.group, tab: r.target.tab, pane: r.target.pane }]);
  }),
);

registerCommand('pane.pick', () => pick('pane'));
registerCommand('tab.moveTo', () => pick('moveTo'));
registerCommand('group.mergeInto', () => pick('merge'));
registerCommand('tab.new', () => {
  if (!overlayOpen()) newTabWizard().catch(showError);
});
registerCommand('app.palette', () => openPalette());
registerCommand('app.openDoc', () => openDocPicker().catch(showError));
// 「사용 설명서 열기」 (plan 261206 설치판 사용설명서 M4·M5): the app-managed copy, or a notice
registerCommand('app.manual', () => openManual({ read: api.docRead, open: openDoc, notify: (t) => toast(t, 'info') }));
// 「쉬는 시간: 백로그」 (plan 261207_블록낙하퍼즐 §3·§4): palette only, this PC only (a phone has no
// keys — the remote palette never lists it), not under 집중근무 (M3 a)
if (!api.isRemote()) registerCommand('app.game', () => openBreakGame());
function openBreakGame() {
  if (!current || overlayOpen()) return;
  if (focusBlocked(focusSync.state)) {
    toast(FOCUS_BLOCK_TEXT, 'info');
    return;
  }
  openGame({ signals: workSignals(current.workspace) }).catch(showError);
}
/** What the open game watches (alertSignals): attention panes, decisions, new inbox items. */
function workSignals(ws) {
  return alertSignals(ws, inboxItems, focusSync.state);
}
// 「작업 상태」 tab (dashboard): opened or focused by the backend (OpenDashboard), a user action
registerCommand('app.dashboard', () => enqueue(() => execute([{ type: 'openDashboard' }])));
// Ctrl+Alt+i / o / e: straight to the inbox / todo / memo applet from any tab (keyboard audit A6)
const APPLET_NAMES = { inbox: '인박스', todo: '할일', memo: '메모' };
function goApplet(kind) {
  return enqueue(() => {
    const ws = current && current.workspace;
    const t = ws && appletTarget(ws, kind);
    if (!t) {
      toast(`${APPLET_NAMES[kind]} 창이 없습니다`, 'info');
      return undefined;
    }
    return execute(focusCommands(ws, t.group, t.tab, t.pane)); // un-maximizes what would hide it
  });
}
registerCommand('app.inbox', () => goApplet('inbox'));
registerCommand('app.todo', () => goApplet('todo'));
registerCommand('app.memo', () => goApplet('memo'));
registerCommand('pane.breakToTab', () =>
  enqueue(() => {
    const pane = current && focusedPaneId(current.workspace);
    return pane ? execute([{ type: 'breakPaneToTab', pane }]) : undefined;
  }),
);

// ---------------------------------------------------------------- copy mode · sync · paste (Task 14)

// ---------------------------------------------------------------- paths in a terminal → preview (plan/261204_창분할_경로열기)

/**
 * Show `path` (a file path_probe found in pane `pane`'s output) in the tab's preview pane, split
 * off `pane` to the right when there is none yet; the focus stays on `pane` (a user action).
 */
function openPathSplit(pane, path) {
  enqueue(() => execute([{ type: 'openPathSplit', pane, path, dir: 'horizontal', focus: false }]));
}

// Alt+e (also in the palette — touch screens have no Ctrl+click): the paths on the focused
// terminal's screen that the preview can show, newest first → pick one → preview
registerCommand('pane.openPath', () => {
  const pane = current && focusedPaneId(current.workspace);
  if (!pane || overlayOpen()) return;
  const term = hasPane(pane) ? getPane(pane).term : null;
  if (!term) {
    toast('터미널 창에서 쓰는 명령입니다', 'info');
    return;
  }
  screenPaths(term, pane)
    .then(async (options) => {
      if (!options.length) {
        toast('화면에 열 수 있는 경로가 없습니다 (md·txt·그림)', 'info');
        return;
      }
      const path = await choose('화면 경로 열기 — 옆 미리 보기 (↑↓ · 글자 · Enter)', options);
      if (path) openPathSplit(pane, path);
    })
    .catch(showError);
});

registerCommand('pane.copyMode', () => {
  const pane = current && focusedPaneId(current.workspace);
  if (pane && !overlayOpen()) toggleCopyMode(pane);
});
registerCommand('tab.syncInput', () =>
  enqueue(() => {
    const ws = current && current.workspace;
    const g = ws && ws.focus && ws.groups[ws.focus.groupId];
    const tab = g && ws.tabs[g.activeTabId];
    return tab ? execute([{ type: 'setSyncInput', tab: tab.id, on: !tab.syncInput }]) : undefined;
  }),
);
registerCommand('pane.paste', async () => {
  const pane = current && focusedPaneId(current.workspace);
  if (!pane || copyActive(pane)) return;
  try {
    // term.paste -> onData -> normal input path (sync input fans it out once per pane).
    pasteText(pane, await api.readClipboardText());
  } catch (err) {
    showError(err);
  }
});

// ---------------------------------------------------------------- status bar buttons (plan/261202_상태바버튼)
// 집중 · ☀/🌙 · A− A+ · ⛶ at the right end of the status bar, and their keys (ui.*). Theme and
// terminal font are kept per device (localStorage: this PC and each remote browser apart).

/** localStorage, or null where reading it throws (blocked site data): defaults, nothing saved. */
function safeStorage() {
  try {
    return globalThis.localStorage || null;
  } catch (_) {
    return null;
  }
}

const prefs = readPrefs(safeStorage());
let fullscreen = false;
applyTheme(prefs.theme); // theme-boot.js already set data-theme before the first paint
tellTermTheme(prefs.theme);
setTermFontSize(prefs.termFont); // before the first snapshot: new terminals start at this size
setDocFont(prefs.docFont); // every document pane (plan 261207_문서미리보기 §2 A), apart from the terminal

function setFont(px) {
  if (px === prefs.termFont) return;
  prefs.termFont = px;
  writePref(safeStorage(), FONT_KEY, px);
  setTermFontSize(px);
  if (current) renderStatus(current);
}

/** One step of the document text size ('bigger' | 'smaller' | 'reset'): keys = - 0 and A− n A+ in a
 * document pane, the palette. Per device (localStorage) like the terminal font, saved apart from it. */
function stepDocFont(op) {
  const px = stepFont(prefs.docFont, op, DOC_FONT);
  if (px === prefs.docFont) return;
  prefs.docFont = px;
  writePref(safeStorage(), DOC_FONT_KEY, px);
  setDocFont(px);
}

/** Claude panes the app starts from now on take this PC's terminal theme (plan §5). This PC only:
 * a remote browser's theme is its own (the backend refuses it from there too). */
function tellTermTheme(t) {
  if (api.isRemote()) return;
  api.termThemeSet(termThemeOf(t)).catch(showError);
}

function setTheme(t) {
  prefs.theme = t;
  writePref(safeStorage(), THEME_KEY, t);
  applyTheme(t);
  tellTermTheme(t);
  // Claude panes started with the other theme: ◐ in their headers and the status bar flag
  // (plan 261207 A) — they stay until the panes are started again, unlike a toast
  renderMarks();
  if (current) renderStatus(current);
}

function refreshFullscreen() {
  api.isFullscreen().then(
    (v) => {
      if (v === fullscreen) return;
      fullscreen = v;
      if (current) renderStatus(current);
    },
    () => {},
  );
}

/** ⛶ / F11. Not queued: a remote browser allows requestFullscreen only inside the key/click. */
function toggleFullscreen() {
  return api.fullscreenToggle().then((v) => {
    fullscreen = v;
    if (current) renderStatus(current);
  }, showError);
}

/** 집중 / Ctrl+Alt+f: 일반 · 집중근무 · 전달 멈춤 (the status flag and the inbox follow focus-changed). */
function openFocusMenu() {
  const opts = focusMenuOptions(focusSync.state);
  if (!opts) return toast('집중근무 상태를 읽는 중입니다', 'info');
  if (overlayOpen()) return undefined;
  return choose('집중 모드', opts)
    .then((m) => (m && focusSync.state && m !== focusSync.state.mode ? api.focusSet(m) : undefined))
    .catch(showError);
}

function uiAction(id) {
  switch (id) {
    case 'focus':
      return openFocusMenu();
    case 'theme':
      return setTheme(nextTheme(prefs.theme));
    case 'fontSmaller':
      return setFont(stepFont(prefs.termFont, 'smaller'));
    case 'fontBigger':
      return setFont(stepFont(prefs.termFont, 'bigger'));
    case 'fullscreen':
      return toggleFullscreen();
    default:
      return undefined;
  }
}

/** The buttons are built once; later renders change only text, title and `.on` (no hover flicker). */
let statusButtonEls = null;
function renderStatusButtons() {
  const box = $('status').querySelector('.status-buttons');
  if (!box) return;
  const model = statusButtons({
    focusMode: focusSync.state && focusSync.state.mode,
    theme: prefs.theme,
    termFont: prefs.termFont,
    fullscreen,
    bindings,
  });
  if (!statusButtonEls) {
    statusButtonEls = new Map();
    for (const b of model) {
      const el = document.createElement('button');
      el.type = 'button';
      el.className = 'status-btn';
      el.tabIndex = -1;
      el.dataset.btn = b.id;
      // like [설정 오류]: the terminal keeps DOM focus; the action runs on click
      el.addEventListener('mousedown', (e) => e.preventDefault());
      el.addEventListener('click', () => {
        if (!overlayOpen()) uiAction(b.id);
      });
      box.appendChild(el);
      statusButtonEls.set(b.id, el);
    }
  }
  for (const b of model) {
    const el = statusButtonEls.get(b.id);
    // ☀ 🌙 A− A+ ⛶ as icons (icons.js), 집중 as a target + its word; redrawn only when the text changes
    if (el.dataset.text !== b.text) {
      if (b.id === 'focus') setIcon(el, '', b.text, { name: 'focus' });
      else setIcon(el, b.text);
      el.dataset.text = b.text;
    }
    el.title = b.title;
    el.setAttribute('aria-label', b.title);
    el.classList.toggle('on', b.on);
  }
}

registerCommand('ui.fontBigger', () => setFont(stepFont(prefs.termFont, 'bigger')));
registerCommand('ui.fontSmaller', () => setFont(stepFont(prefs.termFont, 'smaller')));
registerCommand('ui.fontReset', () => setFont(stepFont(prefs.termFont, 'reset')));
registerCommand('ui.theme', () => setTheme(nextTheme(prefs.theme)));
registerCommand('ui.focusMode', () => openFocusMenu());
registerCommand('ui.fullscreen', () => toggleFullscreen());
registerCommand('doc.fontBigger', () => stepDocFont('bigger'));
registerCommand('doc.fontSmaller', () => stepDocFont('smaller'));
registerCommand('doc.fontReset', () => stepDocFont('reset'));
// 「그림 전체 화면」 (plan 261207_문서미리보기 §2 B): the focused document pane's v
registerCommand('doc.figure', () => {
  if (!openDocFigures(current ? focusedPaneId(current.workspace) : null)) toast('문서 창에서 쓰는 명령입니다 (그림·다이어그램 전체 화면)', 'info');
});

refreshFullscreen();
if (api.isRemote()) document.addEventListener('fullscreenchange', refreshFullscreen);
else if (globalThis.__TAURI__ && globalThis.__TAURI__.window) globalThis.__TAURI__.window.getCurrentWindow().onResized(refreshFullscreen);

/** Spec §4.2: ask (one folder at a time) to create each missing workspace folder. */
function checkMissingDirs() {
  return missingDirsFlow({
    alive: () => true, // R19: a tab/group switch closes the open question (→ no), not the flow
    missingDirs: () => api.missingDirs(),
    confirm,
    createDir: (name) => api.createDir(name),
    panesOf: (tabId) => {
      const t = current && current.workspace.tabs[tabId];
      return t ? leafIds(t.layout) : [];
    },
    restart: (ids) => execute(ids.map((pane) => ({ type: 'restartPane', pane }))),
    toast,
  }).catch(showError);
}

// passthroughKeys per pane (profile-defined, fixed for the pane's life): fetched once.
const passthroughCache = new Map();
function getPassthrough(paneId) {
  if (!passthroughCache.has(paneId)) {
    passthroughCache.set(paneId, []);
    api.passthrough(paneId).then(
      (keys) => passthroughCache.has(paneId) && passthroughCache.set(paneId, Array.isArray(keys) ? keys : []),
      () => {},
    );
  }
  return passthroughCache.get(paneId);
}

/**
 * Render a Snapshot: group layout → per group a tab bar + the active tab's pane layout.
 * Inactive tabs' pane elements are kept in `#parking`. Visible panes are fitted afterwards.
 */
export function render(snap) {
  if (!snap || !snap.workspace) return;
  if (current && snap.version < current.version) return;
  current = snap;
  const ws = snap.workspace;

  // Spec §6.4: a tab/group switch (key, mouse, palette) closes any open overlay.
  const loc = focusLocation(ws);
  if (renderedLoc !== null && loc !== renderedLoc) closeOverlays();
  renderedLoc = loc;

  for (const id of staleIds(knownPaneIds(), ws.panes)) {
    disposePane(id);
    bellInFlight.delete(id);
    pruneCopySessions();
    passthroughCache.delete(id);
  }
  for (const id of Object.keys(ws.panes)) getPassthrough(id);

  const focusedId = focusedPaneId(ws);
  const groupOf = tabGroups(ws);
  for (const pane of Object.values(ws.panes)) {
    syncPane(pane, { group: groupOf[pane.tab] ?? null, tab: pane.tab, focused: pane.id === focusedId, attention: !!pane.attention, entry: boardEntryOf(pane.id) });
  }

  const groupsEl = $('groups');
  const sig = layoutSignature(ws);
  if (sig !== builtSig) {
    const root = renderGroups(ws, {
      renderPane: (id) => getPane(id).el,
      onSizes: (tab, path, sizes) => quiet(sendCmd({ type: 'setSizes', tab, path, sizes })),
    });
    groupsEl.replaceChildren(root);
    builtSig = sig;
  }
  const visible = new Set(visiblePaneIds(ws));
  for (const id of knownPaneIds()) setPaneVisible(id, visible.has(id));

  renderChrome(ws);
  renderStatus(snap);
  // the "작업 상태" view gets snapshots here — never a second onWorkspaceChanged subscriber
  updateDashboard(snap);

  requestAnimationFrame(() => {
    for (const id of visible) fitPane(id);
    if (!overlayOpen()) applyFocus(current); // an open overlay keeps DOM focus
  });
}

/**
 * Tab bars and the sidebar of `ws` with the cached board (tab icons, pane marks), inbox items
 * (✓N close proposals, under the focus state like the inbox list) and the tabs' need_user
 * questions (「결정 N」, Tab.asks under the same focus rule); the open 「결정 N」 list follows.
 */
function renderChrome(ws) {
  const groupsEl = $('groups');
  const decisions = decisionsByTab(ws, focusSync.state);
  renderGroupChrome(groupsEl, ws, {
    board,
    proposed: closeProposedByTab(inboxItems, focusSync.state),
    decisions,
    onSelectTab: (group, tab) => selectTab(ws, group, tab),
    onRefocus: () => {
      if (!overlayOpen()) applyFocus(current);
    },
    onDecision: focusAsk,
    onDecisionPop: (how, badge, tabId, d) => (how === 'tap' ? tapDecisionPop : hoverDecisionPop)(badge, tabId, d),
  });
  refreshDecisionPop(decisions);
  renderSidebar($('sidebar-tree'), ws, { board, todos, issues: issueCounts, onSelect: (g, t, p) => setFocus(g, t, p), onIssues: openIssueList });
  // every workspace / board / inbox / focus refresh redraws here: the open game sees new work
  if (gameOpen()) gameSignals(workSignals(ws));
}

/**
 * 「결정 N」 click / a row of its list: focus the pane that asked (else select the tab), planned
 * against the snapshot current when it runs. A user action, queued like keys.
 */
function focusAsk(tabId, ask) {
  closeDecisionPop();
  enqueue(() => {
    const cmds = current && askFocusCommands(current.workspace, tabId, ask);
    return cmds && cmds.length ? execute(cmds) : undefined;
  });
}

// Sidebar 「하는 일」 (plan 261204): a Manager without a terminal title shows its 진행 todo —
// todo_list cached here, re-read on `todo-changed` the same way (one read at a time, once more
// after); only the chrome redraws.
let todos = null;
let todosPending = false;
let todosAgain = false;
function refreshTodos() {
  if (todosPending) {
    todosAgain = true;
    return;
  }
  todosPending = true;
  todosAgain = false;
  api
    .todoList()
    .then((r) => {
      todos = r && Array.isArray(r.todos) ? r.todos : null;
      if (current) renderChrome(current.workspace);
    })
    .catch(() => {}) // the todo applet reports its errors; the sidebar keeps the last list
    .finally(() => {
      todosPending = false;
      if (todosAgain) refreshTodos();
    });
}

// Sidebar issues (plan 261206 사이드바이슈표시 §I7): issue_counts() cached here — read while the
// sidebar is shown: when it opens, every 30 s while it stays open and after an inbox change (an
// issue_create linked to an item; the 30 s read catches the rest). Hidden: never asked. One read
// at a time, once more after; only the chrome redraws.
let issueCounts = null;
let issuesPending = false;
let issuesAgain = false;
let issuesTimer = null;
const sidebarShown = () => !!$('sidebar') && !$('sidebar').classList.contains('hidden');
function storeIssueCounts(c) {
  issueCounts = c && typeof c === 'object' ? c : null;
  if (current) renderChrome(current.workspace);
  return issueCounts;
}
function refreshIssues() {
  if (!sidebarShown()) return;
  if (issuesPending) {
    issuesAgain = true;
    return;
  }
  issuesPending = true;
  issuesAgain = false;
  api
    .issueCounts()
    .then(storeIssueCounts)
    .catch(() => {}) // keep the last counts (an older backend without issue_counts: no marks)
    .finally(() => {
      issuesPending = false;
      if (issuesAgain) refreshIssues();
    });
}

/** Show / hide / toggle the sidebar ({@link toggleSidebar}); the issue counts follow it. */
function setSidebar(force) {
  const shown = toggleSidebar(force);
  clearInterval(issuesTimer);
  issuesTimer = null;
  if (shown) {
    refreshIssues();
    issuesTimer = setInterval(refreshIssues, ISSUE_REFRESH_MS);
  }
  return shown;
}

// The list flow (plan §I5): issue → file → that tab's Manager pane gets the file in its preview
// pane on the right, the focus stays on the Manager pane (like a path in a terminal).
const issueDeps = {
  list: (tabId) => api.issueList(tabId),
  viewFiles: (tabId, id) => api.issueViewFiles(tabId, id),
  counts: () => api.issueCounts().then(storeIssueCounts),
  choose,
  toast,
  open: (tabId, path) =>
    enqueue(() => {
      const cmds = current && openIssueCommands(current.workspace, tabId, path);
      return cmds && cmds.length ? execute(cmds) : undefined;
    }),
};

/** A sidebar ⏳N press: tab `tabId`'s issue list. */
function openIssueList(tabId) {
  const t = current && current.workspace.tabs[tabId];
  if (!t || overlayOpen()) return;
  issueFlow(tabId, t.name, issueDeps).catch(showError);
}

// 「이슈 목록 보기」 (palette, plan §I6): the focused tab's list, else a workspace picker first
registerCommand('issues.list', () => {
  if (!current || overlayOpen()) return;
  issuesPaletteFlow(current.workspace, issueDeps).catch(showError);
});

// Activity icons (plan 261202 탭상태아이콘): board_status() cached here — re-read on
// `board-changed` (one read at a time; a change meanwhile reads once more after, like refreshEnv),
// snapshots draw with what is cached. Only the marks are redrawn: no layout, fit or focus.
let board = null;
let boardPending = false;
let boardAgain = false;
const boardEntryOf = (id) => boardEntry(board, id);
function refreshBoard() {
  if (boardPending) {
    boardAgain = true;
    return;
  }
  boardPending = true;
  boardAgain = false;
  api
    .boardStatus()
    .then((b) => {
      board = b && typeof b === 'object' ? b : null;
      setClaudeThemes(board && board.claudeThemes);
      renderMarks();
      // a restarted pane starts with this PC's theme: the status bar flag counts one less
      if (current && claudeMismatchKey() !== mismatchShown) renderStatus(current);
    })
    .catch(() => {}) // keep the last board (an older backend without it: none, role panes stay ◌)
    .finally(() => {
      boardPending = false;
      if (boardAgain) refreshBoard();
    });
}
function renderMarks() {
  if (!current) return;
  const ws = current.workspace;
  for (const id of Object.keys(ws.panes)) refreshHeader(id, boardEntryOf(id));
  renderChrome(ws);
}

// Claude panes whose theme is not this PC's terminal theme (plan 261207 밝은테마_diff배경 A): a
// running Claude keeps the theme it started with (gate 12-07), so the status bar keeps a flag with
// their count until they are started again; a click restarts the idle ones after a confirm.
/** This PC only: a remote browser's theme is its own, and ⟳ would still start this PC's theme. */
function mismatchedIds() {
  if (api.isRemote() || !current) return [];
  return mismatchedClaude(board && board.claudeThemes, termThemeOf(prefs.theme), current.workspace.panes);
}
let mismatchShown = ''; // the ids the status bar flag was drawn for
const claudeMismatchKey = () => mismatchedIds().join(' ');
function restartMismatched() {
  return claudeRestartFlow({
    ids: mismatchedIds(),
    panes: current ? current.workspace.panes : {},
    board,
    termTheme: termThemeOf(prefs.theme),
    nowMs: Date.now(),
    confirm,
    restart: (ids) => execute(ids.map((pane) => ({ type: 'restartPane', pane }))),
    toast,
  }).catch(showError);
}

// ✓N close proposals (plan 261202 탭상태아이콘 ③): open inbox items cached here — re-read on
// `inbox-changed` the same way (one read at a time, once more after); only the tab bars redraw.
let inboxItems = [];
let proposalsPending = false;
let proposalsAgain = false;
function refreshProposals() {
  if (proposalsPending) {
    proposalsAgain = true;
    return;
  }
  proposalsPending = true;
  proposalsAgain = false;
  api
    .inboxList(false)
    .then((r) => {
      inboxItems = r && Array.isArray(r.items) ? r.items : [];
      if (current) renderChrome(current.workspace);
    })
    .catch(() => {}) // the inbox applet reports inbox errors; the marks just stay
    .finally(() => {
      proposalsPending = false;
      if (proposalsAgain) refreshProposals();
    });
}

/**
 * Focus the inbox applet (the one in `fromPane`'s tab, else any — inboxJumpCommand) and open item
 * `itemId` there: Enter on a todo card. A user action, queued like keys (the no-auto-focus rule
 * holds).
 */
function jumpToInboxItem(itemId, fromPane) {
  return enqueue(async () => {
    const cmd = current && inboxJumpCommand(current.workspace, fromPane);
    if (!cmd) {
      toast('인박스 창이 없습니다');
      return;
    }
    if ((await execute([cmd])) && !revealInboxItem(itemId)) {
      toast('인박스 목록에 보이지 않는 항목입니다(완료 숨김 h · 집중근무)', 'info');
    }
  });
}

function selectTab(ws, group, tab) {
  const g = ws.groups[group];
  if (ws.focus.groupId === group && g && g.activeTabId === tab) return;
  setFocus(group, tab, null);
}

function renderStatus(snap) {
  const s = statusParts(snap);
  $('status').querySelector('.status-path').textContent = s.path;
  renderAttentionList($('status').querySelector('.status-attn'), snap);
  const flags = $('status').querySelector('.status-flags');
  flags.replaceChildren();
  if (api.isRemote()) {
    const rc = connectionFlag(remoteConn);
    if (rc) flags.appendChild(flag(rc, 'remote-conn', '이 PC 와의 연결이 끊겨 다시 연결하는 중입니다'));
  } else {
    const rf = remoteFlags(remoteStatus, Date.now()); // null while off/unknown: nothing, as before
    if (rf) flags.appendChild(flag(rf.text, ['remote-on', rf.input && 'remote-input', rf.warn && 'remote-warn'].filter(Boolean).join(' '), rf.title));
  }
  const fm = focusFlag(focusSync.state);
  if (fm) flags.appendChild(flag(fm.text, 'focus-mode', fm.title));
  if (s.sync) flags.appendChild(flag('[SYNC]', 'sync', '입력 동기화: 이 탭의 모든 실행 중 창에 입력이 전달됩니다'));
  if (s.errors > 0) {
    if (configErrorLines.length !== s.errors) refreshConfigErrors();
    const f = flag(`[설정 오류 ${s.errors}]`, 'errors', configErrorLines.join('\n') || '설정 오류');
    f.addEventListener('mousedown', (e) => {
      e.preventDefault();
      if (!overlayOpen()) openErrors();
    });
    flags.appendChild(f);
  }
  const env = envStatusFlag(envItems);
  if (env) flags.appendChild(flag(env.text, env.highlight ? 'env env-error' : 'env', env.title));
  const mismatched = mismatchedIds();
  mismatchShown = mismatched.join(' ');
  const ct = claudeThemeFlag(mismatched.length);
  if (ct) {
    const f = flag(ct.text, 'claude-theme', ct.title);
    f.addEventListener('mousedown', (e) => {
      e.preventDefault(); // like [설정 오류]: the terminal keeps DOM focus
      if (!overlayOpen()) restartMismatched();
    });
    flags.appendChild(f);
  }
  renderStatusButtons();
}

// 집중근무 / 전달 멈춤 (focus-mode spec): the backend owns the mode; the status bar flag, the
// palette entries, the inbox (hidden / held / released items) and the 작업 상태 counts follow it.
const focusSync = makeFocusSync({
  get: () => api.focusGet(),
  apply: (state) => {
    setInboxFocus(state);
    setDashboardFocus(state);
    // 쉬는 시간 게임 (plan 261207_블록낙하퍼즐 M3 a): 집중근무 stops and closes it
    if (focusBlocked(state) && gameOpen()) {
      closeGame();
      toast(FOCUS_CLOSED_TEXT, 'info');
    }
    if (current) {
      renderStatus(current);
      renderChrome(current.workspace); // ✓N and 「결정 N」 follow the inbox list's focus rule
    }
  },
});

// Environment check (Task 12): cached items from the backend; re-read when the check finishes
// (`env-changed`) and after model changes (folder-trust items follow pane state).
let envItems = null;
let envPending = false;
let envAgain = false; // a request that arrived while one was in flight: run once more after
function refreshEnv() {
  if (envPending) {
    envAgain = true;
    return;
  }
  envPending = true;
  envAgain = false;
  api
    .envStatus()
    .then((items) => {
      const changed = JSON.stringify(items) !== JSON.stringify(envItems);
      envItems = items;
      if (changed && current) renderStatus(current);
    })
    .catch(() => {})
    .finally(() => {
      envPending = false;
      if (envAgain) refreshEnv();
    });
}

/**
 * `⚠ billing(사유…), api  ? ops(질문…)`: attention tabs whose tab bar is off screen (spec §5-1),
 * under the head symbol their tab icon shows — ⚠ (확인 필요) first, then ? (질문 대기). Text only
 * via textContent (reasons come from agents); a click focuses that tab's attention pane, which
 * clears it. Alt+a (pane.nextAttention) reaches the same panes.
 */
function renderAttentionList(el, snap) {
  if (!el) return;
  const groups = attentionGroups(hiddenAttentionTabs(snap));
  el.replaceChildren();
  el.classList.toggle('hidden', groups.length === 0);
  groups.forEach((g, gi) => {
    if (gi > 0) el.appendChild(document.createTextNode('  '));
    const head = document.createElement('span');
    head.className = `attn-sym ${g.cls}`;
    head.textContent = g.sym;
    el.append(head, document.createTextNode(' '));
    g.entries.forEach((en, i) => {
      if (i > 0) el.appendChild(document.createTextNode(', '));
      const a = document.createElement('span');
      a.className = 'attn-tab';
      a.textContent = statusEntryText(en);
      const none = en.kind === 'question' ? '답을 기다리는 창이 있습니다' : '주의가 필요한 창이 있습니다';
      a.title = `${en.name}: ${en.reason || none}`;
      a.addEventListener('mousedown', (e) => {
        e.preventDefault();
        if (overlayOpen()) return;
        enqueue(() => execute([{ type: 'setFocus', group: en.group, tab: en.tab, pane: en.pane }]));
      });
      el.appendChild(a);
    });
  });
}

function flag(text, cls, title) {
  const el = document.createElement('span');
  el.className = `flag ${cls}`;
  el.textContent = text;
  el.title = title;
  return el;
}

let errorsPending = false;
function refreshConfigErrors() {
  if (errorsPending) return;
  errorsPending = true;
  api
    .configErrors()
    .then((lines) => {
      configErrorLines = lines;
      const el = document.querySelector('#status .flag.errors');
      if (el) el.title = lines.join('\n');
    })
    .catch(() => {})
    .finally(() => (errorsPending = false));
}

const router = installKeyRouter({
  keymap: new Map(),
  getPassthrough,
  focusedPane: () => (current ? focusedPaneId(current.workspace) : null),
  // Unregistered ids (overlays, palette, … until Tasks 13–15) are swallowed as no-ops.
  run: (id, event) => runCommand(id, { id, event, snapshot: current }),
});

configureOverlays({
  pushModal: (fn) => router.pushModal(fn),
  popModal: (t) => router.popModal(t),
  restoreFocus: () => applyFocus(current),
  createTab: (cmd) => execute([cmd]),
  createManager: ({ name, dir }) =>
    api.createManagerTab(name, dir).then(
      () => true,
      (e) => {
        showError(e);
        return false;
      },
    ),
});
configureCopyMode({
  pushModal: (fn) => router.pushModal(fn),
  popModal: (t) => router.popModal(t),
  isAppKey: (e) => router.isAppKey(e),
  focusedPane: () => (current ? focusedPaneId(current.workspace) : null),
  prompt,
  toast,
});
configureGame({ isAppKey: (e) => router.isAppKey(e) });
configurePanes({
  syncTargets: (id) => (current ? syncTargets(current.workspace, id) : null),
  send: sendCmd,
  onFocus: setFocus,
  report: showError,
  keyFilter: (paneId, ev) => router.termKeyFilter(paneId, ev),
  onBell,
  openPath: (paneId, path) => openPathSplit(paneId, path),
  // Applet panes (Task 10): the inbox view replaces the xterm. Its keys are handled on the
  // applet element (bubble phase), so the router's app chords always win.
  // Document tabs (Task 14) mount the markdown viewer the same way; the memo (below the inbox)
  // renders MEMO.md's body with the same pipeline; the "작업 상태" tab is the dashboard; the todo
  // cards (between the inbox and the memo) are view-only.
  mountApplet: (kind, paneId, model) =>
    kind === 'inbox'
      ? mountInbox()
      : kind === 'doc'
        ? mountDoc(paneId, model)
        : kind === 'memo'
          ? mountMemo(paneId)
          : kind === 'dashboard' ? mountDashboard(paneId) : kind === 'todo' ? mountTodo(paneId) : null,
});
configureInbox({ toast, confirm, promptText, choose, onOpenFile: openDoc, pickFiles });
configureDocView({ toast, prompt, choose, docFont: stepDocFont });
configureMemo({ render: renderMarkdown, loadImages, confirm, toast, choose });
// Enter / double-click on a dashboard row focuses that pane (a user action, queued like keys)
configureDashboard({ jump: (cmd) => enqueue(() => execute([cmd])), toast });
// The 「결정 N」 list: a row goes to the pane that asked; ✕ clears that question (G1, no rights
// check for the user) — both user actions, queued like keys
configureDecisionPop({
  onFocus: focusAsk,
  onClear: (tabId, id) => enqueue(() => execute([clearAskCommand(tabId, id)])),
  overlayOpen,
});
// Enter on a todo card: focus the inbox applet of that tab and open the item there (a user
// action, queued like keys — the no-auto-focus rule holds)
configureTodo({
  openItem: (itemId, fromPane) => jumpToInboxItem(itemId, fromPane),
  openUrl: (url) => api.docOpenUrl(url).catch(showError),
  toast,
  confirm,
});
// Tab drag & drop (spec 6.6). Errors from MoveTab/SplitGroupWith are toasted by sendCmd.
installDnd($('groups'), {
  getWs: () => (current ? current.workspace : null),
  send: (cmd) => quiet(execute([cmd])),
  refocus: () => {
    if (!overlayOpen()) applyFocus(current);
  },
});
api.onWorkspaceChanged((snap) => {
  render(snap);
  refreshEnv();
});
// Remote (spec §6.5): events missed while disconnected — after a reconnect (same app run) re-read
// the model and let every view re-read its data; pane.js re-attaches the terminals itself.
if (api.isRemote()) {
  api.onReconnect(() => {
    api.snapshot().then(render, showError);
    for (const [name, payload] of reconnectEvents(current && current.workspace)) api.emitLocal(name, payload);
  });
  api.onConnection((s) => {
    remoteConn = s;
    if (current) renderStatus(current);
  });
} else {
  // This PC (spec §9.2): remote access state for the palette and the status bar flag. A backend
  // without remote_* (older build) rejects: stay unknown → no entries, no flag.
  api.on('remote-status', setRemote);
  api.remoteGet().then(setRemote, () => {});
  // the Slack login-QR notice's result after turning remote on (remote.json `slack`)
  api.on('remote-notice', (n) => {
    const t = remoteNoticeToast(n);
    if (t) toast(t.text, t.kind);
  });
}
startClock($('sidebar-clock')); // the sidebar's top: time and date, once a minute (plan 261206_사이드바시계)
api.on('env-changed', refreshEnv);
refreshEnv();
api.on('board-changed', refreshBoard);
refreshBoard();
api.on('inbox-changed', refreshProposals);
refreshProposals();
api.on('inbox-changed', refreshIssues); // only while the sidebar is shown
api.on('todo-changed', refreshTodos);
refreshTodos();
// 집중근무 / 전달 멈춤: re-read on every change (palette or the dispatcher's MCP focus_set)
api.on('focus-changed', () => focusSync.refresh());
focusSync.refresh();
api
  .snapshot()
  .then(render)
  .then(checkMissingDirs, showError);
loadKeybindings();
// settings re-read at runtime (palette, or the dispatcher's MCP config_reload): key settings
// and the config error count may have changed
api.on('config-reloaded', () => {
  loadKeybindings();
  refreshConfigErrors();
});
refreshConfigErrors();
// Re-activating the app window returns DOM focus to the current pane (spec §6.4); an open
// overlay keeps it.
window.addEventListener('focus', () => {
  if (!overlayOpen()) applyFocus(current);
  // A bell that arrived while the window was unfocused flagged the focused pane; seeing it
  // again clears it (SetFocus on the already focused pane; focus does not move).
  // Everything is re-evaluated when the queued job runs: earlier key commands may have moved focus.
  enqueue(() => {
    if (overlayOpen()) return undefined;
    const ws = current && current.workspace;
    const id = ws && focusedPaneId(ws);
    if (!id || !ws.panes[id] || !ws.panes[id].attention) return undefined;
    const r = currentRef(ws);
    return execute([{ type: 'setFocus', group: r.group, tab: r.tab, pane: r.pane }]);
  });
});

// App close (spec §8): the window never closes by itself; ask when agents are running, then
// app_exit (save → kill all panes → exit). A failed lookup falls back to asking (safe side).
const closeState = { busy: false };
const closeWin = globalThis.__TAURI__ && globalThis.__TAURI__.window;
if (closeWin) {
  closeWin.getCurrentWindow().onCloseRequested((e) => {
    e.preventDefault();
    if (closeState.busy) return undefined; // dialog already open: ignore repeats
    closeOverlays();
    return closeFlow(closeState, {
      runningCount: () => api.runningCount().catch(() => 1),
      confirm,
      exit: () => api.appExit(),
    }).catch(showError);
  });
}
