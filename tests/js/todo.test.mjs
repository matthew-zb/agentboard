import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  elapsedMs, formatElapsed, localYmd, clockText, todoCards, todoHeadline, titleNumber, addedText,
  latestNote, prSegments, todoKeyAction, msToNextMinute, inboxJumpCommand, todosEndedByConfirm,
  CONFIRM_ENDS_TODOS,
} from '../../src/todo-logic.js';
import { buildTodo, mountTodo, configureTodo, TODO_CARD_EMPTY } from '../../src/todo.js';
import { mountInbox, configureInbox } from '../../src/inbox.js';

const T = (iso) => Date.parse(iso);
const todo = (id, state, extra = {}) => ({
  id, title: `제목 ${id}`, text: '', owner: 'billing', item: `i-${id}`, state,
  started: '2026-11-30T09:00:00+09:00', heldMs: 0, heldSince: null, ended: null, ...extra,
});

test('elapsed: running, held (stopped), settled hold, done (fixed) — same formula as todo::elapsed_ms', () => {
  assert.equal(elapsedMs(todo('a', 'active'), T('2026-11-30T11:05:00+09:00')), 125 * 60000);
  const held = todo('b', 'held', { heldSince: '2026-11-30T10:00:00+09:00' });
  assert.equal(elapsedMs(held, T('2026-11-30T10:15:00+09:00')), 60 * 60000);
  assert.equal(elapsedMs(held, T('2026-11-30T12:00:00+09:00')), 60 * 60000, 'stays while held');
  const back = todo('c', 'active', { heldMs: 30 * 60000 });
  assert.equal(elapsedMs(back, T('2026-11-30T11:00:00+09:00')), 90 * 60000);
  const done = todo('d', 'done', { heldMs: 20 * 60000, ended: '2026-11-30T11:00:00+09:00' });
  assert.equal(elapsedMs(done, T('2026-12-02T00:00:00+09:00')), 100 * 60000);
  assert.equal(elapsedMs(todo('e', 'active', { started: 'x' }), Date.now()), 0);
  assert.equal(elapsedMs(todo('f', 'active'), T('2026-11-30T08:00:00+09:00')), 0, 'never negative');
  assert.equal(elapsedMs(todo('g', 'waiting', { started: null }), Date.now()), 0, 'waiting: elapsed starts at todo_start');
  const skipped = todo('h', 'done', { started: null, ended: '2026-11-30T11:00:00+09:00' });
  assert.equal(elapsedMs(skipped, Date.now()), 0, 'done straight from waiting');
});

test('elapsed text: minutes, hours with two-digit minutes, days past 24h', () => {
  assert.equal(formatElapsed(0), '0분');
  assert.equal(formatElapsed(45 * 60000 + 59000), '45분');
  assert.equal(formatElapsed(125 * 60000), '2시간 05분');
  assert.equal(formatElapsed(100 * 60000), '1시간 40분');
  assert.equal(formatElapsed((27 * 60 + 10) * 60000), '1일 3시간');
});

test('start/end clock: time only today, month-day before', () => {
  assert.equal(clockText('2026-11-30T09:12:05+09:00', '2026-11-30'), '09:12');
  assert.equal(clockText('2026-11-29T16:40:00+09:00', '2026-11-30'), '11-29 16:40');
  assert.equal(clockText('', '2026-11-30'), '');
  assert.match(localYmd(T('2026-11-30T12:00:00+09:00')), /^\d{4}-\d\d-\d\d$/);
});

test('cards: 진행 → 보류 → 대기 groups, list order inside each; done ones newest end first', () => {
  const list = [
    todo('w1', 'waiting'), todo('h1', 'held'), todo('d1', 'done', { ended: '2026-11-30T10:00:00+09:00' }),
    todo('a1', 'active'), todo('w2', 'waiting'), todo('a2', 'active'), todo('h2', 'held'),
    todo('d2', 'done', { ended: '2026-11-30T11:00:00+09:00' }),
  ];
  const c = todoCards(list);
  assert.deepEqual(c.open.map((t) => t.id), ['a1', 'a2', 'h1', 'h2', 'w1', 'w2']);
  assert.deepEqual(c.done.map((t) => t.id), ['d2', 'd1']);
  assert.deepEqual(c.counts, { open: 6, active: 2, held: 2, waiting: 2 });
  assert.deepEqual(todoCards([]), { current: null, open: [], done: [], counts: { open: 0, active: 0, held: 0, waiting: 0 } });
  assert.equal(todoCards(null).counts.open, 0);
});

test('the card: the one 진행 todo; none while nothing runs; two or more (bad data) → the first in list order', () => {
  assert.equal(todoCards([todo('w1', 'waiting'), todo('a1', 'active'), todo('h1', 'held')]).current.id, 'a1');
  assert.equal(todoCards([todo('w1', 'waiting'), todo('h1', 'held'), todo('d1', 'done')]).current, null, 'held is not running');
  assert.equal(todoCards([]).current, null);
  const two = todoCards([todo('w1', 'waiting'), todo('a2', 'active'), todo('a1', 'active')]);
  assert.equal(two.current.id, 'a2');
  assert.deepEqual(two.open.map((t) => t.id), ['a2', 'a1', 'w1'], 'the list still has both');
});

test('head line: 할일 N · 진행 a · 대기 b · 보류 c over the unfinished ones; none when nothing is open', () => {
  const list = [todo('w1', 'waiting'), todo('a1', 'active'), todo('w2', 'waiting'), todo('w3', 'waiting'), todo('h1', 'held'), todo('d1', 'done')];
  assert.equal(todoHeadline(todoCards(list).counts), '할일 5 · 진행 1 · 대기 3 · 보류 1');
  assert.equal(todoHeadline(todoCards([todo('w1', 'waiting')]).counts), '할일 1 · 진행 0 · 대기 1 · 보류 0');
  assert.equal(todoHeadline(todoCards([todo('d1', 'done')]).counts), '', 'N = 0: no head line (TODO_EMPTY instead)');
  assert.equal(todoHeadline(todoCards([]).counts), '');
});

test('titleNumber: the head number of a title (G1DS list number) and the rest', () => {
  const rows = [
    ['6. Keep-alive 점검', '6', 'Keep-alive 점검'],
    ['c54e-1. keep', 'c54e-1', 'keep'],
    ['23) LCD', '23', 'LCD'],
    ['G1-DS-3) 회로', 'G1-DS-3', '회로'],
    ['  7.   앞 공백', '7', '앞 공백'],
    ['1.5V 측정', null, '1.5V 측정'],
    ['OTA 정리', null, 'OTA 정리'],
    ['Fix. 글자만', null, 'Fix. 글자만'],
    ['12.붙음', null, '12.붙음'],
    ['6.', null, '6.'],
    ['6. ', null, '6. '],
    ['', null, ''],
  ];
  for (const [title, no, rest] of rows) assert.deepEqual(titleNumber(title), { no, rest }, title);
  assert.deepEqual(titleNumber(null), { no: null, rest: '' });
});

test('등록 N일: calendar days on this PC between added and now — midnight is the boundary', () => {
  const at = (...a) => new Date(...a).getTime(); // this PC's local time
  const iso = (...a) => new Date(...a).toISOString();
  assert.equal(addedText(iso(2026, 11, 1, 0, 0), at(2026, 11, 1, 23, 59)), '오늘');
  assert.equal(addedText(iso(2026, 10, 30, 23, 59), at(2026, 11, 1, 0, 1)), '1일', 'two minutes, but yesterday');
  assert.equal(addedText(iso(2026, 10, 30, 0, 1), at(2026, 11, 1, 23, 59)), '1일');
  assert.equal(addedText(iso(2026, 10, 27, 12, 0), at(2026, 11, 1, 9, 0)), '4일', 'across a month end');
  assert.equal(addedText(iso(2026, 11, 2, 9, 0), at(2026, 11, 1, 9, 0)), '오늘', 'a clock behind the stamp is not negative');
  assert.equal(addedText('', at(2026, 11, 1)), '—');
  assert.equal(addedText(null, at(2026, 11, 1)), '—');
  assert.equal(addedText('어제', at(2026, 11, 1)), '—');
});

test('confirm-done count: the unfinished todos of that item (waiting too) while CONFIRM_ENDS_TODOS', () => {
  assert.equal(CONFIRM_ENDS_TODOS, true, 'same as Rust todo_ops::CONFIRM_ENDS_TODOS');
  const list = [
    todo('a', 'active', { item: 'i1' }), todo('w', 'waiting', { item: 'i1' }), todo('h', 'held', { item: 'i1' }),
    todo('d', 'done', { item: 'i1' }), todo('x', 'active', { item: 'i2' }),
  ];
  assert.equal(todosEndedByConfirm(list, 'i1'), 3);
  assert.equal(todosEndedByConfirm(list, 'i3'), 0);
  assert.equal(todosEndedByConfirm(list, 'i1', false), 0, 'policy off: the confirm ends no todo');
  assert.equal(todosEndedByConfirm(null, 'i1'), 0);
});

test('latest note: the owner Manager note after the todo started, one line; app notes skipped', () => {
  const item = { timeline: [
    { at: '2026-11-30T08:59:00+09:00', who: 'billing', kind: { type: 'note' }, text: '시작 전 메모' },
    { at: '2026-11-30T09:00:00+09:00', who: 'user', kind: { type: 'todo' }, text: '제목' },
    { at: '2026-11-30T09:30:00+09:00', who: 'billing', kind: { type: 'note' }, text: '빌드 중\n곧 PR' },
    { at: '2026-11-30T09:40:00+09:00', who: 'app', kind: { type: 'note' }, text: '전달 실패' },
  ] };
  assert.deepEqual(latestNote(item, '2026-11-30T09:00:00+09:00'), { at: '2026-11-30T09:30:00+09:00', text: '빌드 중 곧 PR' });
  assert.equal(latestNote(item, '2026-11-30T09:31:00+09:00'), null, 'older notes belong to an earlier todo');
  assert.equal(latestNote(null, '2026-11-30T09:00:00+09:00'), null);
});

test('PR links shrink to PR #n, the rest stays text', () => {
  const s = prSegments('PR https://github.com/matthew-zb/agentboard/pull/12 올림, 리뷰 대기');
  assert.deepEqual(s, [
    { text: 'PR ' },
    { pr: '12', url: 'https://github.com/matthew-zb/agentboard/pull/12' },
    { text: ' 올림, 리뷰 대기' },
  ]);
  assert.deepEqual(prSegments('https://x.io/a/pull/7/files).'), [{ pr: '7', url: 'https://x.io/a/pull/7/files' }, { text: ').' }]);
  assert.deepEqual(prSegments('없음'), [{ text: '없음' }]);
});

test('keys: j/k/arrows, Enter, z; modifiers, IME and held non-move keys ignored', () => {
  const k = (code, extra = {}) => ({ code, ...extra });
  assert.equal(todoKeyAction(k('KeyJ')), 'down');
  assert.equal(todoKeyAction(k('ArrowUp')), 'up');
  assert.equal(todoKeyAction(k('Enter')), 'open');
  assert.equal(todoKeyAction(k('NumpadEnter')), 'open');
  assert.equal(todoKeyAction(k('KeyZ')), 'toggleDone');
  assert.equal(todoKeyAction(k('KeyJ', { repeat: true })), 'down');
  assert.equal(todoKeyAction(k('KeyZ', { repeat: true })), null);
  assert.equal(todoKeyAction(k('KeyJ', { altKey: true })), null);
  assert.equal(todoKeyAction(k('KeyJ', { isComposing: true })), null);
  assert.equal(todoKeyAction(k('KeyE')), null, 'no edit keys: the pane is view-only');
});

test('keys: h/← card, l/→ list, Tab swaps; chords (Alt+h/l = app pane focus, Shift+Tab) are not ours', () => {
  const k = (code, extra = {}) => ({ code, ...extra });
  assert.equal(todoKeyAction(k('KeyH')), 'card');
  assert.equal(todoKeyAction(k('ArrowLeft')), 'card');
  assert.equal(todoKeyAction(k('KeyL')), 'list');
  assert.equal(todoKeyAction(k('ArrowRight')), 'list');
  assert.equal(todoKeyAction(k('Tab')), 'swap');
  assert.equal(todoKeyAction(k('KeyH', { repeat: true })), 'card', 'held h/l land on the same side');
  assert.equal(todoKeyAction(k('Tab', { repeat: true })), null, 'a held Tab does not flicker');
  for (const mod of ['altKey', 'ctrlKey', 'shiftKey', 'metaKey']) {
    for (const code of ['KeyH', 'KeyL', 'ArrowLeft', 'ArrowRight', 'Tab']) assert.equal(todoKeyAction(k(code, { [mod]: true })), null, `${mod}+${code}`);
  }
  // s/b/c change a todo's state (plan 261202 B1, tested below); no delete / edit keys (remove stays the dispatcher's)
  for (const code of ['KeyD', 'KeyX', 'Space', 'Delete', 'Backspace']) assert.equal(todoKeyAction(k(code)), null, code);
});

test('minute timer fires on the minute', () => {
  assert.equal(msToNextMinute(T('2026-11-30T09:12:00+09:00')), 60000);
  assert.equal(msToNextMinute(T('2026-11-30T09:12:59+09:00') + 500), 500);
  assert.equal(msToNextMinute(T('2026-11-30T09:12:30+09:00')), 30000);
});

