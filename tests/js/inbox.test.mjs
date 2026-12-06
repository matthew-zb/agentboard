import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  stateLabel,
  sortItems,
  visibleItems,
  keyAction,
  canDo,
  moveSelection,
  keepSelection,
  isFocusTrapKey,
  focusLost,
  saveStep,
  parsePaths,
  timelineLabel,
  routeText,
  shortTime,
  ownerLabel,
  markUnknownOwners,
  splitTodoInput,
  closeConfirmText,
  deleteConfirmText,
  inboxKeysHint,
  pendingAsk,
  askKindLabel,
  TODO_SOURCE,
} from '../../src/inbox-logic.js';
import { buildList, buildHead, buildDetail, flatFiles } from '../../src/inbox.js';
import { issueDirName } from '../../src/inbox.js';
import { readFileSync } from 'node:fs';

const item = (id, state, read, extra = {}) => ({
  id,
  ownerTab: 't1',
  ownerName: 'billing',
  title: `제목 ${id}`,
  check: [],
  risk: [],
  source: 'slack #ops',
  refs: [],
  state,
  read,
  issue: null,
  issuePath: null,
  created: `2026-10-25T${id}:00+09:00`,
  timeline: [],
  ...extra,
});

const key = (code, mods = {}) => ({ code, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, isComposing: false, repeat: false, ...mods });

test('stateLabel: Korean labels for every state', () => {
  assert.equal(stateLabel('new'), '새 항목');
  assert.equal(stateLabel('in_progress'), '진행 중');
  assert.equal(stateLabel('close_proposed'), '종료 제안됨');
  assert.equal(stateLabel('done'), '완료');
  assert.equal(stateLabel('weird'), 'weird');
});

test('sortItems: newest first by created time only — reading, state and notes never move an item (3f1f)', () => {
  const items = [
    item('09:00', 'in_progress', true),
    item('10:00', 'new', true),
    item('11:00', 'close_proposed', true),
    item('12:00', 'new', false),
    item('08:00', 'new', false),
    item('13:00', 'done', true),
    item('07:00', 'close_proposed', false),
    item('14:00', 'in_progress', false),
  ];
  const ids = sortItems(items).map((i) => i.id);
  assert.deepEqual(ids, ['14:00', '13:00', '12:00', '11:00', '10:00', '09:00', '08:00', '07:00']);
  // input untouched
  assert.equal(items[0].id, '09:00');
  // read / unread, a close proposal or a note on an old item: the same order
  const changed = items.map((it) =>
    it.id === '12:00' ? { ...it, read: true } : it.id === '08:00' ? { ...it, state: 'close_proposed', read: false } : it.id === '09:00' ? { ...it, read: false, timeline: [{ at: '2026-10-25T15:00:00+09:00', who: 'billing', kind: { type: 'note' }, text: 'n' }] } : it,
  );
  assert.deepEqual(sortItems(changed).map((i) => i.id), ids);
  // same created time: the id (newer first) decides
  const same = [item('10:00', 'new', true, { id: 'a' }), item('10:00', 'new', true, { id: 'b' })];
  assert.deepEqual(sortItems(same).map((i) => i.id), ['b', 'a']);
});

test('visibleItems hides done items only while hideDone is on', () => {
  const items = [item('09:00', 'done', true), item('10:00', 'new', false)];
  assert.deepEqual(visibleItems(items, { hideDone: true }).map((i) => i.id), ['10:00']);
  assert.deepEqual(visibleItems(items, { hideDone: false }).map((i) => i.id), ['10:00', '09:00']);
  assert.deepEqual(visibleItems(null, { hideDone: true }), []);
});

