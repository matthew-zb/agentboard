// Status bar buttons (plan/261202_상태바버튼): per-device prefs (localStorage), font steps, the focus
// menu and the button model. No DOM: unit-tested in Node.
export const THEME_KEY = 'agentboard.ui.theme';
export const FONT_KEY = 'agentboard.ui.termFont';
export const FONT_DEFAULT = 14;
export const FONT_MIN = 8;
export const FONT_MAX = 28;
/** Decision ①: the light theme is UI only; flip this (and add the light term colors) to change. */
export const TERMINAL_FOLLOWS_THEME = false;

const clampFont = (n) => Math.min(FONT_MAX, Math.max(FONT_MIN, Math.round(n)));
const get = (s, k) => {
  try {
    return s ? s.getItem(k) : null;
  } catch (_) {
    return null;
  }
};

/** Saved prefs, each field falling back to its default when missing, junk or unreadable. */
export function readPrefs(storage) {
  const t = get(storage, THEME_KEY);
  const raw = get(storage, FONT_KEY);
  const f = raw === null || String(raw).trim() === '' ? NaN : Number(raw);
  return { theme: t === 'light' ? 'light' : 'dark', termFont: Number.isFinite(f) ? clampFont(f) : FONT_DEFAULT };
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

/** One step of the terminal font: ±1px within FONT_MIN..FONT_MAX, 'reset' = FONT_DEFAULT. */
export function stepFont(size, op) {
  if (op === 'reset') return FONT_DEFAULT;
  const cur = Number.isFinite(size) ? size : FONT_DEFAULT;
  return clampFont(cur + (op === 'bigger' ? 1 : op === 'smaller' ? -1 : 0));
}

export const termThemeOf = (theme) => (TERMINAL_FOLLOWS_THEME && theme === 'light' ? 'light' : 'dark');

const TERM = { dark: { background: '#1e1e1e' } }; // add `light` here when TERMINAL_FOLLOWS_THEME
export const terminalColors = (termTheme) => TERM[termTheme] || TERM.dark;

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
