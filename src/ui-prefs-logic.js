// Status bar buttons (plan/261202_상태바버튼): per-device prefs (localStorage), font steps, the focus
// menu and the button model. No DOM: unit-tested in Node.
import { paneActivity, boardEntry } from './status-logic.js';

export const THEME_KEY = 'agentboard.ui.theme';
export const FONT_KEY = 'agentboard.ui.termFont';
export const FONT_DEFAULT = 14;
export const FONT_MIN = 8;
export const FONT_MAX = 28;
// The document panes' text size (plan 261207_문서미리보기 §2 A, A1 a): one size for every document
// pane (tab and preview), per device like the terminal font but saved apart from it.
export const DOC_FONT_KEY = 'agentboard.ui.docFont';
export const DOC_FONT_DEFAULT = 14;
export const DOC_FONT_MIN = 10;
export const DOC_FONT_MAX = 32;
/** A font range for {@link stepFont}: the terminal's (the default) and the documents'. */
export const TERM_FONT = Object.freeze({ def: FONT_DEFAULT, min: FONT_MIN, max: FONT_MAX });
export const DOC_FONT = Object.freeze({ def: DOC_FONT_DEFAULT, min: DOC_FONT_MIN, max: DOC_FONT_MAX });
/** The terminal follows the theme too (plan §5 — decision ① was 「UI only」, changed 12-04). */
export const TERMINAL_FOLLOWS_THEME = true;

const clampFont = (n, r = TERM_FONT) => Math.min(r.max, Math.max(r.min, Math.round(n)));
const get = (s, k) => {
  try {
    return s ? s.getItem(k) : null;
  } catch (_) {
    return null;
  }
};

/** A saved size of range `r`, clamped; the range's default when missing, junk or unreadable. */
const readFont = (storage, key, r) => {
  const raw = get(storage, key);
  const f = raw === null || String(raw).trim() === '' ? NaN : Number(raw);
  return Number.isFinite(f) ? clampFont(f, r) : r.def;
};

/** Saved prefs, each field falling back to its default when missing, junk or unreadable. */
export function readPrefs(storage) {
  const t = get(storage, THEME_KEY);
  return { theme: t === 'light' ? 'light' : 'dark', termFont: readFont(storage, FONT_KEY, TERM_FONT), docFont: readFont(storage, DOC_FONT_KEY, DOC_FONT) };
}

/** true when saved; false when the storage is missing or refuses (private window, blocked site data). */
export function writePref(storage, key, value) {
  try {
    if (!storage) return false;
    storage.setItem(key, String(value));
    return true;
  } catch (_) {
    return false;
  }
}

export const nextTheme = (theme) => (theme === 'light' ? 'dark' : 'light');

/**
 * One step of a font size: ±1px within the range, 'reset' = its default. `r` = {@link TERM_FONT}
 * (the terminal, FONT_MIN..FONT_MAX) unless given ({@link DOC_FONT} for the document panes).
 */
export function stepFont(size, op, r = TERM_FONT) {
  if (op === 'reset') return r.def;
  const cur = Number.isFinite(size) ? size : r.def;
  return clampFont(cur + (op === 'bigger' ? 1 : op === 'smaller' ? -1 : 0), r);
}

export const termThemeOf = (theme) => (TERMINAL_FOLLOWS_THEME && theme === 'light' ? 'light' : 'dark');