test('keyAction maps plain keys by code; modifiers, composing and repeats of one-shot actions are ignored', () => {
  assert.equal(keyAction(key('KeyJ')), 'down');
  assert.equal(keyAction(key('ArrowDown')), 'down');
  assert.equal(keyAction(key('KeyK')), 'up');
  assert.equal(keyAction(key('ArrowUp')), 'up');
  assert.equal(keyAction(key('Enter')), 'open');
  assert.equal(keyAction(key('NumpadEnter')), 'open');
  assert.equal(keyAction(key('Escape')), 'back');
  assert.equal(keyAction(key('KeyI')), 'todo');
  assert.equal(keyAction(key('KeyS')), 'save');
  assert.equal(keyAction(key('KeyU')), 'issue');
  assert.equal(keyAction(key('KeyC')), 'close');
  assert.equal(keyAction(key('KeyH')), 'toggleDone');
  assert.equal(keyAction(key('KeyD')), 'delete');
  assert.equal(keyAction(key('KeyD', { repeat: true })), null, 'a held d opens one confirm');
  assert.equal(keyAction(key('KeyX')), null);
  // app chords (Alt/Ctrl+Alt…) are never applet keys
  assert.equal(keyAction(key('KeyJ', { altKey: true })), null);
  assert.equal(keyAction(key('KeyH', { ctrlKey: true, altKey: true })), null);
  assert.equal(keyAction(key('KeyC', { ctrlKey: true })), null);
  assert.equal(keyAction(key('KeyI', { shiftKey: true })), null);
  assert.equal(keyAction(key('KeyI', { metaKey: true })), null);
  assert.equal(keyAction(key('KeyJ', { isComposing: true })), null);
  // held j/k repeat; held i/c/s/u/Enter do not open a second dialog
  assert.equal(keyAction(key('KeyJ', { repeat: true })), 'down');
  assert.equal(keyAction(key('KeyC', { repeat: true })), null);
  assert.equal(keyAction(key('Enter', { repeat: true })), null);
  // the Korean layout still gives KeyJ for ㅓ
  assert.equal(keyAction({ ...key('KeyJ'), key: 'ㅓ' }), 'down');
  // Space: 읽음 on / off (3f1f) — a held Space toggles once
  assert.equal(keyAction(key('Space')), 'read');
  assert.equal(keyAction(key('Space', { repeat: true })), null);
  assert.equal(keyAction(key('Space', { shiftKey: true })), null);
});

test('canDo: c (종료) on any open item (직접 종료, 12-02); nothing but viewing on done items', () => {
  const np = item('10:00', 'new', false);
  const ip = item('10:00', 'in_progress', true);
  const cp = item('10:00', 'close_proposed', true);
  const dn = item('10:00', 'done', true);
  for (const it of [np, ip, cp]) assert.equal(canDo('close', it), true, it.state);
  assert.equal(canDo('close', dn), false);
  for (const a of ['todo', 'save', 'issue']) {
    assert.equal(canDo(a, np), true, a);
    assert.equal(canDo(a, cp), true, a);
    assert.equal(canDo(a, dn), false, a);
  }
  assert.equal(canDo('issue', { ...np, issue: '20261025-x' }), false, 'already has an issue');
  assert.equal(canDo('todo', null), false);
  assert.equal(canDo('close', undefined), false);
  // 삭제 (d): any item, done ones too (2026-11-30)
  for (const it of [np, ip, cp, dn, { ...np, ownerMissing: true }]) assert.equal(canDo('delete', it), true, it.state);
  // 읽음 (Space): any item (3f1f)
  for (const it of [np, ip, cp, dn, { ...np, ownerMissing: true }]) assert.equal(canDo('read', it), true, it.state);
  assert.equal(canDo('read', null), false);
  assert.equal(canDo('delete', null), false);
});

test('moveSelection / keepSelection', () => {
  const list = [item('12:00', 'new', false), item('11:00', 'new', false), item('10:00', 'new', false)];
  assert.equal(moveSelection(list, '12:00', 1), '11:00');
  assert.equal(moveSelection(list, '10:00', 1), '10:00', 'no wrap at the bottom');
  assert.equal(moveSelection(list, '12:00', -1), '12:00', 'no wrap at the top');
  assert.equal(moveSelection(list, 'gone', 1), '12:00');
  assert.equal(moveSelection([], null, 1), null);
  assert.equal(keepSelection(list, '11:00'), '11:00');
  assert.equal(keepSelection(list, 'gone'), '12:00');
  assert.equal(keepSelection([], 'gone'), null);
});

test('saveStep: no issue → ask for one first; done → nothing', () => {
  assert.equal(saveStep(item('10:00', 'new', false)), 'needIssue');
  assert.equal(saveStep(item('10:00', 'new', false, { issue: '20261025-x' })), 'save');
  assert.equal(saveStep(item('10:00', 'done', true, { issue: '20261025-x' })), null);
  assert.equal(saveStep(null), null);
});

