// 설명서 예시 환경: remote_dev 예제(src-tauri/examples/remote_dev.rs)를 장면(--demo)으로 띄우고 끝낸다.
// 127.0.0.1 전용, 예시 데이터만, 실제 세션·운영 설정은 건드리지 않는다.
//
// 끝내기는 늘 stdin 의 Enter 한 줄이다 — 예제가 스스로 터미널을 끄고 --root 폴더를 지운다.
// kill·Ctrl+C 로 끝내지 않는다(그러면 폴더가 남는다). 예제는 자기 콘솔(detached)에서 돌아
// 이 스크립트의 Ctrl+C 를 받지 않고, 이 스크립트가 갑자기 죽어 입력이 닫혀도 같은 정리를 한다.
import { spawn } from 'node:child_process';
import { existsSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { sleep } from './cdp.mjs';

const REPO = fileURLToPath(new URL('../../', import.meta.url));

/** 예제 exe — REMOTE_DEV_EXE, 없으면 `$CARGO_TARGET_DIR`(없으면 src-tauri/target)/debug/examples. */
export const EXE =
  process.env.REMOTE_DEV_EXE ||
  join(process.env.CARGO_TARGET_DIR || join(REPO, 'src-tauri', 'target'), 'debug', 'examples', 'remote_dev.exe');

/**
 * 예시 작업 루트(화면에 보이는 경로). 실행 전에 없거나 비어 있어야 하고, 예제가 끝날 때 지운다.
 * GUIDE_SHOTS_ROOT 로 바꿀 수 있다 — 그 경로가 경로를 보여 주는 그림에 그대로 나온다.
 */
export const ROOT = process.env.GUIDE_SHOTS_ROOT || 'C:\\agentboard-demo';

/** 화면 파일: 이 체크아웃의 src/ (예제에 컴파일된 경로가 아니라). */
const SRC = join(REPO, 'src');

/**
 * 장면 `scene` 으로 예제를 띄운다. `ready()` 가 토큰을 읽을 때까지 기다리고, `stop()` 은 Enter 만
 * 보낸다 — 띄운 뒤에는 무슨 일이 있어도 `stop()` 을 부를 것(try/finally).
 */
export function startDemo(scene, { port = 47699, root = ROOT } = {}) {
  if (!existsSync(EXE)) throw new Error(`예제가 없습니다: ${EXE} — README 의 빌드 명령을 먼저`);
  // like the example's own check: a missing or empty folder (it removes the folder when it ends)
  if (existsSync(root) && readdirSync(root).length) throw new Error(`${root} 가 비어 있지 않습니다 — 앞 실행이 남긴 것인지 확인하세요(이 스크립트는 지우지 않습니다)`);
  const p = spawn(EXE, ['--port', String(port), '--src', SRC, '--demo', scene, '--root', root], {
    stdio: ['pipe', 'pipe', 'pipe'],
    detached: true,
    windowsHide: true,
  });
  let out = '';
  let err = '';
  p.stdout.on('data', (d) => (out += d.toString('utf8')));
  p.stderr.on('data', (d) => (err += d.toString('utf8')));
  p.stdin.on('error', () => {}); // already gone: exit is reported by stop()
  const exited = new Promise((r) => p.on('exit', (code) => r(code)));
  const demo = {
    url: `http://127.0.0.1:${port}`,
    token: null,
    root,
    stderr: () => err,
    async ready() {
      for (let i = 0; i < 1200 && !out.includes('Enter 를 누르면'); i++) {
        if (p.exitCode !== null) throw new Error(`예제가 끝났습니다: ${err || out}`);
        await sleep(100);
      }
      const m = /토큰: ([0-9a-f]{64})/.exec(out);
      if (!m) throw new Error(`토큰을 읽지 못했습니다: ${err || out}`);
      demo.token = m[1];
      await sleep(1500); // role panes print their example output
    },
    /** Enter 로 끝내고 기다린다: 종료 코드, 또는 'timeout'(죽이지 않는다 — 호출한 쪽이 알린다). */
    async stop(waitMs = 30000) {
      if (p.exitCode === null) p.stdin.end('\n');
      return Promise.race([exited, sleep(waitMs).then(() => 'timeout')]);
    },
  };
  return demo;
}

/** Log in through the QR fragment path and wait for the board. */
export async function login(page, demo, waitMs = 3500) {
  await page.goto('about:blank', 200);
  await page.goto(`${demo.url}/#t=${demo.token}`, waitMs);
}
