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

/**
 * Palette entries for `RemoteStatus` `st`; null (unknown — a remote browser never asks) → none.
 * 「앱 시작 때 원격 켜기」 only when the backend sends `startOn` (older builds do not).
 */
export function remotePaletteItems(st) {
  if (!st) return [];
  const toggle = st.on
    ? { label: '원격 접속 끄기', hint: `현재: 켜짐 · 접속 ${st.clients.length}`, action: { type: 'remote', op: 'off' } }
    : { label: '원격 접속 켜기', hint: '현재: 꺼짐', action: { type: 'remote', op: 'on' } };
  const startOn =
    typeof st.startOn === 'boolean'
      ? [{
          label: st.startOn ? '앱 시작 때 원격 켜기 끄기' : '앱 시작 때 원격 켜기 켜기',
          hint: `현재: ${st.startOn ? '켬' : '끔'}`,
          action: { type: 'remote', op: 'startOn', on: !st.startOn },
        }]
      : [];
  return [
    toggle,
    { label: '원격 접속 정보', hint: '', action: { type: 'remote', op: 'info' } },
    ...startOn,
    { label: '원격 접속 토큰 새로 만들기', hint: '', action: { type: 'remote', op: 'reset' } },
  ];
}

/**
 * Display name of a remote client (`ClientInfo`, or `{via, login}`) by where it came in (plan/261204
 * §4.4): SSH tunnel port, this PC's own port, or the Tailscale login. Without `via` (older backend)
 * or without a Tailscale login: the rule as before (login, else this PC).
 */
export function clientName(c) {
  if (c && c.via === 'tunnel') return 'SSH 터널';
  if (c && c.via === 'local') return '이 PC(127.0.0.1)';
  return (c && c.login) || '이 PC(127.0.0.1)';
}

/** How long 「원격 입력 중」 stays after a remote change input (`inputAt`). */
export const INPUT_SHOW_MS = 3000;

/**
 * `RemoteStatus.tunnel` (the program run with remote, plan/261204 §4.2) as one phrase; null when
 * the backend sends none (older build). Never a path or arguments — the backend sends only these.
 */
export function tunnelText(t) {
  if (!t) return null;
  switch (t.state) {
    case 'none':
      return '없음';
    case 'off':
      return '꺼짐';
    case 'running':
      return `켜짐(PID ${t.pid})`;
    case 'exited':
      return `끝남(코드 ${t.code ?? '없음'})`;
    case 'error':
      return `오류 — ${t.message}`;
    default:
      return null;
  }
}

/** Status bar words for a tunnel that ended or failed (remote stays on); null otherwise. */
function tunnelTrouble(t) {
  if (!t) return null;
  if (t.state === 'exited') return `터널 끝남(코드 ${t.code ?? '없음'})`;
  if (t.state === 'error') return '터널 오류';
  return null;
}

/**
 * Status bar flag `{text, title, input}` at time `now` (ms); null when off or unknown. A tunnel
 * that ended or failed while remote is on adds its words and `warn: true`.
 */
export function remoteFlags(st, now) {
  if (!st || !st.on) return null;
  const n = st.clients.length;
  const input = !!st.inputAt && now - Date.parse(st.inputAt) <= INPUT_SHOW_MS;
  const who = st.clients.map((c) => `${clientName(c)} · ${c.since.slice(11, 16)}`).join('\n');
  const trouble = tunnelTrouble(st.tunnel);
  const parts = [n ? `원격 ${n}` : '원격 켜짐'];
  if (trouble) parts.push(trouble);
  if (input) parts.push(st.inputFrom ? `원격 입력 중 · ${clientName(st.inputFrom)}` : '원격 입력 중');
  const f = { text: parts.join(' · '), title: n ? who : '접속 없음', input };
  if (trouble) f.warn = true;
  return f;
}

/**
 * 「원격 접속 정보」 lines (never the token): state, tunnel and start-on (when the backend sends
 * them), addresses, what blocks Tailscale access.
 */
