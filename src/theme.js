// Applies the theme to the UI and the terminal (plan §5: the terminal follows it — termThemeOf).
// The CSS reads <html data-theme> / data-term-theme; docview.js watches data-theme for mermaid;
// the panes get the xterm colors with the terminal theme (their contrast rule needs it).
// theme-boot.js sets data-theme before the first paint; this runs at start and on every change.
import { termThemeOf, terminalColors } from './ui-prefs-logic.js';
import { setTermColors } from './pane.js';

const META = { dark: '#18191c', light: '#f3f3f1' };

export function applyTheme(theme, doc = globalThis.document, setColors = setTermColors) {
  const t = theme === 'light' ? 'light' : 'dark';
  const term = termThemeOf(t);
  const root = doc.documentElement;
  root.dataset.theme = t;
  root.dataset.termTheme = term;
  const meta = doc.querySelector('meta[name="theme-color"]');
  if (meta) meta.setAttribute('content', META[t]);
  setColors(terminalColors(term), term);
}
