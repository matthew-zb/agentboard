// Sidebar clock (plan 261206_사이드바시계 §3·§5): local time to the minute over the date with a
// Korean weekday (only the weekday coloured on weekends), redrawn at the minute boundary and on
// visibilitychange / focus, in its own element above the tree.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { clockText, msToNextMinute, weekendOf } from '../../src/clock-logic.js';
import { startClock } from '../../src/clock.js';

const at = (y, mo, d, h = 0, mi = 0, s = 0, ms = 0) => new Date(y, mo - 1, d, h, mi, s, ms); // local time
const src = (p) => readFileSync(new URL(`../../${p}`, import.meta.url), 'utf8').replace(/\r\n/g, '\n');

test('clockText: two-digit 24-hour time, no seconds', () => {
  assert.equal(clockText(at(2026, 12, 6, 0, 5, 59)).time, '00:05');
  assert.equal(clockText(at(2026, 12, 6, 9, 5)).time, '09:05');
  assert.equal(clockText(at(2026, 12, 6, 23, 59, 59, 999)).time, '23:59');
  assert.equal(clockText(at(2026, 12, 6, 17, 4).getTime()).time, '17:04', 'ms works like a Date');
});

test('clockText: the date without a year, single-digit month and day as they are, the year rolls over', () => {
  assert.equal(clockText(at(2026, 12, 31, 23, 59)).date, '12월 31일 (목)');
  assert.equal(clockText(at(2027, 1, 1, 0, 0)).date, '1월 1일 (금)');
  assert.equal(clockText(at(2026, 3, 1)).date, '3월 1일 (일)');
});

test('clockText: Korean weekdays 일..토, weekend only on Saturday and Sunday', () => {
  // 2026-01-04 is a Sunday
  const week = [0, 1, 2, 3, 4, 5, 6].map((i) => clockText(at(2026, 1, 4 + i, 12)));
  assert.deepEqual(week.map((t) => t.dow), ['일', '월', '화', '수', '목', '금', '토']);
  assert.deepEqual(week.map((t) => t.day), [0, 1, 2, 3, 4, 5, 6]);
  assert.deepEqual(week.map((t) => weekendOf(t.day)), ['sun', '', '', '', '', '', 'sat']);
  for (const t of week) assert.ok(t.date.endsWith(`(${t.dow})`), t.date);
});

test('msToNextMinute: to the next whole minute', () => {
  assert.equal(msToNextMinute(at(2026, 12, 6, 17, 4, 59, 999)), 1);
  assert.equal(msToNextMinute(at(2026, 12, 6, 17, 4, 0, 0)), 60000);
  assert.equal(msToNextMinute(at(2026, 12, 6, 17, 4, 30)), 30000);
  assert.equal(msToNextMinute(at(2026, 12, 6, 17, 4, 30).getTime()), 30000);
});

// ---- startClock with a fake DOM, clock and timers

function fakeDoc() {
  const listeners = {};
  const mk = (tag) => {
    const el = {
      tagName: tag.toUpperCase(),
      className: '',
      dataset: {},
      nodes: [],
      replaceChildren(...ns) {
        this.nodes = ns;
      },
      get textContent() {
        return this.nodes.map((n) => (typeof n === 'string' ? n : n.textContent)).join('');
      },
      set textContent(v) {
        this.nodes = v === '' ? [] : [String(v)];
      },
    };
    return el;
  };
  return {
    visibilityState: 'visible',
    listeners,
    createElement: mk,
    addEventListener(t, f) {
      (listeners[t] ||= []).push(f);
    },
    removeEventListener(t, f) {
      listeners[t] = (listeners[t] || []).filter((g) => g !== f);
    },
  };
}
function fakeWin() {
  const listeners = {};
  return {
    listeners,
    addEventListener(t, f) {
      (listeners[t] ||= []).push(f);
    },
    removeEventListener(t, f) {
      listeners[t] = (listeners[t] || []).filter((g) => g !== f);
    },
  };
}
function fakeTimers() {
  const t = { pending: new Map(), next: 1, set: null, clear: null };
  t.set = (f, ms) => {
    const id = t.next++;
    t.pending.set(id, { f, ms });
    return id;
  };
  t.clear = (id) => t.pending.delete(id);
  t.fire = () => {
    const [[id, { f }]] = [...t.pending];
    t.pending.delete(id);
    f();
  };
  return t;
}
function setup(start) {
  const doc = fakeDoc();
  const win = fakeWin();
  const timers = fakeTimers();
  const clock = { now: start };
  const el = doc.createElement('div');
  const stop = startClock(el, { now: () => clock.now, doc, win, setTimer: timers.set, clearTimer: timers.clear });
  const [card] = el.nodes;
  const [time, date] = card.nodes;
  return { doc, win, timers, clock, el, stop, card, time, date };
}