// The background is the UI's (style.css --term-bg / --bg, plan 261206_UI시안 §5 V4: graphite dark,
// off-white light), so the pane header and the terminal meet without a band. dark: xterm's own
// colors on the graphite. light (plan §5.3): the UI light values (--bg, --text, --sel) and VS Code Light+'s terminal ANSI colors, whose white/brightWhite
// are greys — white text would vanish on the white background.
// The cursor (plan 261209 ②): the focus magenta of the theme (style.css --focus), the character
// under a block cursor in the background color.
const TERM = {
  dark: { background: '#18191c', cursor: '#e070e0', cursorAccent: '#18191c' },
  light: {
    background: '#fbfbfa',
    foreground: '#202226',
    cursor: '#b02a9e',
    cursorAccent: '#fbfbfa',
    selectionBackground: '#cce0f7',
    black: '#000000',
    red: '#cd3131',
    green: '#00bc00',
    yellow: '#949800',
    blue: '#0451a5',
    magenta: '#bc05bc',
    cyan: '#0598bc',
    white: '#555555',
    brightBlack: '#666666',
    brightRed: '#cd3131',
    brightGreen: '#14ce14',
    brightYellow: '#b5ba00',
    brightBlue: '#0451a5',
    brightMagenta: '#bc05bc',
    brightCyan: '#0598bc',
    brightWhite: '#a5a5a5',
  },
};
export const terminalColors = (termTheme) => TERM[termTheme] || TERM.dark;

/** xterm `minimumContrastRatio` that lifts too-faint text (Claude Code's RGB colors included). */
export const CONTRAST_RAISED = 4.5;
/**
 * One pane's `minimumContrastRatio` (plan §5): raised on every light terminal, and on a dark one
 * for a Claude pane started with the light theme (its black and grey text) until it is started
 * again; otherwise 1 — the dark screen stays exactly as it was. `claudeTheme`: board
 * `claudeThemes[pane]` (`'dark'` | `'light'`, missing for panes the app gave no theme).
 */
export const terminalContrast = (termTheme, claudeTheme) =>
  termTheme === 'light' || (!!claudeTheme && claudeTheme !== termTheme) ? CONTRAST_RAISED : 1;

// Claude Code keeps the theme it started with: ConPTY keeps it from asking the terminal, and it
// never re-reads its --settings file (gate 12-07, teams/remote/term-theme/gate-settings-reload.md).
// Its RGB colours (diff backgrounds and the like) stay in that theme until the pane is started
// again (plan 261207 밝은테마_diff배경 A): a header mark, a status bar flag that stays, a restart
// of the idle ones after a confirm.
const isTheme = (t) => t === 'dark' || t === 'light';
const THEME_WORD = { dark: '어두운', light: '밝은' };

/** Ids of `panes` (the workspace's) whose board `claudeThemes` entry is not `termTheme`, in pane order. */
export function mismatchedClaude(claudeThemes, termTheme, panes) {
  if (!claudeThemes || typeof claudeThemes !== 'object' || !panes || typeof panes !== 'object') return [];
  return Object.keys(panes).filter((id) => isTheme(claudeThemes[id]) && claudeThemes[id] !== termTheme);
}

/** Header mark `{text, title}` of a pane whose Claude started with the other theme; null otherwise. */
export function claudeThemeMark(claudeTheme, termTheme) {
  if (!isTheme(claudeTheme) || claudeTheme === termTheme) return null;
  const w = THEME_WORD[claudeTheme];
  return {
    text: `◐ ${w} Claude`,
    title: `이 Claude 창은 ${w} 테마로 떴습니다 — ⟳ 다시 띄우면 지금 테마로 맞춰집니다(새 대화로 시작)`,
  };
}

/** Status bar flag `{text, title}` while `n` Claude panes run with the other theme; null at 0. */
export function claudeThemeFlag(n) {
  if (!(n > 0)) return null;
  return {
    text: `Claude 창 ${n}개가 이전 테마 · 다시 띄우기`,
    title:
      `지금 화면과 다른 테마로 뜬 Claude 창 ${n}개 — 새로 그리는 diff 바탕 같은 색도 그 테마 그대로입니다.\n` +
      '누르면 쉬고 있는(○) 창만 확인을 받아 지금 테마로 다시 띄웁니다(새 대화로 시작). 쉬고 있지 않은 창은 건너뜁니다.',
  };
}

const NAMES_SHOWN = 5;

