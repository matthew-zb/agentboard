# guide-shots — 사용 설명서 그림 촬영

`docs/guide/images/` 의 그림을 **예시 환경**에서 찍습니다. 예시 환경 = `remote_dev` 예제(`src-tauri/examples/remote_dev.rs`)의 `--demo <장면>` + 헤드리스 크롬(127.0.0.1, 임시 프로필). 실제 세션·운영 설정(`<작업 루트>\.agentboard`, `%APPDATA%\agentboard`)·설치된 앱은 쓰지 않습니다.

| 파일 | 하는 일 |
|---|---|
| `shots.mjs` | 장면별로 예제를 띄워 그림을 찍음. `mermaid` 장면은 그림 없이 설명서의 Mermaid 를 앱 문서 탭으로 그려 오류를 확인 |
| `demo.mjs` | 예제 띄우기·끝내기(Enter 로만), 토큰 로그인 |
| `cdp.mjs` | 크롬 DevTools 프로토콜 최소 구현(Node 22 의 전역 WebSocket·fetch), 그림 위 번호 상자 |

## 준비

```powershell
cargo build --manifest-path src-tauri/Cargo.toml --example remote_dev
```

- 예제 exe 는 `REMOTE_DEV_EXE` → `$env:CARGO_TARGET_DIR\debug\examples\remote_dev.exe` → `src-tauri\target\debug\examples\remote_dev.exe` 순서로 찾습니다.
- 크롬은 `CHROME`(없으면 `C:/Program Files/Google/Chrome/Application/chrome.exe`). 새로 설치할 패키지는 없습니다.
- 화면 파일은 이 체크아웃의 `src/` 를 씁니다(`--src`).

## 실행

```powershell
node scripts/guide-shots/shots.mjs                 # 그림 장면 전부
node scripts/guide-shots/shots.mjs main focus      # 고른 장면만
node scripts/guide-shots/shots.mjs mermaid         # Mermaid 점검(그림 없음)
```

장면: `main`(03·04 대부분, 02-new-tab-role·02-manager-tab) · `tabs`(03-tabbar-header — main 에 Manager 탭 ops ⚠·web ◌·api ✕ 1·sales ● 를 더한 예시) · `sidebar`(03-sidebar — main 의 사이드바, 창마다 「하는 일」 한 줄) · `phone`(05-login·05-phone-view) · `first`(02-first-start) · `env`(02-env-status) · `error`(03-statusbar·06-config-errors) · `hold`(04-hold-inbox) · `focus`(06-focus-inbox) · `remote`(05-palette-remote·05-remote-info) · `mermaid`.

- `remote`: 팔레트의 원격 항목과 「원격 접속 정보」는 이 PC 창에만 있어 원격 브라우저(예시 환경)에는 나오지 않습니다. 그래서 앱의 팔레트·정보 창 코드를 **예시 상태**(이 PC 주소 `http://127.0.0.1:47615`, 터널 전용 주소 `http://127.0.0.1:47616`)로 불러 그립니다. 토큰은 「보기」 전(가림)이고 QR 은 없습니다.

## 예시 작업 루트 `C:\agentboard-demo`

- 예제가 `--root` 로 만들고, **끝날 때 스스로 지웁니다**. 그래서 실행 전에 그 폴더가 없거나 비어 있어야 합니다(안에 무언가 있으면 시작하지 않음).
- 그 폴더를 쓸 수 없으면 환경 변수 `GUIDE_SHOTS_ROOT` 로 다른 빈 폴더를 줍니다. 경로가 보이는 그림(상태 표시줄 등)에는 그 경로가 나오니, 설명서 그림 전체를 다시 찍을 때는 기본값을 씁니다.
- 끝내기는 늘 stdin 의 Enter 입니다. 스크립트가 오류로 끝나도 `finally` 에서 Enter 를 보내고, 스크립트가 갑자기 죽어 입력이 닫혀도 예제가 같은 정리를 합니다(예제는 자기 콘솔에서 돌아 Ctrl+C 를 받지 않음).
- **예제를 kill·Ctrl+C 로 끝내지 마세요**, 폴더가 남습니다. 장면마다 끝난 뒤 `C:\agentboard-demo 없음` 을 출력하고, 남았거나 예제가 30초 안에 끝나지 않으면 다음 장면을 멈추고 실패로 끝냅니다.

## 그림에 넣지 않는 것

- 찍을 때마다 화면 글자(본문 innerText + 모든 터미널 버퍼)를 검사합니다: `X:\Users\…`, `C:\workspace…`, `AppData`(자리표시 `%APPDATA%` 는 됨), 예제 임시 폴더, `\Temp\`, 실행한 PC 의 사용자 이름·컴퓨터 이름(환경 변수에서 읽음), 그 실행의 토큰. 걸리면 그림 이름만 출력하고 실패로 끝냅니다.
- 실제 기기 이름·중계 서버 주소·계정·토큰·QR, 실제 탭 이름·인박스·메모 내용은 예시 환경에 없습니다. 데이터는 `remote_dev.rs` 의 `mod demo` 가 만든 예시뿐입니다.
- 그림 하나는 300KB 이하로 둡니다.
