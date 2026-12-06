// 「결정 N」 (plan 261204 탭결정대기표시 §11, teams decision-n2 spec §3): the tabs' need_user
// questions (Tab.asks) — decision-logic.js (pure) and the list under the badge (decision-pop.js).
// The tab bar itself is tested in status.test.mjs.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { decisionsByTab, askTime, decisionRows, askTarget, askFocusCommands, clearAskCommand, ASK_REASON_CHARS } from '../../src/decision-logic.js';
import {
  popPlace,
  buildDecisionList,
  configureDecisionPop,
  hoverDecisionPop,
  tapDecisionPop,
  refreshDecisionPop,
  closeDecisionPop,
  decisionPopTab,
  HOVER_CLOSE_MS,
} from '../../src/decision-pop.js';

const SINCE = '2026-12-06T10:00:00+09:00';
const ask = (id, reason, at, pane = 'mgr', from = null) => ({ id, reason, at, pane, from });
const leaf = (id) => ({ leaf: id });
const split = (...ids) => ({ split: 'horizontal', children: ids.map(leaf), sizes: ids.map(() => 100 / ids.length) });

const WS = () => ({
  groupLayout: leaf('g1'),
  groups: { g1: { id: 'g1', name: 'work', tabIds: ['d', 't1', 't2', 't3'], activeTabId: 'd' } },
  tabs: {
    d: { id: 'd', name: 'dispatcher', isDispatcher: true, layout: leaf('pd'), asks: [ask('q1', '설치 시점?', '2026-12-06T09:00:00+09:00', 'pd')] },
    t1: {
      id: 't1',
      name: 'billing',
      layout: split('mgr', 'lead'),
      asks: [
        ask('q2', '배포 A안 / B안?', '2026-12-06T09:30:00+09:00', 'mgr'),
        ask('q3', 'billing-pay-lead: 키 교체 승인', '2026-12-06T09:59:59+09:00', 'lead', 'billing-pay-lead'),
        ask('q4', '집중근무 중 질문', SINCE, 'mgr'),
        ask('q5', '그 뒤 질문', '2026-12-06T11:00:00+09:00', 'mgr'),
      ],
    },
    t2: { id: 't2', name: 'ops', layout: leaf('ops'), asks: [] },
    t3: { id: 't3', name: 'api', layout: leaf('api') }, // an older snapshot: no asks field
  },
  panes: { pd: { id: 'pd' }, mgr: { id: 'mgr' }, lead: { id: 'lead' }, ops: { id: 'ops' }, api: { id: 'api' } },
  focus: { groupId: 'g1', tabId: 'd', paneId: 'pd' },
});
const ids = (d, tab) => d[tab] && { count: d[tab].count, ids: d[tab].asks.map((a) => a.id) };

// ---------------------------------------------------------------- decision-logic

test('decisionsByTab: per tab id, every tab with questions (the Dispatcher too), oldest first as the snapshot keeps them; 0 → no entry', () => {
  const d = decisionsByTab(WS());
  assert.deepEqual(Object.keys(d).sort(), ['d', 't1'], 'ops: empty, api: no field');
  assert.deepEqual(ids(d, 'd'), { count: 1, ids: ['q1'] }, 'G2');
  assert.deepEqual(ids(d, 't1'), { count: 4, ids: ['q2', 'q3', 'q4', 'q5'] });
  assert.equal(d.t1.asks[1].from, 'billing-pay-lead', 'the entries themselves (pane, from) for the click and the list');
  // what is not a question is left out
  const ws = WS();
  ws.tabs.t2.asks = [null, 3, 'x', {}, { id: '' }, { id: 7 }, ask('ok', '남는 것', '2026-12-06T09:00:00+09:00')];
  assert.deepEqual(ids(decisionsByTab(ws), 't2'), { count: 1, ids: ['ok'] });
  for (const bad of [null, undefined, {}, { tabs: null }]) assert.deepEqual(decisionsByTab(bad), {});
});