test('Enter target: the inbox applet in the same tab, else any; null without one', () => {
  const ws = {
    groups: { g1: { id: 'g1', tabIds: ['a', 'b'] }, g2: { id: 'g2', tabIds: ['c'] } },
    panes: {
      todo1: { id: 'todo1', tab: 'b', kind: { type: 'applet', kind: 'todo' } },
      inb1: { id: 'inb1', tab: 'c', kind: { type: 'applet', kind: 'inbox' } },
      inb2: { id: 'inb2', tab: 'b', kind: { type: 'applet', kind: 'inbox' } },
      term: { id: 'term', tab: 'b', kind: { type: 'terminal' } },
    },
  };
  assert.deepEqual(inboxJumpCommand(ws, 'todo1'), { type: 'setFocus', group: 'g1', tab: 'b', pane: 'inb2' });
  delete ws.panes.inb2;
  assert.deepEqual(inboxJumpCommand(ws, 'todo1'), { type: 'setFocus', group: 'g2', tab: 'c', pane: 'inb1' });
  delete ws.panes.inb1;
  assert.equal(inboxJumpCommand(ws, 'todo1'), null);
  assert.equal(inboxJumpCommand(null, 'todo1'), null);
});

// ---------------------------------------------------------------- rendering (fake DOM, copied from inbox.test.mjs)

/** Minimal document: elements record text; any innerHTML/outerHTML/insertAdjacentHTML use throws. */
function fakeDoc() {
  const created = [];
  const mk = (tag) => {
    const el = {
      tagName: String(tag).toUpperCase(),
      children: [],
      className: '',
      dataset: {},
      attrs: {},
      _text: '',
      listeners: {},
      classList: {
        set: new Set(),
        add(...c) {
          c.forEach((x) => this.set.add(x));
        },
        remove(...c) {
          c.forEach((x) => this.set.delete(x));
        },
        toggle(c, on) {
          if (on === undefined ? !this.set.has(c) : on) this.set.add(c);
          else this.set.delete(c);
        },
        contains(c) {
          return this.set.has(c);
        },
      },
      set textContent(v) {
        this._text = String(v);
        this.children = [];
      },
      get textContent() {
        return this._text + this.children.map((c) => c.textContent).join('');
      },
      set innerHTML(_) {
        throw new Error('innerHTML used');
      },
      set outerHTML(_) {
        throw new Error('outerHTML used');
      },
      insertAdjacentHTML() {
        throw new Error('insertAdjacentHTML used');
      },
      append(...c) {
        c.forEach((x) => this.children.push(typeof x === 'string' ? textNode(x) : x));
      },
      appendChild(c) {
        this.children.push(c);
        return c;
      },
      replaceChildren(...c) {
        this.children = [];
        this.append(...c);
      },
      setAttribute(k, v) {
        this.attrs[k] = String(v);
      },
      addEventListener(t, f) {
        (this.listeners[t] ||= []).push(f);
      },
      removeEventListener() {},
    };
    created.push(el);
    return el;
  };
  const textNode = (t) => ({ tagName: '#text', children: [], textContent: String(t) });
  return {
    created,
    createElement: mk,
    createTextNode: textNode,
  };
}

const all = (el) => [el, ...(el.children || []).flatMap(all)];

const byClass = (root, c) => all(root).filter((e) => e.classList && e.classList.contains(c));

const sideOf = (root, c) => byClass(root, c)[0];
const rowsOf = (root) => byClass(root, 'todo-row');

test('view: head line, then the card (left) and the one-line list (right) — 진행 → 보류 → 대기 → 완료', () => {
  const now = Date.parse('2026-11-30T11:05:00+09:00');
  const twoDaysAgo = new Date(now - 2 * 86400000).toISOString();
  const base = { text: '', heldMs: 0, heldSince: null, ended: null, added: twoDaysAgo };
  const todos = [
    { ...base, id: 'w1', title: '6. Keep-alive 점검', owner: 'RTCmod', item: 'i4', state: 'waiting', started: null },
    { ...base, id: 't1', title: '23) 정산 재실행', owner: 'billing', item: 'i1', state: 'active', started: '2026-11-30T09:00:00+09:00' },
    { ...base, id: 'w2', title: 'OTA 정리', owner: 'ops', item: 'i5', state: 'waiting', started: null, added: '' },
    { ...base, id: 't2', title: '배포 확인', owner: 'ops', item: 'i2', state: 'held', started: '2026-11-30T09:00:00+09:00', heldSince: '2026-11-30T10:10:00+09:00' },
    { ...base, id: 't3', title: 'c54e-1. 끝난 일', owner: 'ops', item: 'i3', state: 'done', started: '2026-11-30T09:00:00+09:00', ended: '2026-11-30T10:40:00+09:00' },
    { ...base, id: 't5', title: '바로 끝', owner: 'ops', item: 'i3', state: 'done', started: null, ended: '2026-11-30T10:50:00+09:00' },
  ];
  const note = (who, text) => ({ at: '2026-11-30T10:30:00+09:00', who, kind: { type: 'note' }, text });
  const items = {
    i1: { state: 'in_progress', timeline: [note('billing', 'PR https://github.com/a/b/pull/12 올림')] },
    i4: { state: 'new', timeline: [note('RTCmod', '대기 중에 쓴 노트')] },
  };
  const root = buildTodo(fakeDoc(), { todos, items, selected: 't2', showDone: false, nowMs: now, today: '2026-11-30' });
  // head line first (N = unfinished ones, then the key hint), then the split: card side, list side
  assert.equal(root.children[0].classList.contains('todo-summary'), true);
  assert.equal(byClass(root.children[0], 'todo-count')[0].textContent, '할일 4 · 진행 1 · 대기 2 · 보류 1');
  const split = root.children[1];
  assert.ok(split.classList.contains('todo-split'));
  assert.deepEqual(split.children.map((c) => ['todo-cardside', 'todo-listside'].filter((k) => c.classList.contains(k))), [['todo-cardside'], ['todo-listside']]);
  // the card: only the running todo — ▶ 진행 · 23번 · 담당 / rest of the title / 시작 · 경과 / ↳ note
  const cardSide = sideOf(root, 'todo-cardside');
  const cards = byClass(cardSide, 'todo-card');
  assert.deepEqual(cards.map((c) => c.dataset.id), ['t1']);
  const [card] = cards;
  assert.ok(card.classList.contains('active'));
  assert.deepEqual(byClass(card, 'todo-no').map((e) => e.textContent), ['23번']);
  for (const s of ['▶ 진행', 'billing', '시작 09:00 · 경과 2시간 05분', '↳ 10:30', 'PR #12']) assert.ok(card.textContent.includes(s), s);
  const title = byClass(card, 'todo-title')[0];
  assert.equal(title.textContent, '정산 재실행');
  assert.equal(title.title, '23) 정산 재실행');
  assert.equal(all(card).find((e) => e.dataset && e.dataset.url).dataset.url, 'https://github.com/a/b/pull/12');
  assert.deepEqual(byClass(card, 'todo-elapsed').map((e) => e.dataset.id), ['t1'], 'the minute timer rewrites this one');
  // the list: everything, one line each, 진행 → 보류 → 대기 (list order inside), done folded
  const listSide = sideOf(root, 'todo-listside');
  const rows = rowsOf(listSide);
  assert.deepEqual(rows.map((c) => c.dataset.id), ['t1', 't2', 'w1', 'w2']);
  assert.deepEqual(rows.map((c) => ['active', 'held', 'waiting', 'done'].filter((k) => c.classList.contains(k))), [['active'], ['held'], ['waiting'], ['waiting']]);
  assert.deepEqual(rows.map((c) => c.textContent), [
    '▶ 23번 정산 재실행 · billing',
    '⏸ 배포 확인 · ops · 보류',
    '○ 6번 Keep-alive 점검 · RTCmod · 등록 2일',
    '○ OTA 정리 · ops · 등록 —',
  ]);
  assert.deepEqual(rows.map((c) => c.title), [
    '▶ 23) 정산 재실행 · billing',
    '⏸ 배포 확인 · ops · 보류',
    '○ 6. Keep-alive 점검 · RTCmod · 등록 2일',
    '○ OTA 정리 · ops · 등록 —',
  ], 'hover: the whole title');
  assert.deepEqual(rows.map((c) => byClass(c, 'todo-no').map((e) => e.textContent)), [['23번'], [], ['6번'], []]);
  assert.deepEqual(rows.filter((c) => c.classList.contains('sel')).map((c) => c.dataset.id), ['t2']);
  assert.deepEqual(byClass(cardSide, 'sel'), [], 'the card is not a list selection');
  // list rows carry no note and no timer (only the card's elapsed changes every minute)
  assert.deepEqual([...byClass(listSide, 'todo-note'), ...byClass(listSide, 'todo-elapsed')], []);
  assert.ok(!root.textContent.includes('대기 중에 쓴 노트'));
  // the circled priority numbers are gone
  assert.ok(!/[①-⑳]/.test(root.textContent), root.textContent);
  assert.equal(byClass(listSide, 'todo-done-toggle')[0].textContent, '완료한 업무 (2) ▸');
  // 완료 unfolded: ✅ number + rest · 담당 · 걸린 시간 (— without a start) · 끝, newest end first
  const open = buildTodo(fakeDoc(), { todos, items, showDone: true, nowMs: now, today: '2026-11-30' });
  const done = rowsOf(open).filter((c) => c.classList.contains('done'));
  assert.deepEqual(done.map((c) => c.textContent), [
    '✅ 바로 끝 · ops · 걸린 시간 — · 10:50 끝',
    '✅ c54e-1번 끝난 일 · ops · 걸린 시간 1시간 40분 · 10:40 끝',
  ]);
  assert.equal(done[1].title, '✅ c54e-1. 끝난 일 · ops · 걸린 시간 1시간 40분 · 10:40 끝', 'hover: the whole title');
  assert.equal(byClass(sideOf(open, 'todo-listside'), 'todo-done-toggle')[0].textContent, '완료한 업무 (2) ▾');
  assert.deepEqual(rowsOf(open).map((c) => c.dataset.id), ['t1', 't2', 'w1', 'w2', 't5', 't3']);
});

test('view: no 진행 todo → the empty card text; held ones stay in the list only', () => {
  const now = Date.parse('2026-11-30T11:05:00+09:00');
  const base = { text: '', owner: 'ops', heldMs: 0, heldSince: null, ended: null, added: '2026-11-30T08:00:00+09:00' };
  const todos = [
    { ...base, id: 'h', title: '2. 나', item: 'i', state: 'held', started: '2026-11-30T09:00:00+09:00', heldSince: '2026-11-30T10:00:00+09:00' },
    { ...base, id: 'w', title: '3. 다', item: 'i', state: 'waiting', started: null },
  ];
  const root = buildTodo(fakeDoc(), { todos, items: {}, nowMs: now, today: '2026-11-30' });
  const cardSide = sideOf(root, 'todo-cardside');
  assert.deepEqual(byClass(cardSide, 'todo-card'), []);
  assert.equal(byClass(cardSide, 'todo-card-empty')[0].textContent, TODO_CARD_EMPTY);
  assert.equal(TODO_CARD_EMPTY, '진행 중인 할일 없음 — 목록에서 고르고 s, 또는 dispatcher에게 「N번 처리 시작」');
  assert.deepEqual(rowsOf(root).map((c) => c.dataset.id), ['h', 'w']);
});

test('view: two 진행 todos (bad data) → the first in list order on the card, both in the list', () => {
  const now = Date.parse('2026-11-30T11:05:00+09:00');
  const base = { text: '', owner: 'ops', item: 'i', heldMs: 0, heldSince: null, ended: null, added: '', started: '2026-11-30T09:00:00+09:00' };
  const todos = [
    { ...base, id: 'w', title: '1. 대기', state: 'waiting', started: null },
    { ...base, id: 'b', title: '2. 둘째', state: 'active' },
    { ...base, id: 'a', title: '3. 셋째', state: 'active' },
  ];
  const root = buildTodo(fakeDoc(), { todos, items: {}, nowMs: now, today: '2026-11-30' });
  assert.deepEqual(byClass(sideOf(root, 'todo-cardside'), 'todo-card').map((c) => c.dataset.id), ['b']);
  assert.deepEqual(rowsOf(root).map((c) => c.dataset.id), ['b', 'a', 'w']);
  assert.equal(byClass(root.children[0], 'todo-count')[0].textContent, '할일 3 · 진행 2 · 대기 1 · 보류 0');
});

test('view: 종료 제안 on the card when its inbox item is close_proposed', () => {
  const now = Date.parse('2026-11-30T11:05:00+09:00');
  const base = { text: '', owner: 'ops', heldMs: 0, heldSince: null, ended: null, added: '2026-11-30T08:00:00+09:00', started: '2026-11-30T09:00:00+09:00' };
  const items = { cp: { state: 'close_proposed', timeline: [] }, ip: { state: 'in_progress', timeline: [] } };
  const markOf = (todos) => {
    const card = byClass(buildTodo(fakeDoc(), { todos, items, nowMs: now, today: '2026-11-30' }), 'todo-card')[0];
    return byClass(byClass(card, 'todo-head')[0], 'todo-close').map((e) => e.textContent);
  };
  assert.deepEqual(markOf([{ ...base, id: 'a', title: '1. 가', item: 'cp', state: 'active' }]), ['종료 제안'], 'in the head line of the card');
  assert.deepEqual(markOf([{ ...base, id: 'b', title: '3. 다', item: 'ip', state: 'active' }]), []);
});

