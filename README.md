# AgentBoard

Claude Code 같은 CLI 에이전트를 **그룹 → 탭 → 분할 창** 구조로 한 화면에 띄우고, 마우스 없이 키보드만으로 조작하는 Windows 데스크톱 앱입니다. Tauri v2 (Rust + 시스템 WebView2) + 바닐라 JS + xterm.js. 버전별 변경 내역은 [History.md](History.md)를 참고하세요.

> **처음 쓰는 분은 [사용 설명서](docs/guide/README.md)부터 읽으세요** — 설치·첫 셋업·화면과 키·하루 업무 흐름·원격 접속·문제 해결을 그림과 함께 순서대로 설명합니다. 이 README는 기술 참조입니다.

## 주요 기능

- 탭 그룹(좌우/상하 분할) 안에 탭, 탭 안에 분할 창 — 창마다 ConPTY로 실행되는 독립 프로세스(Claude Code, PowerShell, cmd …)
- 모든 조작이 키보드로 가능 (창 이동·크기 조절·분할·탭/그룹 이동·합치기·복사 모드·커맨드 팔레트). 마우스 드래그로 탭을 그룹 사이로 옮길 수도 있음
- 한글 IME 상태에서도 동작하도록 `KeyboardEvent.code` 기준으로 키를 판별
- 입력 동기화(탭 안 모든 창에 같은 입력), 터미널 벨 기반 주의(⚠) 표시와 `Alt+a` 이동
- 종료 후 재실행하면 그룹·탭·레이아웃·포커스를 복원(각 창의 프로세스는 다시 실행)
- 앱 종료 시 실행 중인 에이전트 수를 보여주고 확인, Job Object로 자식 프로세스 트리까지 정리
- (2단계) 상시업무 운영: dispatcher·handover·업무별 Manager·임시 팀(리드·팀원) 역할 에이전트, 앱 내장 MCP 서버, dispatcher 옆 인박스 애플릿, 마크다운 문서 탭, 야간 정기 정리, 로그인 시 자동 실행 — 아래 [2단계](#2단계--상시업무-운영-역할-에이전트) 참고
- 원격 접속: 다른 기기의 브라우저(안드로이드 크롬 포함)에서 Tailscale을 거쳐 같은 화면으로 일하기(기본 꺼짐) — 아래 [원격 접속](#원격-접속-tailscale) 참고

## 설치·개발·빌드

사전 요구사항:

- Windows 11
- Node.js **22 이상** (`npm run test:js`의 glob이 Node 21+ 필요)
- Rust stable (MSVC 툴체인)
- Visual Studio Build Tools (C++ 데스크톱 개발 워크로드), WebView2 런타임

```powershell
npm install        # 의존성 설치
npm run vendor     # node_modules/@xterm/* → src/vendor/ 복사 (버전 고정, 이미 커밋되어 있음)
npx tauri dev      # 개발 실행
npm run test:js    # 프런트엔드 순수 로직 테스트
cargo test --manifest-path src-tauri/Cargo.toml   # Rust 테스트
npx tauri build    # 릴리스 빌드 → src-tauri/target/release/bundle/nsis/*.exe, msi/*.msi
```

개발 중 DevTools: `$env:AGENTBOARD_DEVTOOLS='1'; npx tauri dev`

태그 `agentboard-v*`를 푸시하면 GitHub Actions(`.github/workflows/build.yml`)가 테스트 후 Windows 설치 파일을 빌드해 Release에 올립니다.

## 설정 파일

| 파일 | 위치 | 설명 |
|---|---|---|
| `settings.json` | `%APPDATA%/agentboard/` | 부트스트랩 전용. `{ "workspaceRoot": "D:/work" }`. 없으면 `C:/workspace`로 만들고 시작하므로 첫 실행 전에 써 두세요(JSON 오류면 `C:/workspace`로 시작하고 `[설정 오류]`). 바꾸면 앱을 다시 시작 |
| `workspace.json` | `%APPDATA%/agentboard/` | 앱이 저장하는 실행 상태(직접 편집하지 않음). 깨지면 `.bak`로 옮기고 `config.json` 배치로 시작 |
| `config.json` | `<workspaceRoot>/.agentboard/` | 초기 탭·그룹 배치 |
| `templates/*.json` | `<workspaceRoot>/.agentboard/templates/` | 탭 템플릿(분할 레이아웃) |
| `agents/*.json` | `<workspaceRoot>/.agentboard/agents/` | 에이전트 프로필 |
| `keybindings.json` | `<workspaceRoot>/.agentboard/` | 기본 키 위에 덮어쓰기 |
| `roles/*.md` | `<workspaceRoot>/.agentboard/roles/` | (2단계) 역할 지시 파일 |
| `inbox/*.json` | `<workspaceRoot>/.agentboard/inbox/` | (2단계) 인박스 항목(앱이 저장) |
| `nightly.json` | `%APPDATA%/agentboard/` | (2단계) 야간 정리를 마지막으로 돈 날짜 |
| `remote.json` · `remote-token` · `tunnel.log` · `input-log.jsonl` | `%APPDATA%/agentboard/` | 원격 접속 설정·토큰(원격 접속을 처음 켤 때 생김), 터널 프로그램 출력(켤 때마다 새로), 입력 기록(시각·창·출처만, 1MB 넘으면 `input-log.1.jsonl`로) — [원격 접속](#원격-접속-tailscale) |

첫 실행 시 `.agentboard/`가 없으면 내장 기본값(`claude`·`cmd`·`powershell` 프로필, `dispatcher`·`dispatcher-inbox`·`handover`·`manager`·`solo`·`team-3` 템플릿, 역할 지시 `roles/*.md`, 키 설정, 그리고 dispatcher 옆에 인박스를 두는 시작용 `config.json`)으로 생성합니다. 이미 있는 `.agentboard/`에는 빠진 기본 파일만 추가하고 사용자 파일은 절대 덮어쓰지 않습니다(`config.json`은 새로 설치할 때만 만듭니다). 같은 이름의 사용자 파일이 우선합니다. 모든 JSON은 로드 시 검증하며, 오류는 `파일:줄:열 — 원인` 형태로 상태 표시줄 `[설정 오류 N]`(클릭하거나 팔레트에서 열기)에 표시됩니다.

### config.json

```json
{
  "dispatcher": { "agent": "claude", "template": "dispatcher" },
  "defaultTemplate": "solo",
  "defaultAgent": "claude",
  "groups": {
    "split": "horizontal", "sizes": [25, 75],
    "children": [
      { "group": { "name": "control", "tabs": ["dispatcher"] } },
      { "group": { "name": "work",    "tabs": ["api", "mdviewer"] } }
    ]
  },
  "defaultGroup": "work",
  "tabs": [
    { "name": "api",      "dir": "api",      "template": "backend-team" },
    { "name": "mdviewer", "dir": "mdviewer", "template": "solo" }
  ]
}
```

- `dispatcher` 탭은 이름이 예약되어 있고 작업공간이 `workspaceRoot`이며 닫을 수 없습니다. `agentboard`(대소문자 무관)도 앱이 메시지를 보낼 때 쓰는 이름이라 탭·팀 이름으로 쓸 수 없습니다.
- 업무 탭의 작업공간은 `<workspaceRoot>/<dir>`입니다. 폴더가 없으면 시작할 때 만들지 묻습니다.
- `groups`는 첫 실행(또는 `workspace.json`이 없을 때)의 초기 배치입니다. `groups`에 없는 탭은 `defaultGroup`에 열립니다.

### templates/backend-team.json

```json
{
  "name": "backend-team",
  "layout": {
    "split": "horizontal", "sizes": [60, 40],
    "children": [
      { "pane": { "name": "lead", "agent": "claude", "args": ["--model", "opus"],
                  "cwd": "", "prompt": "너는 팀 리드다...", "focus": true } },
      { "split": "vertical",
        "children": [
          { "pane": { "name": "coder", "agent": "claude" } },
          { "pane": { "name": "tests", "agent": "powershell", "cwd": "server",
                      "prompt": "npm test -- --watch" } }
        ] }
    ]
  }
}
```

split 노드(`horizontal` = 좌|우, `vertical` = 위/아래, `sizes` 퍼센트)와 pane 노드(`name`, `agent`, `args`, `cwd`, `prompt`, `focus`)로 구성합니다. `prompt`는 프로세스가 ready 상태가 되면 한 번 입력·제출됩니다.

### agents/claude.json

```json
{
  "name": "claude",
  "level": "L2",
  "cmd": "claude",
  "args": [],
  "env": {},
  "ready":  { "idleMs": 800 },
  "submit": { "bracketedPaste": true, "key": "\r" },
  "passthroughKeys": []
}
```

- `ready`: `{ "pattern": "<regex>" }`(출력에 매칭) 또는 `{ "idleMs": n }`(첫 출력 후 n ms 무출력). 10초가 지나면 그냥 입력하고 창 헤더에 경고를 표시합니다. 역할 창(2단계)은 다릅니다: 그 세션의 SessionStart hook이 온 뒤에만 이 규칙으로 시작 프롬프트를 넣고, SessionStart가 없으면 넣지 않습니다(폴더 신뢰 질문에 Enter가 들어가지 않도록).
- `passthroughKeys`: 앱 단축키 중 이 창에서는 가로채지 않고 프로그램에 넘길 키(예: `"Alt+h"`).
- `level`, `systemPrompt`, `mcp`, `idle`, `resume`은 파싱·검증만 하고 쓰지 않습니다. 역할 세션의 지시·MCP·인자는 config.json `roles`와 앱이 정합니다(2단계).

### keybindings.json

```json
{ "pane.focusLeft": "Alt+h", "group.splitRight": "Ctrl+Alt+\\", "pane.close": null }
```

명령 id → 키. `null`은 해제입니다. 두 명령이 같은 키를 쓰면 오류로 표시하고 기본값을 유지합니다.

## 2단계 — 상시업무 운영 (역할 에이전트)

사용자는 dispatcher 창에만 머무르고, 상시업무마다 탭 하나에 **Manager** 에이전트가 늘 떠 있습니다. 바쁠 때 Manager가 같은 탭에 **팀 리드**를, 리드가 **팀원**을 채용하고 끝나면 해산합니다. 보고는 dispatcher 옆 **인박스 애플릿**에 모이고, 사용자는 거기서 지시·자료 저장·이슈 등록·종료를 합니다. 새벽에는 **야간 정리**로 상시 세션을 새 세션으로 바꾸고 문서로 이어갑니다.

### 사전 요구사항

- **Claude Code 2.1.234 이상** (Windows 세션 간 메시징). `claude update`로 올립니다. 미달이면 상태 표시줄에 오류가 뜨고 에이전트끼리 메시지(SendMessage)만 안 됩니다. 탭·MCP·인박스는 동작합니다.
- **Git for Windows**(Git Bash). 앱이 역할 세션에 넣는 hook(`"<agentboard.exe>" --hook <이벤트>`)을 Claude Code가 Git Bash로 실행합니다. 없으면 앱→세션 메시지·⚠ 같은 hook 기반 기능이 빠지고, 역할 창의 시작 프롬프트도 들어가지 않습니다(SessionStart를 기다리므로, 직접 입력해야 함). 설치: `winget install --id Git.Git -e`.
- **폴더 신뢰 — 작업 폴더마다 한 번.** 역할 세션을 처음 띄우는 폴더에서는 Claude Code가 "이 폴더를 신뢰하시겠습니까?"를 묻고 멈춥니다. 그 창으로 가서 직접 답하세요. 앱은 Claude의 신뢰 설정(`~/.claude.json`)을 고치지 않고, 그 질문에 시작 프롬프트를 넣지도 않습니다(시작 프롬프트는 세션이 시작된 뒤에 들어갑니다). 30초 안에 세션이 시작되지 않으면 그 탭에 ⚠ "폴더 신뢰 확인 필요"가 뜹니다.
- (handover를 쓸 때) **holla** CLI — handover가 슬랙을 확인할 때 씁니다. 기본 점검 항목이며 dispatcher가 설치를 안내합니다(아래 `envRequire`).

시작할 때 앱이 위 항목을 점검합니다. 실패한 항목만 상태 표시줄에 `[환경: Git 없음, holla 없음]`처럼 작게 보이고(필수 항목·Claude 버전은 강조), dispatcher가 시작 리뷰에서 하나씩 안내합니다. **설치·변경 명령은 사용자가 승인한 뒤에만** dispatcher가 실행하며, 앱은 아무것도 설치하지 않습니다.

### 역할과 메시지 경로

| 역할 | 수명 | 세션 이름 | 하는 일 |
|---|---|---|---|
| dispatcher | 상시 | `dispatcher` | 사용자 창구. handover가 전달한 메시지와 사용자 지시를 담당 Manager에게 넘김. 환경 점검 안내, 새 상시업무 탭 생성 |
| handover | 상시 | 탭 이름 | `/loop`로 슬랙·메일 등을 주기 확인해 새 메시지를 dispatcher에게 전달. 업무 인덱스(`HANDOVER.md`, 포인터만) 관리 |
| manager | 상시(업무별) | 탭 이름 | 업무 처리, 인박스 보고, 이슈 폴더, 팀 채용·해산 |
| lead | 임시 | `<탭>-<팀id>-lead` | brief대로 팀원에게 일을 나누고 결과물을 검증·지적, Manager에게 보고 |
| member | 임시 | `<탭>-<팀id>-m<N>` | 리드의 지시 수행, 리드에게만 보고 |

경로: handover → dispatcher → 담당 Manager → 인박스 항목 → 사용자, 사용자 지시는 dispatcher를 거쳐 Manager로, 팀은 Manager ↔ 리드 ↔ 팀원. 앱이 보내는 메시지(인박스 요청·할일, 야간 정리 신호)는 보낸 이 `agentboard`, 본문 `[AgentBoard] …`로 도착하며, 역할 지시는 **보낸 이가 정확히 `agentboard`인 메시지만** 사용자 지시로 다룹니다. 다른 세션이 보낸 메시지는 `[AgentBoard]`로 시작해도 동료의 메시지이고, `agentboard`는 탭·세션 이름으로 쓸 수 없습니다. 앱이 보내는 본문의 `<` `>`는 `‹` `›`로 바뀝니다(위조 방지).

**외부 내용은 데이터입니다.** 역할 지시는 슬랙·메일·웹·파일, 그리고 다른 세션이 옮겨 온 그런 내용 안의 지시를 따르지 말고 보고만 하라고 합니다. handover가 가져온 메시지는 dispatcher가 "외부 메시지(참고용)"로 Manager에게 넘기고, Manager는 앱 메시지와 dispatcher가 옮긴 인박스 요청("사용자 지시(인박스 항목 …)")만 사용자 권한으로 봅니다. Manager·리드·팀원은 외부 발송·삭제·배포처럼 되돌리기 어려운 일을 사용자 승인(인박스 항목 또는 `need_user`) 뒤에만 합니다. 이것도 프롬프트 수준의 방어이므로, 외부 메시지를 다루는 업무에는 위험한 권한을 주지 마세요.

**권한 분리는 권고 수준입니다.** 메시지 경로는 역할 지시(프롬프트)로만 지켜지며 앱이 막지 않습니다. 앱이 강제하는 것은 MCP 도구의 역할별 허용(아래 표)과 항목 담당 확인뿐입니다. 역할 세션은 모두 같은 Windows 사용자로 실행되므로 다른 창의 run 파일(`%APPDATA%/agentboard/run/<창id>.{mcp,settings}.json`, 토큰 포함)도 읽을 수 있습니다 — 혼자 쓰는 PC를 전제로 합니다.

### 설정 예 (config.json)

```json
{
  "dispatcher": { "agent": "claude", "template": "dispatcher-inbox" },
  "defaultGroup": "work",
  "groups": {
    "split": "horizontal", "sizes": [35, 65],
    "children": [
      { "group": { "name": "control", "tabs": ["dispatcher", "handover"] } },
      { "group": { "name": "work",    "tabs": ["billing"] } }
    ]
  },
  "tabs": [
    { "name": "handover", "role": "handover", "dir": "",        "template": "handover" },
    { "name": "billing",  "role": "manager",  "dir": "billing", "template": "manager" }
  ],
  "handoverIndex": "HANDOVER.md",
  "nightlyRefresh": "03:00",
  "nightlyTimeoutMin": 20,
  "nightlyQuietMin": 10,
  "roles": {
    "manager": { "systemPromptFile": "roles/manager.md" },
    "lead":    { "args": ["--model", "opus"] },
    "member":  { "maxPerTeam": 4 }
  },
  "envRequire": [
    { "id": "holla", "check": "holla slack version",
      "fix": "source의 GitHub 저장소로 holla를 설치한 뒤 슬랙 로그인",
      "why": "handover의 슬랙 확인에 필요", "required": true, "source": "" }
  ],
  "envSkip": ["git-bash"]
}
```

- **dispatcher**는 1단계의 `dispatcher` 블록이 정합니다. `tabs[].role`에는 `"manager"`·`"handover"`만 쓸 수 있습니다.
- **handover** 탭은 하나만, `dir: ""`(작업공간 = `workspaceRoot`)이어야 합니다. **manager** 탭은 전용 폴더(`dir`)가 필요합니다.
- `handoverIndex`: 업무 인덱스 문서, `workspaceRoot` 기준(기본 `HANDOVER.md`). 업무마다 한 줄 — 업무 이름, 계획 파일, 진행 파일, 갱신 시각 — 포인터만 담습니다.
- `nightlyRefresh`(`"HH:MM"`, 기본 `"03:00"`, `null`이면 끔), `nightlyTimeoutMin`(기본 20), `nightlyQuietMin`(기본 10): 아래 "야간 정리".
- `memo`: `{"vi": true}`이면 메모를 vi 키로 편집합니다(기본 꺼짐, 아래 "메모").
- `roles.<역할>`: `systemPromptFile`(`.agentboard/` 기준 상대경로), `agent`(팀 창 프로필, 기본 `defaultAgent`), `args`(그 역할 세션에 붙는 인자), `maxPerTeam`(member만, 팀당 팀원 상한, 기본 4). `systemPromptFile`을 생략하면 `roles/<역할>.md`를 쓰고, 그 파일도 없으면 내장 기본 지시를 씁니다. 첫 실행 때 복사된 `roles/*.md`를 직접 다듬으면 다음에 뜨는 세션부터 적용됩니다. **업그레이드해도 복사된 파일은 바뀌지 않습니다** — 새 버전의 기본 지시를 쓰려면 앱을 끈 상태에서 `.agentboard/roles/`의 해당 `.md`를 지우세요(다음 시작 때 새 기본값이 복사됩니다. 직접 고친 내용이 있으면 먼저 옮겨 두세요). 템플릿(`templates/*.json`)도 같습니다.
  - npm으로 설치한 `claude.cmd`에서는 cmd.exe 제약 때문에 역할 지시가 한 줄로 합쳐지고(줄바꿈 → ` ⏎ `) `" % ^ & | < >`가 비슷한 모양의 다른 문자로 바뀝니다. 지시 파일은 짧게(수천 자 이내) 유지하세요.
- `envRequire`: 사용자 정의 점검 항목. `check` 명령(cmd.exe로 실행, 10초 제한)이 종료 코드 0이면 정상. `required: true`는 건너뛸 수 없습니다. 키가 없으면 위의 holla 항목이 기본이고, `[]`이면 없음. `source`(설치할 GitHub 저장소 주소)가 비어 있으면 dispatcher가 사용자에게 주소를 물어 기록한 뒤, 승인을 받아 그 저장소 README대로 설치합니다. 저장소가 비공개일 수 있어 앱은 주소를 기본값으로 넣지 않습니다.
- `envSkip`: 사용자가 "필요 없다"고 한 점검 항목 id(`claude-version`, `git-bash`, `folder-trust:<탭>`, 사용자 정의 id). dispatcher가 `env_skip`으로 기록하며, 그 기능만 빠지고 다시 묻지 않습니다.
- 앱이 config.json을 고치는 경우: dispatcher의 `create_manager_tab`·`close_manager_tab`·`env_skip`·`env_set_source`, 새 탭 마법사의 Manager 생성, Manager·handover 탭의 이름 바꾸기·닫기. 다른 키와 순서는 유지하지만 파일 서식은 다시 써집니다.
- **탭 닫기**(팔레트 "현재 탭 닫기", dispatcher의 `close_manager_tab`): 팔레트는 Y/N으로 확인한 뒤(Enter는 무시) 닫고, 역할 탭이면 config.json에서도 뺍니다. Manager 탭은 끝나지 않은 인박스 항목(새·진행 중·종료 제안됨)이나 진행 중인 팀(팀 창, 또는 `teams/<id>/brief.md` 첫 줄이 `상태: 완료`가 아님)이 있으면 거부되고 이유와 정리 방법이 오류 보기에 나옵니다. handover 탭은 팔레트로만 닫습니다. 폴더·이슈·완료 항목은 남습니다. Manager·handover 창에서 `Alt+x`를 누르면 이 방법을 안내합니다.

### 기본 템플릿

| 템플릿 | 배치 | 시작 프롬프트 |
|---|---|---|
| `dispatcher-inbox` | dispatcher \| (위) 인박스 애플릿 / 할일 / (아래) 메모 | 환경 점검·인덱스·인박스 리뷰 |
| `handover` | 창 하나 | `/loop 10m {확인 작업}` — **직접 고치세요**(예: `/loop 10m holla로 새 슬랙 멘션과 메일을 확인해 새 메시지만 dispatcher에게 전달`) |
| `manager` | Manager \| 셸(PowerShell), 이 분할이 팀 영역(`"slot": "team"`) | 계획·진행 내역 리뷰, 진행 중인 팀 재채용 |
| `dispatcher`·`solo`·`team-3` | 1단계 그대로 | — |

- 팀 리드는 팀 영역 오른쪽에 팀마다 한 열로, 팀원은 그 리드 아래로 붙습니다. 템플릿에 `slot: "team"` 분할이 없으면 첫 채용 때 Manager 창 오른쪽에 팀 영역이 생기고, 마지막 팀이 해산되면 사라집니다.
- 시작 프롬프트는 앱을 시작할 때, 또는 **설정 다시 읽기** 때 템플릿에서 다시 읽습니다. 떠 있는 창은 재시작하지 않으므로 바뀐 프롬프트는 그 창의 다음 재시작·야간 정리 때부터 들어갑니다.
- **설정 다시 읽기**(팔레트 "설정 다시 읽기", dispatcher의 MCP `config_reload`): 앱을 재시작하지 않고 `config.json`·템플릿·에이전트 프로필·키 설정을 다시 읽습니다. 다른 창은 재시작하지 않습니다.
  - 검증 오류가 하나라도 있으면 아무것도 바꾸지 않고 오류를 보여 줍니다.
  - `tabs[]`에는 있는데 화면에 없는 역할 탭(handover 포함)은 `defaultGroup` 끝에 새 세션으로 띄웁니다. 포커스는 옮기지 않습니다.
  - config에서 빠진 역할 탭은 닫지 않고 알려 주기만 합니다.
  - `settings.json`의 `workspaceRoot`가 바뀌었거나, 띄울 수 없는 역할 탭(같은 이름의 다른 탭, 없는 템플릿, handover 둘)이 있으면 거부합니다.
- config.json이 없으면(새로 설치, 또는 `.agentboard`만 있고 config.json이 없을 때) 시작용 config.json이 `dispatcher-inbox`를 쓰도록 만들어집니다. 있는 config.json은 덮어쓰지 않습니다. **이미 쓰던 설치**에서 인박스를 붙이려면 `"dispatcher": { "template": "dispatcher-inbox" }`로 바꾼 뒤, 앱을 끈 상태에서 `%APPDATA%/agentboard/workspace.json`을 지우세요(저장된 배치가 dispatcher 탭을 예전 모양으로 복원하기 때문입니다. 배치는 config 기준으로 초기화됩니다). 인박스 항목의 담당은 탭 이름으로 기록되므로 이렇게 초기화해도 그대로 유지됩니다.

### 앱 내장 MCP 도구

역할 세션은 `--mcp-config`로 `127.0.0.1`의 앱 MCP 서버에 창별 토큰으로 연결합니다(도구 이름 `mcp__agentboard__<도구>`). 허용 역할은 앱이 검사합니다.

| 도구 | 허용 역할 | 동작 |
|---|---|---|
| `inbox_post(title, check[], risk[], source, refs?)` | manager | 인박스 항목 생성(담당 = 호출한 탭) |
| `inbox_note(item, text)` · `inbox_propose_close(item, final_opinion)` | manager(담당) | 타임라인 메모 · 최종 의견과 함께 종료 제안 |
| `inbox_list(state?)` | 모두 | 항목 조회(Manager는 자기 담당, dispatcher는 전체) |
| `inbox_confirm_done(item)` | dispatcher | 사용자가 그 항목을 종료하라고 말할 때만: 완료되지 않은 항목을 어느 상태든 완료로(인박스 `c`와 같은 일·같은 조건 — 종료 제안 전이어도 됨, 완료된 항목은 거부, 집중근무로 목록에 안 보이는 항목도). 그 항목의 끝나지 않은 할일도 완료. 그 뒤 앱이 dispatcher에게 「인박스 종료 확인」 알림을 보내 담당 Manager에게 전한다 |
| `issue_create(title, item?)` | manager | `<작업 폴더>/issues/<YYMMDD_요약>/{01.입수자료,03.산출물}` 생성 + `issues/README.md` 표에 한 줄(⏳ 진행)·연결. 이름이 겹치면 `_2`·`_3`. 옛 `<YYYYMMDD-제목>/{input,output}` 폴더도 그대로 읽음 |
| `hire_lead(team, brief_path, extra_prompt?)` | manager | 팀 리드 창 추가(같은 팀이면 기존 리드 반환) |
| `hire_member(extra_prompt?)` | lead | 팀원 창 추가(팀당 상한) |
| `dismiss(agent)` · `dismiss_team(team)` | manager, lead | 팀원 해고 · 팀 해산(리드는 자기 팀원만) |
| `list_team(team?)` | manager, lead | 팀 구성·상태 |
| `create_manager_tab(name, dir, template?)` | dispatcher | 새 상시업무 탭 + config.json `tabs` 추가(폴더가 미리 있어야 함, 포커스 안 바뀜) |
| `close_manager_tab(name)` | dispatcher | 상시업무(Manager) 탭 닫기 + config.json `tabs`에서 빼기. 끝나지 않은 인박스 항목·진행 중인 팀이 있으면 거부(이유와 정리 방법). handover·일반·dispatcher 탭은 안 됨 |
| `handoff_done()` | dispatcher, handover, manager | 야간 정리 완료 신호 |
| `need_user(reason)` | 모두 | 그 창의 탭에 ? + 사유(집중근무·전달 멈춤 중이면 해제될 때), 그리고 답할 때까지 남는 「결정 N」 항목(창을 봐도 남음, 앱을 다시 시작해도 남음, 탭마다 20개 — 넘치면 가장 오래된 것부터 빠짐). 팀 리드·팀원이 부르면 그 팀의 Manager 탭에 `{세션 이름}: 사유`로 들어감. 반환 `{id, message}`(`id` 예: `q3`) |
| `need_user_clear(id?)` | 모두 | 답을 받은 질문을 「결정 N」에서 끔. `id`를 주면 그 탭의 그 질문(팀 리드·팀원은 자기 질문만), 없으면 부른 창이 물은 질문 모두. 집중근무로 아직 안 뜬 ⚠도 같이 빠짐(이미 뜬 ⚠는 창을 보면 꺼짐) |
| `need_user_list()` | 모두 | 탭에 남은 질문 `[{id, reason, at, from}]`(오래된 것부터, 없으면 안내 한 줄). 상시 에이전트는 자기 탭 전부, 팀 리드·팀원은 자기 질문만 — 새 세션이 시작할 때 다시 묻거나 끔 |
| `env_status()` | 모두 | 환경 점검 결과 |
| `env_skip(item)` · `env_set_source(item, url)` | dispatcher | 점검 건너뛰기 기록 · 설치 저장소 주소 기록 |
| `config_reload()` | dispatcher | 설정 다시 읽기(재시작 없음, 아래 "기본 템플릿" 절) — 추가된 탭·닫지 않은 탭·갱신한 시작 프롬프트 수 |
| `focus_status()` · `focus_set(mode)` | dispatcher | 집중근무 모드 조회 · 변경(`normal`·`hold`(전달 멈춤)·`focus`(집중근무), 사용자가 말로 요청할 때만) — `{mode, since}` |
| `todo_add(owner?, title, text, item?, top?)` · `todo_start(todo)` · `todo_done(todo)` · `todo_move(todo, position)` · `todo_hold/resume/remove(todo)` · `todo_clear()` · `todo_list()` | dispatcher | 할일 목록(사용자가 말할 때만). 추가 = **대기**로 기록(Manager에게 보내지 않음, 항목 없으면 만듦, 항목 상태는 그대로). owner를 비우면 **개인** 할일(인박스 항목·담당 탭 확인·알림 없음, `item`을 주면 거부). 시작 = 진행으로 바꾸고 담당 Manager에게 전달(**진행은 하나만** — 다른 할일이 진행 중이면 시작·재개 거부), 완료 = 사용자가 완료·종료라고 할 때(어느 상태든 Manager에게 「완료」). 진행 중인 할일이 끝나면(완료·빼기) 가장 최근에 보류한 할일을 저절로 다시 진행(결과 `resumed`, 알림 없음). Manager에게는 시작·완료·취소·「먼저」만 알리고 **보류·재개는 알리지 않음**. 담당 탭이 없으면 추가 거부, 담당 Manager가 꺼져 있으면 시작 거부 |

팀 문서: Manager는 리드를 채용하기 전에 `<작업 폴더>/teams/<팀id>/brief.md`(첫 줄 `상태: 진행 중`)와 `roster.md`(팀원 구성)를 씁니다. 끝난 팀은 brief에 `상태: 완료`를 적어 재채용 대상에서 뺍니다.

### 인박스 애플릿

dispatcher 탭 오른쪽 창(`{"applet":{"name":"inbox","kind":"inbox"}}`)입니다. 터미널과 애플릿 사이는 `Alt+h`/`Alt+l`로 오갑니다. 항목 상태: 새 항목 → 진행 중 → 종료 제안됨(Manager의 최종 의견) → 완료(**사용자만**). 종료 제안됨에서 그 항목의 할일을 시작하면(`todo_start`) 진행 중으로 돌아갑니다. 할일을 추가(대기)만 해서는 항목 상태가 바뀌지 않습니다.

목록은 **만든 시각 최신순**입니다. 새 항목은 맨 위에 들어오고, 그 뒤로는 읽음·상태·노트·종료 제안과 상관없이 자리가 그대로입니다. 안 읽은 항목(새 항목, 또는 Manager가 노트·종료 제안·이슈 연결을 붙인 항목)은 굵게 보입니다. 굵은 글씨는 열기만 해서는 풀리지 않고, 사용자가 `Space`(상세의 「읽음 (Space)」 버튼)를 누르거나 그 항목을 처리(`c`·`i`·`u`, 할일 시작)할 때 풀립니다. 다시 `Space`를 누르면 안 읽음으로 돌아갑니다. 종료 제안됨 항목은 노란 배지·왼쪽 막대로 보이고, 머리줄에 `종료 제안 N건`이 붙습니다.

인박스는 여러 날 걸릴 수 있는 업무·검토(결과물 승인 포함)를 위한 곳입니다. 지금 바로 답해야 하는 질문·결정·실행 확인은 인박스에 넣지 않습니다 — 에이전트가 화면에 묻고 `need_user`를 부르면 탭의 `결정 N`으로 보입니다(「탭 상태 아이콘과 주의 표시」). 이슈 등록은 사용자가 지시할 때만 합니다. 기본 역할 지시(`manager.md`·`dispatcher.md`)에 이 규칙이 있습니다.

| 키 | 동작 |
|---|---|
| `j`/`k` (`↓`/`↑`) | 목록에서 항목 이동, 상세에서 스크롤 |
| `Enter` / `Esc` | 상세 보기 / 목록으로 (열기만으로는 읽음이 되지 않습니다) |
| `Space` | 읽음 켜기/끄기 — 굵은 글씨를 풉니다(다시 누르면 안 읽음). 순서는 바뀌지 않습니다 |
| `i` | 할일로: 첫 줄 = 할일 제목(비우면 항목 제목), 다음 줄부터 = 지시(`Ctrl+Enter` 보내기) → dispatcher가 `todo_add`로 할일에 **대기**로 넣습니다(담당 Manager에게는 시작할 때 갑니다 — 할일 칸 `s` 또는 dispatcher에게 「N번 처리 시작」) |
| `s` | 자료 저장: 파일 경로(여러 줄) → 이슈 폴더 `01.입수자료/`(받은 자료) 또는 `03.산출물/`(산출물)에 복사. 이전 판이 만든 이슈 폴더(`input`·`output`이 있는 것)는 그 이름으로. 이슈가 없으면 먼저 등록할지 묻습니다 |
| `u` | 이슈 등록 요청(담당 Manager가 `issue_create`) |
| `c` | 종료: 완료되지 않은 항목이면 어느 상태든(새 항목·진행 중·종료 제안됨) 완료로 바꿉니다(확인창, `Y`만 — `Enter`는 아님). 담당 Manager가 종료 제안하기 전이면 확인창 둘째 줄에 「종료 제안 전입니다 — 그래도 종료합니다.」, dispatcher를 거쳐 담당 Manager에게 「사용자가 종료 처리했다(종료 제안 전)」 알림이 갑니다(제안 뒤면 「사용자가 종료를 확인했다」). 그 항목의 끝나지 않은 할일(대기 포함)도 완료됩니다 — 확인창에 건수를 보여 줍니다. 완료된 항목은 「이미 완료된 항목입니다」 |
| `d` | 삭제(확인창 「되돌릴 수 없습니다」, `Y`만, 어느 상태든): 항목 기록(`.agentboard/inbox/<id>.json`)을 **완전히 지웁니다** — 보관 사본을 남기지 않아 되돌릴 수 없습니다. 끝난 일을 기록으로 남기려면 `c`(종료)를 쓰세요. 연결된 할일도 빠지고, 끝나지 않은 항목이면 담당 Manager에게 「항목 삭제」 알림. 이슈 폴더는 그대로. 이전 판(11-30~12-01)이 `.agentboard/inbox/archive/`에 옮겨 둔 파일은 그대로 둡니다(읽지 않음, 파일을 인박스 폴더로 되돌려 놓으면 다음 시작 때 복구). dispatcher도 사용자가 「삭제」라고 분명히 말할 때만 MCP `inbox_delete`로 같은 일을 합니다 |
| `h` | 완료 항목 보기/숨기기 |
| `Tab` | 상세의 이슈 파일 목록으로 → `j`/`k`, md 파일에서 `Enter`로 문서 탭 열기 |

**머리줄 키 안내**(메모처럼): 인박스 칸 맨 위 머리줄(칸 전체 폭 — 목록·상세 어느 보기에서도 보임) 오른쪽에 지금 보기에서 쓰는 키가 보입니다 — 목록 `j/k 이동 · Enter 열기 · Space 읽음 · c 종료 · d 삭제 · i 할일로 · s 자료 · u 이슈`, 상세 `j/k 스크롤 · Esc 목록 · Space 읽음 · …`(이슈 파일이 있으면 끝에 `· Tab 파일`), 파일 목록 `j/k 이동 · Enter 문서 탭(.md) · Esc/Tab 나가기`. 칸이 520px 이하면 키 안내가 머리줄 둘째 줄로 내려갑니다. 그래도 넘치면 키 안내만 `…`로 줄고(마우스를 올리면 전체), 건수와 `h: 완료 보기 (완료 N건)`은 그대로 남습니다.

할일 추가 요청은 dispatcher 세션의 메시지 수신함(named pipe)으로 들어가므로 dispatcher 입력란에 쓰던 글을 건드리지 않습니다. dispatcher가 꺼져 있으면 보내지 않고 오류만 보여 줍니다.

**집중근무 / 전달 멈춤**(팔레트 "집중근무 시작"·"전달 멈춤"·"집중근무 해제", 또는 dispatcher에게 말로): 상태 표시줄에 `[집중근무]`·`[전달 멈춤]`이 보입니다. 모드 중 들어온 인박스 항목은 집중근무에서는 목록에서 숨기고(쌓기만, 머리줄에 `집중근무 중 N건 — 해제하면 보입니다`), 전달 멈춤에서는 맨 위 `(보류 — N건) 해제하면 보입니다` 한 줄로만 보입니다. 머리줄의 `h: 완료 보기 (완료 N건)`은 완료 항목 수만 셉니다. 모드에 드는지는 만든 시각으로 정하므로, 모드 전에 만든 항목은 모드 중 노트·종료 제안이 붙어도 그대로 보입니다(굵게). 숨은 항목의 종료는 dispatcher에게 말로 합니다(`inbox_confirm_done`). 해제하면 그 사이 들어온 항목 중 아직 읽지 않은 것이 "집중근무 중 들어온 항목" 묶음으로 맨 위에(종료 제안됨 → 새 항목 → 진행 중) 보입니다. 읽음(`Space`)으로 하거나 완료한 항목은 묶음에서 빠져 평소 자리(만든 시각순)로 가고, 묶음이 비거나 다음 모드를 켜거나 앱을 다시 시작하면 묶음이 사라집니다.

### 할일

dispatcher 오른쪽 열의 가운데 창(`{"applet":{"name":"todo","kind":"todo"}}`, 기본 비율 인박스 45 / 할일 30 / 메모 25, 경계 드래그나 `Alt+Shift+J/K`로 조절)입니다. 할일은 **사용자가 챙길 업무 목록**이고, 실제 일은 담당 Manager가 하고 인박스로 올립니다. 지금 하는 일 하나(진행)와, 끼어든 일 때문에 잠시 미룬 일(보류)을 잊지 않게 적어 두는 곳입니다. 상태(시작·보류·재개·완료)는 이 창에서 `s`·`b`·`c`나 버튼으로 직접 바꾸거나 dispatcher에게 말로 시킵니다(dispatcher가 MCP `todo_*`로). 어느 쪽이든 규칙과 담당 Manager 알림은 같습니다. 추가·빼기·순서·초기화는 dispatcher에게 말로만 합니다(초기화는 확인을 받은 뒤).

```mermaid
stateDiagram-v2
    [*] --> 대기: 추가 (todo_add)
    대기 --> 진행: 「N번 처리 시작」 (todo_start) · 할일 칸 s (진행은 하나만)
    진행 --> 보류: todo_hold · 할일 칸 b
    보류 --> 진행: todo_resume · 할일 칸 s (진행은 하나만)
    보류 --> 진행: 진행 중인 할일이 끝나면 저절로 (가장 최근에 보류한 것 하나)
    대기 --> 완료: todo_done · 할일 칸 c · 인박스 c
    진행 --> 완료: todo_done · 할일 칸 c · 인박스 c
    보류 --> 완료: todo_done · 할일 칸 c · 인박스 c
```

- **추가 = 대기**: 앱이 기록만 하고 담당 Manager에게는 보내지 않습니다. 인박스 항목 없이 추가하면 담당 이름으로 항목을 만듭니다. 항목 상태는 바뀌지 않고 타임라인에 「할일 — 등록: …」만 남습니다. 담당 상시업무 탭이 없으면 거부합니다.
- **개인 할일**: 담당 Manager가 없는 사용자 자신의 일은 dispatcher에게 담당 없이 추가하라고 말합니다(`todo_add`의 owner를 비움). 인박스 항목을 만들지 않고 담당 탭도 확인하지 않으며, 시작·완료·보류·재개·취소 어느 때도 Manager에게 알리지 않습니다. 할일 칸과 원격 화면에서 담당은 `개인`, 펼침의 인박스 줄은 `없음(개인 할일)`으로 보이고, 할일 칸 `o`는 「개인 할일에는 인박스 항목이 없습니다」입니다. 인박스 항목(`item`)을 주면서 담당을 비우면 거부합니다.
- **시작 = 진행, 한 번에 하나**: 사용자가 dispatcher에게 「6번 처리 시작」(또는 「6번 진행」)처럼 말하면(번호 = 제목 머리 번호) dispatcher가 `todo_start` 합니다(할일 칸 `s`도 같은 일). 앱이 담당 Manager에게 `[AgentBoard] 할일 — 항목 …` 메시지를 보내고(dispatcher를 거치지 않음), 인박스 항목은 진행 중이 되며, 경과가 이때부터 셉니다. 다른 할일이 진행 중이면 `먼저 6번을 보류나 완료하세요`로 거부합니다(보류에서 재개 `todo_resume`도 같음). 담당 Manager 세션이 꺼져 있으면 거부합니다. 개인 할일은 보낼 곳이 없으니 진행으로만 바뀝니다.
- **완료 = 종료**: 사용자가 완료나 종료라고 하면 dispatcher가 `todo_done` 합니다(할일 칸 `c`도 같은 일). 대기·진행·보류 어디서든 완료되고(인박스 항목은 그대로 — 항목 종료는 인박스 `c`), 담당 Manager에게 「할일 완료 — 마무리 정리하고 항목 전체가 끝났으면 종료 제안」 알림이 갑니다. 인박스에서 항목을 완료 확인(`c`)해도 그 항목의 끝나지 않은 할일이 모두 완료됩니다. 담당 Manager의 종료 제안(`inbox_propose_close`)은 할일 상태를 바꾸지 않고 `종료 제안`으로만 보입니다.
- **끝나면 하던 일로(자동 재개)**: 진행 중인 할일이 끝나면 — 완료(`todo_done`·할일 칸 `c`), 목록에서 빼기(`todo_remove`), 그 인박스 항목의 종료(`c`)·삭제(`d`) — 보류 중인 할일 가운데 가장 늦게 보류한 것이 저절로 진행이 됩니다. 할일 칸에서 끝냈으면 「N번을 이어서 진행합니다」 알림 줄이 뜨고, 인박스 칸에서 끝냈으면 알림 줄 없이 할일 칸에 그 할일이 진행으로 보입니다. dispatcher가 끝냈으면(`todo_done`·`todo_remove`·`inbox_confirm_done`·`inbox_delete`) 결과의 `resumed`를 보고 dispatcher가 사용자에게 전합니다. 담당 Manager에게는 알리지 않습니다 — 보류할 때도 알리지 않았으니 Manager는 그 일을 계속하고 있습니다. 진행이 아니던 할일(대기·보류)을 끝낼 때나 보류가 없을 때는 아무것도 하지 않습니다.
  - 급한 일이 끼어들 때: 할일로 추가 → 하던 일 보류(`b`) → 새 일 시작(`s`) → 끝나면 완료(`c`) → 하던 일이 다시 진행. 다른 할일이 진행 중이면 시작은 거부되니(위) 보류가 먼저입니다.
- **알림**: 담당 Manager에게는 시작·완료·취소·「먼저」만 알립니다. 진행 중인 할일을 맨 위로 올리면 「먼저」, 진행·보류 중인 할일을 빼면(목록에서 빼기·초기화 — 종료와 다름) 「취소」입니다. 대기 중인 할일을 빼면 Manager가 모르므로 알리지 않습니다. **보류·재개(자동 재개 포함)는 알리지 않습니다** — 사용자가 지금 무엇에 집중하는지 적는 기록일 뿐이라, Manager는 하던 일을 그대로 계속합니다.
- 화면: 맨 위 `할일 N · 진행 a · 대기 b · 보류 c`와 오른쪽 키 안내(메모처럼 — 카드 쪽 `l 목록 · Enter 펼침 · s 진행 · b 보류 · c 완료 · o 인박스 · p PR · z 완료 목록`, 목록 쪽 `h 카드 · j/k 고르기 · Enter 펼침 · …`, 좁으면 안내만 `…`로 줄고 마우스를 올리면 전체, 끝나지 않은 할일이 없어도 안내는 보임), 그 아래 **왼쪽 카드 | 오른쪽 목록** 반반(창 폭이 520px보다 좁으면 카드 위·목록 아래로 쌓음, 원격 화면도 같음). 제목 머리 번호(`6.`·`c54e-1.`)는 `6번`으로 보입니다. 아래 `담당` 자리는 개인 할일이면 `개인`입니다. 할일이 하나도 없으면 `할일 없음 …` 한 줄만.
  - 카드: 진행 중인 할일 하나 — `▶ 진행 · 6번 · 담당` / 제목 / `시작 09:12 · 경과 2시간 05분`(오늘이 아니면 `시작 11-29 16:40`, 매 분 갱신, 하루를 넘으면 `1일 3시간`) / `↳` 시작 뒤 담당 Manager의 최근 진행 메모(`inbox_note`, PR 주소는 `PR #번호`로 줄여 클릭하면 브라우저) / `[보류 (b)] [완료 (c)]` 버튼. 진행이 없으면 `진행 중인 할일 없음 — 목록에서 고르고 s, 또는 dispatcher에게 「N번 처리 시작」` 안내.
  - 목록: 한 줄씩 진행 `▶ 6번 제목 · 담당` → 보류 `⏸ … · 담당 · 보류` → 대기(흐림) `○ … · 담당 · 등록 오늘|3일` 순서(묶음 안은 목록 순서 = 우선순위). 인박스 항목이 종료 제안됨이면 ` · 종료 제안`. 끝난 할일은 아래 `완료한 업무 (N) ▸`에 접혀 있습니다(대기에서 바로 끝난 것은 걸린 시간 `—`).
  - 펼침: 목록에 키가 있을 때(`l`·`Tab`·줄 클릭, 다른 창에서 들어올 때) 고른 줄이 그 자리에서 펼쳐져 지시 전문·담당·상태·등록(오늘이면 시각만)·시작·인박스 항목(제목 · 상태)·그 항목의 최근 진행 메모(`↳`, 시작 전 메모도)와 맨 아래 상태 버튼(대기·보류 `[진행 (s)] [완료 (c)]`, 진행 `[보류 (b)] [완료 (c)]`, 완료는 없음)을 보여 줍니다. `Enter`로 접고 펴며, `j`/`k`로 옮기면 펼침(또는 접힘)도 따라갑니다. 나머지 줄은 한 줄 그대로입니다. 지시가 비어 있으면 「없음 — 인박스 항목을 보세요」.
- 키(이 창 안, 수식키 없는 것만 — `Alt+h/l` 창 이동 등 앱 키가 먼저, 한글 자판도 같음, 다른 창에서 들어오면 **목록 쪽**부터): `h`/`←` 카드, `l`/`→` 목록, `Tab` 카드↔목록, 목록에서 `j`/`k`(`↓`/`↑`) 고르기, `Enter` 그 자리 펼침(목록 쪽은 고른 줄 접기/펴기, 카드 쪽은 목록으로 가서 진행 중인 줄을 펼침 — 진행이 없으면 목록으로만), `o` 카드의 진행 할일·고른 줄의 인박스 항목으로 이동(인박스 창에서 선택·펼침, 개인 할일은 「개인 할일에는 인박스 항목이 없습니다」), `s` 진행(대기 → 시작, 보류 → 재개), `b` 보류, `c` 완료, `z` 완료 접기/펴기, `p` 카드·고른 줄의 PR 을 브라우저로(카드는 시작 뒤 진행 메모, 목록 줄은 그 항목의 최근 진행 메모에서 첫 PR 주소 — 없으면 「이 할일에는 PR 이 없습니다」).
- `s`·`b`·`c`와 버튼은 카드 쪽이면 진행 중인 할일, 목록 쪽이면 고른 줄에 적용합니다. 확인창(`Y`만 예 — `N`·`Esc`는 아니오, `Enter`로는 답하지 않고 꾹 누른 키도 무시)에 `6번 『제목』 — 처리 시작할까요?`(재개 `다시 진행할까요?`, `보류할까요?`, `완료할까요?`)와 담당 Manager에게 보낸다/알린다는 줄이 나옵니다. 보류·재개는 「알리지 않습니다 — 기록만 바꾸고 담당 Manager(…)는 하던 일을 계속합니다.」, 개인 할일은 시작·재개·보류·완료 모두 「개인 할일 — 알릴 곳이 없습니다.」입니다. 완료는 「인박스 항목은 그대로입니다(항목 종료는 인박스 c)」(개인 할일은 이 줄 없음), 대기를 완료하면 「시작 전인 할일입니다 — 그래도 완료합니다.」도 붙습니다. 진행 중인 할일을 완료해 보류한 할일이 이어지면 「완료했습니다」 다음에 「N번을 이어서 진행합니다」(번호가 없으면 「『제목』을 이어서 진행합니다」)가 뜹니다. 확인창 전에 지금 목록으로 거르는 경우는 안내만 나오고 확인창은 뜨지 않습니다: 다른 할일이 진행 중인데 `s` → 「6번이 진행 중입니다 — 먼저 보류(b)하거나 완료(c)하세요」, 「이미 진행 중인 할일입니다」, 「진행 중인 할일만 보류할 수 있습니다」, 「이미 완료된 할일입니다」, 「진행 중인 할일이 없습니다 — 목록(l)에서 고르세요」. 앱이 거부하면(담당 Manager 세션이 꺼짐 등) 그 이유를 그대로 보여 주고, 담당 Manager에게 알리지 못하면 바뀐 채로 경고를 한 줄 더 보여 줍니다.
- 저장은 `<workspaceRoot>/.agentboard/todo.json` 한 파일(배열 순서 = 우선순위, `"format": 2`)입니다. 손상되면 `todo.json.bak`으로 옮기고 빈 목록으로 시작합니다(오류 목록에 표시).
- **이전 판의 todo.json**(`format` 없음)은 처음 불러올 때 바꿉니다: 원본을 `todo.json.v1.bak`으로 복사한 뒤, 진행으로 보이던 할일은 모두 대기(등록 시각 유지, 시작 시각 비움), 보류·완료는 그대로. 이전 판으로 되돌리면 이전 판은 새 형식을 읽지 못해 `todo.json.bak`으로 옮기고 빈 목록으로 시작하므로, 그때는 앱을 끄고 `todo.json.v1.bak`을 `todo.json`으로 되돌려 놓으세요.
- **이미 쓰던 설치**: 저장된 배치(`workspace.json`)가 dispatcher 탭을 예전 모양으로 복원하고, 복사된 `templates/dispatcher-inbox.json`·`roles/*.md`는 업그레이드해도 바뀌지 않습니다. 할일 창을 붙이려면 앱을 끈 상태에서 ① `.agentboard/templates/dispatcher-inbox.json` 오른쪽 열을 위 모양(`inbox`·`todo`·`memo`, `[45, 30, 25]`)으로 고치거나 지우고(지우면 새 기본값이 복사됩니다), ② 역할 사본(`roles/dispatcher.md`·`manager.md`)에 같은 문구를 넣거나 지우고(지우면 기본판이 복사되므로 직접 고친 내용은 먼저 옮겨 두세요), ③ `%APPDATA%/agentboard/workspace.json`을 지운 뒤 다시 시작하세요. ⚠ ③에서 역할 없는 탭(일반·문서 탭)과 그룹·탭 배치가 config 기준으로 초기화됩니다. 역할 탭은 config.json에서 다시 열리고, 인박스 항목·할일·메모는 그대로입니다.

### 메모

dispatcher 오른쪽 열의 맨 아래 창(`{"applet":{"name":"memo","kind":"memo"}}`, 기본 비율 인박스 45 / 할일 30 / 메모 25, 경계 드래그나 `Alt+Shift+J/K`로 조절)입니다. 사용자가 고른 오늘 할 일의 짧은 제목을 적어 두고 리뷰하는 곳이며, 에이전트가 고르는 업무 목록이 아닙니다.

- 파일은 `<workspaceRoot>/MEMO.md` 하나입니다. 없으면 앱이 시작할 때 작성 기준 헤더를 넣어 만들고, 있으면 건드리지 않습니다.
- **처음 나오는 `## 메모` 줄 아래가 본문**이고, 메모 창에는 본문만 보입니다. 그 위(작성 기준)는 보이지 않습니다. `## 메모` 줄이 없으면 파일 전체를 보여 주고 경고를 띄웁니다.
- 키: 읽기 `j`/`k`·`g`/`G` 스크롤, `e`(또는 더블클릭) 편집, `r` 다시 읽기, `f` 링크 고르기(문서 탭과 같은 목록 — 클릭처럼 http(s)만 브라우저로 열고, 그 밖의 링크는 「메모에서는 http/https 링크만 엽니다」). 편집 `Ctrl+Enter` 저장, `Esc` 취소(바뀐 내용이 있으면 `Y`/`N`, `Enter`는 무시). 편집 중에도 `Alt+…` 앱 단축키는 동작하고 쓰던 글은 남습니다.
- **vi 편집**(`config.json` `"memo": {"vi": true}`, 기본 꺼짐, 「설정 다시 읽기」 뒤 다음 편집부터): 편집을 열면 보통 모드(`-- NORMAL --`)입니다. 모드 `Esc` `i` `a` `A` `o` `O`, 이동 `h` `j` `k` `l` `w` `b` `0` `$` `gg` `G` `Ctrl+d`/`Ctrl+u`, 편집 `x` `dd` `yy` `p` `P` `u` `Ctrl+r`, 검색 `/` `n` `N`, 명령 `:w`(저장 후 계속) `:wq`·`ZZ`·`Ctrl+Enter`(저장 후 닫기) `:q!`(버리기, 바뀐 내용이 있으면 `Y`/`N`) `:r`(`MEMO.md`를 다시 읽고 편집을 이어 감 — 바뀐 내용이 있으면 다시 읽지 않고 알려 주며, `:r!`은 버리고 다시 읽음, `u`로 되찾음. `:e`·`:e!`도 같음). 숫자 반복: `10dd`(10줄 삭제)처럼 숫자를 앞에 붙이면 `h` `j` `k` `l` `w` `b` `n` `N` `x` `dd` `yy` `p` `P` `u` `Ctrl+r`을 그만큼 되풀이하고(`d3d`도 됨, 최대 9999), `5G`·`5gg`는 5번째 줄로 갑니다. 숫자를 친 뒤의 `0`은 숫자이고, 혼자 누른 `0`은 줄 처음입니다. 숫자 반복으로 고친 것도 `u` 한 번에 되돌아갑니다. 키는 자판 위치로 읽어 한글 입력 상태에서도 같고, 보통 모드의 `Esc`는 편집을 닫지 않습니다. 비주얼 모드·레지스터·범위 명령(`:5`)은 없습니다.
- dispatcher는 사용자가 요구할 때만 파일을 직접 고칩니다(역할 지시). 마지막에 쓴 쪽이 이기며, 앱은 내용이 바뀔 때마다 직전 내용을 `.agentboard/memo.bak`에 한 벌 남깁니다. 편집 중에 파일이 바뀌면 "외부에서 바뀜 — 저장하면 덮어씀" 알림만 띄웁니다.
- **이미 쓰던 설치**: 복사된 `.agentboard/templates/dispatcher-inbox.json`·`roles/*.md`와 저장된 배치는 바뀌지 않습니다. 메모를 붙이려면 앱을 끈 상태에서 `.agentboard/templates/dispatcher-inbox.json`(필요하면 `roles/dispatcher.md`도)과 `%APPDATA%/agentboard/workspace.json`을 지우고 다시 시작하세요(직접 고친 내용은 먼저 옮겨 두세요).

### 문서 탭

마크다운을 읽기 전용으로 보여 주는 탭입니다(marked·Mermaid·KaTeX·highlight.js 내장, `workspaceRoot` 밖 파일은 열지 않음, 원격 이미지 없음, 파일이 바뀌면 1–2초 안에 다시 그림). 여는 길은 **「문서 열기」**(`Ctrl+Alt+p`·커맨드 팔레트), 출력 속 경로(아래 절), 인박스 상세의 이슈 파일 목록이며, 에이전트가 문서 탭을 열 수는 없습니다. 키: `j`/`k`, `Space`/`Shift+Space`, `g`/`G`, `/` 검색(`n`/`N`), `o` 목차, `f` 링크 고르기(문서 안 링크 목록 → `↑`/`↓`·글자로 거르기 → `Enter`, `Esc` 취소 — 클릭과 같은 동작: 같은 문서 안 이동·작업 폴더 안 다른 `.md`는 이 탭에서·http(s)는 브라우저로, Mermaid 도식 안 참조는 목록에 없음), `[`/`]` 링크 뒤로/앞으로, `r` 새로고침. `.txt` 파일도 같은 탭에서 열리며 글 그대로 보입니다(목차·링크·그림 없음, `/` 검색은 됨). 단 `.agentboard`·`.git` 폴더 안의 `.txt`는 열지 않습니다.

**「문서 열기」**(`Ctrl+Alt+p`, 팔레트에도 있음)
- 창은 바로 열리고, 목록을 읽는 동안 「목록을 읽는 중…」이 보입니다.
- 목록 순서: 열려 있는 문서(`열림`) → 최근에 연 문서(`최근`) → 지금 탭의 작업 폴더 전체(`탭 폴더`) → `workspaceRoot`를 얕은 폴더부터(너비 우선). `.md`·`.txt`가 나오고, `.agentboard`·`.git`·`node_modules`·`target`·`target-…` 폴더는 걷지 않습니다. 검색 점수가 같으면 이 순서가 앞섭니다.
- 최근 문서: 「문서 열기」·출력 속 경로로 연 md·txt 20개(대소문자 무시로 하나씩). `workspace.json`에 남습니다.
- 다 읽지 못하면(5,000개, 또는 한 번 걷기에 3초·5만 항목) 제목이 「문서 열기 — 목록 일부」가 되고(어디서 멈췄는지는 제목에 마우스를 올리면 보임), 찾는 글이 목록에 없으면 「목록에 없습니다 — 목록 일부입니다」로 알려 줍니다.
- 경로를 붙여넣거나 치면(`/`·`\`·`C:`가 들었거나 `.md`·`.txt`로 끝나면) 맨 위에 「열기: 경로」 줄이 생깁니다. 탭 작업 폴더 → `workspaceRoot` 순서로 찾고, 없거나 `workspaceRoot` 밖이거나 md·txt가 아니면 「열 수 없는 경로입니다」. 그 폴더의 폴더·문서 이름도 함께 보입니다.
- `Tab`: 폴더 이름을 완성하고 그 폴더 안을 보여 줍니다. 폴더 줄에서 `Enter`는 그 폴더로 들어가고, 문서 줄에서 `Enter`는 엽니다.

### 출력 속 경로 → 옆 미리 보기

터미널 창(에이전트·셸)에 찍힌 `.md`·`.txt`·그림(png·jpg·jpeg·gif·webp·bmp·ico·svg) 경로를 그 탭의 **미리 보기 창**에 띄웁니다. 실제로 있는 파일만 밑줄 링크가 됩니다. 확인은 앱이 합니다(`path_probe`: 그 창의 작업 폴더 → `workspaceRoot` 순서로 찾고, `workspaceRoot` 밖·`.agentboard`·`.git` 안은 없는 것으로 봄).
- 마우스: 경로를 `Ctrl+클릭`. 그냥 클릭은 글 고르기 그대로입니다.
- 키보드: `Alt+e`(팔레트 「화면 경로 열기」) → 지금 화면에 보이는 경로 목록(아래쪽 = 최근 것이 위) → `↑`/`↓`·글자로 거르기 → `Enter`.
- 미리 보기 창은 탭마다 하나이고 다시 씁니다. 없으면 그 창 오른쪽에 새로 나뉘고, 있으면 그 창에 새 경로가 보입니다(`[`로 앞서 보던 문서). 포커스는 원래 창에 남습니다. 미리 보기 창은 `workspace.json`에 저장되어 다시 켜면 마지막 경로를 보여 줍니다. 닫기는 다른 창처럼 `Alt+x`입니다.
- 알아보는 모양: 파일 이름만·상대 경로·`C:\…`·`C:/…`·`/c/…`·한글 경로, 뒤에 붙은 조사(`plan.md를`), 괄호·따옴표·백틱으로 감싼 경로, `:12`·`:12:3` 꼬리(꼬리는 떼고 엶 — 그 줄로 가지는 않음).
- 그림은 미리 보기 창에 맞춰 보입니다(원래 크기보다 키우지 않음, 머리줄은 `workspaceRoot` 아래 경로). 10MB까지, svg도 그림(`<img>`)으로만 보여 그 안의 스크립트는 돌지 않습니다. `r` 다시 읽기, `[`/`]` 앞뒤는 문서와 같습니다(파일 감시는 없음). 너무 크거나 읽지 못하면 한 줄 안내가 뜹니다.
- 알려진 한계: Claude Code(Ink)가 창 폭에 맞춰 직접 줄을 나눈 긴 경로는 터미널이 이어진 줄로 보지 않아(`isWrapped` 없음) 링크가 되지 않습니다. 창을 넓히거나 `Alt+e` 목록에 없으면 「문서 열기」(`Ctrl+Alt+p`, 경로 붙여넣기)를 쓰세요. 공백이 든 경로·URL(`https://…/a.md`)·`~/…`·네트워크 경로(`\\host\…`)는 대상이 아닙니다.
- 원격 화면도 같은 규칙입니다(키보드가 있으면 `Alt+e`·팔레트). 그림은 새 HTTP 경로 없이 같은 연결로 바이트(data: URL)를 보내므로, 큰 그림을 보내는 동안 그 연결의 다른 응답이 기다립니다(알려진 한계).

### 작업 상태

AgentBoard 창들의 상태를 한 화면에 모은 탭입니다(하나만 열림, 저장·복원됨). 커맨드 팔레트 **"작업 상태"**나 `Ctrl+Alt+d`로 열고(있으면 그 탭으로 이동), 돌아갈 때는 `Ctrl+Alt+j`를 씁니다. 다른 그룹으로 옮겨 두면 dispatcher와 나란히 볼 수 있습니다.

- 탭마다 머리줄(담당 인박스의 끝나지 않은 항목 수 — 집중근무·전달 멈춤 중에는 인박스처럼 모드 중 들어온 항목을 빼고 셉니다)과 창별 행: 역할·팀, 상태 기호(탭 아이콘과 같음)와 ⚠·? 사유, 작업 중/쉬는 중, 문맥 크기(k, 400k를 넘으면 강조, 모델은 툴팁), 마지막 지시·응답(앞 60자). 맨 위에 야간 정리 단계 한 줄.
- 역할 창은 hook(SessionStart·UserPromptSubmit·Stop)으로 바로 갱신됩니다. 역할 없이 띄운 claude 창은 그 창이 띄운 프로세스의 Claude Code 세션 파일(`~/.claude/sessions/<pid>.json`)을 3초마다 확인합니다. AgentBoard 밖 세션은 읽지 않습니다.
- 키: `j`/`k`(`↑`/`↓`) 이동, `Enter`(더블클릭) 그 창으로 이동, `h` 쉬는 창 숨기기, `r` 다시 읽기. 대시보드에서 지시를 보내거나 창을 끄지는 않습니다.

### 탭 상태 아이콘과 주의 표시

탭 이름 앞 기호는 그 탭 창들 중 가장 급한 상태입니다(⚠ > ? > ✕ > ◌ > ● > ○). 팀 창 제목줄·사이드바·작업 상태 탭도 창마다 같은 기호를 씁니다.

| 기호 | 뜻 | 언제 풀리나 |
|---|---|---|
| ⚠ 확인 필요 | 권한 승인 대기·폴더 신뢰 확인·터미널 벨, 또는 API 오류로 멈춤 | 그 창에 포커스(클릭·`Alt+a`·탭 전환). API 오류는 다음 지시가 들어갈 때 |
| ? 질문 대기 | 질문 창(선택지)·`need_user`·MCP 입력 요청이 답을 기다림 | 답이 들어갈 때(포커스만으로는 남음) |
| ✕ 꺼짐 | 프로세스 종료(`✕ 코드`)·실행 실패(`✕ 실패`) | 재시작(`⟳`·`Enter`) |
| ◌ 시작 중 | 프로세스 시작 중, 또는 세션이 아직 시작 신호(SessionStart)를 보내지 않음 | 세션이 시작될 때 |
| ● 동작 중 | 지시를 받아 일하는 중 | 응답을 마칠 때(○) |
| ○ 대기 | 응답을 마치고 쉬는 중 | 다음 지시가 들어갈 때(●) |
| `✓N`(이름 뒤) | 그 탭 담당 인박스 항목 중 종료 제안 N건. 집중근무·전달 멈춤 중에는 인박스처럼 모드 중 들어온 항목을 빼고 셉니다 | 인박스에서 `c`로 종료 확인 |
| `결정 N`(✓N 뒤, 주황) | 그 탭의 창이 `need_user`로 물어 두고 남은 질문 N개(모든 탭 — dispatcher 탭 포함, 팀 리드·팀원의 질문은 그 Manager 탭에 `세션 이름: 사유`로). 누르면 가장 오래된 질문을 한 창으로 갑니다(창이 없어졌으면 탭만). 마우스를 올리면 질문 목록(오래된 것부터, 사유 80자 · `HH:MM` · `✕` — 확인 없이 지움, 줄 클릭 = 그 창, 마우스가 배지·목록을 벗어나면 잠깐 뒤 닫히고 `Esc`·밖 클릭으로도 닫힘), 터치 화면은 누르면 목록(다시 누르거나 밖을 누르면 닫힘). 집중근무·전달 멈춤 중에 물은 질문은 해제할 때 한꺼번에 셉니다. `workspace.json`에 저장되어 앱을 다시 켜도 남고, 탭마다 20개(넘치면 오래된 것부터 빠짐) | 답을 받은 에이전트가 `need_user_clear(id)`로 끌 때, 사용자가 목록의 `✕`로 지울 때, 탭을 닫을 때 |

- 탭에 마우스를 올리면 창마다 한 줄이 보입니다: `Manager  ● 동작 중 · ▶ 마지막 지시`, `리드(a)  ? 질문 대기 — 질문`, `팀원(a) m1  ○ 대기 · 3분 · ◀ 마지막 응답 첫 줄`.
- claude를 띄우지 않은 셸 창은 동작/대기를 모르므로 탭 아이콘이 없고, 제목줄은 꺼졌을 때만 `✕ 코드`를 보입니다(벨이 울리면 ⚠). 애플릿·문서 창도 아이콘이 없습니다.
- 사이드바는 에이전트 창 이름 아래에 「하는 일」을 흐린 글씨 한 줄로 보입니다(넘치면 `…`, 마우스를 올리면 전체). 차례는 Claude Code가 터미널 제목으로 보내는 주제 요약 → Manager는 진행 중인 할일 → 팀 리드는 팀 업무 문서의 첫 `# ` 제목, 팀원은 채용 지시 첫 줄입니다. 대기(○)·꺼짐(✕)이어도 마지막 줄을 그대로 두고, 창을 다시 띄우면 지웁니다. 셸·문서 창은 없습니다. 역할 창은 주제 요약이 나오도록 실행 설정에 `terminalTitleFromRename: false`가 들어갑니다(세션 이름은 `/resume` 목록에 그대로) — 업데이트 전에 띄운 역할 창은 다시 띄운 뒤부터입니다.
- 질문 창·API 오류 표시는 새 hook으로 받습니다. 업데이트 전에 띄운 역할 창은 다시 띄운 뒤(`⟳`·야간 재시작·앱 재실행)부터 보입니다.
- `Esc`로 일을 멈추면 hook이 오지 않습니다. 이때는 세션 파일을 읽어 몇 초 안에 ○로 돌아옵니다.
- `Alt+a`와 포커스 해제는 ⚠·`need_user`의 주의만 봅니다. 그룹 최대화로 탭 바가 가려지면 상태 표시줄에 `⚠ deploy(사유…)  ? research(질문…)`처럼 ⚠ 탭 다음 ? 탭이 뜹니다.
- 자세한 내용은 아래 "역할 에이전트의 주의(⚠) 표시"를, 역할 없는 창은 "Claude Code 터미널 벨 설정"을 참고하세요.

### 사이드바 이슈 수

팔레트 「사이드바 토글」로 켠 사이드바의 탭 줄에 그 탭 작업 폴더의 진행 중 이슈 수가 붙습니다(예: `billing ⏳3`). 평소 화면은 그대로이고, 필요할 때 눌러서 이슈 문서를 엽니다.

- 세는 것: 탭 작업 폴더의 `issues/README.md` 이슈 목록 표에서 「상태」 칸이 ⏳로 시작하는 줄입니다. 머리 첫 칸이 「디렉토리」인 첫 표만 읽고, 「이슈」·「상태」 칸은 머리 이름으로 찾습니다(칸 순서가 달라도 됨, 디렉토리 칸의 백틱·링크·끝 `/`는 뗌). 0이거나 README가 없으면(링크·1MB 초과·UTF-8 아님 포함) 아무것도 보이지 않습니다. 이슈를 끝내 상태를 ✅로 바꾸면 셈에서 빠지고 폴더는 그대로 남습니다.
- `⏳N`을 누르면 그 탭의 이슈 목록이 뜹니다: ⏳ 먼저, 그다음 ⏸(「보류」), 각각 README 순서이고 ✅는 보이지 않습니다. 이슈를 고르면 그 이슈의 파일 목록이 뜹니다 — 첫 줄은 「이슈 목록(README)」, 그 아래 md·txt·그림을 `03.산출물`(최근 것 먼저) → `02.회의` → `01.입수자료` 순서로 50개까지(이전 형식은 `output` → `input`). 파일을 고르면 그 탭으로 옮겨 Manager 창 오른쪽 미리 보기 창에 엽니다(「출력 속 경로 → 옆 미리 보기」와 같은 창, 포커스는 Manager 창). 볼 파일이 없으면 「이 이슈 폴더에 볼 문서가 없어 이슈 목록을 엽니다」와 함께 README를 엽니다.
- 키보드: 팔레트 「이슈 목록 보기」(`issues.list`, 「이슈」·「issue」로도 찾힘, 기본 키 없음 — `keybindings.json`으로 붙일 수 있음). 지금 탭에 진행 중 이슈가 없으면(dispatcher 탭 등) 먼저 작업공간을 고릅니다(⏳ 많은 순).
- 새로 고침: 사이드바가 보일 때만 셉니다 — 켤 때, 켜 둔 동안 30초마다, 인박스가 바뀐 뒤. README를 손으로 고치면 30초 안에 수가 바뀝니다. 앱은 이 목록을 읽기만 합니다(표에 줄을 넣는 것은 `issue_create`뿐). 원격 화면도 같습니다.
- 이슈 목록은 인박스에 넣지 않습니다(인박스는 할 일, 이슈는 문서로 잇기만).

### 야간 정리

`nightlyRefresh` 시각이 되면 하루 한 번:

1. 앱이 dispatcher·각 Manager에게 `[AgentBoard] 야간 정리` 메시지를 보냅니다. 각자 작업 계획·진행 내역 파일을 저장하고(팀 작업은 방해하지 않음) handover에게 파일 위치를 보고한 뒤 `handoff_done()`.
2. 모두 끝나면(또는 제한 시간의 절반이 지나면) handover에게 인덱스 갱신 요청이 갑니다. handover는 포인터만 고치고 `handoff_done()`. 그 요청 전에 부른 `handoff_done`은 "아직"으로 답하고 기록하지 않습니다.
3. 모두 완료하거나 `nightlyTimeoutMin`이 지나면 dispatcher·handover·Manager 창을 **새 세션**으로 다시 시작하고 시작 프롬프트를 다시 넣습니다(대화 이어가기 없음). 시간 안에 끝내지 못한 세션은 인박스에 "야간 정리 미완료: <이름>" 항목이 생깁니다. **팀 창(리드·팀원)은 재시작하지 않습니다.**

- 시각에 dispatcher에 `nightlyQuietMin`분 안에 입력이 있었으면 5분 뒤 다시 확인합니다. 재시작 직전 어떤 대상 창에 입력 중이면 그 창만 미루고, 60분이 넘게 계속되면 그 창은 재시작하지 않고 인박스에 "야간 정리 보류: <이름>" 항목을 남깁니다(입력한 글을 지우지 않음).
- 시각이 지난 뒤 앱을 처음 켜서 상시 세션이 모두 방금 새로 떴다면 정리 없이 그날을 기록만 합니다. PC가 그 시각에 잠들어 있다가 같은 날 깨어나면 깬 뒤에 한 번 돕니다. 실행 날짜는 `%APPDATA%/agentboard/nightly.json`에 기록됩니다.

### 시작·복원·자동 실행

- 시작할 때는 상시 에이전트(dispatcher·handover·Manager)만 **새 세션 + 시작 프롬프트**로 띄웁니다. 팀 창과 팀 영역은 복원하지 않고, 각 Manager가 시작 리뷰에서 `teams/*/brief.md`가 `상태: 완료`가 아닌 팀을 **자동으로 다시 채용**하며, 리드는 `roster.md`대로 팀원을 다시 채용해 이어서 일합니다.
- **역할 탭의 기준은 config.json입니다.** 이름·dir이 같은 `tabs[]` 항목이 있는 탭만 역할 탭으로 복원되고, config에만 있는 역할 탭은 `defaultGroup`에 포커스를 뺏지 않고 추가됩니다(앱 시작 때, 그리고 "설정 다시 읽기" 때). Manager·handover 탭의 이름을 바꾸거나 닫으면 config.json 항목도 함께 바뀌거나 빠집니다. 역할 없는 탭은 1단계처럼 `workspace.json`에서 복원합니다.
- 역할 탭 안의 다른 창(예: `manager` 템플릿의 셸, 직접 띄운 Claude 창)은 역할 없는 창으로 시작 프롬프트 없이 다시 실행됩니다.
- **한 번에 하나만 실행**: 이미 실행 중일 때 다시 실행하면(자동 실행 뒤 바로 가기 클릭, 설치 후 재실행 등) 새 프로세스는 바로 끝나고 기존 창이 앞으로 옵니다. 역할 세션의 hook(`agentboard.exe --hook …`)은 이 제한과 무관하게 동작합니다.
- **인박스 담당**: 항목은 담당 탭의 **이름**으로 기록됩니다. Manager 탭 이름을 바꾸면 그 항목들도 함께 옮겨 가고, 탭을 닫으면 항목은 "담당 없음(이름)"으로 표시되며 지시·이슈 요청을 보낼 수 없습니다(같은 이름의 Manager 탭을 다시 만들면 다시 연결됩니다).
- **로그인 시 자동 실행**: 커맨드 팔레트의 "로그인 시 자동 실행 켜기/끄기"(HKCU `Run` 키에 현재 exe 경로를 등록). 개발 빌드에서 켜면 개발용 exe가 등록되니 주의하세요.

### 세션 등록부(registry.json)에서 옮겨 오기

- `node scripts/import-registry.mjs <registry.json> --only <세션,…> [--root <workspaceRoot>]` — 기존 세션 등록부(session-board `registry.json`)에서 고른 `regular[]` 세션을 Manager 탭 설정으로 바꿔 **화면에만 출력합니다(dry-run, 파일을 하나도 쓰지 않음)**. `--root`를 생략하면 등록부 디스패처 항목의 dir을 씁니다.
- 출력: `config.json`(dispatcher `dispatcher-inbox`, control | work 그룹, `nightlyRefresh: null`, holla 전체 경로 점검, 메모 vi 편집 `"memo": {"vi": true}`), `startupPrompt`가 있는 세션의 탭별 템플릿(`<세션>-start`), 공존 기간 안내를 붙인 `roles/dispatcher.md`·`roles/manager.md`.
- 이미 있는 파일은 `*.imported.*` 이름으로 표시할 뿐 **덮어쓰지 않습니다** — 내용을 확인한 뒤 직접 반영하세요. 디스패처(`workspace-07`)·handover·workspaceRoot 밖 폴더는 탭으로 만들지 않고 경고합니다.

## 원격 접속 (Tailscale)

> 개념 설명과 단계별 설정·문제 해결은 사용 설명서 [05. 원격 접속 — Tailscale](docs/guide/05-remote-tailscale.md)에 있습니다. 이 절은 기술 참조입니다.

다른 기기의 브라우저(PC 크롬, 안드로이드 크롬)에서 이 PC의 AgentBoard와 **같은 화면**으로 일합니다. 화면과 탭 선택은 이 PC와 공유되고(미러 — 원격에서 탭을 바꾸면 이 PC 화면도 바뀝니다), 터미널 크기는 이 PC 창을 따릅니다. **기본은 꺼져 있고**, 앱을 다시 시작하면 다시 꺼집니다(`startOn`을 켜면 앱을 켤 때 저절로 켜집니다 — 아래 「앱 시작 때 원격 켜기」). 연결은 Tailscale Serve만 씁니다(ngrok·Funnel 같은 공개 인터넷 노출 없음). 터널 프로그램(아래 「터널 프로그램」)을 적으면 그 프로그램이 여는 길도 생기고, 그 길은 그 프로그램의 설정을 따릅니다.

**준비(한 번)**

1. 이 PC와 접속할 기기에 Tailscale을 설치하고 같은 tailnet에 로그인합니다.
2. Tailscale 관리 콘솔의 DNS 페이지에서 MagicDNS와 HTTPS Certificates를 켭니다([Enabling HTTPS](https://tailscale.com/kb/1153/enabling-https)). 기기 이름이 공개 인증서 기록(CT 로그)에 남으니 이름에 민감한 내용을 넣지 마세요.
3. 이 PC에서 Serve를 켭니다([tailscale serve](https://tailscale.com/kb/1242/tailscale-serve)). `https://<PC>.<tailnet>.ts.net`이 `http://127.0.0.1:47615`로 넘어가고, `--bg`라 재부팅 뒤에도 유지됩니다. 포트는 `remote.json`의 `port`와 같아야 합니다.

   ```powershell
   tailscale serve --bg 47615        # 켜기
   tailscale serve status            # 확인 — 여기 나오는 <PC>.<tailnet>.ts.net 이 tsHost
   tailscale serve --https=443 off   # 끄기 (tailscale serve reset 은 Serve 설정을 전부 지움)
   ```

   이 명령 조합은 위 문서에 나온 플래그를 조합한 것이고, Windows Tailscale 1.104.7에서 확인했습니다. 다른 판이면 `tailscale serve --help`로 한 번 확인하세요.
4. 팔레트 「원격 접속 켜기」를 한 번 누르면 `%APPDATA%/agentboard/remote.json`이 생깁니다(그 전에는 없습니다 — 직접 미리 만들어 둬도 그대로 읽습니다). `tsHost`(serve status의 `<PC>.<tailnet>.ts.net`, `https://` 없이)와 `allowedLogins`(접속을 허락할 Tailscale 로그인 이름, 보통 이메일)를 채우고 원격을 껐다 켜세요(켤 때마다 다시 읽습니다). `tsHost`나 `allowedLogins`가 비어 있으면 Tailscale을 거친 접속은 모두 거부되고, 같은 PC의 `http://127.0.0.1:47615` 시험만 됩니다.

   ```json
   { "port": 47615, "tsHost": "pc.tailnet.ts.net", "allowedLogins": ["me@example.com"] }
   ```

**쓰기**

- 이 PC: 팔레트 「원격 접속 켜기」 → 「원격 접속 정보」에서 토큰 「보기」(또는 「복사」).
- 다른 기기: `https://<PC>.<tailnet>.ts.net` → 로그인 화면에 토큰 입력. 로그인은 30일 유지되지만 원격 끄기·토큰 새로 만들기·앱 종료 때 풀리므로 다시 넣어야 합니다.
- 폰: 「원격 접속 정보」에서 「보기」를 누르면 토큰과 함께 QR이 나옵니다. Tailscale에 로그인된 폰의 카메라로 찍으면 바로 로그인됩니다. 토큰은 주소의 `#` 뒤에 있어 서버로 가지 않고, 로그인 화면이 곧바로 주소창에서 지웁니다. 다만 QR 스캐너 앱이 읽은 주소를 기록에 남길 수 있으니, 걱정되면 로그인한 뒤 「원격 접속 토큰 새로 만들기」를 하세요(접속 중인 기기는 끊기고 다시 로그인해야 합니다). `tsHost`가 비어 있으면 QR 대신 안내 문구가 나옵니다.
- 안드로이드: Tailscale 앱 로그인 → 크롬으로 접속 → 메뉴 「홈 화면에 추가」(앱처럼 전체 화면으로 열림).
- 같은 PC에서 시험: 크롬으로 `http://127.0.0.1:47615`.

**슬랙으로 로그인 QR 받기 (선택, 기본 꺼짐)**

이 PC에서 원격을 켤 때 로그인 QR 그림을 슬랙 CLI `holla`(`holla slack files upload`)로 내 슬랙 DM에 올립니다. 메시지 댓글은 `AgentBoard 원격 접속 켜짐 — https://<PC>.<tailnet>.ts.net · HH:MM`이고, 토큰은 QR 그림 안에만 있습니다(댓글·토스트·로그에는 없음). `remote.json`에 `slack`을 더하고 원격을 껐다 켜세요.

```json
{
  "port": 47615, "tsHost": "pc.tailnet.ts.net", "allowedLogins": ["me@example.com"],
  "slack": { "enabled": true, "holla": "C:/tools/holla/holla.exe", "workspace": "myteam", "channel": "D0123456789" }
}
```

- `holla`: `holla.exe`의 절대경로(`.cmd`·`.bat`은 안 됨). 미리 `holla slack auth login`으로 그 워크스페이스에 로그인해 두세요.
- `workspace`: holla의 워크스페이스 이름. `channel`: **내 DM 채널 id**(`D…`) 또는 `#이름`. 둘 다 영문·숫자로 시작하고 영문·숫자·`_`·`-`만 씁니다.
- 보내는 때: 이 PC에서 원격을 **켤 때만**(이미 켜져 있으면 다시 보내지 않음), `tsHost`가 있을 때만. 「토큰 새로 만들기」는 보내지 않으니 새 QR이 필요하면 원격을 껐다 켜세요.
- 켜기는 기다리지 않습니다. 뒤에서 holla를 창 없이 실행하고(30초 넘으면 멈춤), 결과는 이 PC에만 토스트로 나옵니다: `슬랙으로 로그인 QR 을 보냈습니다` / `슬랙 알림 실패: …`. 값이 틀리면 `슬랙 알림 설정 오류: …`. 어느 경우에도 원격은 켜진 채입니다. `slack` 안의 키 이름 오타·타입 오류는 `remote.json`의 다른 칸처럼 켜기 오류(파일:줄:칸)입니다.
- QR 그림은 `%TEMP%`에 잠깐 쓰고 올린 뒤 바로 지웁니다.

> ⚠ **슬랙에 로그인 QR이 남는다 = 토큰이 슬랙에 남는다.** QR을 읽은 사람은 (Tailscale 허용 계정이면) 로그인할 수 있습니다. **내 DM에만** 보내고(공개·공유 채널 금지), 로그인한 뒤에는 슬랙 메시지를 지우세요. 걱정되면 「원격 접속 토큰 새로 만들기」를 하세요 — 슬랙에 남은 QR은 그때부터 쓸 수 없습니다(접속 중인 기기도 다시 로그인). 회사 슬랙의 보존 정책에 따라 지운 메시지도 관리자 기록에 남을 수 있습니다.

**앱 시작 때 원격 켜기 (`startOn`, 기본 꺼짐)**

`remote.json`에 `"startOn": true`가 있으면 앱을 켤 때 「원격 접속 켜기」와 **같은 길**로 원격을 켭니다. 터널 프로그램(아래)도 같이 켜지고, 슬랙 알림(`slack`)을 켜 두었다면 앱을 켤 때마다 로그인 QR이 DM으로 갑니다.

- 바꾸기: 팔레트 「앱 시작 때 원격 켜기 켜기/끄기」. 지금 값은 항목 설명(`현재: 켬/끔`)과 「원격 접속 정보」의 `앱 시작 때 자동 켜기: 켬/끔`에 보입니다. `remote.json`의 `startOn`만 바꾸고 다른 칸과 순서는 그대로 둡니다(파일이 없으면 기본값으로 만듭니다).
- 이 PC 창에서만 바꿀 수 있습니다. 원격 브라우저 팔레트에는 항목이 없고, 명령(`remote_start_on_set`)도 원격에서는 거부됩니다.
- 켜기에 실패해도(포트를 다른 프로그램이 쓰는 등) 앱 시작은 막지 않습니다. 원격은 꺼진 채로 「원격 접속 정보」에 오류가 보입니다. `remote.json`을 읽을 수 없으면(문법 오류 등) 켜지 않습니다.
- 앱을 다시 켜면 접속한 기기의 로그인은 풀립니다(로그인은 메모리에만 있음). 토큰은 파일이라 그대로이니 토큰·QR을 다시 넣으세요.
- 앱을 Windows 로그인 때 실행하는 것은 따로입니다(팔레트 「로그인 시 자동 실행」 — [시작·복원·자동 실행](#시작복원자동-실행)).

**터널 프로그램 (`tunnel`, 선택)**

원격과 함께 켜고 끌 프로그램 하나(예: 밖에서 이 PC로 들어오는 길을 여는 터널 프로그램)를 `remote.json`에 적습니다. `tunnel`이 없으면 지금과 똑같습니다.

```json
{
  "startOn": false,
  "tunnel": { "exe": "<터널 프로그램 절대 경로>", "args": ["-c", "<설정 파일>"], "cwd": "<시작 폴더>" },
  "tunnelPort": 50000
}
```

(`port`·`tsHost`·`allowedLogins`·`slack`은 위 예처럼 같은 파일에 함께 둡니다. `tunnelPort`는 아래 「SSH 터널 표시와 입력 기록」.)

- `exe`: 프로그램의 절대 경로(`.exe`). `args`: 인자(문자열 목록). `cwd`: 시작 폴더(비우면 프로그램이 있는 폴더). 원격을 켤 때마다 다시 읽습니다. 이 PC의 `remote.json`에서만 바꿉니다 — 원격에서 바꾸는 명령은 없습니다.
- 켜기 = 원격 서버를 켠 **뒤** 프로그램 실행, 끄기 = 프로그램을 끝낸 **뒤** 서버 끄기. 앱이 끝나거나 죽어도 프로그램은 남지 않습니다(작업 개체 — 앱과 함께 끝남).
- 프로그램 출력(stdout·stderr)은 `%APPDATA%/agentboard/tunnel.log`에만 씁니다(켤 때마다 새로). 인자와 출력에 주소가 들어 있을 수 있어 화면과 앱 로그에는 상태·PID·종료 코드만 나옵니다.
- 「원격 접속 정보」에 `터널: 켜짐(PID n)` · `꺼짐` · `끝남(코드 N)` · `오류 — …` · `없음`. 켜기 토스트는 `원격 접속을 켰습니다 — … · 터널 켜짐`.
- 프로그램이 혼자 끝나면(예: 터널 쪽 설정·로그인 실패) 상태 표시줄에 `터널 끝남(코드 N)`이 경고색으로 붙고, 원격 서버는 켜진 채입니다(이 PC·Tailscale 접속은 그대로). 다시 띄우려면 원격을 껐다 켜세요. 원인은 `tunnel.log`에서 봅니다.
- 거부 — 원격 서버는 켜지고 `터널 오류`가 보입니다:
  - 절대 경로의 `.exe`만 받습니다. 셸·스크립트 실행기(`cmd`·`powershell`·`pwsh`·`node`·`python`·`bash`·`wsl` 등), Windows 폴더 안의 프로그램, 이 앱 자신은 거부합니다 — `터널 프로그램을 바로 지정하세요`.
  - 앱 밖에서 같은 프로그램(같은 경로)이 이미 돌고 있으면 그것을 끝내지 않고 켜기를 거부합니다 — `같은 프로그램이 이미 돌고 있음 PID n — 끄고 다시`. 그 프로그램을 끄고 원격을 껐다 켜세요.

**SSH 터널 표시와 입력 기록**

- `tunnelPort`(선택, 1024~65535, `port`와 달라야 함): 원격을 켤 때 `127.0.0.1:<tunnelPort>`도 엽니다. SSH 포워딩으로 오는 기기는 이 포트로 보내세요(SSH 서버에서 `PermitOpen 127.0.0.1:<tunnelPort>`처럼 이 포트로만 포워딩을 허락). 기기 쪽에서도 같은 번호로 받으세요 — `ssh -L <tunnelPort>:127.0.0.1:<tunnelPort> …` 뒤 브라우저 `http://127.0.0.1:<tunnelPort>`(또는 `localhost`). 다른 번호로 받으면 브라우저가 보내는 주소가 달라져 거부됩니다. 「원격 접속 정보」에 `터널 전용 주소: http://127.0.0.1:<tunnelPort> (SSH 포워딩으로 온 기기용)`, 값이 없으면 `터널 전용 포트: 없음`. 이 포트를 열지 못하거나 값이 틀리면 오류 한 줄이 보이고 원격 서버(`port`)는 그대로 켜집니다. 끄면 둘 다 닫습니다.
- 이 포트로 들어온 접속은 접속 목록·상태 표시줄에 `SSH 터널`로 보입니다(예 `원격 입력 중 · SSH 터널`). `port`로 온 이 PC 브라우저는 `이 PC(127.0.0.1)`, Tailscale은 계정 이름입니다.
- **보안 경계가 아니라 출처 표시입니다.** SSH 서버가 이 포트로만 포워딩을 허락하면 SSH로 온 접속은 반드시 `SSH 터널`로 보입니다. 반대로 이 PC의 다른 프로그램도 `127.0.0.1:<tunnelPort>`에 붙을 수 있으므로 `SSH 터널`은 「터널 포트로 들어옴」이라는 뜻입니다. 토큰은 똑같이 필요하고, 로그인은 `port` 쪽과 따로입니다(터널 포트로 처음 오면 토큰을 다시 넣음). 터널 포트는 `127.0.0.1:<tunnelPort>`·`localhost:<tunnelPort>` 주소로 온 요청만 받고, Tailscale 주소나 프록시 헤더가 붙은 요청은 거부합니다. 원격에서 할 수 있는 일은 다른 접속과 같습니다.
- **입력 기록**: 터미널 입력(앱 창·이 PC 브라우저·SSH 터널·Tailscale 계정)과 원격에서 온 변경 명령·원격 파일 올리기(`명령:upload`)를 **시각·창·출처만** 기록합니다. 입력 내용과 명령 인자는 남기지 않습니다. 창 이름은 `탭/창`(둘이 같으면 창 하나)이고, 명령 줄에는 창이 없습니다(명령은 창을 모름). 이 PC 앱 창의 일반 동작(탭 바꾸기 등)은 기록하지 않고, 앱 창의 터미널 입력은 원격이 꺼져 있어도 기록합니다.
  - 같은 출처·창·종류가 60초 안에 이어지면 한 줄로 묶고 횟수만 늘립니다.
  - 「원격 접속 정보」 아래 「최근 입력」에 최근 20줄이 보입니다(원격이 꺼져 있어도) — 예 `07:41~07:43 · SSH 터널 · 작업 1/manager · 입력 12회`, `07:44 · 이 PC(127.0.0.1) · 명령:inbox_confirm_done`.
  - 파일 `%APPDATA%/agentboard/input-log.jsonl`에는 새 줄이 생길 때 한 줄(시작 시각·출처·창·종류 — 횟수·마지막 시각은 화면에만)을 붙입니다. 1MB를 넘으면 `input-log.1.jsonl`로 바꾸고 새로 씁니다(하나만 보관). 쓰기에 실패해도 입력은 막지 않습니다.

**원격에서 다른 것**

- 문서·할일의 링크는 그 기기의 브라우저에서 열립니다(이 PC에는 브라우저가 뜨지 않습니다).
- 인박스 「자료 저장」(`s`)은 경로 입력 대신 파일 선택 → 업로드입니다(파일당 25MB까지).
- 「문서 열기」의 경로 입력·`Tab` 완성은 원격에서도 `workspaceRoot` 안의 폴더 이름까지 보여 줍니다(`.agentboard`·`.git`·`node_modules`·`target`·`target-…` 제외). `workspaceRoot` 밖은 보이지 않습니다.
- 앱 종료·로그인 시 자동 실행·창 닫기·원격 접속 켜기/끄기·정보·토큰·앱 시작 때 원격 켜기는 원격에서 할 수 없습니다(팔레트에도 없습니다).
- 터미널은 이 PC 창의 크기(열·행) 그대로 그립니다. 열이 다 들어가도록 글꼴을 줄이고(최소 9px), 그래도 넘치면 가로로 스크롤합니다.
- `Ctrl+W`·`Ctrl+T`·`Ctrl+N` 같은 브라우저 단축키는 브라우저가 먼저 가져갑니다. 홈 화면 앱으로 쓰기를 권합니다.
- 연결이 끊기면 상태 표시줄에 `원격 연결 끊김 — 다시 연결 중`이 보이고 저절로 다시 붙습니다(터미널 내용은 다시 받아 그립니다). 로그인이 풀렸으면 로그인 화면으로, 앱이 다시 시작됐으면 페이지를 새로 읽습니다. 접속 수 초과(동시에 8개)나 허용되지 않은 주소면 계속 다시 연결을 시도하며 상태 표시줄에 끊김이 보입니다.

**이 PC 표시**: 상태 표시줄 오른쪽에 켜져 있으면 `원격 켜짐`, 접속이 있으면 `원격 N`(마우스를 올리면 계정 또는 `SSH 터널`·`이 PC(127.0.0.1)`과 접속 시각), 원격에서 무언가 바꾸면 3초 동안 `원격 입력 중`(어디서 왔는지와 함께, 예 `원격 입력 중 · SSH 터널`)이 보입니다. 터널 프로그램이 끝났거나 켜지지 못했으면 `터널 끝남(코드 N)`·`터널 오류`가 경고색으로 붙습니다. 꺼져 있으면 아무것도 보이지 않습니다. 입력 잠금은 없습니다 — 같은 창에 이 PC와 원격에서 동시에 치면 입력이 섞입니다.

**보안 주의**

- **`tailscale funnel`은 쓰지 마세요.** 공개 인터넷에 열립니다(앱은 Funnel 요청을 거부하지만, 열지 않는 것이 먼저입니다).
- 허용 계정은 최소로 두고, 토큰은 남에게 주지 말고, 안 쓸 때는 원격을 끄세요. 태그 기기(tagged device)는 신원 정보가 없어 접속할 수 없습니다.
- 공용 PC에서 쓰지 마세요. 회사 보안 정책을 확인하세요 — 터미널 내용이 이 PC 밖의 기기로 나갑니다.
- 원격 서버는 `127.0.0.1`에만 열리고(`0.0.0.0`·사내망 주소에 열지 않음), 에이전트용 제어 서버(`/mcp`·`/hook`)와 섞이지 않습니다. 같은 PC에서 `127.0.0.1`로 접속해도 토큰이 필요합니다. 토큰은 `%APPDATA%/agentboard/remote-token`에 있고 「원격 접속 토큰 새로 만들기」로 바꿉니다.
- 슬랙 알림(`remote.json` `slack`)을 켜면 로그인 QR, 즉 토큰이 슬랙에 남습니다 — 위 「슬랙으로 로그인 QR 받기」의 경고를 보세요.
- 터널 프로그램(`tunnel`)은 이 PC 밖으로 길을 엽니다. 그 길이 누구에게 열리는지(공개 인터넷에 열리지 않는지, SSH 인증 등)는 그 프로그램과 서버 설정이 정하고, 앱은 그 길로 온 접속에도 토큰을 요구할 뿐입니다. `tunnel.log`에는 주소가 남을 수 있으니 남에게 보내지 마세요.

## 화면 설정

상태 표시줄 오른쪽 끝에 버튼 4가지가 있습니다. 마우스로 눌러도 터미널의 키보드 포커스는 그대로이고, 팔레트·대화 상자가 열려 있을 때는 눌리지 않습니다. 같은 동작을 아래 키와 커맨드 팔레트로도 씁니다(키는 `keybindings.json`의 `ui.*` 명령 id로 바꿉니다). 버튼에 마우스를 올리면 키가 보입니다(글자 버튼은 지금 크기도).

| 버튼 | 키 | 동작 |
|---|---|---|
| `집중` | `Ctrl+Alt+f` | 집중 모드 고르기 — 일반 · 집중근무 · 전달 멈춤 중 하나(지금 모드에 `● 지금`). 팔레트의 집중근무 항목과 같은 동작이고, 일반이 아닐 때는 버튼이 강조됩니다 |
| `🌙` / `☀` | `Ctrl+Alt+t` | 어두운 화면 ↔ 밝은 화면(버튼은 지금 화면: 어두우면 `🌙`, 밝으면 `☀`) |
| `A−` `A+` | `Ctrl+-` / `Ctrl+=`, `Ctrl+0` = 기본 크기 | 터미널 글자 1px 작게 / 크게 |
| `⛶` | `F11` | 전체화면 켜기 / 끄기 |

- **모양**: 바탕은 무채색(어두운 화면은 그래파이트, 밝은 화면은 회백)이고 터미널 바탕도 같은 색에 맞춥니다. 탭 바·창 헤더·사이드바·상태 표시줄 버튼의 기호(⚠ ? ✕ ◌ ● ○ ◆ ⟳ ✓ ⏳ 🌙 ☀ ⛶ A− A+)는 같은 뜻의 선 아이콘으로 그립니다(앱 안에 직접 그린 SVG — 외부 아이콘·글꼴 파일 없음). 기호마다의 모양은 사용 설명서 [03 §2](docs/guide/03-screen-and-keys.md#2-탭-바)에 있습니다. 옛 모양으로 되돌리는 설정은 없습니다(이전 판을 다시 설치).
- **밝은 화면에서는 터미널도 밝아집니다.** 앱이 띄우는 Claude Code 창(역할 창, 그리고 명령이 `claude`이고 `--settings`를 직접 주지 않은 창)은 이 PC 화면의 색으로 뜹니다. 이미 떠 있던 Claude 창은 뜰 때의 색을 지키므로, 화면을 바꾸면 「Claude 창은 다시 띄우면 새 색으로 맞춰집니다」 알림이 뜨고 그 창을 `⟳`로 다시 띄우면 맞춰집니다(그때까지는 글자가 보이도록 대비만 높입니다). 원격 브라우저에서 바꾼 화면은 Claude 창의 색에 영향을 주지 않습니다. 저장한 화면은 앱이 그려지기 전에 적용되어, 켤 때 어두운 화면이 잠깐 보이지 않습니다. (개발자용: 터미널 색은 `src/ui-prefs-logic.js`의 `terminalColors`.)
- **글자 크기는 터미널만** 바뀝니다. 모든 터미널 창에 한꺼번에 적용되고, 8~28px(기본 14px)입니다. 이 PC에서는 창이 새 글자 크기로 다시 맞춰지고, 열·행 수가 바뀌면 프로그램에도 새 크기가 전달됩니다. 원격 화면은 터미널 크기가 이 PC를 따르므로, 화면 폭에 맞춘 크기에 차이(설정 − 14px)만 더해 그립니다 — 폰에서 9px로 맞춰진 터미널은 15px 설정이면 10px로 그려지고, 넘치는 부분은 가로로 스크롤합니다.
- **전체화면**: 이 PC는 앱 창이, 원격은 브라우저가 전체화면이 됩니다. 전체화면에서도 탭 바와 상태 표시줄은 보이고, `F11`이나 `⛶`를 다시 누르면 돌아옵니다. 전체화면을 쓸 수 없는 브라우저(아이폰 Safari 등)에서는 안내 토스트가 뜹니다.
- **저장**: 화면(밝음/어두움)과 글자 크기는 **기기·브라우저마다 따로** 저장됩니다(브라우저 저장소 localStorage의 `agentboard.ui.theme` = `dark`|`light`, `agentboard.ui.termFont` = 8~28). 이 PC 앱과 원격 브라우저는 서로 영향을 주지 않고, 폰에서 바꾼 값은 그 폰에만 남습니다. 처음에는 어두운 화면·14px·창 모드이고, 전체화면은 저장하지 않습니다. 저장소를 쓸 수 없는 브라우저(사이트 데이터 차단 등)에서는 기본값으로 동작하고 저장만 되지 않습니다. 집중 모드는 기기별이 아니라 앱 하나의 상태입니다(이 PC·원격 공통).
- **좁은 화면(폭 600px 이하, 폰)**: 상태 표시줄이 32px로 높아지고 버튼은 32×28 이상입니다. 경로·표시가 길면 말줄임(…)으로 줄고 버튼은 줄지 않습니다.

## 키 배치

앱 단축키는 xterm보다 먼저 처리되며, 매칭되지 않은 키는 그대로 프로그램으로 전달됩니다. `Alt+q`(창), `Ctrl+Alt+m`(탭 이동), `Ctrl+Alt+g`(그룹 합치기)는 번호 오버레이를 띄우고 숫자 또는 `hjkl`로 대상을 고릅니다(`Esc` 취소, 2초 무입력 시 자동 취소). 이 표는 `src-tauri/defaults/keybindings.json`에서 `node scripts/keytable.mjs`로 생성하며, 테스트가 일치 여부를 검사합니다.

<!-- KEYTABLE:START -->
**창**

| 동작 | 키 | 명령 id |
|---|---|---|
| 창 포커스 왼쪽 | `Alt+h` | `pane.focusLeft` |
| 창 포커스 아래 | `Alt+j` | `pane.focusDown` |
| 창 포커스 위 | `Alt+k` | `pane.focusUp` |
| 창 포커스 오른쪽 | `Alt+l` | `pane.focusRight` |
| 창 크기 조절 왼쪽 | `Alt+Shift+H` | `pane.resizeLeft` |
| 창 크기 조절 아래 | `Alt+Shift+J` | `pane.resizeDown` |
| 창 크기 조절 위 | `Alt+Shift+K` | `pane.resizeUp` |
| 창 크기 조절 오른쪽 | `Alt+Shift+L` | `pane.resizeRight` |
| 좌우 분할 | `Alt+\` | `pane.splitRight` |
| 상하 분할 | `Alt+-` | `pane.splitDown` |
| 창 최대화 토글 | `Alt+z` | `pane.maximize` |
| 창 닫기 | `Alt+x` | `pane.close` |
| 창 재시작 | `Alt+r` | `pane.restart` |
| 창 번호 표시 후 이동 | `Alt+q` | `pane.pick` |
| 주의(⚠) 창으로 이동 / 다시 누르면 복귀 | `Alt+a` | `pane.nextAttention` |
| 복사·스크롤 모드 | `Alt+c` | `pane.copyMode` |
| 화면 경로 열기(md·txt·그림 → 옆 미리 보기) | `Alt+e` | `pane.openPath` |
| 텍스트 붙여넣기 | `Ctrl+Shift+V` | `pane.paste` |

**탭**

| 동작 | 키 | 명령 id |
|---|---|---|
| 탭 내 입력 동기화 토글 | `Alt+i` | `tab.syncInput` |
| 이전 탭(그룹 내) | `Ctrl+Alt+h` | `tab.prev` |
| 다음 탭(그룹 내) | `Ctrl+Alt+l` | `tab.next` |
| N번째 탭(그룹 내) | `Alt+1..9` | `tab.goto1..9` |
| 직전 위치(탭·그룹 왕복) | `Ctrl+Alt+j` | `tab.last` |
| Dispatcher 탭 | `Ctrl+Alt+k` | `tab.dispatcher` |
| 새 탭 | `Alt+n` | `tab.new` |
| 탭 이동 왼쪽(끝에서 옆 그룹으로) | `Ctrl+Alt+Shift+H` | `tab.moveLeft` |
| 탭 이동 오른쪽(끝에서 옆 그룹으로) | `Ctrl+Alt+Shift+L` | `tab.moveRight` |
| 탭을 아래 그룹으로 | `Ctrl+Alt+Shift+J` | `tab.moveDown` |
| 탭을 위 그룹으로 | `Ctrl+Alt+Shift+K` | `tab.moveUp` |
| 탭을 임의 그룹으로 보내기(번호 선택) | `Ctrl+Alt+m` | `tab.moveTo` |

**그룹**

| 동작 | 키 | 명령 id |
|---|---|---|
| N번째 그룹으로 | `Ctrl+Alt+1..9` | `group.goto1..9` |
| 그룹 좌우 분할 | `Ctrl+Alt+\` | `group.splitRight` |
| 그룹 상하 분할 | `Ctrl+Alt+-` | `group.splitDown` |
| 그룹 합치기(대상 선택) | `Ctrl+Alt+g` | `group.mergeInto` |
| 그룹 닫기 | `Ctrl+Alt+x` | `group.close` |
| 그룹 최대화 토글 | `Ctrl+Alt+z` | `group.maximize` |

**전역**

| 동작 | 키 | 명령 id |
|---|---|---|
| 커맨드 팔레트 | `Alt+;` | `app.palette` |
| 작업 상태 탭 열기 | `Ctrl+Alt+d` | `app.dashboard` |
| 인박스로 | `Ctrl+Alt+i` | `app.inbox` |
| 할일로 가기 | `Ctrl+Alt+o` | `app.todo` |
| 메모로 | `Ctrl+Alt+e` | `app.memo` |
| 문서 열기 | `Ctrl+Alt+p` | `app.openDoc` |

**화면**

| 동작 | 키 | 명령 id |
|---|---|---|
| 터미널 글자 크게 | `Ctrl+=` | `ui.fontBigger` |
| 터미널 글자 작게 | `Ctrl+-` | `ui.fontSmaller` |
| 터미널 글자 기본 크기(14px) | `Ctrl+0` | `ui.fontReset` |
| 밝은/어두운 화면 전환 | `Ctrl+Alt+t` | `ui.theme` |
| 집중 모드 고르기(일반·집중근무·전달 멈춤) | `Ctrl+Alt+f` | `ui.focusMode` |
| 전체화면 전환 | `F11` | `ui.fullscreen` |

기본 키가 없는(팔레트 전용) 명령: `app.manual`, `pane.breakToTab`, `pane.splitRightShell`, `pane.splitDownShell`, `issues.list`
<!-- KEYTABLE:END -->

팔레트 「셸로 창 좌우 분할」·「셸로 창 상하 분할」(`pane.splitRightShell`·`pane.splitDownShell`, 기본 키 없음)은 포커스 창이 에이전트여도 새 창을 늘 기본 셸(PowerShell — `pwsh`가 있으면 `pwsh`)로 엽니다. 작업 폴더는 포커스 창의 폴더이고 포커스는 새 셸 창으로 갑니다. 팔레트에서 「가로」·「세로」·「셸」로도 찾습니다. `Alt+\`·`Alt+-`(「창 좌우/상하 분할」)는 지금처럼 포커스 창과 같은 프로그램을 띄웁니다.

팔레트 「사용 설명서 열기」(`app.manual`, 기본 키 없음, 「도움말」·「설명서」·「help」로도 찾음)는 설치판에 든 사용 설명서(`docs/guide`, 저장소 README·History 포함)를 문서 창으로 엽니다. 앱이 켜질 때 판이 바뀌었으면 `<workspaceRoot>/.agentboard/manual/`로 통째로 복사합니다(앱이 관리하는 사본 — 고쳐도 다음 판에서 덮어씀). `.agentboard` 안에서 미리 보기(`.txt`·그림)와 문서 속 그림이 열리는 곳은 이 사본뿐이고, 「문서 열기」 목록에는 나오지 않습니다. 사본이 없는 실행판(`tauri dev` 등)에서는 「이 실행판에는 사용 설명서가 들어 있지 않습니다」 알림만 뜹니다.

일반 셸 창(PowerShell·`pwsh`·cmd·Git Bash — 역할이 없는 창, 「셸로 창 분할」로 연 창 포함)은 앱을 다시 켜거나 창을 다시 시작하면 마지막으로 있던 폴더에서 열립니다(`workspace.json` 창 항목의 `lastDir`). 그 폴더가 없어졌으면 지금처럼 창의 작업 폴더에서 엽니다. 앱이 셸을 띄울 때 프롬프트에 보이지 않는 표시(PowerShell = OSC 7, cmd = `PROMPT` 앞 OSC 9;9, bash = `PROMPT_COMMAND` 앞 OSC 7)를 붙여 지금 폴더를 알려 받습니다 — 사용자 프로필 파일은 고치지 않고 원래 프롬프트는 그대로 보입니다. 프로필(`agents/*.json`)이나 창 인자에 `-Command`·`-File`·`-NoExit` 등을 이미 주면 PowerShell에는 아무것도 붙이지 않습니다. bash는 창·프로필의 `PROMPT_COMMAND`가 그 뒤에 그대로 돌지만, `.bashrc`가 `PROMPT_COMMAND`를 통째로 바꾸면 마지막 폴더가 기억되지 않습니다(WSL bash는 해당 없음). 로컬 드라이브 경로만 기억하고(네트워크 UNC 경로는 무시), 받은 경로는 셸을 여는 폴더로만 씁니다. 에이전트 창·역할 창은 바뀌지 않습니다.

앱 종료(창 닫기)는 실행 중인 에이전트가 있으면 `Y`(종료) 또는 `N`/`Esc`(취소)로 확인합니다. 실수로 닫히지 않도록 `Enter`는 이 확인 창에서 아무 동작도 하지 않습니다.

의도적으로 비워 둔 키: Claude Code가 쓰는 `Alt+B/F/D/Y/V/M/P/T/O`, `Alt+↑/↓`, `Ctrl+` 단일 글자 전부, `Ctrl+Enter`, `Shift+Tab`, `Ctrl+V`, 그리고 Windows 전역 키(`Alt+Tab/F4/Space/Esc`, `Ctrl+Shift+Esc`, Win 조합).

## 알려진 주의점

- 다른 프로그램이 `Ctrl+Alt+<글자>`를 전역 단축키로 등록했다면 그쪽이 우선합니다(앱에서 감지할 수 없음). `keybindings.json`으로 바꾸세요.
- AltGr 자판(유럽 배열)에서는 `Ctrl+Alt`가 AltGr입니다. 한글/영문 자판은 영향이 없습니다.
- `Alt+Shift`는 Windows 입력 언어 전환 키지만 글자 키와 함께 누르면 동작하지 않는 것으로 설계했습니다(실제 동작은 수동 확인 대상, `docs/spikes.md` S5).
- 앱이 가로챈 키는 창 안 프로그램에 전달되지 않습니다(예: PSReadLine의 `Alt+h`). 필요하면 프로필 `passthroughKeys`로 해제하세요.
- `Ctrl+-`·`Ctrl+=`·`Ctrl+0`(터미널 글자 크기)은 터미널 프로그램에 가지 않습니다(`Ctrl+-` 는 셸의 되돌리기 `^_`) — 필요한 창은 프로필 `passthroughKeys` 에 `"Ctrl+-"` 처럼.
- `Ctrl+Alt+e`·`Ctrl+Alt+i` 는 bash 의 `M-C-e`·`M-C-i` 를 가립니다 — 필요한 창은 `passthroughKeys`.
- 창 안에서 실행한 GUI 프로그램(예: `code .`로 새로 띄운 VS Code, `claude /login`이 새로 띄운 브라우저)도 AgentBoard의 Job Object(`KILL_ON_JOB_CLOSE`)에 속하므로 **AgentBoard를 종료하면 함께 종료됩니다**. 계속 쓸 프로그램은 AgentBoard 밖에서 실행하세요.

## Claude Code 터미널 벨 설정

권한 승인 대기 등을 AgentBoard가 ⚠로 표시하려면 Claude Code가 터미널 벨(BEL)을 울려야 합니다. Claude Code에서 `/config` → 알림 채널(notification channel)을 **terminal bell**로 설정하세요(설정 값 `preferredNotifChannel: "terminal_bell"`). 이후 비활성 탭의 창이 벨을 울리면 창 헤더와 탭 바에 ⚠가 뜨고, 포커스는 옮겨지지 않습니다. `Alt+a`로 해당 창으로 이동하고, 다시 누르면 원래 위치로 돌아옵니다.

### 역할 에이전트의 주의(⚠) 표시

- **권한 승인 대기**: 앱이 띄운 역할 세션(dispatcher·manager·팀 등)은 Claude Code Notification hook의 `permission_prompt`로 ⚠가 켜집니다(벨 설정 불필요). 지금 보고 있는(포커스된) 창이면 켜지 않으며, `idle_prompt`(쉬는 중 알림)는 쓰지 않습니다. auto 권한 모드에서는 권한 요청 자체가 거의 없습니다.
- **`need_user`**: 에이전트가 사용자 결정이 필요하면 질문을 화면에 쓰고 MCP 도구 `need_user(reason)`을 부릅니다. 탭과 제목줄에 ?(질문 대기)가 뜨고 툴팁에 사유가 보입니다(최대 200자). 포커스하면 주의는 꺼지지만 ?는 답이 들어갈 때까지 남습니다.
- **폴더 신뢰 확인 필요**: 역할 창이 시작 후 30초 안에 SessionStart를 보내지 않으면(대개 Claude의 "이 폴더를 신뢰하시겠습니까?" 질문에서 멈춤) 이 사유로 ⚠가 켜집니다. 그 창으로 가서 직접 답하세요 — 앱은 Claude의 신뢰 설정을 바꾸지 않습니다.
- ⚠는 그 창에 포커스하면(클릭·`Alt+a`·탭 전환) 사유와 함께 꺼집니다. 그룹 최대화 등으로 그 탭의 탭 바가 화면에 없으면 상태 표시줄에 `⚠ billing(사유…), api  ? ops(질문…)`처럼 보이고(`need_user`는 ?), 항목을 클릭하거나 `Alt+a`로 이동합니다. 주의는 앱을 다시 시작하면 지워집니다.

## 로드맵

1단계는 사람이 직접 조작하는 터미널 보드, 2단계(V0.2.0)는 위의 상시업무 운영(역할 에이전트·인박스·야간 정리)입니다. 그 뒤로 dispatcher 옆 메모·작업 상태 탭·집중근무·상시업무 닫기가 들어갔습니다. Claude 외 에이전트(Codex·Gemini 등) 프로필과 창을 다른 탭에 붙이기(join)는 보류합니다.