export function remoteInfoLines(st) {
  const lines = [`상태: ${st.on ? `켜짐 · 접속 ${st.clients.length}` : '꺼짐'}`];
  if (st.error) lines.push(`오류: ${st.error}`);
  const tunnel = tunnelText(st.tunnel);
  if (tunnel) lines.push(`터널: ${tunnel}`);
  if (typeof st.startOn === 'boolean') lines.push(`앱 시작 때 자동 켜기: ${st.startOn ? '켬' : '끔'}`);
  lines.push(`이 PC 주소: ${st.localUrl}`);
  if (st.tunnelUrl) lines.push(`터널 전용 주소: ${st.tunnelUrl} (SSH 포워딩으로 온 기기용)`);
  else if (st.tunnelUrl === null) lines.push('터널 전용 포트: 없음');
  lines.push(st.tsUrl ? `Tailscale 주소: ${st.tsUrl}` : 'Tailscale 주소: remote.json 의 tsHost 가 비어 있음 — Tailscale 접속은 모두 거부');
  lines.push(st.allowedLogins.length ? `허용 계정: ${st.allowedLogins.join(', ')}` : '허용 계정: 없음 — Tailscale 접속은 모두 거부');
  lines.push(`설정 파일: ${st.settingsPath}`);
  for (const c of st.clients) lines.push(`접속: ${clientName(c)} · ${c.since}`);
  return lines;
}

/**
 * 「최근 입력」 lines under 「원격 접속 정보」 (plan/261204 §4.5) for `remote_input_log` entries
 * (newest first): at most `n`, one per entry — `HH:MM[~HH:MM] · source · pane · kind`. Only the
 * known fields are read (time, source, login, pane name, kind, command name, count).
 */
export function inputLogLines(entries, n = 20) {
  if (!entries.length) return ['최근 입력: 없음'];
  const line = (e) => {
    const a = e.first.slice(11, 16);
    const b = e.last.slice(11, 16);
    const kind = e.kind === 'command' ? `명령:${e.command}${e.count > 1 ? ` ${e.count}회` : ''}` : `입력 ${e.count}회`;
    return [
      a === b ? a : `${a}~${b}`,
      e.source === 'app' ? '앱 창' : clientName({ via: e.source, login: e.login }),
      e.paneName || e.pane,
      kind,
    ].filter(Boolean).join(' · ');
  };
  return ['최근 입력', ...entries.slice(0, n).map(line)];
}

/**
 * Toast `{text, kind}` after 「원격 접속 켜기/끄기」 (`remote_set` result): an error, or a tunnel
 * that failed or already ended, uses the default (error) kind; the rest is `info`. On with an
 * error (the tunnel-only port could not open — the server is on) says both.
 */
export function remoteSetToast(st) {
  const head = `원격 접속을 켰습니다 — ${st.localUrl}`;
  if (st.error) return { text: st.on ? `${head} · ${st.error}` : st.error, kind: '' };
  if (!st.on) return { text: '원격 접속을 껐습니다', kind: 'info' };
  const t = st.tunnel;
  if (t && t.state === 'error') return { text: `${head} · 터널 오류: ${t.message}`, kind: '' };
  if (t && t.state === 'exited') return { text: `${head} · 터널 끝남(코드 ${t.code ?? '없음'})`, kind: '' };
  if (t && t.state === 'running') return { text: `${head} · 터널 켜짐`, kind: 'info' };
  return { text: head, kind: 'info' };
}

/** Toast `{text, kind}` after 「앱 시작 때 원격 켜기 켜기/끄기」 (`remote_start_on_set` result). */
export function remoteStartOnToast(st) {
  return { text: st.startOn ? '앱을 시작할 때 원격 접속을 켭니다' : '앱을 시작할 때 원격 접속을 켜지 않습니다', kind: 'info' };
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
