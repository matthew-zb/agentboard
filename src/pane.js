// xterm instances per PaneId: created once, reused (DOM moved, never recreated) until the pane
// disappears from the snapshot. Header, attach/re-attach, fit + pty_resize, restart on Enter.
// No top-level DOM access: the pure helpers are unit-tested in Node.
import { Terminal } from './vendor/xterm.mjs';
import { FitAddon } from './vendor/addon-fit.mjs';
import { Unicode11Addon } from './vendor/addon-unicode11.mjs';
import { SearchAddon } from './vendor/addon-search.mjs';
import { WebglAddon } from './vendor/addon-webgl.mjs';
import * as api from './api.js';
import { remoteFontSize } from './remote-logic.js';
import { FONT_DEFAULT, terminalColors, terminalContrast, claudeThemeMark } from './ui-prefs-logic.js';
import { paneActivity } from './status-logic.js';
import { registerPathLinks } from './pathlink.js';
import { setIcon } from './icons.js';

// ---------------------------------------------------------------- pure helpers

/**
 * Process state mark (shells, applets): nothing while running (a shell does not know busy/idle,
 * and ● means 「동작 중」 for agent panes), ✕ code when exited, ◌ starting, ✕ 실패 failed.
 */
export function statusSymbol(pane) {
  const s = (pane && pane.status) || {};
  switch (s.state) {
    case 'running':
      return { symbol: '', label: '', title: '실행 중', cls: 'running' };
    case 'exited':
      return { symbol: '✕', label: `✕ ${s.code}`, title: `종료됨 (코드 ${s.code})`, cls: 'exited' };
    case 'starting':
      return { symbol: '◌', label: '◌', title: '시작 중', cls: 'starting' };
    case 'failed':
      return { symbol: '✕', label: '✕ 실패', title: s.message ? `실행 실패: ${s.message}` : '실행 실패', cls: 'failed' };
    default:
      return { symbol: '?', label: '?', title: '알 수 없는 상태', cls: 'unknown' };
  }
}

/**
 * The mark of a pane `{symbol, label, title, cls}` from its activity (status-logic paneActivity,
 * null for shells and applets): ⚠ ? ◌ ● ○ as they are, ✕ with the exit code / 실패 of the
 * process (`label`); without an activity, the process state (statusSymbol). `cls` = `act st-…`
 * for an activity (theme colors in style.css), the statusSymbol class otherwise.
 */
export function activityMark(act, pane) {
  if (!act) return statusSymbol(pane);
  return { symbol: act.sym, label: act.cls === 'off' ? statusSymbol(pane).label : act.sym, title: act.title, cls: `act st-${act.cls}` };
}

/** activityMark of a pane with its board_status entry (null when the board has none). */
export function paneMark(pane, entry, nowMs = Date.now()) {
  return activityMark(paneActivity(pane, entry, nowMs), pane);
}

/** Tooltip for ⚠, or null when the pane needs no attention. */
export function warnTitle(pane) {
  const parts = [];
  if (pane.attention) parts.push(pane.attentionReason ? `주의: ${pane.attentionReason}` : '주의: 이 창에서 알림(벨)이 왔습니다');
  if (pane.promptWarning) parts.push('프롬프트 경고: 준비 신호를 감지하지 못해 시간 초과 후 프롬프트를 넣었습니다');
  return parts.length ? parts.join('\n') : null;
}

/** Exited or failed: shows "Enter: 재시작" and Enter restarts. */
export function isDead(pane) {
  const st = pane && pane.status && pane.status.state;
  return st === 'exited' || st === 'failed';
}

/**
 * What to do with the PTY subscription when a pane's status is seen.
 * - never attached + running/exited → 'attach' (exited still has its ring buffer)
 * - attached + running, coming from another state or after a local restart → 'reattach'
 *   (a restarted process has a fresh ring and the old channel is gone)
 * - attached + exited right after a restart (starting → exited, or marked) → 'reattach': the new
 *   process died before it was seen running; its output is only in the fresh ring
 * - otherwise 'none' (starting: no process yet; failed: nothing to show)
 */
