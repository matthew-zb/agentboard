// Thin wrappers over the Tauri global API — or, in a remote browser (no __TAURI__), over the
// WebSocket transport (remote spec §7). No top-level window access (importable in Node).
import { createWsTransport } from './transport.js';

const tauri = () => globalThis.__TAURI__;
export const REMOTE_DENIED = '원격에서는 할 수 없는 동작입니다';
export const UPLOAD_MAX = 26_214_400;

let transport = null;
export function _setTransportForTest(t) {
  transport = t;
}
function remote() {
  if (!transport) transport = createWsTransport({ url: wsUrl(globalThis.location) });
  return transport;
}

/** True in a browser reached through the remote server (no Tauri). */
export function isRemote() {
  return !tauri();
}

export function wsUrl(loc) {
  return `${loc.protocol === 'https:' ? 'wss' : 'ws'}://${loc.host}/ws`;
}

export function toBytes(v) {
  if (v instanceof Uint8Array) return v;
  if (v instanceof ArrayBuffer) return new Uint8Array(v);
  if (Array.isArray(v)) return Uint8Array.from(v);
  return new Uint8Array(0);
}

/**
 * Subscribe to a pane's output. Live bytes arrive through onBytes(Uint8Array) as raw
 * binary; resolves with the snapshot (Uint8Array) taken atomically with the subscription.
 * Live chunks may be delivered before this promise resolves; the caller must buffer them.
 */
export async function attach(paneId, onBytes) {
  if (!tauri()) return remote().attach(paneId, onBytes); // SNAP frame first, then OUT (spec §6.4)
  const { invoke, Channel } = tauri().core;
  const channel = new Channel();
  channel.onmessage = (msg) => onBytes(toBytes(msg));
  const snap = await invoke('pty_attach', { pane: paneId, channel });
  return toBytes(snap);
}

/** User input (keys, paste, IME): `pty_write`, counted as the user's typing (R4). */
export function write(paneId, str) {
  if (!tauri()) return remote().write(paneId, str); // IN frame
  return tauri().core.invoke('pty_write', { pane: paneId, data: str });
}

/**
 * Terminal replies and xterm binary data: raw bytes (0–255) through `pty_write_raw`, not counted
 * as user input. Sent as a plain number array (a Uint8Array inside the args object would be
 * JSON-serialized as an object, not an array).
 */
export function writeRaw(paneId, bytes) {
  if (!tauri()) return remote().writeRaw(paneId, bytes); // RAW frame
  return tauri().core.invoke('pty_write_raw', { pane: paneId, bytes: Array.from(bytes) });
}

export function resize(paneId, cols, rows) {
  if (!tauri()) return Promise.resolve(); // remote draws at this PC's window size (spec §10.1)
  return tauri().core.invoke('pty_resize', { pane: paneId, cols, rows });
}

// Remote: args are always an object ({} when none) — the server contract (spec §6.2).
const invoke = (name, args) => (tauri() ? tauri().core.invoke(name, args) : remote().invoke(name, args ?? {}));

/**
 * Version gate (R16): snapshots are emitted from several backend threads and may arrive out
 * of order. `accept(snap)` is true only for a version greater than the last accepted one.
 * Pure — no Tauri access — so it is unit-testable.
 */
export function makeVersionGate() {
  let last = 0;
  return {
    accept(snap) {
      if (!snap || typeof snap.version !== 'number' || snap.version <= last) return false;
      last = snap.version;
      return true;
    },
    get last() {
      return last;
    },
  };
}

// Module-wide last-seen snapshot version shared by send/snapshot/onWorkspaceChanged.
const gate = makeVersionGate();

/**
 * Apply a WsCommand (`{type: 'splitPane', ...}`). Resolves to the Snapshot
 * `{workspace, errors, version}` it produced, or `null` when a newer snapshot was already
 * delivered (the caller then already has newer state). Rejects with the Korean error.
 */
export async function send(cmd) {
  const snap = await invoke('ws_command', { cmd });
  return gate.accept(snap) ? snap : null;
}

/** Current Snapshot `{workspace, errors, version}` (always returned; also advances the gate). */
export async function snapshot() {
  const snap = await invoke('ws_snapshot');
  gate.accept(snap);
  return snap;
}

/**
 * Called with a Snapshot after every model or pane status change, skipping snapshots older
 * than the last delivered one; resolves to an unlisten fn.
 */
export function onWorkspaceChanged(fn) {
  return on('workspace-changed', (snap) => {
    if (gate.accept(snap)) fn(snap);
  });
}

/** Config error lines (`파일:줄:열 — 원인`), job object problems included. */
export function configErrors() {
  return invoke('config_errors');
}