test('decisionsByTab under 집중근무 / 전달 멈춤: an ask at or after `since` waits for the release (the inbox rule); then all come in', () => {
  for (const mode of ['focus', 'hold']) {
    const d = decisionsByTab(WS(), { mode, since: SINCE });
    assert.deepEqual(ids(d, 't1'), { count: 2, ids: ['q2', 'q3'] }, `${mode}: q4 (at since) and q5 (after) held`);
    assert.deepEqual(ids(d, 'd'), { count: 1, ids: ['q1'] });
  }
  // all held: the tab has no badge
  const ws = WS();
  ws.tabs.d.asks = [ask('late', '늦은 질문', '2026-12-06T12:00:00+09:00', 'pd')];
  assert.equal(decisionsByTab(ws, { mode: 'focus', since: SINCE }).d, undefined);
  // released / normal / unknown state: everything
  const all = { count: 4, ids: ['q2', 'q3', 'q4', 'q5'] };
  assert.deepEqual(ids(decisionsByTab(WS(), { mode: 'normal', since: null, released: { from: SINCE, to: '2026-12-06T12:00:00+09:00' } }), 't1'), all);
  assert.deepEqual(ids(decisionsByTab(WS(), null), 't1'), all);
  assert.deepEqual(ids(decisionsByTab(WS(), { mode: 'focus', since: null }), 't1'), all, 'no readable since: nothing held');
  // an ask without a readable time is never held back
  const odd = WS();
  odd.tabs.t1.asks.push(ask('q6', '시각 없음', 'not a time'));
  assert.deepEqual(ids(decisionsByTab(odd, { mode: 'hold', since: SINCE }), 't1'), { count: 3, ids: ['q2', 'q3', 'q6'] });
});

test('askTime / decisionRows: HH:MM as written; the reason on one line, cut to 80 (…), the whole one kept', () => {
  assert.equal(askTime('2026-12-06T09:05:59+09:00'), '09:05');
  assert.equal(askTime('2026-12-06T23:40:00Z'), '23:40');
  for (const bad of [undefined, null, '', 'nope']) assert.equal(askTime(bad), '');
  const long = '가'.repeat(150);
  const rows = decisionRows({ count: 3, asks: [ask('a', ' 배포\n A안?  ', '2026-12-06T09:05:00+09:00'), ask('b', long, '2026-12-06T10:00:00+09:00'), { id: 'c', at: 'x' }] });
  assert.deepEqual(
    rows.map((r) => [r.id, r.text, r.time]),
    [
      ['a', '배포 A안?', '09:05'],
      ['b', `${'가'.repeat(ASK_REASON_CHARS)}…`, '10:00'],
      ['c', '(사유 없음)', ''],
    ],
  );
  assert.equal(rows[1].full, long);
  assert.equal(rows[0].ask.id, 'a', 'the entry itself, for the click');
  assert.deepEqual(decisionRows(null), []);
});

test('askTarget / askFocusCommands: the asking pane (its tab first, then any tab); a gone pane → the tab alone; a gone tab → nothing', () => {
  const ws = WS();
  const q3 = ws.tabs.t1.asks[1];
  assert.deepEqual(askTarget(ws, 't1', q3), { group: 'g1', tab: 't1', pane: 'lead' });
  assert.deepEqual(askFocusCommands(ws, 't1', q3), [{ type: 'setFocus', group: 'g1', tab: 't1', pane: 'lead' }]);
  // the pane moved to another tab
  ws.tabs.t2.layout = split('ops', 'lead');
  ws.tabs.t1.layout = leaf('mgr');
  assert.deepEqual(askTarget(ws, 't1', q3), { group: 'g1', tab: 't2', pane: 'lead' });
  // the pane is gone: just the badge's tab
  delete ws.panes.lead;
  ws.tabs.t2.layout = leaf('ops');
  assert.deepEqual(askFocusCommands(ws, 't1', q3), [{ type: 'setFocus', group: 'g1', tab: 't1', pane: null }]);
  assert.deepEqual(askFocusCommands(ws, 't1', { id: 'x', pane: null }), [{ type: 'setFocus', group: 'g1', tab: 't1', pane: null }]);
  // the tab is gone
  assert.deepEqual(askFocusCommands(ws, 'gone', q3), []);
  assert.deepEqual(askFocusCommands(null, 't1', q3), []);
});

