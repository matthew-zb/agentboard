import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { authErrorText, tokenFromHash } from '../../src/remote-login.js';

const src = (p) => new URL(`../../src/${p}`, import.meta.url);
const pngSize = (buf) => [buf.readUInt32BE(16), buf.readUInt32BE(20)];

test('manifest has what Chrome needs for 「홈 화면에 추가」', () => {
  const m = JSON.parse(readFileSync(src('manifest.webmanifest'), 'utf8'));
  assert.equal(m.name, 'AgentBoard');
  assert.equal(m.start_url, '/');
  assert.equal(m.scope, '/');
  assert.equal(m.display, 'standalone');
  assert.ok(m.background_color && m.theme_color);
  const sizes = m.icons.map((i) => i.sizes).sort();
  assert.deepEqual(sizes, ['192x192', '512x512']);
  for (const i of m.icons) {
    const buf = readFileSync(src(i.src));
    assert.equal(buf.subarray(1, 4).toString(), 'PNG', i.src);
    assert.deepEqual(pngSize(buf), i.sizes.split('x').map(Number), i.src);
    assert.equal(i.type, 'image/png');
  }
});

test('index and login pages link the manifest; the login page loads only its own script', () => {
  for (const page of ['index.html', 'remote-login.html']) {
    const html = readFileSync(src(page), 'utf8');
    assert.match(html, /<link rel="manifest" href="manifest\.webmanifest">/, page);
    assert.match(html, /<meta name="theme-color"/, page);
  }
  const login = readFileSync(src('remote-login.html'), 'utf8');
  assert.match(login, /<script type="module" src="remote-login\.js"><\/script>/);
  assert.doesNotMatch(login, /<script>(?!<\/script>)/, 'no inline script (CSP script-src self)');
  assert.match(login, /type="password"/);
});

test('one background colour: style.css --bg = manifest = both pages theme-color', () => {
  const bg = /--bg:\s*(#[0-9a-fA-F]{6})/.exec(readFileSync(src('style.css'), 'utf8'))[1].toLowerCase();
  const m = JSON.parse(readFileSync(src('manifest.webmanifest'), 'utf8'));
  assert.equal(m.background_color, bg);
  assert.equal(m.theme_color, bg);
  for (const page of ['index.html', 'remote-login.html']) {
    const html = readFileSync(src(page), 'utf8');
    assert.match(html, new RegExp(`<meta name="theme-color" content="${bg}">`), page);
  }
});

test('auth error texts', () => {
  assert.equal(authErrorText(401, { error: '토큰이 맞지 않습니다' }), '토큰이 맞지 않습니다');
  assert.equal(authErrorText(429, {}), '잠시 뒤 다시 시도하세요');
  assert.equal(authErrorText(403, {}), '이 주소에서는 접속할 수 없습니다');
  assert.equal(authErrorText(500, {}), '접속하지 못했습니다(500)');
  assert.equal(authErrorText(0, null), '서버에 연결할 수 없습니다');
});

test('QR login fragment: only #t=<64 lowercase hex>', () => {
  const t = 'a'.repeat(64);
  assert.equal(tokenFromHash(`#t=${t}`), t);
  assert.equal(tokenFromHash(''), null);
  assert.equal(tokenFromHash('#t='), null);
  assert.equal(tokenFromHash(`#t=${'A'.repeat(64)}`), null);
  assert.equal(tokenFromHash(`#t=${t}&x=1`), null);
  assert.equal(tokenFromHash(`#x=${t}`), null);
  assert.equal(tokenFromHash(`#t=${t.slice(1)}`), null);
});
