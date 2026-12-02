// Minimal Chrome DevTools Protocol driver for guide screenshots (Node 22: global WebSocket/fetch).
// Headless Chrome with a throwaway profile (removed on close) — never the user's own browser.
import { spawn, execFileSync } from 'node:child_process';
import { mkdtempSync, writeFileSync, rmSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const CHROME = process.env.CHROME || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export async function launch({ port = 9333, headless = true } = {}) {
  const profile = mkdtempSync(join(tmpdir(), 'ab-shots-'));
  const args = [
    `--remote-debugging-port=${port}`,
    `--user-data-dir=${profile}`,
    '--no-first-run',
    '--no-default-browser-check',
    '--disable-extensions',
    '--hide-scrollbars',
    '--force-color-profile=srgb',
    '--lang=ko-KR',
  ];
  if (headless) args.push('--headless=new');
  args.push('about:blank');
  const proc = spawn(CHROME, args, { stdio: 'ignore' });
  const exited = new Promise((r) => proc.once('exit', r));
  let ver;
  for (let i = 0; i < 50; i++) {
    try {
      ver = await (await fetch(`http://127.0.0.1:${port}/json/version`)).json();
      break;
    } catch {
      await sleep(200);
    }
  }
  if (!ver) throw new Error('chrome did not start');
  // Ends Chrome and removes its temp profile. Chrome's child processes (renderer, GPU, utility)
  // hold profile files, so the whole tree is ended and the exit awaited (up to 5 s) before the
  // profile is removed, with retries. A profile that still cannot be removed is reported with its
  // path (never silently left behind). Resolves to { left: null | path }.
  const close = async () => {
    if (proc.exitCode === null && proc.signalCode === null) {
      try {
        execFileSync('taskkill', ['/PID', String(proc.pid), '/T', '/F'], { stdio: 'ignore' });
      } catch {
        proc.kill();
      }
    }
    await Promise.race([exited, sleep(5000)]);
    for (let i = 0; i < 10 && existsSync(profile); i++) {
      try {
        rmSync(profile, { recursive: true, force: true, maxRetries: 3, retryDelay: 200 });
      } catch {}
      if (existsSync(profile)) await sleep(500);
    }
    if (existsSync(profile)) {
      console.error(`[cdp] 크롬 프로필을 지우지 못했습니다 — 남은 경로: ${profile}`);
      return { left: profile };
    }
    return { left: null };
  };
  return { port, close, profile };
}

export async function openPage(port) {
  const t = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: 'PUT' })).json();
  const ws = new WebSocket(t.webSocketDebuggerUrl);
  await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
  let id = 0;
  const pending = new Map();
  const listeners = [];
  ws.onmessage = (m) => {
    const msg = JSON.parse(m.data);
    if (msg.id && pending.has(msg.id)) {
      const { res, rej } = pending.get(msg.id);
      pending.delete(msg.id);
      msg.error ? rej(new Error(JSON.stringify(msg.error))) : res(msg.result);
    } else if (msg.method) {
      for (const l of listeners) l(msg);
    }
  };
  const send = (method, params = {}) =>
    new Promise((res, rej) => {
      const i = ++id;
      pending.set(i, { res, rej });
      ws.send(JSON.stringify({ id: i, method, params }));
    });
  await send('Page.enable');
  await send('Runtime.enable');
  const page = {
    send,
    on: (f) => listeners.push(f),
    async viewport(width, height, scale = 1, mobile = false) {
      await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: scale, mobile });
    },
    async goto(url, waitMs = 1500) {
      await send('Page.navigate', { url });
      await sleep(waitMs);
    },
    async eval(expr) {
      const r = await send('Runtime.evaluate', { expression: expr, awaitPromise: true, returnByValue: true });
      if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
      return r.result.value;
    },
    /** Run a function in the page: fn(...args) (args are JSON). */
    async run(fn, ...args) {
      return page.eval(`(${fn.toString()})(...${JSON.stringify(args)})`);
    },
    async key(key, { code, mods = 0, text } = {}) {
      // mods: 1 Alt, 2 Ctrl, 4 Meta, 8 Shift
      const base = { key, code: code || codeOf(key), modifiers: mods, windowsVirtualKeyCode: vk(key) };
      await send('Input.dispatchKeyEvent', { type: text ? 'keyDown' : 'rawKeyDown', ...base, text });
      await send('Input.dispatchKeyEvent', { type: 'keyUp', ...base });
      await sleep(120);
    },
    /** "Alt+;" / "Ctrl+Alt+d" / "Enter" / "j" — one chord. */
    async press(chord) {
      const parts = chord.split('+');
      let k = parts.pop();
      if (k === '' ) k = '+';
      let mods = 0;
      for (const m of parts) mods |= { Alt: 1, Ctrl: 2, Meta: 4, Shift: 8 }[m];
      const printable = k.length === 1 && !(mods & 3);
      await page.key(k, { mods, text: printable ? k : undefined });
    },
    async click(sel) {
      const r = await page.run((s) => {
        const el = typeof s === 'string' ? document.querySelector(s) : null;
        if (!el) return null;
        const b = el.getBoundingClientRect();
        return { x: b.left + b.width / 2, y: b.top + b.height / 2 };
      }, sel);
      if (!r) throw new Error('no element: ' + sel);
      for (const type of ['mousePressed', 'mouseReleased'])
        await send('Input.dispatchMouseEvent', { type, x: r.x, y: r.y, button: 'left', clickCount: 1 });
      await sleep(200);
    },
    async type(s) {
      await send('Input.insertText', { text: s });
    },
    async shot(file, clip) {
      const p = { format: 'png', captureBeyondViewport: false };
      if (clip) p.clip = { ...clip, scale: 1 };
      const r = await send('Page.captureScreenshot', p);
      writeFileSync(file, Buffer.from(r.data, 'base64'));
    },
    close: () => ws.close(),
  };
  return page;
}

