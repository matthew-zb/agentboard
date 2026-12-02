// Pure helpers for the remote browser and this PC's remote indicator (remote spec §9.3, §10).

/** Font size (px, one decimal) at which the host's columns fit `hostWidth` (spec §10.1). */
export function fitFontSize({ fontSize, screenWidth, hostWidth, base = 14, min = 9 }) {
  if (!screenWidth || !hostWidth) return fontSize || base;
  const want = (fontSize * hostWidth) / screenWidth;
  return Math.max(min, Math.min(base, Math.floor(want * 10) / 10));
}

/**
 * Remote terminal font with the status bar setting (plan/261202_상태바버튼 1.4): the size that fits
 * (fitFontSize) + (pref − 14), kept in 6..32. `screenWidth` is measured at the size drawn now
 * (`fontSize`, already shifted), so the fit is computed from that pair — width/size is the same at
 * any size, so the earlier shift cancels out and repeated measuring returns the same value (no
 * drift back to the unshifted fit). Not measured yet → base 14 + shift.
 */
export function remoteFontSize({ fontSize, screenWidth, hostWidth, pref = 14 }) {
  const shift = (Number.isFinite(pref) ? pref : 14) - 14;
  const fitted = screenWidth && hostWidth && fontSize ? fitFontSize({ fontSize, screenWidth, hostWidth }) : 14;
  return Math.max(6, Math.min(32, Math.round((fitted + shift) * 10) / 10));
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

// ---------------------------------------------------------------- this PC (spec §9.2, §9.3)

/** Palette entries for `RemoteStatus` `st`; null (unknown — a remote browser never asks) → none. */
export function remotePaletteItems(st) {
  if (!st) return [];
  const toggle = st.on
    ? { label: '원격 접속 끄기', hint: `현재: 켜짐 · 접속 ${st.clients.length}`, action: { type: 'remote', op: 'off' } }
    : { label: '원격 접속 켜기', hint: '현재: 꺼짐', action: { type: 'remote', op: 'on' } };
  return [
    toggle,
    { label: '원격 접속 정보', hint: '', action: { type: 'remote', op: 'info' } },
    { label: '원격 접속 토큰 새로 만들기', hint: '', action: { type: 'remote', op: 'reset' } },
  ];
}

/** How long 「원격 입력 중」 stays after a remote change input (`inputAt`). */
export const INPUT_SHOW_MS = 3000;

/** Status bar flag `{text, title, input}` at time `now` (ms); null when off or unknown. */
export function remoteFlags(st, now) {
  if (!st || !st.on) return null;
  const n = st.clients.length;
  const input = !!st.inputAt && now - Date.parse(st.inputAt) <= INPUT_SHOW_MS;
  const who = st.clients.map((c) => `${c.login || '이 PC(127.0.0.1)'} · ${c.since.slice(11, 16)}`).join('\n');
  const base = n ? `원격 ${n}` : '원격 켜짐';
  return { text: input ? `${base} · 원격 입력 중` : base, title: n ? who : '접속 없음', input };
}

/** 「원격 접속 정보」 lines (never the token): state, addresses, what blocks Tailscale access. */
export function remoteInfoLines(st) {
  const lines = [`상태: ${st.on ? `켜짐 · 접속 ${st.clients.length}` : '꺼짐'}`];
  if (st.error) lines.push(`오류: ${st.error}`);
  lines.push(`이 PC 주소: ${st.localUrl}`);
  lines.push(st.tsUrl ? `Tailscale 주소: ${st.tsUrl}` : 'Tailscale 주소: remote.json 의 tsHost 가 비어 있음 — Tailscale 접속은 모두 거부');
  lines.push(st.allowedLogins.length ? `허용 계정: ${st.allowedLogins.join(', ')}` : '허용 계정: 없음 — Tailscale 접속은 모두 거부');
  lines.push(`설정 파일: ${st.settingsPath}`);
  for (const c of st.clients) lines.push(`접속: ${c.login || '이 PC(127.0.0.1)'} · ${c.since}`);
  return lines;
}

/**
 * Toast `{text, kind}` for a `remote-notice` (the Slack login-QR notice, this PC only): success
 * is `info`, a failure or a settings error the default (error) kind. Null without text.
 */
export function remoteNoticeToast(n) {
  return n && n.text ? { text: n.text, kind: n.ok ? 'info' : '' } : null;
}

/**
 * The phone-login QR content (spec §5.2): `<tsUrl>/#t=<token>` — a fragment, so the browser never
 * sends the token to a server. Never for 127.0.0.1 (a phone cannot reach it).
 */
export function qrPayload(st, token) {
  return st && st.tsUrl && token ? `${st.tsUrl}/#t=${token}` : null;
}