test('view: list rows of 진행·보류·대기 carry · 종료 제안 before the owner when the item is close_proposed; done rows do not', () => {
  const now = Date.parse('2026-11-30T11:05:00+09:00');
  const base = { text: '', owner: 'ops', heldMs: 0, heldSince: null, ended: null, added: '2026-11-30T08:00:00+09:00', started: '2026-11-30T09:00:00+09:00' };
  // waiting rows added at `now`: 「등록 오늘」 on any machine time zone (08:00+09:00 is the day
  // before in UTC); the midnight boundary itself is the addedText test above
  const justNow = '2026-11-30T11:05:00+09:00';
  const items = { cp: { state: 'close_proposed', timeline: [] }, ip: { state: 'in_progress', timeline: [] } };
  const todos = [
    { ...base, id: 'a', title: '1. 가', item: 'cp', state: 'active' },
    { ...base, id: 'h', title: '2. 나', item: 'cp', state: 'held', heldSince: '2026-11-30T10:00:00+09:00' },
    { ...base, id: 'w', title: '3. 다', item: 'cp', state: 'waiting', started: null, added: justNow },
    { ...base, id: 'x', title: '4. 라', item: 'ip', state: 'waiting', started: null, added: justNow },
    { ...base, id: 'y', title: '5. 마', item: 'gone', state: 'held', heldSince: '2026-11-30T10:00:00+09:00' },
    { ...base, id: 'd', title: '6. 바', item: 'cp', state: 'done', ended: '2026-11-30T10:40:00+09:00' },
  ];
  const root = buildTodo(fakeDoc(), { todos, items, showDone: true, nowMs: now, today: '2026-11-30' });
  const rows = Object.fromEntries(rowsOf(sideOf(root, 'todo-listside')).map((r) => [r.dataset.id, r]));
  assert.deepEqual(Object.fromEntries(Object.entries(rows).map(([id, r]) => [id, r.textContent])), {
    a: '▶ 1번 가 · 종료 제안 · ops',
    h: '⏸ 2번 나 · 종료 제안 · ops · 보류',
    w: '○ 3번 다 · 종료 제안 · ops · 등록 오늘',
    x: '○ 4번 라 · ops · 등록 오늘',
    y: '⏸ 5번 마 · ops · 보류',
    d: '✅ 6번 바 · ops · 걸린 시간 1시간 40분 · 10:40 끝',
  });
  // the mark is its own span, coloured like the card's (todo-close)
  assert.deepEqual(Object.fromEntries(Object.entries(rows).map(([id, r]) => [id, byClass(r, 'todo-close').map((e) => e.textContent)])), {
    a: ['종료 제안'], h: ['종료 제안'], w: ['종료 제안'], x: [], y: [], d: [],
  });
  // hover too
  assert.equal(rows.a.title, '▶ 1. 가 · 종료 제안 · ops');
  assert.equal(rows.h.title, '⏸ 2. 나 · 종료 제안 · ops · 보류');
  assert.equal(rows.w.title, '○ 3. 다 · 종료 제안 · ops · 등록 오늘');
  assert.equal(rows.d.title, '✅ 6. 바 · ops · 걸린 시간 1시간 40분 · 10:40 끝');
  // the card keeps its own mark
  assert.deepEqual(byClass(byClass(root, 'todo-card')[0], 'todo-close').map((e) => e.textContent), ['종료 제안']);
});

test('view: the focused side is marked (card | list), none by default', () => {
  const now = Date.parse('2026-11-30T11:05:00+09:00');
  const todos = [{ id: 'a', title: '1. 가', text: '', owner: 'ops', item: 'i', state: 'active', added: '', started: '2026-11-30T09:00:00+09:00', heldMs: 0, heldSince: null, ended: null }];
  const focused = (focus) => {
    const root = buildTodo(fakeDoc(), { todos, items: {}, nowMs: now, today: '2026-11-30', focus });
    return byClass(root, 'todo-side').filter((s) => s.classList.contains('focus')).map((s) => (s.classList.contains('todo-cardside') ? 'card' : 'list'));
  };
  assert.deepEqual(focused('card'), ['card']);
  assert.deepEqual(focused('list'), ['list']);
  assert.deepEqual(focused(undefined), []);
});

test('view: no todo at all → only the TODO_EMPTY line (no halves, no empty card); an error line stays above it', () => {
  const now = Date.parse('2026-11-30T11:05:00+09:00');
  for (const todos of [[], undefined, null]) {
    const empty = buildTodo(fakeDoc(), { todos, items: {}, nowMs: now, today: '2026-11-30', focus: 'card' });
    assert.deepEqual(empty.children.map((c) => [c.className || [...c.classList.set].join(' '), c.textContent]), [['todo-empty', '할일 없음 — dispatcher에게 말하면 추가합니다']], String(todos));
    assert.deepEqual([...byClass(empty, 'todo-split'), ...byClass(empty, 'todo-side'), ...byClass(empty, 'todo-card-empty')], []);
  }
  const failed = buildTodo(fakeDoc(), { todos: [], items: {}, nowMs: now, today: '2026-11-30', error: '디스크 오류' });
  assert.deepEqual(failed.children.map((c) => c.textContent), ['할일 목록을 읽을 수 없습니다: 디스크 오류', '할일 없음 — dispatcher에게 말하면 추가합니다']);
});

test('view: todos but nothing unfinished → the head line keeps only the key hint (no counts); the empty card and the list (empty text + done fold) as before', () => {
  const now = Date.parse('2026-11-30T11:05:00+09:00');
  const onlyDone = buildTodo(fakeDoc(), {
    todos: [{ id: 'd', title: '끝', owner: 'ops', item: 'i', state: 'done', added: '', started: null, heldMs: 0, heldSince: null, ended: '2026-11-30T10:00:00+09:00' }],
    items: {}, nowMs: now, today: '2026-11-30',
  });
  const head = byClass(onlyDone, 'todo-summary');
  assert.equal(head.length, 1, 'the key hint stays (plan 261202 §9)');
  assert.deepEqual(byClass(head[0], 'todo-count'), []);
  assert.equal(byClass(head[0], 'todo-keys')[0].textContent, 'h 카드 · j/k 고르기 · Enter 펼침 · s 진행 · b 보류 · c 완료 · o 인박스 · p PR · z 완료 목록');
  assert.equal(byClass(sideOf(onlyDone, 'todo-cardside'), 'todo-card-empty')[0].textContent, TODO_CARD_EMPTY);
  const list = sideOf(onlyDone, 'todo-listside');
  assert.equal(byClass(list, 'todo-empty')[0].textContent, '할일 없음 — dispatcher에게 말하면 추가합니다');
  assert.equal(byClass(list, 'todo-done-toggle')[0].textContent, '완료한 업무 (1) ▸');
});

// ---------------------------------------------------------------- the mounted applet (fake DOM + Tauri)
// Same approach as dashboard.test.mjs (fakeDocument / setupDash / press), plus the simple
// selectors todo.js queries ('.a.b', 'tag.a', '.a[data-x]') and a recorded minute timer.

/** Minimal DOM: elements keep children/text/attributes/parents; any innerHTML use throws. */
function fakeDom() {
  const doc = { activeElement: null };
  const camel = (s) => s.replace(/-([a-z])/g, (_, c) => c.toUpperCase());
  const matches = (el, sel) => {
    const m = /^([a-z]*)((?:\.[\w-]+)*)(?:\[data-([\w-]+)\])?$/.exec(sel);
    if (!m) throw new Error(`fakeDom: unsupported selector ${sel}`);
    if (!el.classList) return false;
    if (m[1] && el.tagName !== m[1].toUpperCase()) return false;
    if (!m[2].split('.').filter(Boolean).every((c) => el.classList.contains(c))) return false;
    return !m[3] || el.dataset[camel(m[3])] != null;
  };
  const textNode = (t) => ({ tagName: '#text', children: [], textContent: String(t), contains: () => false });
  const mk = (tag) => {
    const classes = new Set();
    const el = {
      tagName: String(tag).toUpperCase(),
      children: [],
      parent: null,
      dataset: {},
      listeners: {},
      _text: '',
      title: '',
      classList: {
        add: (...c) => c.forEach((x) => classes.add(x)),
        remove: (...c) => c.forEach((x) => classes.delete(x)),
        toggle: (c, on) => ((on === undefined ? !classes.has(c) : on) ? classes.add(c) : classes.delete(c)),
        contains: (c) => classes.has(c),
      },
      get className() {
        return [...classes].join(' ');
      },
      set className(v) {
        classes.clear();
        String(v).split(/\s+/).filter(Boolean).forEach((c) => classes.add(c));
      },
      set textContent(v) {
        this._text = String(v);
        this.children = [];
      },
      get textContent() {
        return this._text + this.children.map((c) => c.textContent).join('');
      },
      set innerHTML(_) {
        throw new Error('innerHTML used');
      },
      append(...c) {
        c.forEach((x) => this.appendChild(typeof x === 'string' ? textNode(x) : x));
      },
      appendChild(c) {
        c.parent = this;
        this.children.push(c);
        return c;
      },
      replaceChildren(...c) {
        this.children = [];
        this.append(...c);
      },
      addEventListener(t, f) {
        (this.listeners[t] ||= []).push(f);
      },
      removeEventListener(t, f) {
        this.listeners[t] = (this.listeners[t] || []).filter((x) => x !== f);
      },
      contains(n) {
        return n === this || this.children.some((c) => c.contains && c.contains(n));
      },
      closest(sel) {
        for (let n = this; n; n = n.parent) if (matches(n, sel)) return n;
        return null;
      },
      querySelectorAll(sel) {
        return all(this).slice(1).filter((n) => matches(n, sel));
      },
      querySelector(sel) {
        return this.querySelectorAll(sel)[0] || null;
      },
      focus() {
        doc.activeElement = this;
      },
      remove() {
        if (this.parent) this.parent.children = this.parent.children.filter((c) => c !== this);
      },
      scrollIntoView() {},
    };
    return el;
  };
  doc.createElement = mk;
  doc.createTextNode = textNode;
  doc.body = mk('body');
  return doc;
}

const settle = async () => {
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
};

const TODOS = {
  version: 1,
  todos: [
    { id: 't0', title: '6. 대기 일', text: '', owner: 'ops', item: 'i0', state: 'waiting', added: '2026-11-30T08:00:00+09:00', started: null, heldMs: 0, heldSince: null, ended: null },
    { id: 't1', title: '정산 재실행', text: '', owner: 'billing', item: 'i1', state: 'active', started: '2026-11-30T09:00:00+09:00', heldMs: 0, heldSince: null, ended: null },
    { id: 't2', title: '배포 확인', text: '', owner: 'ops', item: 'i2', state: 'held', started: '2026-11-30T09:00:00+09:00', heldMs: 0, heldSince: '2026-11-30T10:10:00+09:00', ended: null },
    { id: 't3', title: '끝난 일', text: '', owner: 'ops', item: 'i3', state: 'done', started: '2026-11-30T09:00:00+09:00', heldMs: 0, heldSince: null, ended: '2026-11-30T10:40:00+09:00' },
  ],
};
const ITEMS = {
  version: 4,
  items: [{ id: 'i1', timeline: [{ at: '2026-11-30T10:30:00+09:00', who: 'billing', kind: { type: 'note' }, text: 'PR https://github.com/a/b/pull/12 올림' }] }],
  unknownOwners: [],
};

/**
 * Fake Tauri (invoke + event listen), localStorage and minute timer. `todoList` answers each
 * todo_list call (default: TODOS). Timers of 1 s or more (the minute timer) are recorded in
 * `t.timers` and never run by themselves; `t.cleared` holds what clearTimeout got.
 */
function setupTodo({ todoList = async () => TODOS, inboxList = async () => ITEMS, todoChange = async () => ({ warning: null, resumed: null }) } = {}) {
  // asked: [msg, opts] of each Y/N dialog; answer: its reply (or a function returning it / a promise)
  const t = { calls: [], listeners: {}, opened: [], urls: [], toasts: [], kinds: [], asked: [], answer: false, timers: [], cleared: [], storage: new Map() };
  globalThis.document = fakeDom();
  globalThis.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        t.calls.push([cmd, args]);
        if (cmd === 'todo_list') return todoList();
        if (cmd === 'inbox_list') return inboxList();
        if (cmd === 'todo_change') return todoChange(args);
        return null;
      },
    },
    event: {
      listen: async (ev, cb) => {
        (t.listeners[ev] ||= []).push(cb);
        return () => {
          t.listeners[ev] = t.listeners[ev].filter((x) => x !== cb);
        };
      },
    },
  };
  globalThis.localStorage = {
    getItem: (k) => (t.storage.has(k) ? t.storage.get(k) : null),
    setItem: (k, v) => t.storage.set(k, String(v)),
  };
  t.realSetTimeout = globalThis.setTimeout;
  t.realClearTimeout = globalThis.clearTimeout;
  globalThis.setTimeout = (fn, ms, ...a) => {
    if (!(ms >= 1000)) return t.realSetTimeout(fn, ms, ...a);
    const timer = { fn, ms };
    t.timers.push(timer);
    return timer;
  };
  globalThis.clearTimeout = (id) => {
    if (t.timers.includes(id)) t.cleared.push(id);
    else t.realClearTimeout(id);
  };
  t.emit = (ev) => (t.listeners[ev] || []).forEach((cb) => cb({ payload: { version: 9 } }));
  t.count = (cmd) => t.calls.filter((c) => c[0] === cmd).length;
  configureTodo({
    openItem: (itemId, fromPane) => t.opened.push([itemId, fromPane]),
    openUrl: (url) => t.urls.push(url),
    toast: (m, kind) => {
      t.toasts.push(String(m));
      t.kinds.push(kind);
    },
    confirm: async (msg, opts) => {
      t.asked.push([msg, opts]);
      return typeof t.answer === 'function' ? t.answer() : t.answer;
    },
  });
  return t;
}

function teardownTodo(t, view) {
  view.dispose();
  globalThis.setTimeout = t.realSetTimeout;
  globalThis.clearTimeout = t.realClearTimeout;
  delete globalThis.document;
  delete globalThis.__TAURI__;
  delete globalThis.localStorage;
}

const press = (root, code, extra = {}) => {
  const ev = { code, target: root, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, isComposing: false, repeat: false, defaultPrevented: false, ...extra };
  ev.preventDefault = () => {
    ev.defaultPrevented = true;
  };
  ev.stopPropagation = () => {};
  for (const f of root.listeners.keydown || []) f(ev);
  return ev;
};

const mouse = (root, target, extra = {}) => {
  const ev = { target, button: 0, defaultPrevented: false, ...extra };
  ev.preventDefault = () => {
    ev.defaultPrevented = true;
  };
  for (const f of root.listeners.mousedown || []) f(ev);
  return ev;
};