test('parsePaths: one per line, quotes from "경로로 복사" stripped, blanks and duplicates dropped', () => {
  assert.deepEqual(parsePaths('  "C:\\a b\\x.md"  \r\n\nC:\\y.pdf\nC:\\y.pdf\n\'C:\\z.txt\'\n'), ['C:\\a b\\x.md', 'C:\\y.pdf', 'C:\\z.txt']);
  assert.deepEqual(parsePaths(''), []);
  assert.deepEqual(parsePaths(null), []);
});

test('timeline labels, route and time', () => {
  assert.equal(timelineLabel({ type: 'instruction' }), '지시');
  assert.equal(timelineLabel({ type: 'close_proposed', opinion: 'x' }), '종료 제안');
  assert.equal(timelineLabel({ type: 'issue_requested' }), '이슈 등록 요청');
  assert.equal(timelineLabel({ type: 'files_added' }), '자료 저장');
  assert.equal(timelineLabel({ type: 'zzz' }), 'zzz');
  assert.equal(routeText(item('10:00', 'new', false)), 'handover → dispatcher → billing');
  assert.equal(routeText(item('10:00', 'new', false, { source: 'app' })), '앱 → billing');
  assert.equal(shortTime('2026-10-25T14:03:07+09:00'), '10-25 14:03');
  assert.equal(shortTime(''), '');
});

// ---------------------------------------------------------------- rendering (fake DOM)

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

test('render is text only: item data never becomes markup', () => {
  const evil = '<img src=x onerror="alert(1)"><script>alert(2)</script>';
  const it = item('10:00', 'close_proposed', false, {
    title: evil,
    ownerName: `own${evil}`,
    source: evil,
    check: [evil],
    risk: [evil],
    refs: [evil],
    issue: '20261025-x',
    issuePath: `C:\\w\\issues\\${evil}`,
    timeline: [{ at: '2026-10-25T10:00:00+09:00', who: evil, kind: { type: 'close_proposed', opinion: evil }, text: evil }],
  });
  const doc = fakeDoc();
  const list = buildList(doc, [it], { selected: it.id, hideDone: true });
  const detail = buildDetail(doc, it, { focused: true });
  const tags = new Set(doc.created.map((e) => e.tagName));
  assert.ok(!tags.has('IMG') && !tags.has('SCRIPT'), [...tags].join(','));
  assert.ok(list.textContent.includes(evil), 'title shown literally in the list');
  const text = detail.textContent;
  for (const part of [evil, `own${evil}`, `C:\\w\\issues\\${evil}`]) assert.ok(text.includes(part), part);
  // list marks: unread bold, close_proposed highlighted, selected row
  const row = all(list).find((e) => e.dataset && e.dataset.id === it.id);
  assert.ok(row, 'row carries data-id');
  assert.ok(row.classList.contains('unread') && row.classList.contains('close-proposed') && row.classList.contains('sel'));
});

test('close proposals stay easy to find without moving up: badge, bar, bold and a count in the head (3f1f)', () => {
  const cp = item('08:00', 'close_proposed', false);
  const rows = [item('12:00', 'new', true), item('10:00', 'in_progress', true), cp];
  // this fake keeps className and classList apart: a class set either way counts
  const has = (e, c) => !!e && ((e.classList && e.classList.contains(c)) || String(e.className || '').split(' ').includes(c));
  // the head spans the inbox (12-02 todo-actions): buildHead, not inside the list column
  const part = (h, c) => all(h).find((e) => has(e, c));
  const opts = { released: [item('09:00', 'close_proposed', true)] };
  assert.equal(part(buildHead(fakeDoc(), rows, opts), 'inbox-proposed').textContent, '종료 제안 2건', 'the released group counts too');
  const l = buildList(fakeDoc(), rows, opts);
  const row = all(l).find((e) => e.dataset && e.dataset.id === cp.id);
  assert.ok(row.classList.contains('close-proposed') && row.classList.contains('unread'));
  const badge = all(row).find((e) => has(e, 'inbox-badge'));
  assert.ok(has(badge, 'st-close_proposed'));
  assert.equal(badge.textContent, '종료 제안됨');
  assert.equal(part(buildHead(fakeDoc(), rows.slice(0, 2), {}), 'inbox-proposed'), undefined, 'none: no note');
});