test('startClock: one card, two lines — the time over the date, the weekday in its own span', () => {
  const { el, card, time, date, stop } = setup(at(2026, 12, 5, 17, 4, 30)); // a Saturday
  assert.equal(el.nodes.length, 1);
  assert.equal(card.className, 'clock-card');
  assert.equal(card.nodes.length, 2);
  assert.equal(time.className, 'clock-time');
  assert.equal(time.textContent, '17:04');
  assert.equal(date.className, 'clock-date');
  assert.equal(date.textContent, '12월 5일 (토)');
  assert.equal(date.nodes.length, 3);
  const [before, dow, after] = date.nodes;
  assert.equal(before, '12월 5일 (');
  assert.equal(after, ')');
  assert.equal(dow.tagName, 'SPAN');
  assert.equal(dow.className, 'clock-dow');
  assert.equal(dow.dataset.day, 'sat');
  assert.equal(dow.textContent, '토');
  stop();
});

test('startClock: data-day on Saturday and Sunday only, none on weekdays', () => {
  const dowOf = (s) => s.date.nodes[1];
  for (const [d, want] of [[6, 'sun'], [7, undefined], [8, undefined], [9, undefined], [10, undefined], [11, undefined], [12, 'sat']]) {
    const s = setup(at(2026, 12, d, 9));
    assert.equal(dowOf(s).dataset.day, want, `12-${d}`);
    s.stop();
  }
  // a weekend day after a weekday: the new span has its mark, the old one is gone
  const s = setup(at(2026, 12, 4, 23, 59, 30)); // Friday
  assert.equal(dowOf(s).dataset.day, undefined);
  s.clock.now = at(2026, 12, 5, 0, 0, 1);
  s.timers.fire();
  assert.equal(dowOf(s).dataset.day, 'sat');
  assert.equal(s.date.textContent, '12월 5일 (토)');
  s.stop();
});

test('startClock: one timer to the minute boundary, then redrawn and rescheduled', () => {
  const s = setup(at(2026, 12, 6, 23, 59, 30));
  assert.equal(s.timers.pending.size, 1);
  assert.equal([...s.timers.pending.values()][0].ms, 30000);
  s.clock.now = at(2026, 12, 7, 0, 0, 0, 5);
  s.timers.fire();
  assert.equal(s.time.textContent, '00:00');
  assert.equal(s.date.textContent, '12월 7일 (월)', 'the date follows at midnight');
  assert.equal(s.timers.pending.size, 1, 'still one timer');
  assert.equal([...s.timers.pending.values()][0].ms, 59995);
  s.stop();
});

test('startClock: a timer that fires early keeps the minute and comes back within ms', () => {
  const s = setup(at(2026, 12, 6, 17, 4, 30));
  s.clock.now = at(2026, 12, 6, 17, 4, 59, 998);
  s.timers.fire();
  assert.equal(s.time.textContent, '17:04');
  assert.equal([...s.timers.pending.values()][0].ms, 2);
  s.stop();
});

test('startClock: visibilitychange (visible) and window focus redraw at once; hidden does nothing', () => {
  const s = setup(at(2026, 12, 6, 17, 4, 30));
  s.clock.now = at(2026, 12, 6, 18, 40, 10); // after sleep: the timer is late
  s.doc.visibilityState = 'hidden';
  s.doc.listeners.visibilitychange[0]();
  assert.equal(s.time.textContent, '17:04', 'hidden: no redraw');
  s.doc.visibilityState = 'visible';
  s.doc.listeners.visibilitychange[0]();
  assert.equal(s.time.textContent, '18:40');
  assert.equal(s.timers.pending.size, 1, 'the old timer is replaced, not added to');
  assert.equal([...s.timers.pending.values()][0].ms, 50000);
  s.clock.now = at(2026, 12, 6, 18, 42);
  s.win.listeners.focus[0]();
  assert.equal(s.time.textContent, '18:42');
  assert.equal(s.timers.pending.size, 1);
  s.stop();
});