test('askFocusCommands un-hides the pane first: another group maximized, another pane of the tab maximized', () => {
  const ws = WS();
  ws.groupLayout = split('g1', 'g2');
  ws.groups.g2 = { id: 'g2', name: 'other', tabIds: [], activeTabId: null };
  ws.groupMaximized = 'g2';
  ws.tabs.t1.maximizedPaneId = 'mgr';
  assert.deepEqual(askFocusCommands(ws, 't1', ws.tabs.t1.asks[1]), [
    { type: 'setGroupMaximized', group: null },
    { type: 'setMaximized', tab: 't1', pane: null },
    { type: 'setFocus', group: 'g1', tab: 't1', pane: 'lead' },
  ]);
});

test('clearAskCommand: the ✕ of a row is WsCommand clearAsk {tab, id}', () => {
  assert.deepEqual(clearAskCommand('t1', 'q3'), { type: 'clearAsk', tab: 't1', id: 'q3' });
});

// ---------------------------------------------------------------- the list (decision-pop.js)

/** A small DOM: parent links, contains / closest (class selectors only), remove / replaceWith. */
function fakeDom({ width = 1200, height = 800 } = {}) {
  const docListeners = {};
  const winListeners = {};
  const timers = new Map();
  let nextTimer = 1;
  const created = [];
  const on = (map) => (t, f, capture) => (map[t] ||= []).push({ f, capture: !!capture });
  const off = (map) => (t, f, capture) => {
    map[t] = (map[t] || []).filter((x) => !(x.f === f && x.capture === !!capture));
  };
  const mk = (tag) => {
    const classes = new Set();
    const e = {
      tagName: String(tag).toUpperCase(),
      parent: null,
      children: [],
      dataset: {},
      style: {},
      title: '',
      _text: '',
      listeners: {},
      rect: { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 },
      get className() {
        return [...classes].join(' ');
      },
      set className(v) {
        classes.clear();
        String(v).split(/\s+/).filter(Boolean).forEach((c) => classes.add(c));
      },
      classList: { contains: (c) => classes.has(c), add: (c) => classes.add(c) },
      set textContent(v) {
        this._text = String(v);
        this.children = [];
      },
      get textContent() {
        return this._text + this.children.map((c) => c.textContent).join('');
      },
      append(...c) {
        c.forEach((x) => this.appendChild(x));
      },
      appendChild(c) {
        c.parent = this;
        this.children.push(c);
        return c;
      },
      addEventListener(t, f) {
        (this.listeners[t] ||= []).push(f);
      },
      contains(t) {
        for (let n = t; n; n = n.parent) if (n === this) return true;
        return false;
      },
      closest(sel) {
        const c = sel.replace(/^\./, '');
        for (let n = this; n; n = n.parent) if (n.classList && n.classList.contains(c)) return n;
        return null;
      },
      remove() {
        if (this.parent) this.parent.children = this.parent.children.filter((x) => x !== this);
        this.parent = null;
      },
      replaceWith(n) {
        const p = this.parent;
        p.children = p.children.map((x) => (x === this ? n : x));
        n.parent = p;
        this.parent = null;
      },
      getBoundingClientRect() {
        return this.rect;
      },
    };
    created.push(e);
    return e;
  };
  const body = mk('body');
  const doc = {
    body,
    created,
    createElement: mk,
    addEventListener: on(docListeners),
    removeEventListener: off(docListeners),
    querySelectorAll: (sel) => created.filter((e) => e.classList.contains(sel.replace(/^\./, '')) && body.contains(e)),
  };
  const win = {
    innerWidth: width,
    innerHeight: height,
    addEventListener: on(winListeners),
    removeEventListener: off(winListeners),
    setTimeout: (f, ms) => {
      const id = nextTimer++;
      timers.set(id, { f, ms });
      return id;
    },
    clearTimeout: (id) => timers.delete(id),
  };
  const emit = (map, type, ev) => {
    for (const { f } of [...(map[type] || [])]) f(ev);
  };
  return {
    doc,
    win,
    timers,
    runTimers: () => {
      for (const [id, t] of [...timers]) {
        timers.delete(id);
        t.f();
      }
    },
    docEvent: (type, ev) => emit(docListeners, type, ev),
    winEvent: (type, ev) => emit(winListeners, type, ev),
    listenerCount: () => Object.values(docListeners).flat().length + Object.values(winListeners).flat().length,
    /** A tab with a 「결정 N」 badge on screen, at `rect`. */
    badge(tabId, rect = { left: 300, top: 0, right: 350, bottom: 20, width: 50, height: 20 }) {
      const tab = mk('div');
      tab.className = 'tab';
      tab.dataset.tab = tabId;
      const b = mk('span');
      b.className = 'tab-decision';
      b.rect = rect;
      tab.appendChild(b);
      body.appendChild(tab);
      return b;
    },
  };
}