function vk(key) {
  const m = { Enter: 13, Escape: 27, Tab: 9, Backspace: 8, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, ' ': 32, ';': 186, '\\': 220, '-': 189, '/': 191, '[': 219, ']': 221 };
  if (m[key]) return m[key];
  if (key.length === 1) return key.toUpperCase().charCodeAt(0);
  return 0;
}
function codeOf(key) {
  const m = { ';': 'Semicolon', '\\': 'Backslash', '-': 'Minus', '/': 'Slash', '[': 'BracketLeft', ']': 'BracketRight', ' ': 'Space' };
  if (m[key]) return m[key];
  if (/^[a-zA-Z]$/.test(key)) return 'Key' + key.toUpperCase();
  if (/^[0-9]$/.test(key)) return 'Digit' + key;
  return key; // Enter, Escape, Tab, ArrowUp …
}

/** Draw numbered boxes over elements (selector or {x,y,w,h}) — guide callouts. */
export function markJs(marks) {
  return `(() => {
    document.querySelectorAll('.guide-mark').forEach(e => e.remove());
    const marks = ${JSON.stringify(marks)};
    marks.forEach((m, i) => {
      let r = m.rect;
      if (m.sel) { const el = document.querySelector(m.sel); if (!el) throw new Error('no element: ' + m.sel); const b = el.getBoundingClientRect(); r = { x: b.left, y: b.top, w: b.width, h: b.height }; }
      const pad = m.pad ?? 3;
      const box = document.createElement('div');
      box.className = 'guide-mark';
      Object.assign(box.style, { position: 'fixed', left: (r.x - pad) + 'px', top: (r.y - pad) + 'px', width: (r.w + pad * 2) + 'px', height: (r.h + pad * 2) + 'px', border: '3px solid #ff3b30', borderRadius: '6px', zIndex: 99999, pointerEvents: 'none', boxSizing: 'border-box' });
      document.body.appendChild(box);
      if (m.n !== null) {
        const n = document.createElement('div');
        n.className = 'guide-mark';
        n.textContent = m.n ?? String(i + 1);
        const pos = m.at || 'tl';
        let nx, ny;
        if (m.badge) { nx = m.badge.x; ny = m.badge.y; }
        else if (pos === 'right') { nx = r.x + r.w + pad + 4; ny = r.y + r.h / 2 - 11; }
        else if (pos.startsWith('in-')) {
          nx = pos.includes('r') ? r.x + r.w - 28 : r.x + 6;
          ny = pos.includes('b') ? r.y + r.h - 28 : r.y + 4;
        } else {
          nx = pos.includes('r') ? r.x + r.w + pad - 11 : r.x - pad - 11;
          ny = pos.includes('b') ? r.y + r.h + pad - 11 : r.y - pad - 11;
        }
        nx = Math.min(Math.max(2, nx), innerWidth - 24);
        ny = Math.min(Math.max(2, ny), innerHeight - 24);
        Object.assign(n.style, { position: 'fixed', left: nx + 'px', top: ny + 'px', width: '22px', height: '22px', lineHeight: '22px', borderRadius: '11px', background: '#ff3b30', color: '#fff', font: 'bold 13px sans-serif', textAlign: 'center', zIndex: 100000, pointerEvents: 'none' });
        document.body.appendChild(n);
      }
    });
    return marks.length;
  })()`;
}
