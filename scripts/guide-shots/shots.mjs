// 사용 설명서(docs/guide/) 그림을 예시 환경에서 찍는다 — remote_dev 예제 + 헤드리스 크롬, 127.0.0.1 전용.
//   node scripts/guide-shots/shots.mjs [장면 ...]     (없으면 그림 장면 전부)
//   node scripts/guide-shots/shots.mjs mermaid       (그림 없이: 설명서 .md 의 Mermaid 를 문서 탭으로 그려 오류 확인)
// 찍을 때마다 화면 글자(본문 + 모든 터미널 버퍼)에서 이 PC 경로·사용자 이름·토큰을 찾아, 나오면 실패로 끝낸다.
import { launch, openPage, sleep, markJs } from './cdp.mjs';
import { startDemo, login } from './demo.mjs';
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const GUIDE = fileURLToPath(new URL('../../docs/guide/', import.meta.url));
const OUT = join(GUIDE, 'images');
const W = 1600;
const H = 900;

/** 「원격 접속 정보」·팔레트용 예시 RemoteStatus — 실제 주소·계정이 아닌 자리표시 값. */
const EXAMPLE_REMOTE = {
  on: true,
  clients: [],
  localUrl: 'http://127.0.0.1:47615',
  tsUrl: 'https://example-pc.tailnet-example.ts.net',
  allowedLogins: ['me@example.com'],
  settingsPath: '%APPDATA%\\agentboard\\remote.json',
  error: null,
  inputAt: null,
};

// ---------------------------------------------------------------- 화면 글자 검사

const esc = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
/** 그림에 나오면 안 되는 것: 이 PC 경로·임시 폴더·사용자/PC 이름(실행할 때 환경에서 읽음)·토큰. */
function banned(demo) {
  const list = [
    /[a-z]:[\\/]+users[\\/]/i,
    /[a-z]:[\\/]+workspace\b/i,
    /(?<!%)appdata(?!%)/i, // %APPDATA% (자리표시 표기)는 됨
    /agentboard-remote-dev-/i, // 예제의 임시 폴더
    /[\\/]temp[\\/]/i,
  ];
  for (const v of [process.env.USERNAME, process.env.COMPUTERNAME]) if (v && v.length >= 3) list.push(new RegExp(esc(v), 'i'));
  if (demo.token) list.push(new RegExp(demo.token));
  return list;
}
const leaks = [];
/** 본문 글자(innerText)와 모든 터미널 버퍼(xterm 은 캔버스라 innerText 에 없음). */
async function screenText(p) {
  return p.run(async () => {
    let t = document.body.innerText;
    if (!document.querySelector('.xterm')) return t; // e.g. the login page (no terminals, no app modules yet)
    const m = await import('./pane.js');
    for (const id of m.knownPaneIds()) {
      const b = m.getPane(id).term?.buffer?.active;
      if (!b) continue;
      for (let i = 0; i < b.length; i++) t += '\n' + (b.getLine(i)?.translateToString(true) ?? '');
    }
    return t;
  });
}
async function scan(p, demo, name) {
  const text = await screenText(p);
  const hits = banned(demo).filter((r) => r.test(text));
  if (hits.length) {
    leaks.push(name);
    console.log(`  ✗ 글자 검사 ${name}: ${hits.length}개 규칙에 걸림`); // 걸린 글자 자체는 찍지 않는다
  }
}

// ---------------------------------------------------------------- 도우미