const D = (n, tab = 't1') => ({ count: n, asks: Array.from({ length: n }, (_, i) => ask(`${tab}-q${i + 1}`, `질문 ${i + 1}`, `2026-12-06T09:0${i}:00+09:00`, `p${i + 1}`)) });
const rowsOf = (pop) => pop.children.filter((c) => c.classList.contains('dec-row'));
const partOf = (row, cls) => row.children.find((c) => c.classList.contains(cls));
const evt = (init = {}) => {
  const ev = { stopped: false, prevented: false, ...init };
  ev.stopPropagation = () => (ev.stopped = true);
  ev.preventDefault = () => (ev.prevented = true);
  return ev;
};

test('buildDecisionList: a head, then per question reason · HH:MM · ✕; ✕ → onClear(tab, id) only; a row → onFocus(tab, ask); reasons are text', () => {
  const { doc } = fakeDom();
  const evil = '<img src=x onerror="alert(1)">';
  const d = { count: 2, asks: [ask('q1', `배포 ${evil}`, '2026-12-06T09:05:00+09:00', 'mgr'), ask('q2', '가'.repeat(120), '2026-12-06T13:40:00+09:00', 'lead')] };
  const got = [];
  const pop = buildDecisionList(doc, 't1', d, { onFocus: (tab, a) => got.push(['focus', tab, a.id, a.pane]), onClear: (tab, id) => got.push(['clear', tab, id]) });
  assert.equal(pop.className, 'dec-pop');
  assert.equal(pop.dataset.tab, 't1');
  assert.equal(pop.children[0].className, 'dec-pop-head');
  assert.match(pop.children[0].textContent, /^결정 대기 2건/);
  const rows = rowsOf(pop);
  assert.deepEqual(
    rows.map((r) => r.children.map((c) => [c.className, c.textContent])),
    [
      [['dec-reason', `배포 ${evil}`], ['dec-time', '09:05'], ['dec-clear', '✕']],
      [['dec-reason', `${'가'.repeat(80)}…`], ['dec-time', '13:40'], ['dec-clear', '✕']],
    ],
  );
  assert.equal(rows[1].title, '가'.repeat(120), 'the whole reason in the row tooltip');
  assert.ok(!doc.created.some((e) => e.tagName === 'IMG'), 'text, never markup');
  // ✕ stops at itself (the row would focus otherwise)
  const x = partOf(rows[1], 'dec-clear');
  assert.equal(x.tagName, 'BUTTON');
  assert.equal(x.tabIndex, -1);
  const ev = evt();
  for (const f of x.listeners.click) f(ev);
  if (!ev.stopped) for (const f of rows[1].listeners.click) f(ev);
  assert.deepEqual(got, [['clear', 't1', 'q2']]);
  for (const f of rows[0].listeners.click) f(evt());
  assert.deepEqual(got.slice(1), [['focus', 't1', 'q1', 'mgr']]);
});

test('popPlace: under the badge, inside the window (the 390px phone too); above when no room below; else pinned', () => {
  const a = { left: 300, top: 30, right: 350, bottom: 50 };
  assert.deepEqual(popPlace(a, { width: 200, height: 100 }, { width: 1200, height: 800 }), { left: 300, top: 54 });
  // phone: a badge near the right edge — moved left so the whole list shows
  assert.deepEqual(popPlace(a, { width: 374, height: 100 }, { width: 390, height: 800 }), { left: 8, top: 54 });
  assert.deepEqual(popPlace({ left: 340, top: 30, right: 380, bottom: 50 }, { width: 200, height: 100 }, { width: 390, height: 800 }), { left: 182, top: 54 });
  // no room below: above the badge
  assert.deepEqual(popPlace({ left: 10, top: 700, right: 60, bottom: 720 }, { width: 200, height: 300 }, { width: 1200, height: 800 }), { left: 10, top: 396 });
  // neither: pinned to the bottom edge
  assert.deepEqual(popPlace({ left: 10, top: 100, right: 60, bottom: 120 }, { width: 200, height: 700 }, { width: 1200, height: 750 }), { left: 10, top: 42 });
  assert.deepEqual(popPlace({ left: 10, top: 100, right: 60, bottom: 120 }, { width: 200, height: 900 }, { width: 1200, height: 750 }), { left: 10, top: 8 });
});

