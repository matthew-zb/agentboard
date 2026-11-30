// Pure helpers for the remote browser and this PC's remote indicator (remote spec §9.3, §10).

/** Font size (px, one decimal) at which the host's columns fit `hostWidth` (spec §10.1). */
export function fitFontSize({ fontSize, screenWidth, hostWidth, base = 14, min = 9 }) {
  if (!screenWidth || !hostWidth) return fontSize || base;
  const want = (fontSize * hostWidth) / screenWidth;
  return Math.max(min, Math.min(base, Math.floor(want * 10) / 10));
}

export function connectionFlag(state) {
  return state === 'open' ? null : '원격 연결 끊김 — 다시 연결 중';
}

const REFRESH = ['inbox-changed', 'todo-changed', 'board-changed', 'env-changed', 'focus-changed', 'config-reloaded'];

/** Applets that re-read their file on `doc-changed {paneId}` (docview.js, memo.js). */
const DOC_APPLETS = new Set(['doc', 'memo']);

/**
 * Events to deliver to ourselves after a reconnect so every view re-reads (spec §6.5). Pane kind
 * as serialized by workspace.rs `PaneKind` (`{type: 'applet', kind}`), the same test as
 * pane.js `isApplet` / `isDoc`.
 */
export function reconnectEvents(ws) {
  const out = REFRESH.map((n) => [n, null]);
  for (const p of Object.values((ws && ws.panes) || {})) {
    const k = p.kind && p.kind.type === 'applet' ? p.kind.kind : null;
    if (DOC_APPLETS.has(k)) out.push(['doc-changed', { paneId: p.id }]);
  }
  return out;
}