/** Bounding rect of a selector (index n) or of the first element whose text includes `text`. */
async function rect(p, q) {
  return p.run((q) => {
    let el;
    if (q.text) {
      const all = [...document.querySelectorAll(q.within || '*')].flatMap((r) => [r, ...r.querySelectorAll('*')]);
      el = all.filter((e) => e.children.length === 0 && (e.textContent || '').includes(q.text))[0];
      if (el && q.up) for (let i = 0; i < q.up; i++) el = el.parentElement;
    } else {
      el = document.querySelectorAll(q.sel)[q.n || 0];
      if (el && q.closest) el = el.closest(q.closest);
    }
    if (!el) return null;
    const b = el.getBoundingClientRect();
    return { x: b.left, y: b.top, w: b.width, h: b.height };
  }, q);
}
const pad = (r, d, mw = W, mh = H) => {
  const x = Math.max(0, Math.floor(r.x - d));
  const y = Math.max(0, Math.floor(r.y - d));
  return { x, y, width: Math.min(mw - x, Math.ceil(r.w + 2 * d)), height: Math.min(mh - y, Math.ceil(r.h + 2 * d)) };
};
const unmark = (p) => p.run(() => document.querySelectorAll('.guide-mark').forEach((e) => e.remove()));
const shotNames = [];
async function shot(p, demo, name, clip) {
  await sleep(250);
  await scan(p, demo, name);
  await p.shot(join(OUT, name), clip);
  shotNames.push(name);
  console.log('  ✓', name, clip ? `${clip.width}x${clip.height}` : 'full');
}
async function palette(p, text) {
  await p.press('Alt+;');
  await sleep(250);
  await p.type(text);
  await sleep(350);
}
async function goPane(p, label) {
  await palette(p, label);
  await p.press('Enter');
  await sleep(400);
}
async function reload(p, demo) {
  await p.goto(demo.url + '/', 2500);
}
async function statusBar(p) {
  return p.run(() => {
    const b = document.querySelector('.status-path').parentElement.getBoundingClientRect();
    return { x: b.left, y: b.top, w: b.width, h: b.height };
  });
}
/** Every toast from page load on (before the app's scripts run), in `globalThis.__guideToasts`. */
const TOAST_WATCH = `addEventListener('DOMContentLoaded', () => {
  globalThis.__guideToasts = [];
  new MutationObserver((ms) => {
    for (const m of ms) for (const n of m.addedNodes) if (n.classList && n.classList.contains('toast')) globalThis.__guideToasts.push(n.textContent);
  }).observe(document.body, { childList: true, subtree: true });
});`;
/** No toast at load: the memo applet used to show 「문서 창이 아닙니다」 (fixed in the memo watch). */
async function checkLoadToasts(p) {
  const ts = await p.run(() => globalThis.__guideToasts || []);
  if (ts.length) {
    console.log('  ✗ 시작 알림:', ts.join(' | '));
    process.exitCode = 1;
  }
}

async function withScene(scene, fn) {
  console.log(`[${scene}]`);
  const demo = startDemo(scene);
  let b;
  let p;
  try {
    await demo.ready();
    b = await launch({ port: 9333 });
    p = await openPage(b.port);
    await p.send('Page.addScriptToEvaluateOnNewDocument', { source: TOAST_WATCH });
    await p.viewport(W, H);
    await login(p, demo);
    await checkLoadToasts(p);
    await fn(p, demo);
  } catch (err) {
    console.log('  ✗', scene, err.message);
    process.exitCode = 1;
  } finally {
    if (p) p.close();
    if (b && (await b.close()).left) process.exitCode = 1; // cdp printed the leftover profile path
    const code = await demo.stop();
    const left = existsSync(demo.root);
    console.log(`  예제 끝(${code}) · ${demo.root} ${left ? '⚠ 남아 있음' : '없음'}`);
    if (code !== 0) console.log(demo.stderr());
    if (code === 'timeout' || left) {
      process.exitCode = 1;
      throw new Error('예제가 정리되지 않았습니다 — 다음 장면을 멈춥니다(프로세스를 죽이거나 폴더를 지우지 마세요)');
    }
  }
}

// ---------------------------------------------------------------- 장면