test('startClock: stop clears the timer and the listeners; no element → a no-op stop', () => {
  const s = setup(at(2026, 12, 6, 17, 4));
  s.stop();
  assert.equal(s.timers.pending.size, 0);
  assert.equal(s.doc.listeners.visibilitychange.length, 0);
  assert.equal(s.win.listeners.focus.length, 0);
  const stop = startClock(null, { doc: fakeDoc() });
  assert.equal(typeof stop, 'function');
  stop();
});

test('style: the card sticks at the top; time 20px 600 fixed-width digits; only a weekend weekday coloured; tree rules stay in #sidebar-tree', () => {
  const css = src('src/style.css');
  const rule = (sel) => {
    const m = new RegExp(`${sel.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\s*\\{([^}]*)\\}`).exec(css);
    assert.ok(m, sel);
    return m[1];
  };
  assert.match(rule('#sidebar-clock'), /position:\s*sticky;\s*top:\s*0/);
  assert.match(rule('#sidebar-clock .clock-card'), /background:\s*var\(--clock-card\)/);
  assert.match(rule('#sidebar-clock .clock-card'), /border-radius:\s*var\(--r\)/);
  const time = rule('#sidebar-clock .clock-time');
  for (const want of [/font-size:\s*20px/, /font-weight:\s*600/, /font-variant-numeric:\s*tabular-nums/, /letter-spacing:\s*0\.5px/]) assert.match(time, want);
  const date = rule('#sidebar-clock .clock-date');
  assert.match(date, /font-size:\s*12px/);
  assert.match(date, /color:\s*var\(--clock-date\)/);
  assert.match(date, /white-space:\s*nowrap/, 'the date stays on one line');
  assert.match(rule('#sidebar-clock .clock-dow[data-day="sat"]'), /color:\s*var\(--dow-sat\)/);
  assert.match(rule('#sidebar-clock .clock-dow[data-day="sun"]'), /color:\s*var\(--dow-sun\)/);
  assert.doesNotMatch(css, /animation[^;]*clock|clock[^{]*\{[^}]*animation/, 'no blinking colon (K12)');
  // the tree's descendant rules are scoped to #sidebar-tree: none reach the clock (e.g. a span rule)
  const loose = [...css.matchAll(/^#sidebar (?!\{)[^{]*\{/gm)].map((m) => m[0]);
  assert.deepEqual(loose, [], 'no `#sidebar <descendant>` rule');
  // the four tokens in both themes; the card and weekend colours reuse the theme's own tokens
  const block = (sel) => css.slice(css.indexOf(`${sel} {`), css.indexOf('}', css.indexOf(`${sel} {`)));
  for (const b of [block(':root'), block(':root[data-theme="light"]')]) {
    for (const v of ['--clock-card', '--clock-date', '--dow-sat', '--dow-sun']) assert.match(b, new RegExp(`${v}:`), v);
  }
  assert.match(block(':root'), /--clock-card:\s*var\(--chrome-2\)/);
  assert.match(block(':root[data-theme="light"]'), /--clock-card:\s*var\(--bg\)/);
});

test('wiring: the clock sits above the tree in #sidebar; the tree redraw only touches #sidebar-tree', () => {
  const html = src('src/index.html');
  assert.match(html, /<aside id="sidebar" class="hidden"><div id="sidebar-clock"><\/div><div id="sidebar-tree"><\/div><\/aside>/);
  const app = src('src/app.js');
  assert.match(app, /renderSidebar\(\$\('sidebar-tree'\), ws,/);
  assert.doesNotMatch(app, /renderSidebar\(\$\('sidebar'\)/);
  assert.equal(app.match(/startClock\(/g).length, 1, 'started once');
  assert.match(app, /startClock\(\$\('sidebar-clock'\)\)/);
});
