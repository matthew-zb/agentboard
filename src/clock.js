// Sidebar clock (plan 261206_사이드바시계 K3·K4·K5·K9~K12): fills `#sidebar-clock` (its own element
// above `#sidebar-tree`, so redrawing the tree never removes it) with the time over the date, redraws
// at each minute boundary, and right away when the window shows again or gets focus (a timer can be
// late after sleep). Not clickable, no blinking colon, no icon; the card look is style.css. On a
// remote browser it shows that device's clock (K7).
import { clockText, msToNextMinute, weekendOf } from './clock-logic.js';

/**
 * Start the clock in `el`; returns `stop()` (clears the timer and the listeners — for the tests).
 * opts (tests): `now` () → Date, `doc`, `win`, `setTimer` / `clearTimer` (setTimeout / clearTimeout).
 */
export function startClock(el, opts = {}) {
  const {
    now = () => new Date(),
    doc = globalThis.document,
    win = globalThis.window,
    setTimer = (f, ms) => setTimeout(f, ms),
    clearTimer = (t) => clearTimeout(t),
  } = opts;
  if (!el || !doc) return () => {};
  // one card (K9) holding the two lines
  const card = doc.createElement('div');
  card.className = 'clock-card';
  const timeEl = doc.createElement('div');
  timeEl.className = 'clock-time';
  const dateEl = doc.createElement('div');
  dateEl.className = 'clock-date';
  card.replaceChildren(timeEl, dateEl);
  el.replaceChildren(card);

  // the date line: `12월 5일 (` + the weekday in its own span + `)`; on a weekend the span gets
  // data-day="sat" | "sun" and style.css colours that one character (K11)
  const drawDate = (t) => {
    const dow = doc.createElement('span');
    dow.className = 'clock-dow';
    const weekend = weekendOf(t.day);
    if (weekend) dow.dataset.day = weekend;
    dow.textContent = t.dow;
    const cut = t.date.lastIndexOf(t.dow);
    dateEl.replaceChildren(t.date.slice(0, cut), dow, t.date.slice(cut + t.dow.length));
  };

  let timer = null;
  let stopped = false;
  const tick = () => {
    if (stopped) return;
    const t = clockText(now());
    if (timeEl.textContent !== t.time) timeEl.textContent = t.time;
    if (dateEl.textContent !== t.date) drawDate(t);
    if (timer !== null) clearTimer(timer);
    // a timer that fires a little early draws the same minute and comes back within ms
    timer = setTimer(tick, msToNextMinute(now()));
  };
  const resync = () => {
    if (!stopped && doc.visibilityState !== 'hidden') tick();
  };
  doc.addEventListener('visibilitychange', resync);
  if (win) win.addEventListener('focus', resync);
  tick();

  return function stop() {
    stopped = true;
    if (timer !== null) clearTimer(timer);
    timer = null;
    doc.removeEventListener('visibilitychange', resync);
    if (win) win.removeEventListener('focus', resync);
  };
}