export function attachAction(prevState, state, attached, restartMarked) {
  if (state === 'running') {
    if (!attached) return 'attach';
    if (restartMarked || prevState !== 'running') return 'reattach';
    return 'none';
  }
  if (state === 'exited') {
    if (!attached) return 'attach';
    if (restartMarked || prevState === 'starting') return 'reattach';
  }
  return 'none';
}

/**
 * Whether a local restart mark survives this status. It is consumed by any (re)attach and
 * dropped when the restart ends in a terminal state (exited/failed) without one.
 */
export function keepRestartMark(state, action, marked) {
  return !!marked && action === 'none' && state !== 'failed' && state !== 'exited';
}

/**
 * Applet pane (`kind: {type: 'applet', kind}`): an app screen, not a terminal — no xterm, no
 * process, no input. Panes without `kind` (phase-1 snapshots) are terminals.
 */
export function isApplet(pane) {
  return !!(pane && pane.kind && pane.kind.type === 'applet');
}

const APPLET_LABELS = { inbox: '인박스 (준비 중)', doc: '문서 (준비 중)', memo: '메모 (준비 중)', dashboard: '작업 상태 (준비 중)', todo: '할일 (준비 중)' };

/** Document tab pane (`kind: {type: 'applet', kind: 'doc'}`, Task 14). */
export function isDoc(pane) {
  return isApplet(pane) && pane.kind.kind === 'doc';
}

/** Placeholder text for an applet until its real view exists. */
export function appletLabel(pane) {
  const k = pane && pane.kind && pane.kind.kind;
  return APPLET_LABELS[k] || `애플릿 '${k}' (준비 중)`;
}

/** Header buttons of a pane: applets have nothing to restart. */
export function headerButtons(pane) {
  return isApplet(pane) ? ['close'] : ['restart', 'close'];
}

/** Known pane ids that are no longer in the snapshot's `panes` map. */
export function staleIds(knownIds, panes) {
  return [...knownIds].filter((id) => !Object.prototype.hasOwnProperty.call(panes, id));
}

/** pty_resize only when cols/rows actually change. */
export function sizeChanged(last, cols, rows) {
  return !last || last.cols !== cols || last.rows !== rows;
}

/**
 * Sync input (spec 6.3): panes that receive what is typed in `paneId`. null when the pane's tab
 * has sync off (normal single-pane path); otherwise every Running pane of the tab, each once.
 */
export function syncTargets(ws, paneId) {
  const p = ws && ws.panes && ws.panes[paneId];
  const tab = p && ws.tabs && ws.tabs[p.tab];
  if (!tab || !tab.syncInput) return null;
  return Object.values(ws.panes)
    .filter((q) => q.tab === p.tab && !isApplet(q) && q.status && q.status.state === 'running')
    .map((q) => q.id);
}