const hasClass = (c) => (e) => !!(e.classList && e.classList.contains(c));
const rowsOfList = (root) => all(root).filter(hasClass('todo-row'));
const idsOf = (root) => rowsOfList(root).map((c) => c.dataset.id);
const selOf = (root) => rowsOfList(root).filter(hasClass('sel')).map((c) => c.dataset.id);

test('mounted: reads todo_list and inbox_list once, draws the cards and the ↳ note; events re-read', async () => {
  const t = setupTodo();
  const v = mountTodo('todo-pane');
  try {
    await settle();
    assert.deepEqual([t.count('todo_list'), t.count('inbox_list')], [1, 1]);
    assert.deepEqual(t.calls.find((c) => c[0] === 'inbox_list')[1], { showDone: true }, 'notes of done items too');
    assert.deepEqual(idsOf(v.el), ['t1', 't2', 't0'], '진행 → 보류 → 대기, done card folded');
    assert.ok(v.el.textContent.includes('↳ ') && v.el.textContent.includes('PR #12'), v.el.textContent);
    assert.deepEqual(selOf(v.el), ['t1'], 'first card selected');
    t.emit('todo-changed');
    await settle();
    assert.deepEqual([t.count('todo_list'), t.count('inbox_list')], [2, 1]);
    t.emit('inbox-changed');
    await settle();
    assert.deepEqual([t.count('todo_list'), t.count('inbox_list')], [2, 2]);
  } finally {
    teardownTodo(t, v);
  }
});

const sideFocus = (root) => all(root).filter((e) => hasClass('todo-side')(e) && hasClass('focus')(e)).map((e) => (hasClass('todo-cardside')(e) ? 'card' : 'list'));

test('mounted sides: the list first (plan 261202 §8); h/← the card, l/→ the list, Tab swaps — the focused side is drawn', async () => {
  const t = setupTodo();
  const v = mountTodo('todo-pane');
  try {
    await settle();
    const root = v.el;
    assert.deepEqual(sideFocus(root), ['list']);
    for (const [code, side] of [['KeyH', 'card'], ['KeyL', 'list'], ['ArrowLeft', 'card'], ['ArrowRight', 'list'], ['Tab', 'card'], ['Tab', 'list'], ['KeyL', 'list']]) {
      assert.ok(press(root, code).defaultPrevented, code);
      assert.deepEqual(sideFocus(root), [side], code);
    }
    // a re-read keeps the side
    press(root, 'KeyH');
    t.emit('todo-changed');
    await settle();
    assert.deepEqual(sideFocus(root), ['card']);
    // Alt+h / Alt+l are the app's pane focus (the router takes them first); Shift+Tab only stays in
    for (const [code, extra] of [['KeyH', { altKey: true }], ['KeyL', { altKey: true }], ['KeyL', { ctrlKey: true, altKey: true }], ['ArrowRight', { shiftKey: true }]]) {
      assert.equal(press(root, code, extra).defaultPrevented, false, code);
      assert.deepEqual(sideFocus(root), ['card'], code);
    }
    assert.ok(press(root, 'Tab', { shiftKey: true }).defaultPrevented, 'Shift+Tab never leaves the applet');
    assert.deepEqual(sideFocus(root), ['card'], 'and does not swap');
    assert.ok(press(root, 'Tab', { repeat: true }).defaultPrevented);
    assert.deepEqual(sideFocus(root), ['card'], 'a held Tab does not flicker');
    press(root, 'KeyL', { defaultPrevented: true }); // the router already took it
    assert.deepEqual(sideFocus(root), ['card']);
  } finally {
    teardownTodo(t, v);
  }
});

const openOf = (root) => rowsOfList(root).filter((r) => byClass(r, 'todo-detail').length).map((r) => r.dataset.id);

test('mounted keys: the list first, its line open; Enter folds / unfolds in place (j/k keep it), o opens the inbox item, z folds the done ones; chords ignored', async () => {
  const t = setupTodo();
  const v = mountTodo('todo-pane');
  try {
    await settle();
    const root = v.el;
    assert.deepEqual([sideFocus(root), selOf(root), openOf(root)], [['list'], ['t1'], ['t1']]);
    // Enter stays in the pane: the selected line folds / unfolds; j/k keep it folded or open
    assert.ok(press(root, 'Enter').defaultPrevented);
    assert.deepEqual([selOf(root), openOf(root)], [['t1'], []]);
    assert.ok(press(root, 'KeyJ').defaultPrevented);
    assert.deepEqual([selOf(root), openOf(root)], [['t2'], []], 'folded stays folded');
    assert.ok(press(root, 'NumpadEnter').defaultPrevented);
    assert.deepEqual(openOf(root), ['t2']);
    assert.deepEqual(t.opened, [], 'Enter never leaves the pane');
    // o: the selected line's inbox item (what Enter did before)
    assert.ok(press(root, 'KeyO').defaultPrevented);
    assert.deepEqual(t.opened, [['i2', 'todo-pane']]);
    assert.equal(press(root, 'KeyO', { repeat: true }).defaultPrevented, false, 'a held o is not ours');
    assert.equal(t.opened.length, 1);
    // z: done rows shown (and remembered), again: folded
    press(root, 'KeyZ');
    assert.deepEqual(idsOf(root), ['t1', 't2', 't0', 't3']);
    assert.ok(rowsOfList(root)[3].classList.contains('done'));
    assert.ok(root.textContent.includes('완료한 업무 (1) ▾'));
    assert.equal(t.storage.get('agentboard.todo.showDone'), '1');
    press(root, 'ArrowDown');
    assert.deepEqual(selOf(root), ['t0'], '↓ walks 보류 → 대기');
    press(root, 'KeyJ');
    assert.deepEqual(selOf(root), ['t3'], 'j walks into the unfolded done rows');
    press(root, 'ArrowUp');
    press(root, 'KeyK');
    assert.deepEqual(selOf(root), ['t2']);
    press(root, 'KeyJ');
    press(root, 'KeyJ');
    press(root, 'KeyZ');
    assert.deepEqual(idsOf(root), ['t1', 't2', 't0']);
    assert.equal(t.storage.get('agentboard.todo.showDone'), '0');
    assert.deepEqual(selOf(root), ['t0'], 'a folded selection falls back to its neighbour');
    press(root, 'KeyO');
    assert.deepEqual(t.opened.at(-1), ['i0', 'todo-pane'], 'a waiting row opens its item too');
    press(root, 'Enter'); // fold t0, so the card's Enter below has to open again
    assert.deepEqual(openOf(root), []);
    // the card: o = the 진행 todo's item; Enter = to the list with the 진행 line selected and open
    press(root, 'KeyH');
    press(root, 'KeyO');
    assert.deepEqual(t.opened.at(-1), ['i1', 'todo-pane']);
    assert.ok(press(root, 'Enter').defaultPrevented);
    assert.deepEqual([sideFocus(root), selOf(root), openOf(root)], [['list'], ['t1'], ['t1']]);
    // k on the card side goes to the list without moving
    press(root, 'KeyH');
    press(root, 'KeyK');
    assert.deepEqual([sideFocus(root), selOf(root)], [['list'], ['t1']]);
    // app chords belong to the key router: nothing moves, nothing opens
    const opened = t.opened.length;
    assert.equal(press(root, 'KeyK', { altKey: true }).defaultPrevented, false);
    assert.equal(press(root, 'Enter', { ctrlKey: true }).defaultPrevented, false);
    assert.equal(press(root, 'KeyO', { ctrlKey: true }).defaultPrevented, false, 'Ctrl+Alt+o = app.todo');
    assert.equal(press(root, 'KeyZ', { altKey: true }).defaultPrevented, false, 'Alt+z = pane maximize');
    assert.deepEqual([selOf(root), openOf(root)], [['t1'], ['t1']]);
    assert.equal(t.opened.length, opened);
    assert.equal(t.storage.get('agentboard.todo.showDone'), '0');
    // a key the router already took is not handled again
    press(root, 'KeyK', { defaultPrevented: true });
    assert.deepEqual(selOf(root), ['t1']);
    // no delete / edit keys (s/b/c/o: plan 261202 B2 tests; p = PR, K4)
    for (const code of ['KeyD', 'KeyX', 'Space', 'Delete']) assert.equal(press(root, code).defaultPrevented, false, code);
    assert.equal(t.calls.filter((c) => !['todo_list', 'inbox_list'].includes(c[0])).length, 0, 'no command but the two reads');
  } finally {
    teardownTodo(t, v);
  }
});

test('mounted: no 진행 todo → the empty card; o there opens nothing, Enter only goes to the list (its line open)', async () => {
  const t = setupTodo({ todoList: async () => ({ version: 1, todos: TODOS.todos.filter((x) => x.state !== 'active') }) });
  const v = mountTodo('todo-pane');
  try {
    await settle();
    const root = v.el;
    assert.ok(root.textContent.includes(TODO_CARD_EMPTY));
    assert.deepEqual([sideFocus(root), selOf(root)], [['list'], ['t2']]);
    press(root, 'KeyJ'); // t0
    press(root, 'Enter'); // folded
    press(root, 'KeyH');
    assert.deepEqual(sideFocus(root), ['card']);
    assert.ok(press(root, 'KeyO').defaultPrevented);
    assert.deepEqual(t.opened, []);
    assert.ok(press(root, 'Enter').defaultPrevented);
    assert.deepEqual([sideFocus(root), selOf(root), openOf(root)], [['list'], ['t0'], ['t0']], 'the selection kept, opened');
    press(root, 'KeyO');
    assert.deepEqual(t.opened, [['i0', 'todo-pane']], 'the list still opens its line');
  } finally {
    teardownTodo(t, v);
  }
});

test('mounted mouse: PR link opens the browser; the card focuses the card; a row or the fold line focuses the list', async () => {
  const t = setupTodo();
  const v = mountTodo('todo-pane');
  try {
    await settle();
    const root = v.el;
    const pr = () => all(root).find(hasClass('todo-pr'));
    assert.ok(mouse(root, pr()).defaultPrevented, 'keeps DOM focus where it is');
    assert.deepEqual(t.urls, ['https://github.com/a/b/pull/12']);
    mouse(root, pr(), { button: 2 });
    assert.equal(t.urls.length, 1, 'right button does not open');
    mouse(root, all(root).find(hasClass('todo-done-toggle')));
    assert.deepEqual(idsOf(root), ['t1', 't2', 't0', 't3']);
    assert.deepEqual(sideFocus(root), ['list']);
    mouse(root, all(root).find(hasClass('todo-title'))); // inside the card
    assert.deepEqual(sideFocus(root), ['card']);
    mouse(root, all(rowsOfList(root)[1]).find(hasClass('todo-no')) || rowsOfList(root)[1]);
    assert.deepEqual([sideFocus(root), selOf(root)], [['list'], ['t2']]);
    assert.deepEqual(t.opened, [], 'a click only selects');
  } finally {
    teardownTodo(t, v);
  }
});

test('mounted: a late older todo_list answer is dropped; a failed read shows the error line', async () => {
  const pending = [];
  const t = setupTodo({ todoList: () => new Promise((resolve, reject) => pending.push({ resolve, reject })) });
  const v = mountTodo('todo-pane');
  try {
    await settle();
    pending[0].resolve({ version: 5, todos: [TODOS.todos[1]] });
    await settle();
    assert.deepEqual(idsOf(v.el), ['t1']);
    t.emit('todo-changed');
    t.emit('todo-changed');
    await settle();
    assert.equal(pending.length, 3);
    pending[2].resolve({ version: 7, todos: TODOS.todos.slice(0, 3) });
    await settle();
    assert.deepEqual(idsOf(v.el), ['t1', 't2', 't0']);
    pending[1].resolve({ version: 6, todos: [] }); // older request, older version: dropped
    await settle();
    assert.deepEqual(idsOf(v.el), ['t1', 't2', 't0']);
    assert.ok(!v.el.textContent.includes('할일 없음'));
    t.emit('todo-changed');
    await settle();
    pending[3].reject('디스크 오류');
    await settle();
    assert.ok(v.el.textContent.includes('할일 목록을 읽을 수 없습니다: 디스크 오류'), v.el.textContent);
    assert.deepEqual(idsOf(v.el), ['t1', 't2', 't0'], 'the last list stays');
  } finally {
    teardownTodo(t, v);
  }
});

test('mounted minute timer: next minute, only the card elapsed text, re-armed; dispose clears it and unlistens', async (tc) => {
  // a pinned clock (restored when the test ends), mid-minute: on the real clock the mount and the
  // tick could fall in different minutes (the elapsed text moves on) or days (the tick redraws all),
  // and a mount in a minute's last second arms the timer below setupTodo's 1000 ms capture
  const NOW = T('2026-11-30T11:05:30+09:00');
  tc.mock.method(Date, 'now', () => NOW);
  const t = setupTodo();
  const v = mountTodo('todo-pane');
  try {
    await settle();
    assert.equal(t.timers.length, 1);
    assert.equal(t.timers[0].ms, 30000, 'to the next whole minute');
    const span = () => all(v.el).find((e) => hasClass('todo-elapsed')(e) && e.dataset.id === 't1');
    const node = span();
    const before = node.textContent;
    assert.equal(before, '2시간 05분', 'started 09:00');
    assert.ok(all(byClass(v.el, 'todo-cardside')[0]).includes(node), 'the card carries the timer');
    assert.deepEqual(all(v.el).filter(hasClass('todo-elapsed')).map((e) => e.dataset.id), ['t1'], 'list rows have none');
    const rows = rowsOfList(v.el);
    const rowTexts = rows.map((r) => r.textContent);
    node.textContent = 'x';
    t.timers[0].fn(); // the minute, same day: the card's elapsed text only
    assert.equal(span(), node, 'card not rebuilt');
    assert.equal(node.textContent, before);
    assert.deepEqual(rowsOfList(v.el), rows, 'list not rebuilt');
    assert.deepEqual(rowsOfList(v.el).map((r) => r.textContent), rowTexts);
    assert.deepEqual([t.count('todo_list'), t.count('inbox_list')], [1, 1], 'no IPC on a tick');
    assert.equal(t.timers.length, 2, 're-armed');
    // dispose: the armed timer is cleared and both events are no longer heard
    v.dispose();
    assert.deepEqual(t.cleared, [t.timers[1]]);
    await settle(); // unlisten functions arrive as promises (api.on)
    assert.deepEqual([t.listeners['todo-changed'].length, t.listeners['inbox-changed'].length], [0, 0]);
    t.emit('todo-changed');
    t.emit('inbox-changed');
    await settle();
    assert.deepEqual([t.count('todo_list'), t.count('inbox_list')], [1, 1]);
    t.timers[1].fn(); // a tick that raced the dispose does nothing
    assert.equal(t.timers.length, 2);
  } finally {
    teardownTodo(t, v); // dispose twice is a no-op
  }
});