test('pendingAsk: an ask on a new / in_progress item, folded to one line; approval or question; else null', () => {
  assert.deepEqual(pendingAsk(item('10:00', 'new', false, { ask: ' 배포  A안?\nB안? ', askKind: 'question' })), { ask: '배포 A안? B안?', kind: 'question' });
  assert.deepEqual(pendingAsk(item('10:00', 'in_progress', true, { ask: 'PR 머지', askKind: 'approval' })), { ask: 'PR 머지', kind: 'approval' });
  assert.deepEqual(pendingAsk(item('10:00', 'new', true, { ask: '종류 없음' })), { ask: '종류 없음', kind: 'question' }, 'no askKind (or an unknown one) = question');
  assert.deepEqual(pendingAsk(item('10:00', 'new', true, { ask: 'x', askKind: 'other' })).kind, 'question');
  for (const state of ['close_proposed', 'done']) assert.equal(pendingAsk(item('10:00', state, true, { ask: '남은 질문' })), null, state);
  for (const a of [undefined, null, '', '  \n ', 3]) assert.equal(pendingAsk(item('10:00', 'new', true, { ask: a })), null, String(a));
  assert.equal(pendingAsk(null), null);
  assert.equal(askKindLabel('approval'), '승인');
  assert.equal(askKindLabel('question'), '질문');
  assert.equal(askKindLabel(undefined), '질문');
});

test('list and detail: a waiting ask shows a 「결정·질문」 / 「결정·승인」 mark and the ask on its own line, as text', () => {
  const evil = '<img src=x onerror="alert(1)">';
  const q = item('12:00', 'new', false, { ask: `일정 ${evil}`, askKind: 'question' });
  const a = item('11:00', 'in_progress', true, { ask: '설치 승인', askKind: 'approval' });
  const cp = item('10:00', 'close_proposed', true, { ask: '지난 질문' }); // not waiting any more
  const plain = item('09:00', 'new', true);
  const has = (e, c) => !!e && ((e.classList && e.classList.contains(c)) || String(e.className || '').split(' ').includes(c));
  const doc = fakeDoc();
  const l = buildList(doc, [q, a, cp, plain], {});
  const row = (it) => all(l).find((e) => e.dataset && e.dataset.id === it.id);
  const part = (r, c) => all(r).find((e) => has(e, c));
  assert.equal(part(row(q), 'inbox-ask-mark').textContent, '결정·질문');
  assert.equal(part(row(q), 'inbox-ask').textContent, `일정 ${evil}`, 'the ask is text, never markup');
  assert.ok(row(q).classList.contains('asking'));
  assert.equal(part(row(a), 'inbox-ask-mark').textContent, '결정·승인');
  assert.ok(has(part(row(a), 'inbox-ask-mark'), 'ask-approval'));
  assert.equal(part(row(a), 'inbox-ask').textContent, '설치 승인');
  for (const it of [cp, plain]) {
    assert.equal(part(row(it), 'inbox-ask-mark'), undefined, it.state);
    assert.equal(part(row(it), 'inbox-ask'), undefined);
    assert.ok(!row(it).classList.contains('asking'));
  }
  // the order of a row: state badge, mark, title, meta, then the ask line
  assert.deepEqual(row(q).children.map((c) => String(c.className).split(' ')[0]), ['inbox-badge', 'inbox-ask-mark', 'inbox-title', 'inbox-meta', 'inbox-ask']);
  assert.ok(!doc.created.some((e) => e.tagName === 'IMG'));
  // detail: one field line 「결정 대기」 right under the head
  const d = buildDetail(fakeDoc(), a, {});
  const f = all(d).find((e) => has(e, 'inbox-field') && e.textContent.startsWith('결정 대기'));
  assert.equal(f.textContent, '결정 대기승인: 설치 승인');
  assert.ok(has(f, 'inbox-ask-field'));
  assert.equal(all(buildDetail(fakeDoc(), cp, {})).find((e) => has(e, 'inbox-ask-field')), undefined, 'not waiting: no line');
});