test('the mouse: on the badge the list opens on <body> under it; off both for a moment → closed; back in time → stays', () => {
  const dom = fakeDom();
  configureDecisionPop({ doc: dom.doc, win: dom.win, onFocus() {}, onClear() {}, overlayOpen: () => false });
  const b = dom.badge('t1');
  hoverDecisionPop(b, 't1', D(2));
  assert.equal(decisionPopTab(), 't1');
  const pop = dom.doc.body.children.find((c) => c.className === 'dec-pop');
  assert.ok(pop, 'on <body>, not in the tab bar');
  assert.deepEqual(pop.style, { left: '300px', top: '24px' });
  assert.equal(rowsOf(pop).length, 2);
  // pointer off both: closes after HOVER_CLOSE_MS
  dom.docEvent('pointermove', { pointerType: 'mouse', target: dom.doc.body });
  assert.deepEqual([...dom.timers.values()].map((t) => t.ms), [HOVER_CLOSE_MS]);
  // back on the list in time: stays
  dom.docEvent('pointermove', { pointerType: 'mouse', target: rowsOf(pop)[0] });
  assert.equal(dom.timers.size, 0);
  // the badge again (hover on the open tab) keeps it
  dom.docEvent('pointermove', { pointerType: 'mouse', target: dom.doc.body });
  hoverDecisionPop(b, 't1', D(2));
  assert.equal(dom.timers.size, 0);
  dom.docEvent('pointermove', { pointerType: 'mouse', target: dom.doc.body });
  dom.runTimers();
  assert.equal(decisionPopTab(), null);
  assert.ok(!dom.doc.body.contains(pop));
  assert.equal(dom.listenerCount(), 0, 'its document / window listeners are gone with it');
});

test('Esc closes the list and goes nowhere else; with an overlay open the Esc is the overlay\'s; a press outside closes it, one on a badge does not', () => {
  const dom = fakeDom();
  let overlay = false;
  configureDecisionPop({ doc: dom.doc, win: dom.win, onFocus() {}, onClear() {}, overlayOpen: () => overlay });
  const b = dom.badge('t1');
  hoverDecisionPop(b, 't1', D(1));
  const other = evt({ key: 'a' });
  dom.winEvent('keydown', other);
  assert.equal(decisionPopTab(), 't1', 'other keys go on as usual');
  assert.ok(!other.stopped && !other.prevented);
  const esc = evt({ key: 'Escape' });
  dom.winEvent('keydown', esc);
  assert.equal(decisionPopTab(), null);
  assert.ok(esc.stopped && esc.prevented, 'not to the terminal (Claude would stop), not to the key router');
  // an overlay over it
  hoverDecisionPop(b, 't1', D(1));
  overlay = true;
  const esc2 = evt({ key: 'Escape' });
  dom.winEvent('keydown', esc2);
  assert.equal(decisionPopTab(), null);
  assert.ok(!esc2.stopped && !esc2.prevented);
  overlay = false;
  // a press: on a badge (it decides itself) / in the list → open; elsewhere → closed
  tapDecisionPop(b, 't1', D(1));
  const pop = dom.doc.body.children.find((c) => c.className === 'dec-pop');
  dom.docEvent('pointerdown', { target: dom.badge('t2') });
  dom.docEvent('pointerdown', { target: rowsOf(pop)[0] });
  assert.equal(decisionPopTab(), 't1');
  dom.docEvent('pointerdown', { target: dom.doc.body });
  assert.equal(decisionPopTab(), null);
  // a window resize closes it too
  hoverDecisionPop(b, 't1', D(1));
  dom.winEvent('resize', {});
  assert.equal(decisionPopTab(), null);
  assert.equal(dom.listenerCount(), 0);
});