test('app.js mounts kind "todo" and wires card Enter to the inbox applet', () => {
  const src = readFileSync(new URL('../../src/app.js', import.meta.url), 'utf8');
  assert.match(src, /kind === 'todo' \? mountTodo\(paneId\)/);
  const start = src.indexOf('configureTodo({');
  assert.ok(start > 0, 'configureTodo is called');
  const cfg = src.slice(start, src.indexOf('\n});', start));
  // the card Enter body is jumpToInboxItem, shared with the tab bar's 「결정 N」 (plan 261204)
  assert.match(cfg, /openItem: \(itemId, fromPane\) => jumpToInboxItem\(itemId, fromPane\)/);
  const at = src.indexOf('function jumpToInboxItem(');
  assert.ok(at > 0, 'jumpToInboxItem');
  const jump = src.slice(at, src.indexOf('\n}\n', at));
  assert.match(jump, /inboxJumpCommand\(current\.workspace, fromPane\)/);
  assert.match(jump, /revealInboxItem\(itemId\)/);
  assert.match(jump, /enqueue\(/, 'a user action, queued like keys');
  assert.match(jump, /toast\('인박스 창이 없습니다'\)/);
  assert.match(jump, /toast\('인박스 목록에 보이지 않는 항목입니다\(완료 숨김 h · 집중근무\)', 'info'\)/);
  assert.match(cfg, /docOpenUrl\(url\)/);
  assert.match(cfg, /^\s*confirm,$/m, 's/b/c ask through the app Y/N dialog (plan 261202 §5)');
});

test('inbox 종료 확인 (c): the dialog counts the unfinished todos of the item (todo_list), none when unreadable', async () => {
  const inboxItem = {
    id: 'i1', ownerTab: 'tb', ownerName: 'billing', title: '정산', state: 'close_proposed', read: true,
    created: '2026-11-30T09:00:00+09:00', source: 'app', check: [], risk: [], refs: [], timeline: [],
  };
  const base = { text: '', owner: 'billing', heldMs: 0, heldSince: null, ended: null, added: '2026-11-30T08:00:00+09:00', started: null };
  let todoList = async () => ({
    version: 3,
    todos: [
      { ...base, id: 'a', title: '1. 가', item: 'i1', state: 'active', started: '2026-11-30T09:00:00+09:00' },
      { ...base, id: 'w', title: '2. 나', item: 'i1', state: 'waiting' },
      { ...base, id: 'd', title: '3. 다', item: 'i1', state: 'done', ended: '2026-11-30T10:00:00+09:00' },
      { ...base, id: 'x', title: '4. 라', item: 'other', state: 'active' },
    ],
  });
  const t = setupTodo({ todoList: () => todoList(), inboxList: async () => ({ version: 1, items: [inboxItem], unknownOwners: [] }) });
  const asked = [];
  let answer = false;
  configureInbox({
    confirm: async (msg) => {
      asked.push(msg);
      return answer;
    },
    toast: (m) => t.toasts.push(String(m)),
  });
  const v = mountInbox();
  try {
    await settle();
    press(v.el, 'KeyC');
    await settle();
    assert.deepEqual(asked, ["'정산' 항목을 완료로 바꿀까요?\n끝나지 않은 할일 2건도 완료됩니다.\n담당 Manager에게 알립니다."]);
    assert.equal(t.count('inbox_confirm_done'), 0, 'declined: nothing changes');
    // todo_list fails: the dialog as before, the confirm still works
    todoList = async () => {
      throw new Error('읽기 실패');
    };
    answer = true;
    press(v.el, 'KeyC');
    await settle();
    assert.equal(asked[1], "'정산' 항목을 완료로 바꿀까요?\n담당 Manager에게 알립니다.");
    assert.deepEqual(t.calls.filter((c) => c[0] === 'inbox_confirm_done').map((c) => c[1]), [{ id: 'i1' }]);
    assert.ok(t.toasts.includes('완료로 바꿨습니다'), t.toasts.join('|'));
  } finally {
    v.dispose();
    teardownTodo(t, { dispose() {} });
  }
});

test('style.css: the todo pane is a size container; under 520px the card and the list stack (no JS branch)', () => {
  const css = readFileSync(new URL('../../src/style.css', import.meta.url), 'utf8');
  // the body of the top-level rule written exactly `sel { … }` at a line start
  const rule = (sel) => {
    const at = css.indexOf(`\n${sel} {`);
    return at < 0 ? null : css.slice(css.indexOf('{', at) + 1, css.indexOf('}', at));
  };
  assert.match(rule('.todo-applet') || '', /container:\s*todo\s*\/\s*inline-size/);
  assert.match(rule('.todo-split') || '', /display:\s*flex/);
  assert.doesNotMatch(rule('.todo-split') || '', /flex-direction:\s*column/, 'side by side when wide');
  const at = css.indexOf('@container todo (width < 520px)');
  assert.ok(at > 0, '@container todo (width < 520px)');
  const block = css.slice(at, css.indexOf('\n}', at));
  assert.match(block, /\.todo-split\s*\{[^}]*flex-direction:\s*column/);
  // the focused side and the dimmed waiting rows are drawn
  assert.ok(rule('.todo-row.waiting') && /opacity/.test(rule('.todo-row.waiting')));
  assert.ok(css.includes('.todo-side.focus'));
  assert.ok(!css.includes('.todo-card.waiting'), 'old card-per-todo rules are gone');
});

// ---- K4 (plan 261202 인박스종료_키보드): p = the selected todo's PR, from the keyboard
import { prUrlOf } from '../../src/todo-logic.js';

test('keys: p = pr; with a modifier, IME or held it is not ours', () => {
  const k = (code, extra = {}) => ({ code, ...extra });
  assert.equal(todoKeyAction(k('KeyP')), 'pr');
  assert.equal(todoKeyAction(k('KeyP', { shiftKey: true })), null);
  assert.equal(todoKeyAction(k('KeyP', { ctrlKey: true })), null);
  assert.equal(todoKeyAction(k('KeyP', { altKey: true })), null);
  assert.equal(todoKeyAction(k('KeyP', { isComposing: true })), null);
  assert.equal(todoKeyAction(k('KeyP', { repeat: true })), null, 'a held p does not open tabs over and over');
});

test('keys: the todo pane keys stay one action each (j k h l ← → ↑ ↓ Tab Enter z p s b c o)', () => {
  const want = {
    KeyJ: 'down', ArrowDown: 'down', KeyK: 'up', ArrowUp: 'up', KeyH: 'card', ArrowLeft: 'card',
    KeyL: 'list', ArrowRight: 'list', Tab: 'swap', Enter: 'open', NumpadEnter: 'open', KeyZ: 'toggleDone', KeyP: 'pr',
    KeyS: 'start', KeyB: 'hold', KeyC: 'done', KeyO: 'inbox',
  };
  for (const [code, a] of Object.entries(want)) assert.equal(todoKeyAction({ code }), a, code);
  // nothing else is taken (no edit / delete keys: remove · move · add stay the dispatcher's)
  for (const code of ['KeyE', 'KeyD', 'KeyR', 'Space', 'Escape', 'Delete']) assert.equal(todoKeyAction({ code }), null, code);
});

test('prUrlOf: the first PR link of the note that is shown (card: since started, list: the latest)', () => {
  const t = todo('a', 'active'); // started 09:00
  const n = (at, text, who = 'billing') => ({ at, who, kind: { type: 'note' }, text });
  const item = { timeline: [n('2026-11-30T08:30:00+09:00', 'PR https://github.com/a/b/pull/3 이전 일'), n('2026-11-30T10:30:00+09:00', 'PR https://github.com/a/b/pull/12 올림, 참고 https://github.com/a/b/pull/13')] };
  assert.equal(prUrlOf(t, item), 'https://github.com/a/b/pull/12', 'default since = started (the card)');
  assert.equal(prUrlOf(t, item, null), 'https://github.com/a/b/pull/12', 'list: the latest note');
  const before = { timeline: [n('2026-11-30T08:30:00+09:00', 'PR https://github.com/a/b/pull/3 이전 일')] };
  assert.equal(prUrlOf(t, before), null, 'card: a note from before the start is not shown');
  assert.equal(prUrlOf(t, before, null), 'https://github.com/a/b/pull/3');
  assert.equal(prUrlOf(t, { timeline: [n('2026-11-30T10:30:00+09:00', '빌드 중')] }), null, 'no PR link');
  assert.equal(prUrlOf(t, undefined), null, 'no item');
  assert.equal(prUrlOf(null, item), null, 'no todo');
});

test('mounted p: the card / the selected line opens its PR; none → a toast; the PR link says (p)', async () => {
  const t = setupTodo();
  const v = mountTodo('todo-pane');
  try {
    await settle();
    const root = v.el;
    const pr = all(root).find(hasClass('todo-pr'));
    assert.match(pr.title, /\(p\)$/, pr.title);
    press(root, 'KeyH');
    assert.ok(press(root, 'KeyP').defaultPrevented);
    assert.deepEqual(t.urls, ['https://github.com/a/b/pull/12'], 'the card (t1)');
    press(root, 'KeyL'); // list: t1 selected
    press(root, 'KeyP');
    assert.equal(t.urls.length, 2, 'the selected line t1');
    press(root, 'KeyJ'); // t2: its item has no note
    press(root, 'KeyP');
    assert.equal(t.urls.length, 2);
    assert.deepEqual(t.toasts, ['이 할일에는 PR 이 없습니다']);
    assert.deepEqual(t.opened, [], 'p never opens the inbox item');
  } finally {
    teardownTodo(t, v);
  }
});

// ---- K5 (brief 12-02 12:17): the selected list line opens in place
import { todoDetail } from '../../src/todo-logic.js';

const noteAt = (at, text, who = 'billing') => ({ at, who, kind: { type: 'note' }, text });
const pairs = (d) => d.lines.map((l) => [l.label, l.text]);

test('todoDetail: waiting with an instruction — 지시 in full, 담당, 상태, 등록 (today: time only), 인박스, the latest note', () => {
  const t = { id: 'w1', title: '6. Keep-alive 점검', text: '로그 3일치 확인\n  - 끊김 시각 정리', owner: 'RTCmod', item: 'i4', state: 'waiting', added: '2026-11-30T08:00:00+09:00', started: null };
  const item = { title: 'Keep-alive 끊김', state: 'new', timeline: [noteAt('2026-11-29T18:00:00+09:00', '먼저 쓴 노트', 'RTCmod'), noteAt('2026-11-30T10:30:00+09:00', '대기 중에\n쓴 노트', 'RTCmod')] };
  const d = todoDetail(t, item, { nowMs: Date.parse('2026-11-30T11:00:00+09:00'), today: '2026-11-30' });
  assert.deepEqual(pairs(d), [
    ['지시', '로그 3일치 확인\n  - 끊김 시각 정리'],
    ['담당', 'RTCmod'],
    ['상태', '대기'],
    ['등록', '08:00'],
    ['인박스', 'Keep-alive 끊김 · 새 항목'],
  ]);
  assert.deepEqual(d.note, { at: '2026-11-30T10:30:00+09:00', text: '대기 중에 쓴 노트' }, 'a note from before any start shows');
});

test('todoDetail: active — empty instruction points at the inbox item, 등록 on another day, 시작', () => {
  const t = { id: 't1', title: '정산 재실행', text: '  ', owner: 'billing', item: 'i1', state: 'active', added: '2026-11-29T16:40:00+09:00', started: '2026-11-30T09:00:00+09:00' };
  const item = { title: '정산', state: 'in_progress', timeline: [noteAt('2026-11-30T10:30:00+09:00', 'PR https://github.com/a/b/pull/12 올림')] };
  const d = todoDetail(t, item, { nowMs: Date.parse('2026-11-30T11:00:00+09:00'), today: '2026-11-30' });
  assert.deepEqual(pairs(d), [
    ['지시', '없음 — 인박스 항목을 보세요'],
    ['담당', 'billing'],
    ['상태', '진행'],
    ['등록', '11-29 16:40'],
    ['시작', '09:00'],
    ['인박스', '정산 · 진행 중'],
  ]);
  assert.equal(d.note.text, 'PR https://github.com/a/b/pull/12 올림');
});

test('todoDetail: the item is gone (deleted) / not read yet; 보류 · 완료 labels; unreadable 등록', () => {
  const t = { id: 't2', title: '배포', text: 'x', owner: 'ops', item: 'gone', state: 'held', added: 'x', started: '2026-11-30T09:00:00+09:00' };
  const d = todoDetail(t, undefined, { nowMs: Date.parse('2026-11-30T11:00:00+09:00'), today: '2026-11-30' });
  assert.deepEqual(pairs(d).map((p) => p[0]), ['지시', '담당', '상태', '등록', '시작', '인박스']);
  assert.equal(d.lines[2].text, '보류');
  assert.equal(d.lines[3].text, '—');
  assert.equal(d.lines[5].text, '찾을 수 없음(삭제됨)');
  assert.equal(d.note, null);
  const loading = todoDetail(t, undefined, { nowMs: 0, today: '', itemsReady: false });
  assert.equal(loading.lines[5].text, '읽는 중…', 'before inbox_list answers: not 「삭제됨」');
  assert.equal(todoDetail({ ...t, state: 'done' }, undefined, { nowMs: 0, today: '' }).lines[2].text, '완료');
});

const K5_TODOS = (() => {
  const base = { heldMs: 0, heldSince: null, ended: null, added: '2026-11-30T08:00:00+09:00' };
  return [
    { ...base, id: 't1', title: '23) 정산 재실행', text: '', owner: 'billing', item: 'i1', state: 'active', started: '2026-11-30T09:00:00+09:00' },
    { ...base, id: 't2', title: '배포 확인', text: '보류 사유 확인', owner: 'ops', item: 'i2', state: 'held', started: '2026-11-30T09:00:00+09:00', heldSince: '2026-11-30T10:10:00+09:00' },
    // added at K5_AT's now: 「등록 오늘」 on any machine time zone (see the 종료 제안 rows test)
    { ...base, id: 't3', title: '6. Keep-alive 점검', text: '첫 줄\n둘째 줄', owner: 'RTCmod', item: 'i4', state: 'waiting', started: null, added: '2026-11-30T11:00:00+09:00' },
  ];
})();
const K5_ITEMS = {
  i1: { title: '정산', state: 'in_progress', timeline: [noteAt('2026-11-30T10:30:00+09:00', 'PR https://github.com/a/b/pull/12 올림')] },
  i4: { title: 'Keep-alive', state: 'new', timeline: [] },
};
const K5_AT = { nowMs: Date.parse('2026-11-30T11:00:00+09:00'), today: '2026-11-30' };

test('view: focus on the list → only the selected line opens (line kept, detail below); the card side → none', () => {
  const root = buildTodo(fakeDoc(), { todos: K5_TODOS, items: K5_ITEMS, selected: 't3', focus: 'list', ...K5_AT });
  const rows = rowsOf(root);
  assert.deepEqual(rows.map((r) => byClass(r, 'todo-detail').length), [0, 0, 1]);
  assert.deepEqual(rows.map((r) => r.classList.contains('open')), [false, false, true]);
  const open = rows[2];
  assert.equal(byClass(open, 'todo-line')[0].textContent, '○ 6번 Keep-alive 점검 · RTCmod · 등록 오늘', 'the one line stays on top');
  const detail = byClass(open, 'todo-detail')[0];
  assert.deepEqual(byClass(detail, 'todo-dlabel').map((e) => e.textContent), ['지시', '담당', '상태', '등록', '인박스']);
  assert.equal(byClass(detail, 'todo-dtext')[0].textContent, '첫 줄\n둘째 줄', 'the instruction in full, lines kept');
  // only 지시 wraps (all of it shows); the short values stay one line each, the whole value on hover
  assert.deepEqual(byClass(detail, 'todo-dl').map((l) => l.classList.contains('wrap')), [true, false, false, false, false]);
  const where = byClass(detail, 'todo-dtext')[4];
  assert.equal(where.title, where.textContent);
  assert.equal(where.textContent, 'Keep-alive · 새 항목');
  assert.equal(byClass(detail, 'todo-note').length, 0, 'no note on the item → no ↳ line');
  const card = buildTodo(fakeDoc(), { todos: K5_TODOS, items: K5_ITEMS, selected: 't3', focus: 'card', ...K5_AT });
  assert.equal(byClass(card, 'todo-detail').length, 0);
  const none = buildTodo(fakeDoc(), { todos: K5_TODOS, items: K5_ITEMS, selected: 't3', ...K5_AT });
  assert.equal(byClass(none, 'todo-detail').length, 0, 'no focus (not mounted / unfocused) → none');
});

test('view: the opened line shows the same PR in its ↳ note that p opens (since = null)', () => {
  const root = buildTodo(fakeDoc(), { todos: K5_TODOS, items: K5_ITEMS, selected: 't1', focus: 'list', ...K5_AT });
  const detail = byClass(rowsOf(root)[0], 'todo-detail')[0];
  const note = byClass(detail, 'todo-note')[0];
  assert.ok(note.textContent.startsWith('↳ 10:30 '), note.textContent);
  const a = byClass(note, 'todo-pr')[0];
  assert.equal(a.textContent, 'PR #12');
  assert.equal(a.dataset.url, prUrlOf(K5_TODOS[0], K5_ITEMS.i1, null));
  assert.match(a.title, /\(p\)$/);
});

test('mounted: the opened line follows j/k on the list, closes on the card side; p opens the PR it shows; a click = the keys', async () => {
  const t = setupTodo();
  const v = mountTodo('todo-pane');
  try {
    await settle();
    const root = v.el;
    const opened = () => rowsOfList(root).filter((r) => byClass(r, 'todo-detail').length).map((r) => r.dataset.id);
    assert.deepEqual(opened(), ['t1'], 'the list side has the keys first (plan 261202 §8)');
    press(root, 'KeyL');
    assert.deepEqual(opened(), ['t1']);
    press(root, 'KeyJ');
    assert.deepEqual(opened(), ['t2']);
    press(root, 'KeyK');
    assert.deepEqual(opened(), ['t1']);
    const shown = byClass(byClass(root, 'todo-detail')[0], 'todo-pr')[0];
    press(root, 'KeyP');
    assert.deepEqual(t.urls, [shown.dataset.url]);
    press(root, 'KeyH');
    assert.deepEqual(opened(), []);
    mouse(root, rowsOfList(root)[1]);
    assert.deepEqual(opened(), ['t2']);
    press(root, 'KeyO');
    assert.deepEqual(t.opened, [['i2', 'todo-pane']], 'o opens the inbox item (Enter did before plan 261202)');
  } finally {
    teardownTodo(t, v);
  }
});

test('narrow (stacked) pane: with the keys on the list the card keeps its head line; card-focused and wide stay as they were', () => {
  const css = readFileSync(new URL('../../src/style.css', import.meta.url), 'utf8');
  const at = css.indexOf('@container todo (width < 520px) {');
  assert.ok(at >= 0, 'the narrow container block');
  let end = -1;
  for (let k = css.indexOf('{', at), depth = 0; k < css.length; k++) {
    if (css[k] === '{') depth++;
    else if (css[k] === '}' && --depth === 0) {
      end = k;
      break;
    }
  }
  const narrow = css.slice(at, end);
  const rule = /\.todo-split:has\(> \.todo-listside\.focus\) > \.todo-cardside \{([^}]*)\}/.exec(narrow);
  assert.ok(rule, 'the rule sits inside the narrow block');
  assert.match(rule[1], /max-height:/);
  assert.match(rule[1], /overflow:\s*hidden/, 'no scrollbar in the shrunk card');
  assert.match(narrow, /\.todo-cardside \{ flex: 0 1 auto; max-height: 60%; \}/, 'the card-focused narrow layout is unchanged');
  assert.equal(css.split('.todo-listside.focus').length - 1, 1, 'nowhere else (the wide layout is untouched)');
});

