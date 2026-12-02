// Applies the theme (decision ①: UI only; the terminal follows termThemeOf). The CSS reads
// <html data-theme> / data-term-theme; docview.js watches data-theme for mermaid. theme-boot.js
// sets data-theme before the first paint; this runs at start and on every change.
import { termThemeOf, terminalColors } from './ui-prefs-logic.js';
import { setTermColors } from './pane.js';

const META = { dark: '#1e1e1e', light: '#f3f3f3' };

export function applyTheme(theme, doc = globalThis.document, setColors = setTermColors) {
  const t = theme === 'light' ? 'light' : 'dark';
  const root = doc.documentElement;
  root.dataset.theme = t;
  root.dataset.termTheme = termThemeOf(t);
  const meta = doc.querySelector('meta[name="theme-color"]');
  if (meta) meta.setAttribute('content', META[t]);
  setColors(terminalColors(termThemeOf(t)));
}