test('touch: a tap opens the list, a second tap on the same badge closes it, a tap on another badge moves it; no hover close for a finger', () => {
  const dom = fakeDom({ width: 390, height: 844 });
  configureDecisionPop({ doc: dom.doc, win: dom.win, onFocus() {}, onClear() {}, overlayOpen: () => false });
  const b1 = dom.badge('t1', { left: 330, top: 0, right: 380, bottom: 22, width: 50, height: 22 });
  const b2 = dom.badge('t2');
  tapDecisionPop(b1, 't1', D(3));
  assert.equal(decisionPopTab(), 't1');
  const pop = dom.doc.body.children.find((c) => c.className === 'dec-pop');
  pop.rect = { left: 0, top: 0, right: 374, bottom: 120, width: 374, height: 120 };
  refreshDecisionPop({ t1: D(3) }); // placed again with its real size
  assert.deepEqual(pop.style, { left: '8px', top: '26px' }, 'inside the 390px window');
  dom.docEvent('pointermove', { pointerType: 'touch', target: dom.doc.body });
  dom.docEvent('pointermove', { pointerType: 'mouse', target: dom.doc.body });
  assert.equal(dom.timers.size, 0, 'a tapped list stays until a tap / press / Esc');
  tapDecisionPop(b2, 't2', D(1, 't2'));
  assert.equal(decisionPopTab(), 't2');
  tapDecisionPop(b2, 't2', D(1, 't2'));
  assert.equal(decisionPopTab(), null);
});

test('refreshDecisionPop: after a redraw the open list follows the new badge and rows; it closes when the questions are gone or the badge is', () => {
  const dom = fakeDom();
  const got = [];
  configureDecisionPop({ doc: dom.doc, win: dom.win, onFocus: (t, a) => got.push(['focus', t, a.id]), onClear: (t, id) => got.push(['clear', t, id]), overlayOpen: () => false });
  const old = dom.badge('t1');
  hoverDecisionPop(old, 't1', D(3));
  const first = dom.doc.body.children.find((c) => c.className === 'dec-pop');
  // ✕ on the second row → onClear; the snapshot comes back with two
  for (const f of partOf(rowsOf(first)[1], 'dec-clear').listeners.click) f(evt());
  assert.deepEqual(got, [['clear', 't1', 't1-q2']]);
  // the tab bar is redrawn: the old badge leaves, a new one comes (another place)
  old.parent.remove();
  dom.badge('t1', { left: 500, top: 0, right: 550, bottom: 20, width: 50, height: 20 });
  const two = { count: 2, asks: [D(3).asks[0], D(3).asks[2]] };
  refreshDecisionPop({ t1: two });
  const now = dom.doc.body.children.find((c) => c.className === 'dec-pop');
  assert.notEqual(now, first, 'new rows');
  assert.ok(!dom.doc.body.contains(first));
  assert.deepEqual(rowsOf(now).map((r) => r.dataset.id), ['t1-q1', 't1-q3']);
  assert.equal(now.style.left, '500px', 'under the new badge');
  for (const f of rowsOf(now)[1].listeners.click) f(evt());
  assert.deepEqual(got.slice(1), [['focus', 't1', 't1-q3']]);
  // the same rows again: the element stays (no flicker under the pointer)
  refreshDecisionPop({ t1: two });
  assert.equal(dom.doc.body.children.find((c) => c.className === 'dec-pop'), now);
  // the last one cleared: closed
  refreshDecisionPop({});
  assert.equal(decisionPopTab(), null);
  assert.ok(!dom.doc.body.contains(now));
  // open, then its badge is no longer on screen (e.g. the group was hidden): closed
  const b = dom.doc.querySelectorAll('.tab-decision')[0];
  hoverDecisionPop(b, 't1', two);
  b.parent.remove();
  refreshDecisionPop({ t1: two });
  assert.equal(decisionPopTab(), null);
  refreshDecisionPop({ t1: two }); // nothing open: nothing happens
  closeDecisionPop();
  assert.equal(dom.listenerCount(), 0);
});