// ---- 할일 칸에서 상태 바꾸기 (plan 261202 할일목록_상태변경 B1): s/b/c/o, 거르기, 확인 문구, 버튼, 안내, 들어오기
import {
  todoActionCheck, todoConfirmText, todoButtons, todoKeysHint, entersFromOtherPane, DONE_TOAST,
} from '../../src/todo-logic.js';

test('keys: s 진행 · b 보류 · c 완료 · o 인박스; modifiers, IME and held ones are not ours', () => {
  const k = (code, extra = {}) => ({ code, ...extra });
  const want = { KeyS: 'start', KeyB: 'hold', KeyC: 'done', KeyO: 'inbox' };
  for (const [code, a] of Object.entries(want)) {
    assert.equal(todoKeyAction(k(code)), a, code);
    for (const mod of ['altKey', 'ctrlKey', 'shiftKey', 'metaKey', 'isComposing']) assert.equal(todoKeyAction(k(code, { [mod]: true })), null, `${mod}+${code}`);
    assert.equal(todoKeyAction(k(code, { repeat: true })), null, `held ${code}: one dialog, not many`);
  }
  assert.equal(todoKeyAction(k('Enter')), 'open', 'Enter keeps its action name (todo.js gives it the new meaning)');
  assert.equal(todoKeyAction(k('NumpadEnter')), 'open');
});

const S = (() => {
  const base = { text: '', heldMs: 0, heldSince: null, ended: null, added: '2026-12-02T08:00:00+09:00' };
  return {
    w: { ...base, id: 'w', title: '6. Keep-alive 점검', owner: 'RTCmod', item: 'iw', state: 'waiting', started: null },
    w2: { ...base, id: 'w2', title: 'OTA 정리', owner: 'ops', item: 'iw2', state: 'waiting', started: null },
    a: { ...base, id: 'a', title: '23) 정산 재실행', owner: 'billing', item: 'ia', state: 'active', started: '2026-12-02T09:00:00+09:00' },
    a2: { ...base, id: 'a2', title: '배포 확인', owner: 'ops', item: 'ia2', state: 'active', started: '2026-12-02T09:00:00+09:00' },
    h: { ...base, id: 'h', title: '7. 보류 일', owner: 'ops', item: 'ih', state: 'held', started: '2026-12-02T09:00:00+09:00', heldSince: '2026-12-02T10:00:00+09:00' },
    d: { ...base, id: 'd', title: '끝난 일', owner: 'ops', item: 'id', state: 'done', started: null, ended: '2026-12-02T10:00:00+09:00' },
  };
})();

test('check: s — 대기 → start, 보류 → resume; already running / another running / done are stopped with a toast', () => {
  const none = [S.w, S.h, S.d];
  assert.deepEqual(todoActionCheck(none, S.w, 'start'), { ok: true, call: 'start' });
  assert.deepEqual(todoActionCheck(none, S.h, 'start'), { ok: true, call: 'resume' });
  assert.deepEqual(todoActionCheck([S.w, S.a], S.a, 'start'), { ok: false, msg: '이미 진행 중인 할일입니다' });
  assert.deepEqual(todoActionCheck([S.w, S.a, S.h], S.w, 'start'), { ok: false, msg: '23번이 진행 중입니다 — 먼저 보류(b)하거나 완료(c)하세요' });
  assert.deepEqual(todoActionCheck([S.w, S.a2, S.h], S.h, 'start'), { ok: false, msg: '『배포 확인』이 진행 중입니다 — 먼저 보류(b)하거나 완료(c)하세요' }, 'no head number: the title');
  assert.deepEqual(todoActionCheck(none, S.d, 'start'), { ok: false, msg: '이미 완료된 할일입니다' });
  // any other state counts as 대기 (as todoCards groups it)
  assert.deepEqual(todoActionCheck([], { ...S.w, state: 'x' }, 'start'), { ok: true, call: 'start' });
});

test('check: b only on the 진행 one; c on any unfinished one; done → 이미 완료', () => {
  const list = [S.w, S.a, S.h, S.d];
  assert.deepEqual(todoActionCheck(list, S.a, 'hold'), { ok: true, call: 'hold' });
  for (const t of [S.w, S.h]) assert.deepEqual(todoActionCheck(list, t, 'hold'), { ok: false, msg: '진행 중인 할일만 보류할 수 있습니다' }, t.id);
  for (const t of [S.w, S.a, S.h]) assert.deepEqual(todoActionCheck(list, t, 'done'), { ok: true, call: 'done' }, t.id);
  for (const a of ['start', 'hold', 'done']) assert.deepEqual(todoActionCheck(list, S.d, a), { ok: false, msg: '이미 완료된 할일입니다' }, a);
  assert.deepEqual(todoActionCheck([S.w, S.a2], S.w, 'done'), { ok: true, call: 'done' }, 'another running one does not stop c');
});

test('check: nothing to act on — the card without a 진행 todo, an empty list', () => {
  for (const a of ['start', 'hold', 'done']) {
    assert.deepEqual(todoActionCheck([S.w], null, a, { card: true }), { ok: false, msg: '진행 중인 할일이 없습니다 — 목록(l)에서 고르세요' }, a);
    assert.deepEqual(todoActionCheck([], null, a, { card: false }), { ok: false, msg: '고른 할일이 없습니다' }, a);
    assert.deepEqual(todoActionCheck([], undefined, a), { ok: false, msg: '고른 할일이 없습니다' }, `${a}: list by default`);
  }
  // the card's todo is the 진행 one: s says so, b / c go through
  assert.deepEqual(todoActionCheck([S.a], S.a, 'start', { card: true }), { ok: false, msg: '이미 진행 중인 할일입니다' });
  assert.deepEqual(todoActionCheck([S.a], S.a, 'hold', { card: true }), { ok: true, call: 'hold' });
  assert.deepEqual(todoActionCheck([S.a], S.a, 'done', { card: true }), { ok: true, call: 'done' });
});

