// Tab / pane activity icons (plan 261202 탭상태아이콘, 인박스 1e8d): what each agent pane is doing
// and, per tab, the most urgent of its panes — for the tab bar icon and tooltip, the pane header
// and the status view. One state per pane, the first that matches:
//   1 ⚠ 확인 필요  attention (permission · folder trust · bell; no kind = an older backend) or a
//                  board `error` (StopFailure)
//   2 ? 질문 대기  board `asking` (질문 창 · need_user · MCP 입력), or a question attention the
//                  board has not caught up with
//   3 ✕ 꺼짐       exited / failed
//   4 ◌ 시작 중    starting, or running with no board entry yet (SessionStart not seen)
//   5 ● 동작 중    board idle === false
//   6 ○ 대기       board idle === true
// No icon: applets / document tabs, and shells without claude (no role, no board entry) unless
// they rang the bell. Inputs are the snapshot's Pane (`status`, `attention`, `attentionKind`?,
// `attentionReason`, `role`, `team`, `kind`) and the board_status entry (`idle`, `asking`?,
// `error`?, `lastPrompt`, `lastReply`, `updatedAt` epoch ms); fields the backend does not send yet
// are simply absent. No DOM, no Tauri: unit-tested in Node.
import { leafIds } from './layout.js';

const MIN = 60000;
const PROMPT_SHOW = 40;

const S = {
  attn: { sym: '⚠', cls: 'attn', name: '확인 필요', rank: 1 },
  ask: { sym: '?', cls: 'ask', name: '질문 대기', rank: 2 },
  off: { sym: '✕', cls: 'off', name: '꺼짐', rank: 3 },
  starting: { sym: '◌', cls: 'starting', name: '시작 중', rank: 4 },
  busy: { sym: '●', cls: 'busy', name: '동작 중', rank: 5 },
  idle: { sym: '○', cls: 'idle', name: '대기', rank: 6 },
};

const isApplet = (p) => !!(p && p.kind && p.kind.type === 'applet');
const str = (v) => (typeof v === 'string' && v.trim() ? v : null);

/** One line, whitespace folded, at most `max` code points + `…`; null when empty. */
function oneLine(s, max) {
  const t = str(s) && s.replace(/\s+/g, ' ').trim();
  if (!t) return null;
  const cps = [...t];
  return cps.length > max ? `${cps.slice(0, max).join('')}…` : t;
}

/** `방금` · `3분` · `2시간` · `2일` since `at` (epoch ms); null without a time. */
function ago(at, nowMs) {
  if (!Number.isFinite(at) || at <= 0) return null;
  const m = Math.floor(Math.max(0, nowMs - at) / MIN);
  if (m < 1) return '방금';
  if (m < 60) return `${m}분`;
  if (m < 1440) return `${Math.floor(m / 60)}시간`;
  return `${Math.floor(m / 1440)}일`;
}

const make = (s, detail) => ({ ...s, title: `${s.sym} ${s.name}${detail}` });

/**
 * The pane's activity `{sym, cls, name, title, rank}` from its Pane and board entry (null when
 * the board has none), or null for a pane without an icon. `title` = `● 동작 중 · ▶ …`-style text.
 */
export function paneActivity(pane, entry, nowMs = Date.now()) {
  if (!pane || isApplet(pane)) return null;
  const e = entry && typeof entry === 'object' ? entry : null;
  if (!pane.role && !e && !pane.attention) return null; // a shell: process state only
  const kind = pane.attention ? pane.attentionKind || null : null;
  const reason = str(pane.attentionReason);
  // 1 ⚠: the session stopped for the user (a question attention is ? below)
  const held = pane.attention && kind !== 'question';
  const error = e && str(e.error);
  if (held || error) {
    const parts = [held && (reason || (kind === 'bell' || !kind ? '알림(벨)' : null)), error && `API 오류: ${error}`].filter(Boolean);
    return make(S.attn, parts.length ? ` — ${parts.join(' · ')}` : '');
  }
  // 2 ?: waiting for an answer
  const asking = (e && str(e.asking)) || (kind === 'question' ? reason || '' : null);
  if (asking != null) return make(S.ask, asking ? ` — ${asking}` : '');
  // 3 ✕ / 4 ◌: the process
  const st = (pane.status && pane.status.state) || null;
  if (st === 'exited') return make(S.off, ` (코드 ${pane.status.code})`);
  if (st === 'failed') return make(S.off, pane.status.message ? ` (실행 실패: ${pane.status.message})` : ' (실행 실패)');
  if (st === 'starting' || !e) return make(S.starting, '');
  // 5 ● / 6 ○: the board
  if (e.idle === false) {
    const p = oneLine(e.lastPrompt, PROMPT_SHOW);
    return make(S.busy, p ? ` · ▶ ${p}` : '');
  }
  const since = ago(e.updatedAt, nowMs);
  const reply = oneLine(str(e.lastReply) && e.lastReply.trim().split('\n')[0], PROMPT_SHOW);
  return make(S.idle, `${since ? ` · ${since}` : ''}${reply ? ` · ◀ ${reply}` : ''}`);
}

/** Who a pane is in a tab tooltip: `Manager` · `리드(a)` · `팀원(a) m1` · `dispatcher` · `handover` · its name. */
export function paneLabel(pane) {
  switch (pane && pane.role) {
    case 'manager':
      return 'Manager';
    case 'lead':
      return pane.team ? `리드(${pane.team})` : '리드';
    case 'member': {
      const short = String(pane.name ?? '').split('-').pop();
      return pane.team ? `팀원(${pane.team}) ${short}` : `팀원 ${short}`;
    }
    case 'dispatcher':
    case 'handover':
      return pane.role;
    default:
      return String((pane && pane.name) ?? '');
  }
}

/** The board_status() entry of a pane, or null (no board yet, no hook seen for it). */
export function boardEntry(board, id) {
  const panes = board && typeof board === 'object' ? board.panes : null;
  const e = panes && typeof panes === 'object' ? panes[id] : null;
  return e && typeof e === 'object' ? e : null;
}

/**
 * The tab's icon: the most urgent activity among its panes (Manager, lead, members, claude
 * panes; tab order on ties) `{sym, cls, name, lines, title}`, `lines` = `label  title` per pane
 * with an icon in tab order, `title` = the lines joined. Null when no pane of the tab has an icon.
 * `board` = board_status() (or null before it answers).
 */
export function tabActivity(tab, panes, board, nowMs = Date.now()) {
  if (!tab || !tab.layout) return null;
  let top = null;
  const lines = [];
  for (const id of leafIds(tab.layout)) {
    const p = panes && panes[id];
    const a = paneActivity(p, boardEntry(board, id), nowMs);
    if (!a) continue;
    lines.push(`${paneLabel(p)}  ${a.title}`);
    if (!top || a.rank < top.rank) top = a;
  }
  if (!top) return null;
  return { sym: top.sym, cls: top.cls, name: top.name, lines, title: lines.join('\n') };
}