/**
 * 「다시 띄우기」 (D2 a): of `ids` (mismatched panes) restart the idle ones (activity ○ 대기) after a
 * Y/N question that names them; the others are skipped and counted. Resolves the number restarted.
 * deps: { ids, panes, board, termTheme, nowMs, confirm(msg, opts), restart(ids), toast(msg) }.
 */
export async function claudeRestartFlow(d) {
  const ids = Array.isArray(d.ids) ? d.ids : [];
  if (!ids.length) return 0;
  const idle = [];
  const skipped = [];
  for (const id of ids) {
    const p = d.panes && d.panes[id];
    const a = paneActivity(p, boardEntry(d.board, id), d.nowMs);
    (a && a.cls === 'idle' ? idle : skipped).push(id);
  }
  const skip = skipped.length;
  if (!idle.length) {
    d.toast(`다시 띄울 쉬는 Claude 창이 없습니다 — 쉬고 있지 않은 창 ${skip}개는 끝난 뒤 다시 누르세요`);
    return 0;
  }
  const names = idle.slice(0, NAMES_SHOWN).map((id) => String(d.panes[id].name ?? id));
  const more = idle.length > NAMES_SHOWN ? ` 외 ${idle.length - NAMES_SHOWN}개` : '';
  const question =
    `Claude 창 ${idle.length}개를 지금 테마(${THEME_WORD[d.termTheme] || THEME_WORD.dark})로 다시 띄울까요?\n` +
    `${names.join(', ')}${more}\n` +
    '새 대화로 시작합니다 — 진행 중이던 대화 맥락은 이어지지 않습니다.' +
    (skip ? `\n쉬고 있지 않은 창 ${skip}개는 건너뜁니다.` : '');
  // Y only: a held Enter must not end conversations
  if (!(await d.confirm(question, { enterYes: false }))) return 0;
  await d.restart(idle);
  d.toast(`Claude 창 ${idle.length}개를 다시 띄웠습니다${skip ? ` · ${skip}개 건너뜀` : ''}`);
  return idle.length;
}

const MODES = [
  { value: 'normal', label: '일반', hint: '모든 보고·알림' },
  { value: 'focus', label: '집중근무', hint: '다른 에이전트의 보고를 전하지 않음' },
  { value: 'hold', label: '전달 멈춤', hint: '보류 건수만 한 줄로' },
];
/** The 집중 menu (choose() options); the current mode is marked. null while the state is unknown. */
export function focusMenuOptions(focus) {
  if (!focus || !focus.mode) return null;
  return MODES.map((m) => ({ label: m.label, value: m.value, hint: m.value === focus.mode ? '● 지금' : m.hint }));
}

const withKey = (text, key) => (key ? `${text} (${key})` : text);
/** The status bar buttons, left to right: text, title (with the bound key) and the lit state. */
export function statusButtons({ focusMode, theme, termFont, fullscreen, bindings = {} }) {
  const k = (id) => (bindings && bindings[id]) || null;
  return [
    { id: 'focus', text: '집중', on: !!focusMode && focusMode !== 'normal', title: withKey('집중 모드 고르기 — 일반·집중근무·전달 멈춤', k('ui.focusMode')) },
    { id: 'theme', text: theme === 'light' ? '☀' : '🌙', on: false, title: withKey(theme === 'light' ? '어두운 화면으로' : '밝은 화면으로', k('ui.theme')) },
    { id: 'fontSmaller', text: 'A−', on: false, title: withKey(`터미널 글자 작게 — 지금 ${termFont}px`, k('ui.fontSmaller')) },
    { id: 'fontBigger', text: 'A+', on: false, title: withKey(`터미널 글자 크게 — 지금 ${termFont}px`, k('ui.fontBigger')) },
    { id: 'fullscreen', text: '⛶', on: !!fullscreen, title: withKey(fullscreen ? '전체화면 끝내기' : '전체화면', k('ui.fullscreen')) },
  ];
}
