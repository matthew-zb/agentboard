// Status bar buttons (plan/261202_상태바버튼): per-device prefs (localStorage), font steps, the focus
// menu and the button model. No DOM: unit-tested in Node.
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
const TERM = {
  dark: { background: '#18191c' },
  light: {
    background: '#fbfbfa',
    foreground: '#202226',
    cursor: '#202226',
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

/** Claude Code keeps the theme it started with (ConPTY: it cannot ask the terminal). */
export const CLAUDE_RESTART_NOTICE = 'Claude 창은 다시 띄우면 새 색으로 맞춰집니다';
/** After this PC switched its terminal to `termTheme`: the notice while a Claude pane runs with the other theme. */
export const claudeThemeNotice = (claudeThemes, termTheme) =>
  Object.values(claudeThemes || {}).some((t) => t !== termTheme) ? CLAUDE_RESTART_NOTICE : null;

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