test('detail buttons follow canDo (c on any open item, not done) and show their keys', () => {
  const doc = fakeDoc();
  const d = buildDetail(doc, item('10:00', 'in_progress', true), { focused: false });
  const btns = all(d).filter((e) => e.tagName === 'BUTTON');
  const byAction = Object.fromEntries(btns.map((b) => [b.dataset.action, b]));
  assert.deepEqual(Object.keys(byAction).sort(), ['close', 'delete', 'issue', 'read', 'save', 'todo']);
  assert.equal(byAction.delete.disabled, false);
  assert.equal(byAction.delete.textContent, '삭제 (d)');
  assert.equal(byAction.close.disabled, false);
  assert.equal(byAction.close.textContent, '종료 (c)');
  const done = all(buildDetail(fakeDoc(), item('10:00', 'done', true), {})).find((e) => e.dataset && e.dataset.action === 'close');
  assert.equal(done.disabled, true);
  assert.equal(byAction.todo.disabled, false);
  assert.equal(byAction.todo.textContent, '할일로 (i)');
  // 읽음 (Space) first; on a read item it turns the bold back on
  assert.equal(btns[0].dataset.action, 'read');
  assert.equal(byAction.read.textContent, '안 읽음으로 (Space)');
  assert.equal(byAction.read.disabled, false);
  const unread = all(buildDetail(fakeDoc(), item('10:00', 'new', false), {})).find((e) => e.dataset && e.dataset.action === 'read');
  assert.equal(unread.textContent, '읽음 (Space)');
  const empty = buildDetail(fakeDoc(), null, {});
  assert.ok(empty.textContent.includes('항목을 선택'));
});

test('isFocusTrapKey: plain Tab / Shift+Tab stay in the applet; chords and other keys do not', () => {
  assert.equal(isFocusTrapKey(key('Tab')), true);
  assert.equal(isFocusTrapKey(key('Tab', { shiftKey: true })), true);
  assert.equal(isFocusTrapKey(key('Tab', { ctrlKey: true })), false);
  assert.equal(isFocusTrapKey(key('Tab', { altKey: true })), false);
  assert.equal(isFocusTrapKey(key('Tab', { metaKey: true })), false);
  assert.equal(isFocusTrapKey(key('KeyJ')), false);
  assert.equal(isFocusTrapKey(null), false);
});

test('focusLost: refocus the root only when focus was inside it and is now nowhere useful', () => {
  const body = { id: 'body' };
  const root = { contains: (x) => x === root || x === inner };
  const inner = { id: 'inner' };
  const other = { id: 'xterm' };
  assert.equal(focusLost(true, body, root, body), true, 'replaced child → body');
  assert.equal(focusLost(true, null, root, body), true);
  assert.equal(focusLost(true, inner, root, body), false, 'still inside');
  assert.equal(focusLost(true, other, root, body), false, 'user moved elsewhere');
  assert.equal(focusLost(false, body, root, body), false, 'was not ours');
});

test('keepSelection: a vanished item selects its neighbour at the old position', () => {
  const list = [item('12:00', 'new', false), item('11:00', 'new', false), item('10:00', 'new', false)];
  assert.equal(keepSelection(list, 'gone', 1), '11:00');
  assert.equal(keepSelection(list, 'gone', 7), '10:00', 'clamped to the last');
  assert.equal(keepSelection(list, 'gone', -1), '12:00');
  assert.equal(keepSelection(list, '10:00', 0), '10:00', 'still listed → unchanged');
});

