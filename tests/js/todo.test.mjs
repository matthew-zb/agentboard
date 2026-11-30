import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  elapsedMs, formatElapsed, localYmd, clockText, circled, todoCards, latestNote, prSegments,
  todoKeyAction, msToNextMinute, inboxJumpCommand,
} from '../../src/todo-logic.js';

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

test('cards: open ones numbered in list order, done ones newest end first', () => {
  const list = [
    todo('t3', 'held'), todo('t1', 'done', { ended: '2026-11-30T10:00:00+09:00' }), todo('t2', 'active'),
    todo('t4', 'done', { ended: '2026-11-30T11:00:00+09:00' }),
  ];
  const c = todoCards(list);
  assert.deepEqual(c.open.map((x) => [x.todo.id, x.n]), [['t3', 1], ['t2', 2]]);
  assert.deepEqual(c.done.map((t) => t.id), ['t4', 't1']);
  assert.deepEqual(todoCards([]), { open: [], done: [] });
  assert.equal(circled(1), '①');
  assert.equal(circled(20), '⑳');
  assert.equal(circled(21), '(21)');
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