test('confirm texts: 시작 · 재개 · 보류 · 완료 (대기면 한 줄 더), number or title only; 보류·재개 tell nobody', () => {
  assert.equal(todoConfirmText(S.w, 'start'), '6번 『Keep-alive 점검』 — 처리 시작할까요?\n담당 Manager(RTCmod)에게 보냅니다. 인박스 항목이 진행 중으로 바뀝니다.');
  assert.equal(todoConfirmText(S.h, 'resume'), '7번 『보류 일』 — 다시 진행할까요?\n알리지 않습니다 — 기록만 바꾸고 담당 Manager(ops)는 하던 일을 계속합니다.');
  assert.equal(todoConfirmText(S.a, 'hold'), '23번 『정산 재실행』 — 보류할까요?\n알리지 않습니다 — 기록만 바꾸고 담당 Manager(billing)는 하던 일을 계속합니다.');
  const tail = '담당 Manager(billing)에게 알립니다. 인박스 항목은 그대로입니다(항목 종료는 인박스 c).';
  assert.equal(todoConfirmText(S.a, 'done'), `23번 『정산 재실행』 — 완료할까요?\n${tail}`);
  assert.equal(todoConfirmText(S.h, 'done'), '7번 『보류 일』 — 완료할까요?\n담당 Manager(ops)에게 알립니다. 인박스 항목은 그대로입니다(항목 종료는 인박스 c).');
  assert.equal(todoConfirmText(S.w, 'done'), '6번 『Keep-alive 점검』 — 완료할까요?\n시작 전인 할일입니다 — 그래도 완료합니다.\n담당 Manager(RTCmod)에게 알립니다. 인박스 항목은 그대로입니다(항목 종료는 인박스 c).');
  // no head number: the title alone
  assert.equal(todoConfirmText(S.w2, 'start'), '『OTA 정리』 — 처리 시작할까요?\n담당 Manager(ops)에게 보냅니다. 인박스 항목이 진행 중으로 바뀝니다.');
  assert.equal(todoConfirmText(S.a2, 'hold'), '『배포 확인』 — 보류할까요?\n알리지 않습니다 — 기록만 바꾸고 담당 Manager(ops)는 하던 일을 계속합니다.');
});

// ---- 할일 쓰는 법 (plan 261202 보강 12-06): 개인 할일, 보류·재개 알림 없음, 자동 재개 알림 줄
import { PERSONAL, PERSONAL_LINE, isPersonal, todoOwner, resumedToast, NO_ITEM_TOAST } from '../../src/todo-logic.js';

const P = (extra = {}) => ({ ...S.w, id: 'p', title: '3. 치과 예약', owner: '', item: '', ...extra });

test('personal: no owner (empty or blank) = 「개인」 in the owner spots', () => {
  assert.equal(PERSONAL, '개인');
  for (const owner of ['', '  ', null, undefined]) {
    assert.equal(isPersonal({ owner }), true, String(owner));
    assert.equal(todoOwner({ owner }), '개인', String(owner));
  }
  assert.equal(isPersonal(S.a), false);
  assert.equal(todoOwner(S.a), 'billing');
  assert.equal(isPersonal(null), true, 'nothing at all counts as personal (no owner to tell)');
});

test('personal confirm texts: every call says nobody is told (no inbox line); 대기 → 완료 keeps its line', () => {
  assert.equal(PERSONAL_LINE, '개인 할일 — 알릴 곳이 없습니다.');
  assert.equal(todoConfirmText(P(), 'start'), `3번 『치과 예약』 — 처리 시작할까요?\n${PERSONAL_LINE}`);
  assert.equal(todoConfirmText(P({ state: 'held' }), 'resume'), `3번 『치과 예약』 — 다시 진행할까요?\n${PERSONAL_LINE}`);
  assert.equal(todoConfirmText(P({ state: 'active' }), 'hold'), `3번 『치과 예약』 — 보류할까요?\n${PERSONAL_LINE}`);
  assert.equal(todoConfirmText(P({ state: 'active' }), 'done'), `3번 『치과 예약』 — 완료할까요?\n${PERSONAL_LINE}`);
  assert.equal(todoConfirmText(P(), 'done'), `3번 『치과 예약』 — 완료할까요?\n시작 전인 할일입니다 — 그래도 완료합니다.\n${PERSONAL_LINE}`);
  assert.equal(todoConfirmText(P({ title: '서류 정리', owner: ' ' }), 'start'), `『서류 정리』 — 처리 시작할까요?\n${PERSONAL_LINE}`);
});

test('resumed toast: N번 / 『제목』 / not on screen', () => {
  const list = [S.a, S.h, S.a2];
  assert.equal(resumedToast(list, 'h'), '7번을 이어서 진행합니다');
  assert.equal(resumedToast(list, 'a2'), '『배포 확인』을 이어서 진행합니다');
  assert.equal(resumedToast(list, 'gone'), '보류했던 할일을 이어서 진행합니다');
  assert.equal(resumedToast(null, 'h'), '보류했던 할일을 이어서 진행합니다');
});

test('personal detail: 담당 개인, 인박스 없음(개인 할일) — not 「삭제됨」, not 「읽는 중…」', () => {
  for (const itemsReady of [true, false]) {
    const d = todoDetail(P(), undefined, { today: '2026-12-02', itemsReady });
    const byLabel = Object.fromEntries(d.lines.map((l) => [l.label, l.text]));
    assert.equal(byLabel['담당'], '개인');
    assert.equal(byLabel['인박스'], '없음(개인 할일)', `itemsReady ${itemsReady}`);
    assert.equal(d.note, null);
  }
});

test('personal view: the card head, the list line and its hover show 「개인」', () => {
  const todos = [
    { ...P({ id: 'p1', state: 'active', started: '2026-11-30T09:00:00+09:00' }) },
    { ...P({ id: 'p2', title: '서류 정리', added: '2026-11-27T09:00:00+09:00' }) },
  ];
  const root = buildTodo(fakeDoc(), { todos, items: {}, selected: 'p2', focus: 'card', ...K5_AT });
  assert.equal(byClass(byClass(root, 'todo-card')[0], 'todo-owner')[0].textContent, '개인');
  const rows = rowsOf(root);
  assert.equal(rows[0].textContent, '▶ 3번 치과 예약 · 개인');
  assert.equal(rows[1].textContent, '○ 서류 정리 · 개인 · 등록 3일');
  assert.ok(rows[1].title.includes(' · 개인 · '), rows[1].title);
  const opened = buildTodo(fakeDoc(), { todos, items: {}, selected: 'p2', focus: 'list', ...K5_AT });
  const box = byClass(rowsOf(opened)[1], 'todo-detail')[0];
  assert.deepEqual(byClass(box, 'todo-dtext').map((e) => e.textContent).slice(1, 2), ['개인']);
  assert.ok(byClass(box, 'todo-dtext').some((e) => e.textContent === '없음(개인 할일)'));
});

test('buttons: by state — 대기/보류 [진행 (s)] [완료 (c)], 진행 [보류 (b)] [완료 (c)], 완료 none', () => {
  const go = { action: 'start', label: '진행 (s)' };
  const hold = { action: 'hold', label: '보류 (b)' };
  const done = { action: 'done', label: '완료 (c)' };
  assert.deepEqual(todoButtons(S.w), [go, done]);
  assert.deepEqual(todoButtons(S.h), [go, done]);
  assert.deepEqual(todoButtons(S.a), [hold, done]);
  assert.deepEqual(todoButtons(S.d), []);
  assert.deepEqual(todoButtons({ ...S.w, state: 'x' }), [go, done], 'any other state counts as 대기');
  assert.deepEqual(todoButtons(null), []);
});

test('key hints: the card side and the list side (as the README key lines)', () => {
  assert.equal(todoKeysHint('card'), 'l 목록 · Enter 펼침 · s 진행 · b 보류 · c 완료 · o 인박스 · p PR · z 완료 목록');
  assert.equal(todoKeysHint('list'), 'h 카드 · j/k 고르기 · Enter 펼침 · s 진행 · b 보류 · c 완료 · o 인박스 · p PR · z 완료 목록');
  assert.equal(todoKeysHint(null), todoKeysHint('list'), 'no side (not mounted): the list one');
});

test('entering from another pane: focus in a different .pane → true; body, none, inside the applet, its own pane → false', () => {
  // fake nodes: closest('.pane') walks to the pane they sit in
  const node = (pane) => ({ closest: (sel) => (sel === '.pane' ? pane : null) });
  const own = { id: 'own' };
  const other = { id: 'other' };
  const root = node(own);
  assert.equal(entersFromOtherPane(node(other), root), true, 'from another pane (terminal, inbox, …)');
  assert.equal(entersFromOtherPane(null, root), false, 'no focus');
  assert.equal(entersFromOtherPane(node(null), root), false, 'body: a dialog / the palette closed');
  assert.equal(entersFromOtherPane(node(own), root), false, 'already inside the todo applet (its pane)');
  assert.equal(entersFromOtherPane({}, root), false, 'a node without closest');
  assert.equal(entersFromOtherPane(node(other), {}), true, 'a root outside any pane: another pane still counts');
});

test('success toasts: 시작했습니다 · 다시 진행합니다 · 보류했습니다 · 완료했습니다', () => {
  assert.deepEqual(DONE_TOAST, { start: '시작했습니다', resume: '다시 진행합니다', hold: '보류했습니다', done: '완료했습니다' });
});

// ---- B2: the applet DOM — buttons, head-line hint, Enter in place, o, Y/N dialog, list side first

const btnsOf = (n) => byClass(n, 'todo-btn').map((b) => [b.dataset.action, b.textContent]);
const B_GO = ['start', '진행 (s)'];
const B_HOLD = ['hold', '보류 (b)'];
const B_DONE = ['done', '완료 (c)'];

test('view: buttons — the card (진행: 보류 · 완료) at its bottom, the opened line by state, none on done or a closed line', () => {
  const doneTodo = { ...K5_TODOS[0], id: 't9', title: '9. 끝난 일', state: 'done', ended: '2026-11-30T10:40:00+09:00' };
  const todos = [...K5_TODOS, doneTodo];
  const view = (selected, extra = {}) => buildTodo(fakeDoc(), { todos, items: K5_ITEMS, selected, focus: 'list', showDone: true, ...K5_AT, ...extra });
  const root = view('t3');
  const card = byClass(root, 'todo-card')[0];
  assert.deepEqual(btnsOf(card), [B_HOLD, B_DONE]);
  assert.ok(card.children.at(-1).classList.contains('todo-btns'), 'the last line of the card');
  const b = byClass(card, 'todo-btn')[0];
  assert.deepEqual([b.tagName, b.type, b.tabIndex], ['BUTTON', 'button', -1], 'keys stay letter keys (like the inbox buttons)');
  // the opened line: the buttons are the last part of its detail box
  const opened = (r) => rowsOf(r).find((x) => x.classList.contains('open'));
  const detail = byClass(opened(root), 'todo-detail')[0];
  assert.ok(detail.children.at(-1).classList.contains('todo-btns'));
  assert.deepEqual(btnsOf(opened(root)), [B_GO, B_DONE], '대기');
  assert.deepEqual(btnsOf(opened(view('t2'))), [B_GO, B_DONE], '보류');
  assert.deepEqual(btnsOf(opened(view('t1'))), [B_HOLD, B_DONE], '진행');
  assert.deepEqual(btnsOf(opened(view('t9'))), [], '완료: none');
  assert.equal(byClass(opened(view('t9')), 'todo-btns').length, 0);
  // only the opened line has them; the card keeps its own on either side
  assert.deepEqual(rowsOf(root).map((r) => btnsOf(r).length), [0, 0, 2, 0]);
  const cardSide = view('t3', { focus: 'card' });
  assert.deepEqual(rowsOf(cardSide).map((r) => btnsOf(r).length), [0, 0, 0, 0]);
  assert.deepEqual(btnsOf(byClass(cardSide, 'todo-card')[0]), [B_HOLD, B_DONE]);
});

test('view: open:false folds the selected line (still selected); open by default', () => {
  const closed = buildTodo(fakeDoc(), { todos: K5_TODOS, items: K5_ITEMS, selected: 't3', focus: 'list', open: false, ...K5_AT });
  assert.deepEqual(rowsOf(closed).map((r) => [r.classList.contains('sel'), r.classList.contains('open'), byClass(r, 'todo-detail').length]), [
    [false, false, 0], [false, false, 0], [true, false, 0],
  ]);
  assert.equal(rowsOf(closed)[2].textContent, '○ 6번 Keep-alive 점검 · RTCmod · 등록 오늘', 'the one line, as unselected rows');
  const open = buildTodo(fakeDoc(), { todos: K5_TODOS, items: K5_ITEMS, selected: 't3', focus: 'list', ...K5_AT });
  assert.ok(rowsOf(open)[2].classList.contains('open'));
});

test('view: the head line — counts on the left, the key hint on the right (memo-like), per side; title = the whole hint', () => {
  const head = (focus) => byClass(buildTodo(fakeDoc(), { todos: K5_TODOS, items: K5_ITEMS, selected: 't1', focus, ...K5_AT }), 'todo-summary')[0];
  for (const [focus, side] of [['card', 'card'], ['list', 'list'], [undefined, 'list']]) {
    const h = head(focus);
    assert.deepEqual(h.children.map((c) => [...c.classList.set].join(' ')), ['todo-count', 'todo-keys'], String(focus));
    assert.equal(byClass(h, 'todo-count')[0].textContent, '할일 3 · 진행 1 · 대기 1 · 보류 1');
    const keys = byClass(h, 'todo-keys')[0];
    assert.equal(keys.textContent, todoKeysHint(side), String(focus));
    assert.equal(keys.title, keys.textContent, 'narrow: … and the whole hint on hover');
  }
  assert.notEqual(todoKeysHint('card'), todoKeysHint('list'));
});

test('style.css: the head-line hint is drawn like the memo hint; the todo buttons like the inbox ones', () => {
  const css = readFileSync(new URL('../../src/style.css', import.meta.url), 'utf8');
  const rule = (sel) => {
    const at = css.indexOf(`\n${sel} {`);
    return at < 0 ? '' : css.slice(css.indexOf('{', at) + 1, css.indexOf('}', at));
  };
  assert.match(rule('.todo-summary'), /display:\s*flex/, 'margin-left:auto needs a flex row');
  const keys = rule('.todo-keys');
  for (const re of [/margin-left:\s*auto/, /font-family:\s*var\(--hint-font\)/, /overflow:\s*hidden/, /text-overflow:\s*ellipsis/, /min-width:\s*0/, /white-space:\s*nowrap/]) assert.match(keys, re);
  assert.match(rule('.todo-btns'), /display:\s*flex/);
  assert.match(rule('.todo-btn'), /cursor:\s*pointer/);
  assert.match(rule('.todo-btn'), /var\(--btn-line\)/, 'the inbox button border');
});