/**
 * Re-read config.json, templates, profiles and keybindings without restarting any pane; role tabs
 * that are in config but not on screen are started. Resolves `{added, keptMissing,
 * promptsUpdated}`; rejects with the validation error lines (nothing changed). The backend then
 * emits `config-reloaded` (also after the dispatcher's MCP `config_reload`).
 */
export function configReload() {
  return invoke('config_reload');
}

/** Action → key string map from keybindings.json (defaults merged). */
export function keybindings() {
  return invoke('get_keybindings');
}

/** Keys the pane's agent profile wants delivered to the PTY instead of the app. */
export function passthrough(paneId) {
  return invoke('get_passthrough', { pane: paneId });
}

/** Directory names under workspaceRoot (no dot-dirs), sorted. */
export function listDirs() {
  return invoke('list_workspace_dirs');
}

/** Create `workspaceRoot/<name>`; rejects with a Korean message. */
export function createDir(name) {
  return invoke('create_workspace_dir', { name });
}

export function listTemplates() {
  return invoke('list_templates');
}

/** `config.json` defaultTemplate name. */
export function defaultTemplate() {
  return invoke('default_template');
}

/** `[[tabId, dir], ...]` for tabs whose working folder does not exist. */
export function missingDirs() {
  return invoke('missing_dirs');
}

/** Listen to a backend event; resolves to an unlisten function. */
export function on(event, fn) {
  if (!tauri()) return remote().listen(event, fn); // WS `event` frames call fn(payload)
  return tauri().event.listen(event, (e) => fn(e.payload));
}

/** Remote only: after a reconnect (same app run). Tauri: never. Returns an off function. */
export function onReconnect(fn) {
  return tauri() ? () => {} : remote().onReconnect(fn);
}

/** Remote only: 'connecting' | 'open' | 'closed'. Tauri: never called. */
export function onConnection(fn) {
  return tauri() ? () => {} : remote().onState(fn);
}

/** Deliver an event to this page's own listeners (remote reconnect refresh). */
export function emitLocal(name, payload) {
  if (!tauri()) remote().emitLocal(name, payload);
}

/** Write text to the system clipboard (clipboard-manager plugin; remote: the browser's). */
export function writeClipboardText(text) {
  if (!tauri()) return globalThis.navigator.clipboard.writeText(text);
  return tauri().clipboardManager.writeText(text);
}

/** Clipboard text, '' when empty / not text (remote: also when the browser refuses). */
export async function readClipboardText() {
  if (!tauri()) return globalThis.navigator.clipboard.readText().then((t) => (typeof t === 'string' ? t : ''), () => '');
  const t = await tauri().clipboardManager.readText();
  return typeof t === 'string' ? t : '';
}

export const FULLSCREEN_UNSUPPORTED = '이 브라우저에서는 전체화면을 쓸 수 없습니다';
export const FULLSCREEN_REFUSED = '브라우저가 전체화면을 허락하지 않았습니다';

/** Fullscreen (status bar ⛶ / F11): this PC = the Tauri window, remote = the browser's Fullscreen API. Client side only (no RPC). */
export async function isFullscreen() {
  const w = tauri() && tauri().window;
  if (w) return w.getCurrentWindow().isFullscreen();
  return !!globalThis.document?.fullscreenElement;
}

/** Toggle fullscreen; resolves to the state after the change. */
export async function fullscreenToggle() {
  const w = tauri() && tauri().window;
  if (w) {
    const win = w.getCurrentWindow();
    const next = !(await win.isFullscreen());
    await win.setFullscreen(next);
    return next;
  }
  const d = globalThis.document;
  if (d.fullscreenElement) {
    await d.exitFullscreen();
    return false;
  }
  // iPhone Safari has no Fullscreen API for pages
  if (typeof d.documentElement.requestFullscreen !== 'function') throw new Error(FULLSCREEN_UNSUPPORTED);
  try {
    await d.documentElement.requestFullscreen();
  } catch (_) {
    throw new Error(FULLSCREEN_REFUSED); // the browser's own text ("not granted") says little
  }
  return true;
}

export function runningCount() {
  return invoke('running_count');
}

export function appExit() {
  if (!tauri()) return Promise.reject(REMOTE_DENIED);
  return invoke('app_exit');
}

// ---------------------------------------------------------------- inbox (Task 6 / Task 10)

/** `{version, items}`: every item (done ones too with `showDone`), newest first. */
export function inboxList(showDone) {
  return invoke('inbox_list', { showDone: !!showDone });
}

// ---------------------------------------------------------------- 작업 상태 (dashboard)

/** `{panes: {[paneId]: {idle, lastPrompt, lastReply, contextTokens, updatedAt}}, nightly:
 * {lastRun, phase, pending, held}}` — session state from hooks; `board-changed` says when to re-read. */
export function boardStatus() {
  return invoke('board_status');
}