test('detail lists issue input/output files; .md rows are marked, selection only in file mode', () => {
  const evil = '<img src=x onerror=alert(1)>.md';
  const files = {
    input: [{ name: '메일.md', path: 'C:/w/issues/x/input/메일.md', isMd: true }, { name: '첨부.pdf', path: 'p', isMd: false }],
    output: [{ name: evil, path: 'q', isMd: true }],
  };
  assert.deepEqual(flatFiles(files).map((f) => [f.where, f.name]), [['input', '메일.md'], ['input', '첨부.pdf'], ['output', evil]]);
  assert.deepEqual(flatFiles(null), []);
  const it = item('10:00', 'in_progress', true, { issue: '20261025-x', issuePath: 'C:/w/issues/x' });
  const doc = fakeDoc();
  const d = buildDetail(doc, it, { focused: true, files, fileSel: 2, fileMode: true });
  const rows = all(d).filter((e) => e.className === 'inbox-file');
  assert.deepEqual(rows.map((r) => r.dataset.index), ['0', '1', '2']);
  assert.deepEqual(rows.map((r) => r.classList.contains('md')), [true, false, true]);
  assert.deepEqual(rows.map((r) => r.classList.contains('sel')), [false, false, true]);
  assert.ok(d.textContent.includes(evil), 'file names are text');
  assert.ok(!doc.created.some((e) => e.tagName === 'IMG'));
  assert.ok(d.textContent.includes('Enter: 문서 탭으로 열기'));
  // not in file mode: nothing selected, the hint says how to enter
  const d2 = buildDetail(fakeDoc(), it, { focused: true, files, fileSel: 0, fileMode: false });
  assert.ok(all(d2).filter((e) => e.className === 'inbox-file').every((r) => !r.classList.contains('sel')));
  assert.ok(d2.textContent.includes('Tab: 파일 목록'));
  // no issue → no list even when files are passed
  const d3 = buildDetail(fakeDoc(), item('10:00', 'new', false), { files });
  assert.ok(!all(d3).some((e) => e.className === 'inbox-file'));
});

test('issue file lists are headed by the real folder names (plan 261206 §4.2)', () => {
  const titles = (files) =>
    all(buildDetail(fakeDoc(), item('10:00', 'in_progress', true, { issue: '261025_x', issuePath: 'C:/w/issues/261025_x' }), { files }))
      .filter((e) => e.className === 'inbox-files-title')
      .map((e) => e.textContent);
  const one = [{ name: 'a.md', path: 'p', isMd: true }];
  assert.deepEqual(titles({ input: one, output: [], inputDir: '01.입수자료', outputDir: '03.산출물' }), ['01.입수자료/ (1)', '03.산출물/ (0)']);
  assert.deepEqual(titles({ input: [], output: one, inputDir: 'input', outputDir: 'output' }), ['input/ (0)', 'output/ (1)'], 'an old issue keeps its names');
  assert.deepEqual(titles({ input: [], output: [] }), ['01.입수자료/ (0)', '03.산출물/ (0)'], 'names not sent → the new names');
  assert.equal(issueDirName(null, 'input'), '01.입수자료');
  assert.equal(issueDirName({ inputDir: 'input', outputDir: 'output' }, 'output'), 'output');
});

test('unknown owners (R29): marked from inbox_list, labelled, and not instructable', () => {
  const a = item('10:00', 'new', false);
  const b = item('11:00', 'new', false, { ownerName: 'gone' });
  const out = markUnknownOwners([a, b], ['gone']);
  assert.equal(out[0].ownerMissing, undefined);
  assert.equal(out[1].ownerMissing, true);
  assert.equal(markUnknownOwners([a], undefined)[0], a, 'old backend: unchanged');
  assert.equal(ownerLabel(out[0]), 'billing');
  assert.equal(ownerLabel(out[1]), '담당 없음(gone)');
  assert.equal(routeText(out[1]), 'handover → dispatcher → 담당 없음(gone)');
  assert.equal(canDo('todo', out[1]), false);
  assert.equal(canDo('issue', out[1]), false);
  assert.equal(canDo('save', out[1]), true, 'files can still be saved into a linked issue');
  const list = buildList(fakeDoc(), out, { selected: null, hideDone: true });
  assert.ok(list.textContent.includes('담당 없음(gone)'));
});

test('할일로 input: first line = title (empty → item title), the rest = instruction', () => {
  assert.deepEqual(splitTodoInput('재실행\n오늘 안에\n결과 보고\n', '정산 배치'), { title: '재실행', text: '오늘 안에\n결과 보고' });
  assert.deepEqual(splitTodoInput('\r\n오늘 안에', '정산 배치'), { title: '정산 배치', text: '오늘 안에' });
  assert.deepEqual(splitTodoInput('  한 줄만  ', '정산 배치'), { title: '한 줄만', text: '' });
  assert.deepEqual(splitTodoInput('', '정산 배치'), { title: '정산 배치', text: '' });
});

