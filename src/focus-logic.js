// 집중근무 / 전달 멈춤 (focus-mode spec, decisions F1~F5 a), the parts the app draws: the status
// bar flag, the palette entries and the inbox view. While 집중근무 is on, inbox items that came in
// during the mode are hidden — kept and counted, no line at all (complete silence); while 전달
// 멈춤 is on they collapse into one "(보류 — N건)" line; after release the items of that window
// not seen yet come first as a group, decisions (close_proposed) → new → in progress — an item
// leaves the group once it is read or done, and the group is gone when none is left.
// Focus state shape used here (nextFocus builds it from the backend's focus_get / focus-changed
// `{mode, since}`):
//   { mode: 'normal' | 'focus' | 'hold', since?: ISO time the current mode started,
//     released?: { from: ISO, to: ISO } — the window of the last mode, after its release }
// No DOM, no Tauri: unit-tested in Node.
import { sortItems, visibleItems } from './inbox-logic.js';

const FLAGS = {
  focus: { text: '[집중근무]', title: '집중근무 — 다른 에이전트의 보고·알림을 전하지 않습니다. 직접 물은 것만 답합니다. 들어온 인박스 항목은 해제할 때 보여 줍니다' },
  hold: { text: '[전달 멈춤]', title: '전달 멈춤 — 직접 요청한 일의 답만 전하고, 나머지는 "(보류 — N건)" 한 줄로만 알립니다' },
};

/** Status bar flag `{text, title}` for the mode, or null (normal / unknown). */
export function focusFlag(focus) {
  return (focus && FLAGS[focus.mode]) || null;
}

const ENTRY = {
  focus: { label: '집중근무 시작', hint: '다른 에이전트의 보고를 전하지 않음' },
  hold: { label: '전달 멈춤', hint: '보류 건수만 한 줄로' },
  normal: { label: '집중근무 해제', hint: '보류한 항목 정리' },
};
const OFFER = { normal: ['focus', 'hold'], focus: ['hold', 'normal'], hold: ['focus', 'normal'] };

/** Palette entries for switching from the current mode; none while the state is unknown. */
export function focusPaletteItems(focus) {
  const offer = focus && OFFER[focus.mode];
  return (offer || []).map((mode) => ({ label: ENTRY[mode].label, hint: ENTRY[mode].hint, action: { type: 'focus', mode } }));
}

/** The line shown on top of the inbox while 전달 멈춤 holds `n` items. */
export const FOCUS_HELD_LINE = (n) => `(보류 — ${n}건)`;

/** How the held / hidden items come back: said next to the count (2026-12-01, expense 항목). */
export const FOCUS_RELEASE_HINT = '해제하면 보입니다';

/** Inbox head note while 집중근무 hides `n` open items (no row is drawn for them). */
export const FOCUS_HIDDEN_NOTE = (n) => `집중근무 중 ${n}건 — ${FOCUS_RELEASE_HINT}`;

const time = (s) => {
  const t = Date.parse(s);
  return Number.isFinite(t) ? t : NaN;
};
const inWindow = (it, from, to) => {
  const t = time(it.created);
  return Number.isFinite(t) && t >= from && (to === undefined || t <= to);
};

const RELEASE_ORDER = { close_proposed: 0, new: 1, in_progress: 2 };

/**
 * The inbox under the focus state: `{rest, held, hidden, released, doneHidden}` — `rest` the
 * usual list (visibleItems), `held` the count for the "(보류 — N건)" line (전달 멈춤), `hidden`
 * the open items kept out of sight (집중근무), `released` the group shown first after a release
 * (the window's unread, not done items), `doneHidden` the done items that `h` (hideDone) keeps
 * out of `rest` — so the inbox head can name each reason with its own count. Whether an item
 * belongs to a mode's window is decided by its `created` time only: an item made before the
 * mode stays listed when a note or a close proposal is added to it during the mode.
 */
export function inboxFocusView(items, focus, { hideDone = true } = {}) {
  const all = Array.isArray(items) ? items : [];
  const mode = focus && focus.mode;
  const doneOf = (list) => (hideDone ? list.filter((it) => it.state === 'done').length : 0);
  if ((mode === 'focus' || mode === 'hold') && Number.isFinite(time(focus.since))) {
    const from = time(focus.since);
    const during = all.filter((it) => inWindow(it, from));
    const open = during.filter((it) => it.state !== 'done').length;
    const outside = all.filter((it) => !during.includes(it));
    const rest = visibleItems(outside, { hideDone });
    return { rest, held: mode === 'hold' ? open : 0, hidden: mode === 'focus' ? open : 0, released: [], doneHidden: doneOf(outside) };
  }
  const r = focus && focus.released;
  if (r && Number.isFinite(time(r.from)) && Number.isFinite(time(r.to))) {
    const group = all.filter((it) => it.state !== 'done' && !it.read && inWindow(it, time(r.from), time(r.to)));
    const released = sortItems(group).sort((a, b) => (RELEASE_ORDER[a.state] ?? 3) - (RELEASE_ORDER[b.state] ?? 3)); // stable: newest first kept
    const others = all.filter((it) => !group.includes(it));
    const rest = visibleItems(others, { hideDone });
    return { rest, held: 0, hidden: 0, released, doneHidden: doneOf(others) };
  }
  return { rest: visibleItems(all, { hideDone }), held: 0, hidden: 0, released: [], doneHidden: doneOf(all) };
}

const ON = (m) => m === 'focus' || m === 'hold';

/**
 * The app's focus state after the backend reports `status` (`{mode, since}` from focus_get, read
 * again on every focus-changed), `prev` the state before it, `now` the ISO time of the report.
 * Leaving a mode keeps its window `{from: since, to: now}` as `released` (the inbox shows that
 * window's items first) until the next mode starts; an unknown payload keeps `prev`.
 */
export function nextFocus(prev, status, now) {
  const mode = status && status.mode;
  if (ON(mode)) return { mode, since: status.since ?? null };
  if (mode !== 'normal') return prev ?? null;
  const released = prev && ON(prev.mode) && prev.since ? { from: prev.since, to: now } : prev && prev.released;
  return released ? { mode: 'normal', since: null, released } : { mode: 'normal', since: null };
}

/**
 * Keeps the app's focus state in step with the backend: `refresh()` (at start and on every
 * focus-changed) reads `get()` and hands the next state (nextFocus) to `apply`. Only the latest
 * read is applied — the palette's and the dispatcher's MCP focus_set emit from different threads
 * and the payload has no version, so an event may arrive out of order. A failed read keeps the
 * state. `state` is null until the first answer (the palette then offers no entries).
 */
export function makeFocusSync({ get, apply, now = () => new Date().toISOString() }) {
  let state = null;
  let seq = 0;
  return {
    refresh() {
      const mine = ++seq;
      return Promise.resolve()
        .then(get)
        .then(
          (status) => {
            if (mine !== seq) return;
            state = nextFocus(state, status, now());
            apply(state);
          },
          () => {},
        );
    },
    get state() {
      return state;
    },
  };
}