/** This PC's terminal theme (`'dark'` | `'light'`) for the Claude panes the app starts from now on
 * (plan 261202 §5). This PC only: a remote client is refused (its theme is its own). */
export function termThemeSet(theme) {
  return invoke('term_theme_set', { theme });
}

export function inboxMarkRead(id) {
  return invoke('inbox_mark_read', { id });
}

/** 읽음 off again (Space on a read item): the item is shown bold. */
export function inboxMarkUnread(id) {
  return invoke('inbox_mark_unread', { id });
}

/** close_proposed → done; resolves to a Korean warning (string) when the Manager was not told, else null. */
export function inboxConfirmDone(id) {
  return invoke('inbox_confirm_done', { id });
}

/** Delete an item (its record removed for good, 12-02); resolves to Korean warnings (string[]) — the deletion stands. */
export function inboxDelete(id) {
  return invoke('inbox_delete', { id });
}

/** Copy files into the item's issue `input|output`; resolves `{files: string[], warning: string|null}`. */
export function inboxAddFiles(id, paths, target) {
  if (!tauri()) return Promise.reject(REMOTE_DENIED); // remote: inboxUpload
  return invoke('inbox_add_files', { id, paths, target });
}

/** Remote 「자료 저장」 (spec §10.3): one file → the item's issue `input|output`. */
export async function inboxUpload(id, file, target, fetchImpl = globalThis.fetch) {
  if (file.size > UPLOAD_MAX) throw `파일이 너무 큽니다(최대 25MB): ${file.name}`;
  const res = await fetchImpl('/upload', {
    method: 'POST',
    credentials: 'same-origin',
    headers: {
      'Content-Type': 'application/octet-stream',
      'X-AB-Item': id,
      'X-AB-Target': target,
      'X-AB-Name': encodeURIComponent(file.name),
    },
    body: await file.arrayBuffer(),
  });
  const body = await res.json().catch(() => ({}));
  if (!res.ok) throw body.error || `업로드 실패(${res.status})`;
  return body;
}

/** 인박스 「할일로 (i)」: ask the dispatcher to add a todo for item `id` (`title` '' = item title). */
export function inboxTodoRequest(id, title, text) {
  return invoke('inbox_todo_request', { id, title, text });
}

// ---------------------------------------------------------------- 할일 (todo applet)

/** 할일 목록 `{version, todos}` (array order = priority, done ones included). */
export function todoList() {
  return invoke('todo_list');
}

/**
 * The user changes a todo from the 할일 applet: `action` = 'start' (대기 → 진행, 보류 → 재개)
 * | 'hold' | 'done' — the dispatcher's todo_* rules and notices. Resolves to `{warning, resumed}`:
 * `warning` = why the owner Manager could not be told (the change stands) or null, `resumed` = the
 * id of the held todo that went 진행 by itself because the 진행 one was finished (자동 재개) or
 * null; rejects with the refusal.
 */
export function todoChange(id, action) {
  return invoke('todo_change', { id, action });
}

/** Ask (via the dispatcher) the owner Manager to create an issue for the item. */
export function inboxRequestIssue(id) {
  return invoke('inbox_request_issue', { id });
}

/** `{input, output}` file lists (`{name, path, isMd}`) of the item's issue folder. */
export function inboxIssueFiles(id) {
  return invoke('inbox_issue_files', { id });
}

// ---------------------------------------------------------------- sidebar issues (plan 261206 사이드바이슈표시)

/**
 * `{[tabId]: {open, hold}}`: ⏳ / ⏸ rows of each tab's issues/README.md list — only tabs whose
 * README could be read (none, a link, over 1 MiB or not UTF-8 → not listed).
 */
export function issueCounts() {
  return invoke('issue_counts');
}

/**
 * Tab `tabId`'s issue list in README order, ✅ included: `[{id, title, status, state}]`, `id` = the
 * folder name, `state` = 'open' | 'hold' | 'done' | 'other'. Rejects with a Korean message.
 */
export function issueList(tabId) {
  return invoke('issue_list', { tabId });
}

/**
 * What the preview can show of issue `id` in tab `tabId`: `{readme, files: [{path, sub}]}` —
 * `readme` = issues/README.md, `files` = md · txt · images, 03.산출물 (newest first) → 02.회의 →
 * 01.입수자료, at most 50 (absolute paths).
 */
export function issueViewFiles(tabId, id) {
  return invoke('issue_view_files', { tabId, id });
}

// ---------------------------------------------------------------- document tabs (Task 14)

/** `{text, mtime, rel, path, root}`; the backend validates `path` on every call. */
export function docRead(path) {
  return invoke('doc_read', { path });
}