const REPLY_PATTERNS = [
  /^\x1b\[\??\d+;\d+R$/, // CPR
  /^\x1b\[[?>]\d*(;\d+)*c$/, // DA1 / DA2
  /^\x1b\[[IO]$/, // focus in/out (DECSET 1004)
  /^\x1b\[<\d+;\d+;\d+[Mm]$/, // SGR mouse
  /^\x1b\[M[\s\S]{3}$/, // X10 mouse
  /^\x1b[\]P][\s\S]*(\x07|\x1b\\)$/, // OSC / DCS responses
  /^\x1b\[\??\d*n$/, // DSR status
  /^\x1b\[\??\d+(;\d+)*\$y$/, // DECRPM
  /^\x1b\[\d+(;\d+)+t$/, // window-size reports
];

/** True when `data` (from term.onData) is xterm's own answer/report, not user input. */
export function isTerminalReply(data) {
  return typeof data === 'string' && data.startsWith('\x1b') && REPLY_PATTERNS.some((r) => r.test(data));
}

/**
 * Panes to write `data` typed/pasted in `sourceId` to. Terminal replies go to the source only;
 * user input also goes to the other `targets` (each once) unless they are not live
 * (`suppressInput`), in copy mode (`inputBlocked`) or missing. `entryOf(id) -> entry|undefined`.
 */
export function fanoutIds(sourceId, targets, data, entryOf) {
  if (!targets || !targets.length || isTerminalReply(data)) return [sourceId];
  const out = [sourceId];
  for (const t of new Set(targets)) {
    if (t === sourceId) continue;
    const te = entryOf(t);
    if (te && !te.suppressInput && !te.inputBlocked) out.push(t);
  }
  return out;
}

/** UTF-8 bytes of a string (terminal replies from term.onData). */
export const utf8Bytes = (s) => Array.from(new TextEncoder().encode(s));

/** xterm onBinary data (one char per byte, 0–255) as bytes — not UTF-8 encoded. */
export const binaryBytes = (s) => Array.from(s, (c) => c.charCodeAt(0) & 0xff);

/**
 * Deliver what term.onData produced in `sourceId`. Terminal replies (focus reports, mouse
 * reports, CPR, DA, …) go as raw bytes to the source pane only — `io.writeRaw`, not counted as
 * the user's typing (R4, R21). User input goes through `io.write` to the source and every
 * eligible sync target (`fanoutIds`). `io = {write(id, str), writeRaw(id, bytes)}`.
 */
export function routeInput(sourceId, targets, data, entryOf, io) {
  if (isTerminalReply(data)) {
    io.writeRaw(sourceId, utf8Bytes(data));
    return;
  }
  for (const t of fanoutIds(sourceId, targets, data, entryOf)) io.write(t, data);
}

/** xterm onBinary data (e.g. X10 mouse reports): raw bytes to the source pane only. */
export function routeBinary(sourceId, data, io) {
  io.writeRaw(sourceId, binaryBytes(data));
}

// ---------------------------------------------------------------- runtime

const entries = new Map();

/** Status bar settings (plan/261202_상태바버튼): terminal font px and xterm colors for every pane. */
let termFont = FONT_DEFAULT;
let termColors = terminalColors('dark');
/** Terminal theme, and the Claude theme each pane started with (board claudeThemes): its contrast. */
let termTheme = 'dark';
let claudeThemes = {};

/** Terminal font for every pane (this PC: refit → pty_resize when cols/rows change; remote: refit). */
export function setTermFontSize(px) {
  termFont = px;
  for (const e of entries.values()) {
    if (!e.term) continue;
    if (!api.isRemote()) e.term.options.fontSize = px;
    if (e.visible) scheduleFit(e);
  }
}

/** xterm colors of terminal theme `theme` for every pane (plan §5: the terminal follows the theme). */
export function setTermColors(colors, theme = 'dark') {
  termColors = colors;
  termTheme = theme;
  for (const [id, e] of entries) {
    if (e.term) e.term.options.theme = colors;
    applyContrast(id, e);
  }
}

/** The board's `claudeThemes` ({pane: 'dark' | 'light'}): a Claude pane keeps the theme it started with. */
export function setClaudeThemes(map) {
  claudeThemes = map && typeof map === 'object' ? map : {};
  for (const [id, e] of entries) applyContrast(id, e);
}

function applyContrast(id, e) {
  if (!e.term) return;
  const ratio = terminalContrast(termTheme, claudeThemes[id]);
  if (e.term.options.minimumContrastRatio !== ratio) e.term.options.minimumContrastRatio = ratio;
}
let hooks = {
  send: (cmd) => api.send(cmd),
  onFocus: () => {},
  report: (e) => console.error('[agentboard]', e),
  keyFilter: () => true,
  syncTargets: () => null,
  onBell: () => {},
  mountApplet: () => null,
  openPath: () => {},
};
let remoteWired = false; // remote: pty-size / reconnect listeners registered (once per page)

/**
 * Wire the module to the app: `send(cmd)` (renders its result), `onFocus(group, tab, pane)`
 * (pane clicked while not focused), `report(error)` (status bar message),
 * `keyFilter(paneId, KeyboardEvent) -> bool` (xterm attachCustomKeyEventHandler: false = an app
 * shortcut, xterm must not process it), `syncTargets(paneId) -> paneId[] | null` (sync input), `onBell(paneId)` (terminal bell in a live pane),
 * `mountApplet(kind, paneId, model) -> {el, focus(), dispose(), sync?(model)} | null` (applet view; null keeps the placeholder),
 * `openPath(paneId, path)` (a Ctrl+clicked path in a terminal → the preview pane).
 */
export function configurePanes(h) {
  hooks = { ...hooks, ...h };
  if (api.isRemote() && !remoteWired) {
    remoteWired = true;
    wireRemote();
  }
}

// Remote browser only (remote spec §10.1, §6.5) — registered once per page, never in Tauri.
function wireRemote() {
  // The host PTY size: sent before every attach's snapshot and after the PC window resized it.
  api.on('pty-size', ({ pane, cols, rows }) => {
    const e = entries.get(pane);
    if (!e || !e.term) return;
    e.remoteSize = { cols, rows };
    applyRemoteSize(e); // also while hidden: the snapshot that follows is drawn at these columns
    fitRemote(e);
  });
  // Same app run after a drop: subscriptions are gone, so attach again (fresh snapshot).
  api.onReconnect(() => {
    for (const e of entries.values()) if (e.term && e.attachState !== 'none') attach(e, true);
  });
}

function parking() {
  return document.getElementById('parking') || document.body;
}

function div(cls) {
  const el = document.createElement('div');
  el.className = cls;
  return el;
}

/**
 * The pane's entry `{id, el, term, search, ...}`; created on first use (parked in `#parking`
 * until placed). Attach happens in syncPane once the status allows it (a `starting` pane has no
 * process to attach to yet).
 */
export function getPane(paneId, model) {
  let e = entries.get(paneId);
  if (!e) {
    e = isApplet(model) ? createAppletEntry(paneId, model) : createEntry(paneId);
    entries.set(paneId, e);
  }
  return e;
}

/**
 * Entry for an applet pane: same element/header shape as a terminal entry but `term: null`
 * (no xterm, no attach, no input). The view comes from `hooks.mountApplet` (inbox.js) and is
 * mounted exactly once per pane id: the pane element is only moved between `#parking` and the
 * layout (tab switch, maximize, re-render), so the view and its listeners survive; it is
 * disposed with the pane (disposePane). Unknown kinds keep a placeholder.
 */
function createAppletEntry(id, model) {
  const el = div('pane applet');
  el.dataset.pane = id;
  const header = div('pane-header');
  const host = div('applet-host');
  let applet = null;
  try {
    applet = hooks.mountApplet(model && model.kind && model.kind.kind, id, model);
  } catch (err) {
    hooks.report(err);
  }
  if (applet && applet.el) {
    host.appendChild(applet.el);
  } else {
    applet = null;
    const body = div('applet-placeholder');
    body.textContent = appletLabel(model);
    host.appendChild(body);
  }
  el.append(header, host);
  parking().appendChild(el);
  const e = {
    id,
    el,
    header,
    host,
    restartLine: null,
    term: null,
    fitAddon: null,
    search: null,
    model: null,
    ctx: null,
    prevState: null,
    attachState: 'none',
    gen: 0,
    restartMarked: false,
    suppressInput: true, // never a sync-input target
    live: false,
    queue: [],
    lastSize: null,
    visible: false,
    fitQueued: false,
    resizeTimer: null,
    writeFailed: false,
    inputBlocked: false,
    ro: null,
    applet,
  };
  el.tabIndex = -1; // focusable, so pane focus has somewhere to go
  el.addEventListener('mousedown', (ev) => {
    // A click outside the applet view (header, border) would focus the pane element, where
    // applet keys never arrive: keep/put focus on the applet instead (also when already focused).
    if (applet && !applet.el.contains(ev.target)) {
      ev.preventDefault();
      applet.focus();
    }
    if (e.ctx && (!e.ctx.focused || e.ctx.attention)) hooks.onFocus(e.ctx.group, e.ctx.tab, id);
  });
  return e;
}

export function hasPane(paneId) {
  return entries.has(paneId);
}

export function knownPaneIds() {
  return [...entries.keys()];
}

function createEntry(id) {
  const el = div('pane');
  el.dataset.pane = id;
  const header = div('pane-header');
  // Padding lives on .term-host; xterm opens in .term-inner so FitAddon measures the content box.
  const host = div('term-host');
  const inner = div('term-inner');
  host.appendChild(inner);
  const restartLine = div('pane-restart hidden');
  restartLine.textContent = 'Enter: 재시작';
  el.append(header, host, restartLine);
  parking().appendChild(el); // xterm needs a laid-out element to measure the font

  const term = new Terminal({
    scrollback: 10000,
    fontFamily: 'Consolas, "Cascadia Mono", "Malgun Gothic", monospace',
    fontSize: termFont, // remote: the starting size, fitRemote then draws fit + (termFont − 14)
    allowProposedApi: true,
    theme: termColors,
    minimumContrastRatio: terminalContrast(termTheme, claudeThemes[id]),
  });
  const fitAddon = new FitAddon();
  const search = new SearchAddon();
  term.loadAddon(fitAddon);
  term.loadAddon(new Unicode11Addon());
  term.loadAddon(search);
  term.unicode.activeVersion = '11';
  term.open(inner);
  registerPathLinks(term, id, (path) => hooks.openPath(id, path)); // paths in the output → preview
  // App shortcuts never reach xterm (the document capture router already handles them).
  term.attachCustomKeyEventHandler((ev) => hooks.keyFilter(id, ev));
  try {
    const gl = new WebglAddon();
    gl.onContextLoss(() => gl.dispose()); // falls back to the DOM renderer
    term.loadAddon(gl);
  } catch (err) {
    console.warn('WebGL unavailable, using DOM renderer', err);
  }

  const e = {
    id,
    el,
    header,
    host,
    restartLine,
    term,
    fitAddon,
    search,
    model: null,
    ctx: null,
    prevState: null,
    attachState: 'none', // none | pending | ok | error
    gen: 0,
    restartMarked: false,
    // R5: replies to queries inside a replayed snapshot must not reach the live pty.
    suppressInput: true,
    live: false,
    queue: [],
    lastSize: null,
    visible: false,
    fitQueued: false,
    resizeTimer: null,
    writeFailed: false,
    inputBlocked: false, // copy mode: nothing typed/pasted/composed may reach any PTY
    ro: null,
  };

  const toPty = (target, d) => {
    api.write(target, d).catch((err) => {
      const t = entries.get(target);
      if (t && !t.writeFailed) {
        t.writeFailed = true;
        t.term.write(`\r\n\x1b[31m[입력 전달 실패: ${err}]\x1b[0m\r\n`);
      }
    });
  };
  // Terminal replies / binary data: not user input, so a failure is not reported in the pane.
  const io = { write: toPty, writeRaw: (target, bytes) => api.writeRaw(target, bytes).catch(() => {}) };
  const input = (d) => {
    if (e.inputBlocked) return;
    if (isDead(e.model)) {
      if (d === '\r') restartPane(id);
      return;
    }
    if (e.suppressInput) return;
    // Sync input: user input is written once per Running pane of the tab (source included);
    // terminal replies stay with the source pane, as raw bytes that do not count as typing.
    // No echo loop: other panes' onData is not involved.
    routeInput(id, hooks.syncTargets(id), d, (x) => entries.get(x), io);
  };
  // BEL inside the replayed snapshot (not live yet) is history, not a new request.
  term.onBell(() => {
    if (e.live) hooks.onBell(id);
  });
  term.onData(input);
  term.onBinary((d) => {
    if (!e.inputBlocked && !isDead(e.model) && !e.suppressInput) routeBinary(id, d, io);
  });

  el.addEventListener('mousedown', () => {
    if (e.ctx && (!e.ctx.focused || e.ctx.attention)) hooks.onFocus(e.ctx.group, e.ctx.tab, id);
  });

  e.ro = new ResizeObserver(() => scheduleFit(e));
  e.ro.observe(host);
  return e;
}

/** Block/unblock all input of a pane (copy mode); its terminal still renders output. */
export function setInputBlocked(paneId, blocked) {
  const e = entries.get(paneId);
  if (e) e.inputBlocked = !!blocked;
}

/**
 * Paste text into a pane through xterm (bracketed paste when the app enabled it). The resulting
 * onData goes through the normal input path, so sync input fans it out exactly once per pane.
 * Ignored in copy mode.
 */
export function pasteText(paneId, text) {
  const e = entries.get(paneId);
  if (!e || !e.term || e.inputBlocked || !text) return false;
  e.term.paste(text);
  return true;
}

/**
 * Header element for a Pane model: mark (paneMark, `entry` = its board_status entry), name,
 * profile, ⚠, ◐ (its Claude theme is not the terminal theme), ⟳, ✕. The separate ⚠ carries what
 * the mark does not: with an activity mark (the attention is ⚠ / ? there) only the prompt warning;
 * without one, attention and prompt warning.
 */
export function paneHeader(pane, entry = null, nowMs = Date.now()) {
  const h = div('pane-header');
  const st = paneMark(pane, entry, nowMs);
  const status = document.createElement('span');
  status.className = `pane-status ${st.cls}`;
  // the mark's character as an icon (icons.js), the rest (exit code, 실패) as text
  if (st.symbol && st.label.startsWith(st.symbol)) setIcon(status, st.symbol, st.label.slice(st.symbol.length));
  else status.textContent = st.label;
  status.title = st.title;
  const name = document.createElement('span');
  name.className = 'pane-name';
  name.textContent = pane.name;
  const profile = document.createElement('span');
  profile.className = 'pane-profile';
  profile.textContent = isDoc(pane) ? '문서' : isApplet(pane) ? '애플릿' : pane.agent;
  if (isDoc(pane) && pane.docPath) name.title = pane.docPath;
  h.append(status, name, profile);
  const warn = warnTitle(st.cls.startsWith('act ') ? { promptWarning: pane.promptWarning } : pane);
  if (warn) {
    const w = document.createElement('span');
    w.className = 'pane-warn';
    setIcon(w, '⚠');
    w.title = warn;
    h.appendChild(w);
  }
  const spacer = document.createElement('span');
  spacer.className = 'spacer';
  h.appendChild(spacer);
  // ◐: its Claude started with the other theme (plan 261207 A) — not on a remote browser, whose
  // theme is its own: ⟳ there would still start this PC's theme
  const mark = claudeThemeMark(api.isRemote() ? null : claudeThemes[pane.id], termTheme);
  if (mark) {
    const m = document.createElement('span');
    m.className = 'pane-theme-mark';
    m.textContent = mark.text;
    m.title = mark.title;
    h.appendChild(m);
  }
  if (headerButtons(pane).includes('restart')) h.appendChild(button('restart', '⟳', '재시작', () => restartPane(pane.id)));
  h.appendChild(button('close', '✕', '창 닫기', () => run({ type: 'closePane', pane: pane.id })));
  return h;
}

function button(cls, text, title, onClick) {
  const b = document.createElement('button');
  b.className = `pane-btn ${cls}`;
  b.type = 'button';
  b.tabIndex = -1;
  setIcon(b, text, '', cls === 'close' ? { name: 'close' } : {});
  b.title = title;
  b.addEventListener('mousedown', (ev) => {
    ev.preventDefault(); // keep DOM focus in the terminal
    ev.stopPropagation(); // a header button is not a focus click
  });
  b.addEventListener('click', (ev) => {
    ev.stopPropagation();
    onClick();
  });
  return b;
}

function run(cmd) {
  // hooks.send (app sendCmd) already reports a rejected command (toast); don't report it twice.
  return Promise.resolve(hooks.send(cmd)).catch(() => {});
}

/** Send RestartPane; the next `running` status re-attaches to the new process. */
export function restartPane(paneId) {
  const e = entries.get(paneId);
  if (e) e.restartMarked = true;
  // hooks.send (app sendCmd) already reports the error; reporting again would toast it twice.
  return Promise.resolve(hooks.send({ type: 'restartPane', pane: paneId })).catch(() => {
    if (e) e.restartMarked = false;
  });
}

/** Redraw a pane's header for a new board_status entry (board-changed; no snapshot change). */
export function refreshHeader(paneId, entry) {
  const e = entries.get(paneId);
  if (!e || !e.model) return;
  const h = paneHeader(e.model, entry);
  e.header.replaceWith(h);
  e.header = h;
}

/**
 * Apply a Pane model from a snapshot. ctx: `{group, tab, focused, attention, entry}` (focused =
 * the workspace focus chain ends at this pane; a click on a focused pane that shows ⚠ re-sends
 * SetFocus, which clears it; entry = its board_status entry or null, for the header mark).
 * Updates header/classes and attaches when appropriate.
 */
export function syncPane(pane, ctx) {
  const e = getPane(pane.id, pane);
  const prev = e.prevState;
  const state = pane.status && pane.status.state;
  e.model = pane;
  e.ctx = ctx;

  const h = paneHeader(pane, ctx.entry ?? null);
  e.header.replaceWith(h);
  e.header = h;
  e.el.classList.toggle('focused', !!ctx.focused);
  if (!e.term) {
    // applet: no process to attach to, nothing to restart into
    if (e.applet && e.applet.sync) e.applet.sync(pane); // a preview shows a new path
    e.prevState = state;
    return e;
  }
  e.el.classList.toggle('dead', isDead(pane));
  e.restartLine.classList.toggle('hidden', !isDead(pane));

  const action = attachAction(prev, state, e.attachState !== 'none', e.restartMarked);
  e.restartMarked = keepRestartMark(state, action, e.restartMarked);
  if (prev !== state && action === 'none') {
    if (state === 'exited' && e.attachState === 'ok') e.term.write(`\r\n\x1b[90m[프로세스 종료: ${pane.status.code}]\x1b[0m\r\n`);
    if (state === 'failed') e.term.write(`\r\n\x1b[31m[${pane.status.message || '실행 실패'}]\x1b[0m\r\n`);
  }
  if (action !== 'none') attach(e, action === 'reattach');
  e.prevState = state;
  return e;
}

function attach(e, reset) {
  const gen = ++e.gen;
  const { term, id } = e;
  if (reset) term.reset();
  e.restartMarked = false; // any attach consumes a pending restart
  e.attachState = 'pending';
  e.suppressInput = true;
  e.live = false;
  e.queue = [];
  e.lastSize = null; // a new process starts at 80x24: resend our size
  e.writeFailed = false;
  // Live bytes can arrive before the snapshot call resolves: queue until it is written.
  api
    .attach(id, (bytes) => {
      if (gen !== e.gen) return;
      if (e.live) term.write(bytes);
      else e.queue.push(bytes);
    })
    .then((snap) => {
      if (gen !== e.gen) return;
      const finish = () => {
        if (gen !== e.gen) return;
        goLive(e);
        e.attachState = 'ok';
        fitPane(id);
      };
      if (snap.length) term.write(snap, finish);
      else finish();
    })
    .catch((err) => {
      if (gen !== e.gen) return;
      // Never leave the pane silently ignoring input.
      goLive(e);
      e.attachState = 'error';
      term.write(`\r\n\x1b[31m[터미널 연결 실패: ${err}]\x1b[0m\r\n`);
    });
}

function goLive(e) {
  e.suppressInput = false;
  e.live = true;
  for (const b of e.queue) e.term.write(b);
  e.queue = [];
}

/** Mark whether the pane is on screen; hidden panes are moved into `#parking`. */
export function setPaneVisible(paneId, visible) {
  const e = entries.get(paneId);
  if (!e) return;
  e.visible = visible;
  if (!visible) {
    const p = parking();
    if (e.el.parentElement !== p) p.appendChild(e.el);
  }
}

function scheduleFit(e) {
  if (e.fitQueued) return;
  e.fitQueued = true;
  requestAnimationFrame(() => {
    e.fitQueued = false;
    fitPane(e.id);
  });
}

/** Fit the terminal to its container; pty_resize only when cols/rows change. */
export function fitPane(paneId) {
  const e = entries.get(paneId);
  if (!e || !e.term || !e.visible || !e.el.isConnected) return;
  if (e.host.clientWidth < 20 || e.host.clientHeight < 20) return;
  if (api.isRemote()) {
    fitRemote(e); // never FitAddon / pty_resize: the size is this PC's
    return;
  }
  try {
    e.fitAddon.fit();
  } catch (_) {
    return;
  }
  // The xterm refits immediately; pty_resize is debounced so a border drag sends one resize.
  clearTimeout(e.resizeTimer);
  e.resizeTimer = setTimeout(() => sendResize(e), RESIZE_DEBOUNCE_MS);
}

const RESIZE_DEBOUNCE_MS = 100;

/** Remote: the xterm takes the host PTY size (it is never resized from here). */
function applyRemoteSize(e) {
  const size = e.remoteSize;
  if (size && (e.term.cols !== size.cols || e.term.rows !== size.rows)) e.term.resize(size.cols, size.rows);
}

/**
 * Remote: draw at the host PTY size and shrink the font (down to 9px) until the columns fit the
 * pane; what still does not fit scrolls (`.remote .term-host`). spec §10.1. The status bar font
 * setting shifts that fit by (termFont − 14) (remoteFontSize): A+ on a phone scrolls sideways.
 */
function fitRemote(e) {
  if (!e.remoteSize || !e.visible || !e.el.isConnected) return;
  applyRemoteSize(e);
  const inner = e.host.firstElementChild; // .term-inner = the host's content box (no padding)
  const screen = e.el.querySelector('.xterm-screen');
  // Cell widths round to device pixels, so one step may not land exactly: re-measure a few times.
  // Shrinking always applies; growing only by ≥0.5px, so the size does not flicker.
  for (let i = 0; i < 3; i++) {
    const cur = e.term.options.fontSize;
    const next = remoteFontSize({
      fontSize: cur,
      screenWidth: screen ? screen.getBoundingClientRect().width : 0,
      hostWidth: inner ? inner.clientWidth : e.host.clientWidth,
      pref: termFont,
    });
    if (next === cur || (next > cur && next - cur < 0.5)) break;
    e.term.options.fontSize = next;
  }
  queueTextAreaSync(e);
}

/**
 * Remote: put xterm's hidden input textarea (the IME anchor, in `.xterm-helpers`) back at the
 * cursor after a font or size change. xterm 6.0.0 moves it only on cursor moves
 * (`onCursorMove → _syncTextArea`), so after a font shrink it stays at the old x and widens the
 * scroll area until the cursor moves. No public API redoes it: call the private method, guarded
 * (vendor pinned at 6.0.0 — tests/js/remote-xterm.test.mjs fails when that changes). Next frame,
 * once the new cell size is measured; one per pane. Not by clipping `.xterm-helpers`: the IME
 * composition view lives there too.
 */
function queueTextAreaSync(e) {
  if (e.textAreaSyncQueued) return;
  e.textAreaSyncQueued = true;
  requestAnimationFrame(() => {
    e.textAreaSyncQueued = false;
    if (entries.get(e.id) !== e) return; // disposed meanwhile
    try {
      e.term._core?._syncTextArea?.();
    } catch (_) {
      /* a different xterm: the next cursor move puts it back */
    }
  });
}

function sendResize(e) {
  if (entries.get(e.id) !== e) return; // disposed
  const { cols, rows } = e.term;
  const running = e.model && e.model.status && e.model.status.state === 'running';
  if (e.attachState !== 'ok' || !running || !sizeChanged(e.lastSize, cols, rows)) return;
  e.lastSize = { cols, rows };
  api.resize(e.id, cols, rows).catch(() => {
    e.lastSize = null; // retry on the next fit
  });
}

/**
 * Give the pane's terminal DOM focus unless it already has it. An applet always gets its own
 * root focused (a click on the header focuses the pane element, where applet keys never arrive);
 * `applet.focus()` does nothing when focus is already inside the applet.
 */
export function focusPane(paneId) {
  const e = entries.get(paneId);
  if (!e || !e.el.isConnected) return;
  if (e.applet) {
    e.applet.focus();
    return;
  }
  if (e.el.contains(document.activeElement)) return;
  if (e.term) e.term.focus();
  else e.el.focus({ preventScroll: true });
}

/** Called for panes missing from the snapshot. */
export function disposePane(paneId) {
  const e = entries.get(paneId);
  if (!e) return;
  e.gen++; // ignore late attach callbacks
  clearTimeout(e.resizeTimer);
  entries.delete(paneId);
  if (e.ro) e.ro.disconnect();
  try {
    if (e.term) e.term.dispose();
    if (e.applet) e.applet.dispose();
  } catch (_) {
    /* already gone */
  }
  e.el.remove();
}