test('todo timeline labels and the dispatcher route of todo items', () => {
  assert.equal(timelineLabel({ type: 'todo_requested' }), '할일 추가 요청');
  assert.equal(timelineLabel({ type: 'todo' }), '할일');
  assert.equal(timelineLabel({ type: 'instruction' }), '지시', 'old items still read');
  assert.equal(routeText({ source: TODO_SOURCE, ownerName: 'billing' }), 'dispatcher → billing');
});

test('종료 확인 (c) dialog: 「끝나지 않은 할일 N건도 완료됩니다.」 as the second line when N > 0', () => {
  assert.equal(
    closeConfirmText('정산 배치', 2),
    "'정산 배치' 항목을 완료로 바꿀까요?\n끝나지 않은 할일 2건도 완료됩니다.\n담당 Manager에게 알립니다.",
  );
  const plain = "'정산 배치' 항목을 완료로 바꿀까요?\n담당 Manager에게 알립니다.";
  assert.equal(closeConfirmText('정산 배치', 0), plain, 'no unfinished todo: the dialog as before');
  assert.equal(closeConfirmText('정산 배치', null), plain, 'todo list unread: the dialog as before');
});

test('종료 (c) dialog before a close proposal: 「종료 제안 전입니다 — 그래도 종료합니다.」 as the second line (12-02)', () => {
  const note = '종료 제안 전입니다 — 그래도 종료합니다.';
  for (const s of ['new', 'in_progress']) {
    assert.equal(
      closeConfirmText('t', 0, s),
      `'t' 항목을 완료로 바꿀까요?\n${note}\n담당 Manager에게 알립니다.`,
      s,
    );
  }
  assert.equal(
    closeConfirmText('t', 2, 'new'),
    `'t' 항목을 완료로 바꿀까요?\n${note}\n끝나지 않은 할일 2건도 완료됩니다.\n담당 Manager에게 알립니다.`,
    'the todo and Manager lines as they were',
  );
  assert.ok(!closeConfirmText('t', 0, 'close_proposed').includes(note));
  assert.equal(closeConfirmText('t', 0, 'close_proposed'), "'t' 항목을 완료로 바꿀까요?\n담당 Manager에게 알립니다.");
});

test('삭제 (d) dialog: the record goes for good — 「되돌릴 수 없습니다」, no 보관 (12-02)', () => {
  const open = deleteConfirmText('t', true);
  assert.ok(open.startsWith("'t' 항목을 삭제할까요?\n"), open);
  assert.ok(open.includes('되돌릴 수 없습니다'), open);
  assert.ok(open.includes('연결된 할일도 함께 빠지고 담당 Manager에게 알립니다'), open);
  assert.ok(!open.includes('보관') && !open.includes('archive') && !open.includes('복구'), open);
  const done = deleteConfirmText('t', false);
  assert.ok(done.includes('되돌릴 수 없습니다'), done);
  assert.ok(!done.includes('Manager'), 'a done item: nobody is told');
});

// ---- 머리줄 단축키 표시 (2026-12-02 todo-actions §9, 「memo 처럼」): one hint per view
test('inboxKeysHint: the head line key hint per view — list, detail (+ Tab 파일 with issue files), file list', () => {
  const list = 'j/k 이동 · Enter 열기 · Space 읽음 · c 종료 · d 삭제 · i 할일로 · s 자료 · u 이슈';
  const detail = 'j/k 스크롤 · Esc 목록 · Space 읽음 · c 종료 · d 삭제 · i 할일로 · s 자료 · u 이슈';
  const files = 'j/k 이동 · Enter 문서 탭(.md) · Esc/Tab 나가기';
  assert.equal(inboxKeysHint({ view: 'list' }), list);
  assert.equal(inboxKeysHint({ view: 'list', hasFiles: true }), list, 'files only matter in the detail');
  assert.equal(inboxKeysHint({ view: 'detail' }), detail);
  assert.equal(inboxKeysHint({ view: 'detail', hasFiles: false }), detail);
  assert.equal(inboxKeysHint({ view: 'detail', hasFiles: true }), `${detail} · Tab 파일`);
  assert.equal(inboxKeysHint({ view: 'detail', fileMode: true, hasFiles: true }), files);
  assert.equal(inboxKeysHint(), list, 'no argument: the list');
});