/**
 * The 「문서 열기」 list for tab `tab` (the focused one): `{items: [{rel, kind, from}], partial,
 * stopped}` — open → recent → the tab's folder → workspaceRoot; md / txt, at most 5,000.
 */
export function docList(tab = null) {
  return invoke('doc_list', { tab });
}

/**
 * 「문서 열기」 path input: `{open: {path, rel, kind} | null, text, names: [{name, dir}]}` — the
 * typed text as a document to open, and its last segment completed (Tab).
 */
export function docComplete(tab, text) {
  return invoke('doc_complete', { tab, text });
}

/**
 * Which `cands` (paths written in pane `paneId`'s terminal) the preview can show: same order,
 * `{path, rel, kind: 'md'|'txt'|'image'}` or null (refused, missing or outside the root alike).
 */
export function pathProbe(paneId, cands) {
  return invoke('path_probe', { paneId, cands });
}

/** Poll the document shown in `paneId` (1 s); a change emits `doc-changed {paneId}`. */
export function docWatch(paneId, path) {
  return invoke('doc_watch', { paneId, path });
}

export function docUnwatch(paneId) {
  return invoke('doc_unwatch', { paneId });
}

/** http(s) only, opened in the system browser by the backend (remote: in this browser — never on
 * the PC). */
export function docOpenUrl(url) {
  if (!tauri()) {
    if (!/^https?:\/\//i.test(url)) return Promise.reject('열 수 없는 주소입니다');
    globalThis.open(url, '_blank', 'noopener,noreferrer');
    return Promise.resolve();
  }
  return invoke('doc_open_url', { url });
}

/** A document image (`src` as written in document `doc`) as a data: URL; validated in Rust. */
export function docImage(doc, src) {
  return invoke('doc_image', { doc, src });
}

/** The picture of a preview pane (`path` absolute or root-relative): `{url, rel, path}`, `url` a data: URL; validated in Rust. */
export function viewImage(path) {
  return invoke('view_image', { path });
}

// ---------------------------------------------------------------- memo (next to the dispatcher)

/** `{path, text}` of workspaceRoot/MEMO.md (created from the default header when missing); `path`
 * is root-relative ("MEMO.md") for docWatch. An external change is backed up by the backend. */
export function memoRead() {
  return invoke('memo_read');
}

/** Write the whole MEMO.md `text` (header + body, joined by memo-logic.js); the previous content
 * goes to `.agentboard/memo.bak` first. */
export function memoSave(text) {
  return invoke('memo_save', { text });
}

/** `{vi}` — config.json "memo": {"vi": true} turns vi editing on (memo spec §8 V3 b; default false). */
export function memoSettings() {
  return invoke('memo_settings');
}

// ---------------------------------------------------------------- 집중근무 / 전달 멈춤 (focus-mode spec)

/** `{mode: 'normal'|'hold'|'focus', since}` — `since` is RFC 3339 like inbox `created`, null in
 * the normal mode. A change (palette or the dispatcher's MCP focus_set) emits `focus-changed`. */
export function focusGet() {
  return invoke('focus_get');
}

/** Switch the mode (the same switch as the dispatcher's MCP focus_set); resolves the new status,
 * rejects with a Korean message. The same mode again changes nothing (no event). */
export function focusSet(mode) {
  return invoke('focus_set', { mode });
}

// ---------------------------------------------------------------- startup / environment (Task 12)

/** Environment check items (cached; null until the first check after start finished). */
export function envStatus() {
  return invoke('env_status');
}

/** Whether AgentBoard starts at login. */
export function autostartGet() {
  return invoke('autostart_get');
}

/** Turn starting at login on/off; resolves to the new state. */
export function autostartSet(on) {
  if (!tauri()) return Promise.reject(REMOTE_DENIED);
  return invoke('autostart_set', { on: !!on });
}

/** New-tab wizard "Manager": tab + config.json entry (same path as MCP create_manager_tab). */
export function createManagerTab(name, dir) {
  return invoke('create_manager_tab', { name, dir });
}

// ---------------------------------------------------------------- 원격 접속 (이 PC 창 전용)

/** `RemoteStatus` (spec §9.2). */
export function remoteGet() {
  return invoke('remote_get');
}
export function remoteSet(on) {
  return invoke('remote_set', { on: !!on });
}
/** `remote.json` `startOn` (turn remote on when the app starts) → `RemoteStatus`. Remote: denied by the server. */
export function remoteStartOnSet(on) {
  return invoke('remote_start_on_set', { on: !!on });
}
export function remoteToken() {
  return invoke('remote_token');
}
/** Recent input/command record (plan/261204 §4.5): newest first, time·source·pane only. Read-only, remote allowed. */
export function remoteInputLog() {
  return invoke('remote_input_log');
}
export function remoteTokenReset() {
  return invoke('remote_token_reset');
}
