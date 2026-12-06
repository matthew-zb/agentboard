// 「사용 설명서 열기」 (plan 261206 설치판 사용설명서 M1·M4·M5): palette entry and hidden words,
// the open / notice flow, the registration, and the bundle's resources map.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, existsSync, readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { paletteItems, paletteSearchText, commandLabel } from '../../src/overlay-logic.js';
import { fuzzyRank } from '../../src/fuzzy.js';
import { PENDING_IDS } from '../../src/commands.js';
import { openManual, MANUAL_README, MANUAL_WORDS, NO_MANUAL } from '../../src/manual-logic.js';

const root = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const text = (rel) => readFileSync(join(root, rel), 'utf8').replace(/\r\n/g, '\n');
const defaults = JSON.parse(text('src-tauri/defaults/keybindings.json'));

const leaf = (id) => ({ leaf: id });
function ws() {
  return {
    groupLayout: leaf('g1'),
    groups: { g1: { id: 'g1', name: 'control', tabIds: ['t1'], activeTabId: 't1' } },
    tabs: { t1: { id: 't1', name: 'dispatcher', isDispatcher: true, layout: leaf('p1'), lastFocusedPaneId: 'p1', maximizedPaneId: null } },
    panes: { p1: { id: 'p1', tab: 't1', name: 'main' } },
    focus: { groupId: 'g1' },
    lastLocation: null,
    groupMaximized: null,
  };
}

test('app.manual: no default key, palette only, handled by app.js', () => {
  assert.ok(Object.hasOwn(defaults, 'app.manual'));
  assert.equal(defaults['app.manual'], null, 'no default key (M4)');
  assert.ok(PENDING_IDS.includes('app.manual'));
  assert.equal(commandLabel('app.manual'), '사용 설명서 열기');
  const app = text('src/app.js');
  assert.ok(app.includes("registerCommand('app.manual', () => openManual({ read: api.docRead, open: openDoc, notify: (t) => toast(t, 'info') }));"));
});

test('palette: one 「사용 설명서 열기」 entry, found by its hidden words, not shown', () => {
  // the app gets non-null keys only (config default_keybindings)
  const bindings = Object.fromEntries(Object.entries(defaults).filter(([, v]) => v != null));
  const items = paletteItems(ws(), { bindings, has: () => true });
  const manual = items.filter((i) => i.action.id === 'app.manual');
  assert.deepEqual(manual, [{ label: '사용 설명서 열기', keys: MANUAL_WORDS, action: { type: 'command', id: 'app.manual' } }]);
  assert.equal(MANUAL_WORDS, '사용설명서 설명서 도움말 매뉴얼 가이드 help guide manual');
  const texts = items.map(paletteSearchText);
  for (const q of ['사용 설명서', '사용설명서', '설명서', '도움말', '매뉴얼', '가이드', 'help', 'guide', 'manual']) {
    const found = fuzzyRank(texts, q).map((i) => items[i].action.id);
    assert.ok(found.includes('app.manual'), `${q}: ${found}`);
  }
  // a key the user bound shows as the hint, still one entry
  const bound = paletteItems(ws(), { bindings: { ...bindings, 'app.manual': 'F1' }, has: () => true }).filter((i) => i.action.id === 'app.manual');
  assert.deepEqual(bound.map((i) => i.hint), ['F1']);
  // no handler → not listed
  assert.equal(paletteItems(ws(), { bindings, has: (id) => id !== 'app.manual' }).filter((i) => i.action.id === 'app.manual').length, 0);
});

test('openManual: opens the copy; without one only the notice', async () => {
  const calls = [];
  const deps = (readOk) => ({
    read: async (p) => {
      calls.push(['read', p]);
      if (!readOk) throw '파일을 찾을 수 없습니다: x';
      return { text: '# 설명서' };
    },
    open: (p) => calls.push(['open', p]),
    notify: (t) => calls.push(['notify', t]),
  });
  assert.equal(MANUAL_README, '.agentboard/manual/docs/guide/README.md');
  assert.equal(await openManual(deps(true)), true);
  assert.deepEqual(calls, [['read', MANUAL_README], ['open', MANUAL_README]]);
  calls.length = 0;
  assert.equal(await openManual(deps(false)), false);
  assert.deepEqual(calls, [['read', MANUAL_README], ['notify', '이 실행판에는 사용 설명서가 들어 있지 않습니다']]);
  assert.equal(NO_MANUAL, '이 실행판에는 사용 설명서가 들어 있지 않습니다');
});

test('bundle: resources carry the guide, README and History in the repo layout (manual/…)', () => {
  const conf = JSON.parse(text('src-tauri/tauri.conf.json'));
  assert.deepEqual(conf.bundle.resources, {
    '../docs/guide/': 'manual/docs/guide/',
    '../README.md': 'manual/README.md',
    '../History.md': 'manual/History.md',
  });
  // the sources exist (relative to src-tauri, like bundle.icon)
  for (const src of Object.keys(conf.bundle.resources)) assert.ok(existsSync(join(root, 'src-tauri', src)), src);
  assert.ok(existsSync(join(root, 'docs', 'guide', 'README.md')));
  // the copy's path matches what manual.rs makes: <root>/.agentboard/<manual/docs/guide/README.md>
  assert.equal(MANUAL_README, `.agentboard/${conf.bundle.resources['../docs/guide/']}README.md`);
  assert.ok(text('src-tauri/src/manual.rs').includes('pub const DIR: &str = "manual";'));
  // the guide holds pages and pictures only (what the copy shows)
  const kinds = new Set();
  const walk = (d) => {
    for (const e of readdirSync(d, { withFileTypes: true })) {
      if (e.isDirectory()) walk(join(d, e.name));
      else kinds.add(e.name.split('.').pop().toLowerCase());
    }
  };
  walk(join(root, 'docs', 'guide'));
  assert.deepEqual([...kinds].filter((k) => !['md', 'png', 'jpg', 'gif', 'svg', 'webp'].includes(k)), []);
});