const NO_ACTIVE = { version: 1, todos: TODOS.todos.filter((x) => x.state !== 'active') }; // t2 보류, t0 대기, t3 완료
const changes = (t) => t.calls.filter((c) => c[0] === 'todo_change').map((c) => c[1]);

test('mounted s: a waiting line → the Y/N dialog (Y only: enterYes false) → todo_change start → 시작했습니다; N → nothing', async () => {
  const t = setupTodo({ todoList: async () => NO_ACTIVE });
  const v = mountTodo('todo-pane');
  try {
    await settle();
    const root = v.el;
    press(root, 'KeyJ'); // t0 (6. 대기 일, ops)
    assert.ok(press(root, 'KeyS').defaultPrevented);
    await settle();
    const text = '6번 『대기 일』 — 처리 시작할까요?\n담당 Manager(ops)에게 보냅니다. 인박스 항목이 진행 중으로 바뀝니다.';
    assert.deepEqual(t.asked, [[text, { enterYes: false }]]);
    assert.deepEqual(changes(t), [], 'N / Esc: nothing changes');
    assert.deepEqual(t.toasts, []);
    t.answer = true;
    press(root, 'KeyS');
    await settle();
    assert.deepEqual(changes(t), [{ id: 't0', action: 'start' }]);
    assert.deepEqual([t.toasts, t.kinds], [['시작했습니다'], ['info']]);
  } finally {
    teardownTodo(t, v);
  }
});

test('mounted s on 보류 → 다시 진행 dialog → the same todo_change start (core resumes) → 다시 진행합니다', async () => {
  const t = setupTodo({ todoList: async () => NO_ACTIVE });
  const v = mountTodo('todo-pane');
  try {
    await settle();
    t.answer = true;
    press(v.el, 'KeyS'); // t2 selected first
    await settle();
    assert.deepEqual(t.asked.map((a) => a[0]), ['『배포 확인』 — 다시 진행할까요?\n알리지 않습니다 — 기록만 바꾸고 담당 Manager(ops)는 하던 일을 계속합니다.']);
    assert.deepEqual(changes(t), [{ id: 't2', action: 'start' }]);
    assert.deepEqual(t.toasts, ['다시 진행합니다']);
  } finally {
    teardownTodo(t, v);
  }
});

test('mounted b / c: the card 진행 → 보류; c with a warning → 완료했습니다 + the warning; a refusal is toasted as it comes', async () => {
  let reply = async () => ({ warning: null, resumed: null });
  const t = setupTodo({ todoChange: (args) => reply(args) });
  const v = mountTodo('todo-pane');
  try {
    await settle();
    const root = v.el;
    t.answer = true;
    press(root, 'KeyH');
    press(root, 'KeyB');
    await settle();
    assert.equal(t.asked[0][0], '『정산 재실행』 — 보류할까요?\n알리지 않습니다 — 기록만 바꾸고 담당 Manager(billing)는 하던 일을 계속합니다.');
    assert.deepEqual(changes(t), [{ id: 't1', action: 'hold' }]);
    assert.deepEqual(t.toasts, ['보류했습니다']);
    // c on the card: the 진행 one; Manager not told → the warning toast too
    reply = async () => ({ warning: '담당 Manager에게 알리지 못했습니다', resumed: null });
    press(root, 'KeyC');
    await settle();
    assert.equal(t.asked[1][0], '『정산 재실행』 — 완료할까요?\n담당 Manager(billing)에게 알립니다. 인박스 항목은 그대로입니다(항목 종료는 인박스 c).');
    assert.deepEqual(changes(t).at(-1), { id: 't1', action: 'done' });
    assert.deepEqual(t.toasts.slice(1), ['완료했습니다', '담당 Manager에게 알리지 못했습니다']);
    // c on a waiting line: the 시작 전 line; core refuses → its words, no success toast
    reply = async () => {
      throw '담당 Manager 세션이 꺼져 있습니다';
    };
    press(root, 'KeyL');
    press(root, 'KeyJ');
    press(root, 'KeyJ'); // t0
    press(root, 'KeyC');
    await settle();
    assert.equal(t.asked[2][0], '6번 『대기 일』 — 완료할까요?\n시작 전인 할일입니다 — 그래도 완료합니다.\n담당 Manager(ops)에게 알립니다. 인박스 항목은 그대로입니다(항목 종료는 인박스 c).');
    assert.deepEqual(changes(t).at(-1), { id: 't0', action: 'done' });
    assert.deepEqual(t.toasts.slice(3), ['담당 Manager 세션이 꺼져 있습니다']);
  } finally {
    teardownTodo(t, v);
  }
});

test('mounted c on the 진행 one: resumed → 완료했습니다, then 「N번을 이어서 진행합니다」, then the warning', async () => {
  // t1 진행 (정산 재실행), t2 보류 (배포 확인); a numbered held one for the 「N번」 form
  const list = { version: 1, todos: [...TODOS.todos, { ...TODOS.todos[2], id: 't5', title: '5. 하던 일' }] };
  let reply = async () => ({ warning: null, resumed: 't5' });
  const t = setupTodo({ todoList: async () => list, todoChange: (args) => reply(args) });
  const v = mountTodo('todo-pane');
  try {
    await settle();
    t.answer = true;
    press(v.el, 'KeyH');
    press(v.el, 'KeyC');
    await settle();
    assert.deepEqual(changes(t), [{ id: 't1', action: 'done' }]);
    assert.deepEqual([t.toasts, t.kinds], [['완료했습니다', '5번을 이어서 진행합니다'], ['info', 'info']]);
    reply = async () => ({ warning: '담당 Manager에게 알리지 못했습니다', resumed: 't2' });
    press(v.el, 'KeyC');
    await settle();
    assert.deepEqual(t.toasts.slice(2), ['완료했습니다', '『배포 확인』을 이어서 진행합니다', '담당 Manager에게 알리지 못했습니다']);
    // an old-shaped or empty reply: just the success toast
    reply = async () => null;
    press(v.el, 'KeyC');
    await settle();
    assert.deepEqual(t.toasts.slice(5), ['완료했습니다']);
  } finally {
    teardownTodo(t, v);
  }
});

test('mounted personal: 「개인」 on the card, o → 「개인 할일에는 인박스 항목이 없습니다」 (no jump); s → the no-notice dialog', async () => {
  const personal = {
    version: 1,
    todos: [
      { id: 'p1', title: '3. 치과 예약', text: '', owner: '', item: '', state: 'active', added: '2026-11-30T08:00:00+09:00', started: '2026-11-30T09:00:00+09:00', heldMs: 0, heldSince: null, ended: null },
      { id: 'p2', title: '서류 정리', text: '', owner: '', item: '', state: 'waiting', added: '2026-11-30T08:00:00+09:00', started: null, heldMs: 0, heldSince: null, ended: null },
    ],
  };
  const t = setupTodo({ todoList: async () => personal });
  const v = mountTodo('todo-pane');
  try {
    await settle();
    const root = v.el;
    assert.equal(byClass(root, 'todo-owner')[0].textContent, '개인');
    press(root, 'KeyH');
    press(root, 'KeyO');
    press(root, 'KeyL');
    press(root, 'KeyJ'); // p2
    press(root, 'KeyO');
    await settle();
    assert.deepEqual(t.opened, [], 'no inbox jump');
    assert.deepEqual([t.toasts, t.kinds], [[NO_ITEM_TOAST, NO_ITEM_TOAST], ['info', 'info']]);
    assert.equal(NO_ITEM_TOAST, '개인 할일에는 인박스 항목이 없습니다');
    // b on the card: the personal line, no Manager named
    t.answer = false;
    press(root, 'KeyH');
    press(root, 'KeyB');
    await settle();
    assert.equal(t.asked[0][0], `3번 『치과 예약』 — 보류할까요?\n${PERSONAL_LINE}`);
  } finally {
    teardownTodo(t, v);
  }
});

test('mounted checks: stopped before any dialog — 이미 진행 / another 진행 / b on 보류 / done / an empty card / nothing selected', async () => {
  const t = setupTodo();
  const v = mountTodo('todo-pane');
  try {
    await settle();
    const root = v.el;
    t.answer = true;
    press(root, 'KeyS'); // t1 is the 진행 one
    press(root, 'KeyJ'); // t2 보류 while t1 runs
    press(root, 'KeyS');
    press(root, 'KeyB');
    press(root, 'KeyZ');
    press(root, 'KeyJ');
    press(root, 'KeyJ'); // t3 완료
    press(root, 'KeyC');
    await settle();
    assert.deepEqual(t.toasts, [
      '이미 진행 중인 할일입니다',
      '『정산 재실행』이 진행 중입니다 — 먼저 보류(b)하거나 완료(c)하세요',
      '진행 중인 할일만 보류할 수 있습니다',
      '이미 완료된 할일입니다',
    ]);
    assert.ok(t.kinds.every((k) => k === 'info'), t.kinds.join());
    assert.deepEqual([t.asked, changes(t)], [[], []], 'no dialog, no command');
  } finally {
    teardownTodo(t, v);
  }
  const e = setupTodo({ todoList: async () => ({ version: 1, todos: [TODOS.todos[3]] }) }); // only a done one, folded
  const w = mountTodo('todo-pane');
  try {
    await settle();
    e.answer = true;
    press(w.el, 'KeyS');
    press(w.el, 'KeyH');
    press(w.el, 'KeyC');
    await settle();
    assert.deepEqual(e.toasts, ['고른 할일이 없습니다', '진행 중인 할일이 없습니다 — 목록(l)에서 고르세요']);
    assert.deepEqual([e.asked, changes(e)], [[], []]);
  } finally {
    teardownTodo(e, w);
  }
});

test('mounted: one dialog at a time — s again while it is open asks nothing more', async () => {
  const t = setupTodo({ todoList: async () => NO_ACTIVE });
  const v = mountTodo('todo-pane');
  try {
    await settle();
    let reply;
    t.answer = () => new Promise((r) => (reply = r));
    press(v.el, 'KeyS');
    await settle();
    press(v.el, 'KeyS');
    press(v.el, 'KeyC');
    await settle();
    assert.equal(t.asked.length, 1);
    reply(false);
    await settle();
    t.answer = false;
    press(v.el, 'KeyS');
    await settle();
    assert.equal(t.asked.length, 2, 'free again after the answer');
    assert.deepEqual(changes(t), []);
  } finally {
    teardownTodo(t, v);
  }
});

test('mounted buttons: mousedown picks that side / line and goes the same way (dialog); keeps focus in the applet; right button does nothing', async () => {
  const t = setupTodo();
  const v = mountTodo('todo-pane');
  try {
    await settle();
    const root = v.el;
    t.answer = true;
    // DOM focus sits in another pane (a terminal): the click still lands the keys in the applet
    const pane = document.createElement('div');
    pane.classList.add('pane');
    const term = pane.appendChild(document.createElement('div'));
    term.focus();
    const cardBtn = (action) => byClass(byClass(root, 'todo-card')[0], 'todo-btn').find((b) => b.dataset.action === action);
    assert.ok(mouse(root, cardBtn('hold'), { button: 2 }).defaultPrevented, 'focus kept (like the PR link)');
    await settle();
    assert.deepEqual([t.asked, sideFocus(root)], [[], ['list']], 'right button: nothing happens');
    const ev = mouse(root, cardBtn('hold'));
    assert.ok(ev.defaultPrevented, 'the button never takes DOM focus');
    assert.equal(document.activeElement, root);
    await settle();
    assert.deepEqual(sideFocus(root), ['card']);
    assert.equal(t.asked[0][0], '『정산 재실행』 — 보류할까요?\n알리지 않습니다 — 기록만 바꾸고 담당 Manager(billing)는 하던 일을 계속합니다.');
    assert.deepEqual(changes(t), [{ id: 't1', action: 'hold' }]);
    // the opened line's buttons: that line and the list side
    press(root, 'KeyL');
    press(root, 'KeyJ'); // t2 open: 진행 · 완료
    const row = rowsOfList(root).find((r) => r.dataset.id === 't2');
    const done = byClass(row, 'todo-btn').find((b) => b.dataset.action === 'done');
    mouse(root, done);
    await settle();
    assert.deepEqual([sideFocus(root), selOf(root)], [['list'], ['t2']]);
    assert.equal(t.asked[1][0], '『배포 확인』 — 완료할까요?\n담당 Manager(ops)에게 알립니다. 인박스 항목은 그대로입니다(항목 종료는 인박스 c).');
    assert.deepEqual(changes(t).at(-1), { id: 't2', action: 'done' });
    assert.deepEqual(t.toasts, ['보류했습니다', '완료했습니다']);
  } finally {
    teardownTodo(t, v);
  }
});

test('mounted focus(): from another pane → the list side with its line open; back from a dialog (body) → the side stays', async () => {
  const t = setupTodo();
  const v = mountTodo('todo-pane');
  try {
    await settle();
    const root = v.el;
    press(root, 'Enter'); // fold
    press(root, 'KeyH');
    document.activeElement = document.body; // a dialog / the palette just closed
    v.focus();
    assert.deepEqual(sideFocus(root), ['card'], 'the side does not jump after a dialog');
    assert.equal(document.activeElement, root);
    v.focus(); // already inside: nothing
    assert.deepEqual(sideFocus(root), ['card']);
    const pane = document.createElement('div');
    pane.classList.add('pane');
    const term = pane.appendChild(document.createElement('div'));
    term.focus(); // Alt+h/l, a click, the palette from a terminal pane
    v.focus();
    assert.deepEqual([sideFocus(root), selOf(root), openOf(root)], [['list'], ['t1'], ['t1']]);
    assert.equal(document.activeElement, root);
  } finally {
    teardownTodo(t, v);
  }
});