test('buildHead: the key hint sits in the head as span.inbox-keys (text and title), before the h hint which stays', () => {
  const has = (e, c) => !!e && ((e.classList && e.classList.contains(c)) || String(e.className || '').split(' ').includes(c));
  const rows = [item('12:00', 'new', true)];
  const h = buildHead(fakeDoc(), rows, { hideDone: true, doneHidden: 3, keysHint: 'j/k 이동 · Enter 열기' });
  assert.ok(has(h, 'inbox-head'), 'the head element itself');
  const kids = h.children;
  assert.equal(kids[0].textContent, '인박스 1건', 'the count first');
  const keys = kids.findIndex((e) => has(e, 'inbox-keys'));
  const hint = kids.findIndex((e) => has(e, 'inbox-hint'));
  assert.ok(keys >= 0, 'span.inbox-keys in the head');
  assert.equal(kids[keys].tagName, 'SPAN');
  assert.equal(kids[keys].textContent, 'j/k 이동 · Enter 열기');
  assert.equal(kids[keys].title, 'j/k 이동 · Enter 열기', 'the full text on hover when it is cut');
  assert.equal(kids[hint].textContent, 'h: 완료 보기 (완료 3건)', 'the h hint and the done count stay on their own');
  assert.ok(keys < hint, 'the keys first, the h hint last (it keeps its place when the keys shrink)');
  const none = buildHead(fakeDoc(), rows, {});
  assert.equal(all(none).find((e) => has(e, 'inbox-keys')), undefined, 'no keysHint: no span');
});

// the head spans the whole inbox pane (12-02, 「memo 처럼」 — the 1920 list column showed 19 of
// 64 chars, and under 520px the detail view hid it with the list column)
test('buildList is the list column only: the head is not in it (buildHead draws it for the whole pane)', () => {
  const has = (e, c) => !!e && ((e.classList && e.classList.contains(c)) || String(e.className || '').split(' ').includes(c));
  const l = buildList(fakeDoc(), [item('12:00', 'new', true)], { hideDone: true, doneHidden: 3, keysHint: 'x' });
  assert.ok(has(l, 'inbox-list'));
  for (const c of ['inbox-head', 'inbox-count', 'inbox-keys', 'inbox-hint']) assert.equal(all(l).find((e) => has(e, c)), undefined, `no ${c} in the list column`);
  assert.equal(all(l).filter((e) => has(e, 'inbox-row')).length, 1, 'the rows stay');
});

test('style.css: the inbox stacks head over body (list | detail); under 520px the key hint takes a second full line', () => {
  const css = readFileSync(new URL('../../src/style.css', import.meta.url), 'utf8');
  const rule = (sel, from = 0) => {
    const at = css.indexOf(`\n${sel} {`, from);
    return at < 0 ? '' : css.slice(css.indexOf('{', at) + 1, css.indexOf('}', at));
  };
  assert.match(rule('.inbox'), /flex-direction:\s*column/, 'head over body');
  assert.match(rule('.inbox'), /container-type:\s*inline-size/, 'still the size container of the 520px rules');
  assert.match(rule('.inbox-body'), /display:\s*flex/, 'list | detail side by side');
  assert.match(rule('.inbox-head'), /flex-wrap:\s*wrap/);
  const keys = rule('.inbox-keys');
  for (const re of [/margin-left:\s*auto/, /font-family:\s*Consolas/, /overflow:\s*hidden/, /text-overflow:\s*ellipsis/, /min-width:\s*0/, /white-space:\s*nowrap/]) assert.match(keys, re, `memo-hint look: ${re}`);
  const at = css.indexOf('@container (max-width: 520px)');
  assert.ok(at > 0);
  const block = css.slice(at, css.indexOf('\n}', at));
  assert.match(block, /\.inbox-keys\s*\{[^}]*flex-basis:\s*100%/, 'narrow: its own line, full width');
  assert.match(block, /\.inbox-keys\s*\{[^}]*order:\s*1/, 'after the h hint, so the count and h keep the first line');
  assert.match(block, /\.inbox\.view-detail \.inbox-list\s*\{\s*display:\s*none/, 'one column at a time as before');
});