const scenes = {
  async main(p, demo) {
    // 03 overview: groups' tab bars, a pane, the applet column, the status bar
    const overview = [
      { r: await rect(p, { sel: '.tabbar', n: 0 }), at: 'in-tr' },
      { r: await rect(p, { sel: '.tabbar', n: 1 }), at: 'in-tr' },
      { r: await rect(p, { sel: '.pane', n: 0 }), at: 'in-bl' },
      { r: await rect(p, { sel: '.split.split-v', n: 0 }), at: 'in-bl' },
      { r: await statusBar(p), at: 'in-tr' },
    ];
    // ⑤ left of the status bar buttons (집중 · 🌙 · A− A+ · ⛶), not over them
    const btns = await rect(p, { sel: '.status-buttons' });
    overview[4].badge = { x: btns.x - 30, y: overview[4].r.y };
    await p.eval(markJs(overview.map((o, i) => ({ rect: o.r, n: String(i + 1), at: o.at, badge: o.badge, pad: 2 }))));
    await shot(p, demo, '03-overview.png');
    await unmark(p);

    // 03 palette
    await palette(p, '탭');
    {
      const box = await rect(p, { sel: '.ov-box' });
      await p.eval(markJs([{ rect: await rect(p, { sel: '.ov-item.sel .ov-hint' }), n: null, pad: 2 }]));
      await shot(p, demo, '03-palette.png', pad(box, 24));
      await unmark(p);
    }
    await p.press('Escape');

    // 03 new tab wizard ① and 02 wizard ②
    await p.press('Alt+n');
    await sleep(400);
    await shot(p, demo, '03-new-tab.png', pad(await rect(p, { sel: '.ov-box' }), 24));
    await p.type('docs');
    await sleep(250);
    await p.press('Enter');
    await sleep(400);
    await shot(p, demo, '02-new-tab-role.png', pad(await rect(p, { sel: '.ov-box' }), 24));
    await p.press('Escape');
    await sleep(200);
    await p.press('Escape');

    // 03 pane pick (cancels itself after 2 s)
    await p.press('Alt+q');
    await sleep(250);
    await shot(p, demo, '03-pane-pick.png');
    await sleep(2300);

    // 04 inbox list (focus the inbox applet). 결정 대기: the seed's two asks — billing's 「결정 2」
    // and two marked rows (질문 on the newest, 승인 on the report); none = an app without ask
    await p.press('Alt+l');
    await sleep(300);
    {
      const got = await p.run(() => ({
        badges: [...document.querySelectorAll('.tab-decision')].map((e) => e.textContent),
        marks: [...document.querySelectorAll('.inbox-row .inbox-ask-mark')].map((e) => e.textContent),
      }));
      if (got.badges.join() !== '결정 2' || got.marks.join() !== '결정·질문,결정·승인') {
        throw new Error(`결정 대기 표시가 예시와 다릅니다: ${JSON.stringify(got)}`);
      }
    }
    await shot(p, demo, '04-inbox-list.png', pad(await rect(p, { sel: '.inbox', closest: '.pane' }), 0));

    // 04 inbox detail: the in-progress item with an issue folder, pane maximized
    {
      const rows = await p.run(() => [...document.querySelectorAll('.inbox-row')].map((r) => r.textContent));
      const sel = await p.run(() => [...document.querySelectorAll('.inbox-row')].findIndex((r) => r.classList.contains('sel')));
      const target = rows.findIndex((t) => t.includes('12월 정산 리포트 초안'));
      for (let i = sel; i < target; i++) await p.press('j');
      await p.press('Alt+z');
      await sleep(300);
      await p.press('Enter');
      await sleep(600);
      // the report's approval ask: the detail's 「결정 대기」 line
      const askLine = await p.run(() => document.querySelector('.inbox-detail .inbox-ask-field')?.textContent || '');
      if (!askLine.includes('승인: 리포트 초안 PR #42')) throw new Error(`상세에 결정 대기 줄이 없습니다: ${JSON.stringify(askLine)}`);
      await shot(p, demo, '04-inbox-detail.png', pad(await rect(p, { sel: '.group', n: 0 }), 0));
      // 04 i form
      await p.press('i');
      await sleep(400);
      await p.type('정산 표 합계 다시 확인');
      await p.key('Enter', { text: String.fromCharCode(13) });
      await p.type('합계가 안 맞는 거래처 1곳을 먼저 보고, 원장과 다시 대조');
      await sleep(300);
      const form = await rect(p, { text: 'Ctrl+Enter', up: 1 });
      const g = await rect(p, { sel: '.group', n: 0 });
      const right = Math.min(W, Math.ceil(Math.max(g.x + g.w, form.x + form.w) + 12));
      await shot(p, demo, '04-inbox-todo-input.png', { x: 0, y: 0, width: right, height: Math.ceil(g.y + g.h) });
    }
    await reload(p, demo);
    await p.press('Alt+z'); // the maximize is workspace state: undo it
    await sleep(400);

    // 04 todo applet, maximized (Alt+z) so the halves sit side by side: card | list (l → list)
    {
      await p.click('.todo-applet');
      await p.press('Alt+z');
      await sleep(500);
      await p.press('l');
      await p.press('j');
      await sleep(300);
      const pane = await rect(p, { sel: '.todo-applet', closest: '.pane' });
      const used = await p.run(() => {
        const a = document.querySelector('.todo-applet');
        const bottoms = [...a.querySelectorAll('.todo-card, .todo-card-empty, .todo-row, .todo-done-toggle, .todo-summary')]
          .map((e) => e.getBoundingClientRect().bottom);
        return Math.max(...bottoms);
      });
      await shot(p, demo, '04-todo.png', { x: Math.floor(pane.x), y: Math.floor(pane.y), width: Math.ceil(pane.w), height: Math.min(Math.ceil(used - pane.y + 24), Math.ceil(pane.h)) });
      await p.press('Alt+z');
      await sleep(300);
    }

    // 04 memo edit
    await p.click('.memo-btn');
    await sleep(400);
    await shot(p, demo, '04-memo-edit.png', pad(await rect(p, { sel: '.memo', closest: '.pane' }), 0));
    await reload(p, demo);

    // 03 copy mode in dev/left
    await goPane(p, 'dev/left');
    await p.type('help');
    await p.press('Enter');
    await sleep(1500);
    await p.press('Alt+c');
    await sleep(300);
    for (let i = 0; i < 8; i++) await p.press('k');
    await p.press('v');
    for (let i = 0; i < 4; i++) await p.press('k');
    await sleep(300);
    await shot(p, demo, '03-copy-mode.png', pad(await rect(p, { sel: '.group', n: 1 }), 0));
    await p.press('q');

    // 03 doc tab
    await goPane(p, 'dispatcher');
    await palette(p, '문서 열기');
    await p.press('Enter');
    await sleep(400);
    await p.type('리포트');
    await sleep(400);
    await p.press('Enter');
    await sleep(2500);
    await shot(p, demo, '03-doc-tab.png');
    await reload(p, demo);

    // 04 team area and 02 manager tab: billing tab, group maximized
    await goPane(p, '탭으로 이동: billing');
    await p.press('Ctrl+Alt+z');
    await sleep(600);
    await shot(p, demo, '04-team-area.png');
    {
      const lead = await rect(p, { text: 'billing-batch-lead', within: '.pane-header', up: 1 });
      await shot(p, demo, '02-manager-tab.png', { x: 0, y: 0, width: Math.floor(lead.x) - 2, height: H });
    }
    await p.press('Ctrl+Alt+z');
    await sleep(300);

    // 03 dashboard (last: it adds a tab)
    await p.press('Ctrl+Alt+d');
    await sleep(1200);
    await shot(p, demo, '03-dashboard.png');
  },

  // 03 tab bar icons + pane headers: the `tabs` scene adds Manager tabs in every state
  // (ops ⚠ · web ◌ · api ✕ 1 · sales ●; dispatcher ○, billing ? with ✓1 and 결정 2, dev a shell tab)
  async tabs(p, demo) {
    await goPane(p, '탭으로 이동: billing');
    await sleep(600);
    const got = await p.run(() =>
      Object.fromEntries(
        [...document.querySelectorAll('.tabbar .tab')].map((t) => [
          t.querySelector('.tab-name')?.textContent,
          ['.tab-act', '.tab-done', '.tab-decision'].map((s) => t.querySelector(s)?.textContent || '').join(''),
        ]),
      ),
    );
    const want = { dispatcher: '○', dev: '', billing: '?✓1결정 2', ops: '⚠', web: '◌', api: '✕', sales: '●' };
    const off = Object.entries(want).filter(([k, v]) => got[k] !== v);
    if (off.length) throw new Error(`탭 아이콘이 예시와 다릅니다: ${JSON.stringify(got)}`);
    const icons = await p.run(() => {
      const rs = [...document.querySelectorAll('.tabbar .tab:not(.dispatcher)')]
        .filter((t) => t.querySelector('.tab-act'))
        .map((t) => t.getBoundingClientRect());
      const x = Math.min(...rs.map((r) => r.left));
      const y = Math.min(...rs.map((r) => r.top));
      return { x, y, w: Math.max(...rs.map((r) => r.right)) - x, h: Math.max(...rs.map((r) => r.bottom)) - y };
    });
    const hdr = await p.run(() => {
      // billing's Manager pane (named `manager` by the template) — the one on screen
      const h = [...document.querySelectorAll('.pane-header')].find(
        (e) => e.querySelector('.pane-name')?.textContent === 'manager' && e.getBoundingClientRect().width > 0,
      );
      const prof = h.querySelector('.pane-profile').getBoundingClientRect();
      const b = h.getBoundingClientRect();
      return { r: { x: b.left, y: b.top, w: b.width, h: b.height }, after: prof.right };
    });
    await p.eval(
      markJs([
        { rect: await rect(p, { sel: '.tab.dispatcher' }), n: '1', at: 'right', pad: 1 },
        { rect: icons, n: '2', at: 'right', pad: 1 },
        { rect: hdr.r, n: '3', badge: { x: hdr.after + 10, y: hdr.r.y }, pad: 1 },
      ]),
    );
    await shot(p, demo, '03-tabbar-header.png', { x: 0, y: 0, width: W, height: 57 });
    await unmark(p);
  },

  // 03 sidebar: the 「하는 일」 line under each agent pane — dispatcher·lead a topic title, billing
  // its 진행 todo, m1·m2 what they were hired for (remote_dev demo seed)
  async sidebar(p, demo) {
    await sleep(500);
    await palette(p, '사이드바 토글');
    await p.press('Enter');
    await sleep(600);
    const bar = await rect(p, { sel: '#sidebar' });
    const tree = await rect(p, { sel: '#sidebar > ul.tree' });
    if (!bar || !tree || bar.w < 50) throw new Error('사이드바가 열리지 않았습니다');
    const doing = await p.run(() => [...document.querySelectorAll('#sidebar .tree-doing')].map((e) => e.textContent));
    console.log(`  하는 일 ${doing.length}줄: ${doing.join(' | ')}`);
    await shot(p, demo, '03-sidebar.png', { x: 0, y: Math.floor(bar.y), width: Math.ceil(bar.w) + 1, height: Math.ceil(tree.y - bar.y + tree.h) + 6 });
  },

  async phone(p, demo) {
    await p.viewport(390, 844, 1, true);
    await p.goto('about:blank', 200);
    // a fresh browser: the login screen first
    await p.send('Network.enable');
    await p.send('Network.clearBrowserCookies');
    await p.goto(demo.url + '/', 1500);
    await shot(p, demo, '05-login.png');
    await login(p, demo);
    await sleep(1500);
    await shot(p, demo, '05-phone-view.png');
  },

  async first(p, demo) {
    await sleep(500);
    await shot(p, demo, '02-first-start.png');
  },

  async env(p, demo) {
    await sleep(4000); // env probes
    const flag = await rect(p, { text: '[환경' });
    const term = await rect(p, { sel: '.term-inner', n: 0 });
    await p.eval(
      markJs([
        { rect: { x: term.x, y: term.y, w: term.w, h: 190 }, n: '1', at: 'in-tr', pad: 2 },
        { rect: flag, n: '2', badge: { x: flag.x - 34, y: flag.y - 3 }, pad: 2 },
      ]),
    );
    await shot(p, demo, '02-env-status.png');
    await unmark(p);
  },

  async error(p, demo) {
    // 03 status bar: [전달 멈춤] [SYNC] [설정 오류 1]
    await goPane(p, '전달 멈춤');
    await goPane(p, 'dev/left');
    await p.press('Alt+i');
    await sleep(500);
    const bar = await statusBar(p);
    const flags = [];
    for (const t of ['[전달 멈춤]', '[SYNC]', '[설정 오류']) {
      const r = await rect(p, { text: t });
      if (r) flags.push({ rect: r, n: null, pad: 2 });
    }
    flags.unshift({ rect: await rect(p, { sel: '.status-path' }), n: null, pad: 2 });
    flags.push({ rect: await rect(p, { sel: '.status-buttons' }), n: null, pad: 2 }); // 집중 · 🌙 · A− A+ · ⛶
    await p.eval(markJs(flags));
    await shot(p, demo, '03-statusbar.png', { x: 0, y: Math.floor(bar.y) - 70, width: W, height: H - Math.floor(bar.y) + 70 });
    await unmark(p);
    await p.press('Alt+i');
    // 06 config errors overlay
    await palette(p, '설정 오류 보기');
    await p.press('Enter');
    await sleep(500);
    await shot(p, demo, '06-config-errors.png', pad(await rect(p, { sel: '.ov-box' }), 24));
  },

  async hold(p, demo) {
    await sleep(500);
    const marks = [];
    const held = await rect(p, { sel: '.inbox-held' });
    if (held) marks.push({ rect: held, n: '1', at: 'tr', pad: 3 });
    const flag = await rect(p, { text: '[전달 멈춤]' });
    if (flag) marks.push({ rect: flag, n: '2', badge: { x: flag.x - 34, y: flag.y - 3 }, pad: 2 });
    await p.eval(markJs(marks));
    await shot(p, demo, '04-hold-inbox.png');
  },

  async focus(p, demo) {
    await sleep(500);
    const marks = [];
    const note = await rect(p, { sel: '.inbox-focus' });
    if (!note) throw new Error('집중근무 머리줄이 없습니다');
    marks.push({ rect: note, n: '1', at: 'tr', pad: 3 });
    const flag = await rect(p, { text: '[집중근무]' });
    if (flag) marks.push({ rect: flag, n: '2', badge: { x: flag.x - 34, y: flag.y - 3 }, pad: 2 });
    await p.eval(markJs(marks));
    await shot(p, demo, '06-focus-inbox.png');
  },

  // 05: this-PC-only screens. A remote browser has no remote entries (the palette and the info
  // window are this PC's), so the app's own palette and info window are drawn here with an example
  // RemoteStatus — the token stays masked (보기 is not pressed), no QR, no real address.
  async remote(p, demo) {
    await sleep(1500);
    await p.run(async (st) => {
      const [{ palette }, { paletteItems }, api] = await Promise.all([import('./overlays.js'), import('./overlay-logic.js'), import('./api.js')]);
      const snap = await api.snapshot();
      const items = paletteItems(snap.workspace, { remote: { ...st, on: false }, focus: { mode: 'normal' }, autostart: false }); // before 「켜기」
      palette(items.map((it) => ({ label: it.label, hint: it.hint, run: () => {} })));
    }, EXAMPLE_REMOTE);
    await sleep(300);
    await p.type('원격 접속');
    await sleep(400);
    await shot(p, demo, '05-palette-remote.png', pad(await rect(p, { sel: '.ov-box' }), 24));
    await p.press('Escape');
    await sleep(300);
    await p.run(async (st) => {
      const [{ remoteInfo }, { remoteInfoLines }] = await Promise.all([import('./overlays.js'), import('./remote-logic.js')]);
      remoteInfo(remoteInfoLines(st), {
        reveal: async () => {
          throw new Error('예시 화면 — 토큰 없음');
        },
        copy: () => {},
      });
    }, EXAMPLE_REMOTE);
    await sleep(400);
    await shot(p, demo, '05-remote-info.png', pad(await rect(p, { sel: '.ov-box' }), 24));
    await p.press('Escape');
  },

  // No pictures: every docs/guide/*.md opened in a document tab (the app's own vendored mermaid)
  // — each ```mermaid block must become a drawing, no 「Mermaid 오류」 line.
  async mermaid(p, demo) {
    const dest = join(demo.root, 'docs', 'guide');
    mkdirSync(dest, { recursive: true });
    const files = readdirSync(GUIDE).filter((f) => f.endsWith('.md'));
    for (const f of files) copyFileSync(join(GUIDE, f), join(dest, f));
    await sleep(1500);
    let bad = 0;
    for (const f of files) {
      const expected = (readFileSync(join(GUIDE, f), 'utf8').match(/^```mermaid\s*$/gm) || []).length;
      await goPane(p, 'dispatcher');
      await palette(p, '문서 열기');
      await p.press('Enter');
      await sleep(400);
      await p.type(`docs/guide/${f}`);
      await sleep(400);
      const picked = await p.run(() => document.querySelector('.ov-item.sel')?.textContent || '');
      if (!picked.includes(f)) throw new Error(`문서 열기에서 ${f} 를 고르지 못했습니다: ${picked}`);
      await p.press('Enter');
      let r;
      for (let i = 0; i < 80; i++) {
        await sleep(250);
        r = await p.run(() => ({
          drawn: document.querySelectorAll('.doc-body div.mermaid svg').length,
          errors: [...document.querySelectorAll('.doc-body .doc-error')].map((e) => e.textContent),
        }));
        if (r.drawn + r.errors.length >= expected) break;
      }
      const ok = r.drawn === expected && r.errors.length === 0;
      if (!ok) bad++;
      console.log(`  ${ok ? '✓' : '✗'} ${f}: Mermaid ${expected}개 중 그림 ${r.drawn}, 오류 ${r.errors.length}${r.errors.length ? ` — ${r.errors.join(' / ')}` : ''}`);
      await p.press('Alt+x'); // close the document tab
      await sleep(400);
    }
    if (bad) throw new Error(`Mermaid 문제 ${bad}개 문서`);
  },
};

const ALL = ['main', 'tabs', 'sidebar', 'phone', 'first', 'env', 'error', 'hold', 'focus', 'remote'];
const SCENE_OF = { sidebar: 'main', phone: 'main', remote: 'main', mermaid: 'main' };
const order = process.argv.slice(2).length ? process.argv.slice(2) : ALL;
for (const s of order) {
  if (!scenes[s]) throw new Error(`모르는 장면: ${s} (${Object.keys(scenes).join(', ')})`);
}
mkdirSync(OUT, { recursive: true });
try {
  for (const s of order) await withScene(SCENE_OF[s] || s, scenes[s]);
} finally {
  console.log(`그림 ${shotNames.length}장${leaks.length ? ` · ✗ 글자 검사 실패: ${leaks.join(', ')}` : ' · 글자 검사 통과'}`);
  if (leaks.length) process.exitCode = 1;
}
