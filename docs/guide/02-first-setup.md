[← 설명서 목차](README.md)

# 02. 첫 셋업

설치한 뒤 처음 한 번 하는 일입니다. 작업 루트를 정하고, 첫 실행에서 생기는 파일과 화면을 확인하고, 환경 점검과 폴더 신뢰를 마친 뒤 첫 업무 탭을 만듭니다.

- 이 문서의 `<작업 루트>`, 예시 작업 루트 `C:/agentboard-demo`, 업무 탭 `billing`, 일반 탭 `dev`는 자리표시입니다. 자기 값으로 바꿔 읽으세요.
- 기술 참조(설정 키 전체)는 저장소 [README 「설정 파일」](../../README.md#설정-파일)과 [「2단계 — 상시업무 운영」](../../README.md#2단계--상시업무-운영-역할-에이전트)에 있습니다.

## 1. 무엇이 어디에 생기나

AgentBoard의 파일은 두 곳에 나뉩니다.

- **`%APPDATA%\agentboard`** — 이 PC의 앱 상태. 직접 고치는 것은 `settings.json` 하나입니다.
  - `settings.json`: [작업 루트](README.md#용어) 한 줄.
  - `workspace.json`: 앱이 저장하는 그룹·탭·창 배치(탭마다 남은 질문 `결정 N`도). 직접 고치지 않습니다.
  - `nightly.json`: [야간 정리](README.md#용어)를 마지막으로 돈 날짜.
  - `remote.json`·`remote-token`: 원격 접속 설정·토큰([05. 원격 접속 — Tailscale](05-remote-tailscale.md)).
  - `run\`: [역할 창](README.md#용어)을 띄울 때 앱이 만드는 실행 파일(토큰 포함).
- **`<작업 루트>\.agentboard`** — 업무 설정. 직접 고치는 곳입니다.
  - `config.json`: 탭·그룹·역할 설정.
  - `templates\*.json`: 탭 안 창 배치([템플릿](README.md#용어)).
  - `agents\*.json`: [에이전트 프로필](README.md#용어)(`claude`·`cmd`·`powershell`).
  - `roles\*.md`: 역할 지시(dispatcher·handover·manager·lead·member).
  - `keybindings.json`: 키 바꾸기. 처음에는 `{}`(바꾼 것 없음).
  - `inbox\`, `todo.json`, `memo.bak`: [인박스](README.md#용어) 항목, [할일](README.md#용어), 메모 백업. 앱이 씁니다.
- **`<작업 루트>`의 나머지** — 사용자의 작업물.
  - `MEMO.md`: [메모](README.md#용어).
  - `HANDOVER.md`, `DISPATCHER.md`: handover·dispatcher가 쓰는 정리 문서.
  - `<업무 폴더>\`: [업무 탭](README.md#용어)의 작업 폴더. Manager가 `PLAN.md`·`PROGRESS.md`, `issues\`, `teams\`를 둡니다.

```mermaid
flowchart LR
    subgraph AD["%APPDATA%\agentboard (앱 상태)"]
        S["settings.json<br/>작업 루트 한 줄"]
        W["workspace.json<br/>배치 (앱이 저장)"]
        O["nightly.json · remote.json · run"]
    end
    subgraph WR["작업 루트 (예: C:/agentboard-demo)"]
        subgraph DOT[".agentboard (업무 설정)"]
            C["config.json"]
            T["templates · agents · roles"]
            K["keybindings.json"]
            I["inbox · todo.json"]
        end
        M["MEMO.md · HANDOVER.md · DISPATCHER.md"]
        B["billing (업무 폴더)"]
        D["dev (일반 탭 폴더)"]
    end
    S -->|"workspaceRoot 가 가리킴"| WR
```

자세한 표는 [README 「설정 파일」](../../README.md#설정-파일)에 있습니다.

## 2. 작업 루트 정하기

**작업 루트**는 모든 업무 폴더의 상위 폴더입니다. dispatcher와 handover는 이 폴더에서 일하고, 업무 탭은 그 아래 폴더에서 일합니다.

- 작업 루트는 `settings.json`의 `workspaceRoot`로 정합니다. 첫 실행 화면에서 묻지 않습니다.
- `settings.json`이 없으면 앱이 `C:/workspace`로 만들고 그대로 시작합니다. 그래서 **첫 실행 전에** 직접 씁니다.

1. 작업 루트로 쓸 폴더를 정합니다(예: `C:/agentboard-demo`). 폴더가 없으면 첫 실행 때 앱이 만듭니다.
2. 설정 폴더를 만들고 메모장으로 `settings.json`을 엽니다. 없으면 메모장이 새로 만들지 묻습니다.

   ```powershell
   New-Item -ItemType Directory -Force "$env:APPDATA\agentboard" | Out-Null
   notepad "$env:APPDATA\agentboard\settings.json"
   ```

3. 이렇게 적고 저장합니다.

   ```json
   { "workspaceRoot": "C:/agentboard-demo" }
   ```

   - 경로 구분자는 `/`로 씁니다. `\`를 쓰려면 `C:\\agentboard-demo`처럼 두 번 씁니다(JSON 규칙).
4. 확인:

   ```powershell
   Get-Content "$env:APPDATA\agentboard\settings.json"
   ```

   적은 내용이 그대로 나오면 됩니다.

**나중에 바꿀 때**: 앱을 끄고 `settings.json`을 고친 뒤 다시 시작합니다. 팔레트 「설정 다시 읽기」는 작업 루트 변경을 거부합니다. 새 작업 루트에는 `.agentboard`가 새로 생기고, 옛 작업 루트의 파일은 옮겨지지 않습니다.

## 3. 첫 실행

1. 시작 메뉴에서 AgentBoard를 실행합니다.
2. 앱이 하는 일:
   - `<작업 루트>\.agentboard`를 만들고 기본 템플릿·프로필·역할 지시·키 설정을 복사합니다. 이미 있는 파일은 덮어쓰지 않습니다.
   - 시작용 `config.json`을 만듭니다. 내용은 dispatcher 설정뿐입니다.

     ```json
     {
       "dispatcher": { "agent": "claude", "template": "dispatcher-inbox" }
     }
     ```

   - `<작업 루트>\MEMO.md`를 만듭니다.
3. 확인: 그룹 `main`에 `dispatcher` 탭 하나가 있습니다. 왼쪽에 `dispatcher` 창(Claude Code), 오른쪽 열에 위에서부터 인박스(「인박스 0건」)·할일(「할일 없음」)·메모(「메모가 비어 있습니다」)가 보입니다.

   ![첫 실행 화면 — 그룹 main 의 dispatcher 탭과 오른쪽 열의 인박스·할일·메모](images/02-first-start.png)
   *그림: 첫 실행 화면. 그룹 이름은 `groups` 설정이 없을 때의 기본값 `main`입니다. dispatcher 창의 글은 설명용 예시 출력입니다.*

4. 확인: 파일이 생겼는지 봅니다.

   ```powershell
   Get-ChildItem "C:/agentboard-demo/.agentboard"
   ```

   `agents`, `roles`, `templates`, `config.json`, `keybindings.json`이 보이면 됩니다.

## 4. 환경 점검과 폴더 신뢰

dispatcher가 처음 뜨면 아래 순서로 진행됩니다.

```mermaid
sequenceDiagram
    actor U as 사용자
    participant A as AgentBoard
    participant D as dispatcher 창 (Claude Code)
    U->>A: 실행
    A->>A: settings.json 읽기, .agentboard 준비
    A->>D: claude 실행 (역할 지시 · MCP · hook 설정)
    opt 처음 쓰는 폴더
        D-->>U: Claude 폴더 신뢰 질문
        Note over A,D: 30초 안에 시작 신호가 없으면 탭에 ⚠ 폴더 신뢰 확인 필요
        U->>D: 그 창에서 직접 답함
    end
    D->>A: SessionStart hook (Git Bash로 실행)
    A->>D: 시작 프롬프트 「시작 리뷰 …」
    D->>A: env_status()
    D-->>U: 빠진 항목을 하나씩 안내
    U->>D: 승인 또는 필요 없음
    D-->>U: 인덱스 · 인박스 리뷰 보고
```

1. **폴더 신뢰에 답합니다.** dispatcher 창에 Claude Code의 「이 폴더를 신뢰하시겠습니까?」 질문이 뜨면, 그 창으로 가서 직접 답합니다. 앱은 대신 답하지 않고 Claude의 신뢰 설정도 고치지 않습니다.
   - 30초 안에 답하지 않으면 탭에 [주의(⚠)](README.md#용어) 「폴더 신뢰 확인 필요」가 뜨고, 상태 표시줄에 `[환경: dispatcher 폴더 신뢰]`가 보입니다. 답하면 됩니다.
   - 확인: 답한 뒤 dispatcher 창에 시작 프롬프트 「시작 리뷰: …」가 들어가고 dispatcher가 일을 시작합니다.
   - 화면 모양: 창 안에 작업 폴더 경로와 「이 폴더의 파일을 믿는가」를 묻는 글, 그 아래 「Yes …」(믿음)와 「No, exit」(끝내기) 선택지가 나옵니다. 문구는 Claude Code 판마다 조금 다릅니다. 방향키나 숫자로 Yes 쪽을 고르고 `Enter`를 누릅니다.
   - No를 고르면 Claude Code가 끝나 창 헤더와 탭 이름 앞이 `✕`(꺼짐)로 바뀝니다. 그 창에서 `Enter`를 누르면 다시 시작하고 같은 질문이 다시 나옵니다.
   - 그동안 탭 이름 앞에 `⚠`가 보이고, 마우스를 올리면 「폴더 신뢰 확인 필요」가 보입니다. `Alt+a`로 그 창에 바로 갈 수 있습니다. 질문에 답하기 전 탭은 `◌`(시작 중)이고, 시작 리뷰를 하는 동안 `●`, 마치면 `○`입니다([03 §2](03-screen-and-keys.md#2-탭-바)).

2. **[상태 표시줄](README.md#용어)을 봅니다.** 점검에서 실패한 항목만 `[환경: Git 없음, holla 없음]`처럼 보입니다. 필수 항목과 Claude 버전은 강조됩니다. 마우스를 올리면 항목마다 원인과 조치가 보입니다.

   ![dispatcher의 환경 점검 안내와 상태 표시줄의 환경 표시](images/02-env-status.png)
   *그림: ① dispatcher가 빠진 항목을 안내하는 모습(설명용 예시 출력), ② 상태 표시줄 오른쪽의 `[환경: holla 없음]`. 다른 탭·인박스 내용도 예시입니다.*

3. **dispatcher의 안내를 따릅니다.** dispatcher가 빠진 항목을 하나씩 설명합니다: 무엇이 없는지, 왜 필요한지, 없으면 빠지는 기능, 조치 방법.
   - 설치·설정 명령은 **사용자가 승인한 뒤에만** 실행합니다. 앱은 아무것도 설치하지 않습니다.
   - 필요 없는 항목은 「필요 없다」고 말하면 dispatcher가 건너뛰기로 기록하고 다시 묻지 않습니다. 상태 표시줄에는 `(건너뜀)`이 붙습니다.
   - 필수 항목(`required`)은 건너뛸 수 없습니다. 해결될 때까지 시작할 때마다 다시 안내합니다.
4. **holla를 쓰지 않는다면**: config.json에 아무 설정이 없으면 holla 점검이 기본으로 들어가고 필수입니다. handover로 슬랙을 보지 않을 거면 `config.json`에 `"envRequire": []`를 넣고 팔레트 「설정 다시 읽기」를 합니다.

   ```json
   {
     "dispatcher": { "agent": "claude", "template": "dispatcher-inbox" },
     "envRequire": []
   }
   ```

   - 확인: 상태 표시줄에서 `holla 없음`이 사라집니다.
5. 확인: dispatcher가 환경 점검을 마치고 handover 인덱스와 인박스를 짧게 보고합니다. 처음에는 인덱스 파일이 없고 인박스도 비어 있습니다.

**Git Bash가 없으면** hook이 돌지 않아 시작 프롬프트가 들어가지 않습니다. dispatcher 창에 직접 입력하거나, Git을 설치한 뒤 앱을 다시 시작합니다.

## 5. 역할 한눈에

- **dispatcher**: 사용자의 창구. 이 창에만 말하면 담당 Manager에게 넘깁니다.
- **handover**: 슬랙·메일을 주기적으로 확인해 새 메시지를 dispatcher에게 전합니다.
- **Manager**: 업무 탭마다 하나씩 늘 떠서 그 업무를 맡고, 볼 것을 인박스에 올립니다.
- **리드·팀원**: Manager가 바쁠 때 채용하는 임시 팀입니다.

자세한 것은 [README 「역할과 메시지 경로」](../../README.md#역할과-메시지-경로)와 [용어](README.md#용어)를 보세요. 일이 오가는 흐름은 [04 §1](04-daily-workflow.md#1-메시지가-오가는-길)에 있습니다.

## 6. 업무 탭(Manager) 만들기

업무 하나에 업무 탭 하나를 둡니다. 탭 이름이 그 Manager의 이름이 됩니다. 방법은 두 가지입니다.

### 6.1 새 탭 마법사로

1. `Alt+n`을 누릅니다.
2. ① 작업 폴더: 목록에서 고르거나 새 이름을 입력합니다.
   - 목록은 작업 루트 바로 아래 폴더입니다(`.`으로 시작하는 폴더 제외).
   - 새 이름이면 「새 폴더 만들기: billing」을 고르고, `'billing' 디렉토리를 만들까요?`에 답합니다.
3. ② 역할: 「Manager」를 고릅니다(「일반」은 템플릿을 골라 역할 없는 탭을 엽니다).
   - 탭 이름은 폴더 이름과 같습니다. 템플릿은 `manager`입니다. 지금 보고 있는 그룹에 열리고 그 탭으로 이동합니다.

   ![새 탭 마법사 ② 역할 선택 — 일반과 Manager](images/02-new-tab-role.png)
   *그림: 폴더 이름을 넣은 뒤의 ② 역할 단계. 제목에 고른 폴더가 나옵니다(그림은 `docs`).*

4. 처음 쓰는 폴더라 Manager 창에 폴더 신뢰 질문이 뜹니다. 직접 답합니다.
5. 확인: `billing` 탭에 왼쪽 `manager` 창(Claude Code), 오른쪽 `shell` 창(PowerShell, 작업 폴더 `<작업 루트>\billing`)이 있습니다. Manager에 「시작 리뷰: …」가 들어가 일을 시작합니다.

   ![업무 탭 billing — 왼쪽 manager 창, 오른쪽 shell 창](images/02-manager-tab.png)
   *그림: 업무 탭 `billing`. 오른쪽 셸은 업무 폴더(`C:\agentboard-demo\billing`)에서 뜹니다. manager 창의 글은 설명용 예시 출력입니다. 탭 이름 앞 `?`는 manager가 결정 요청의 답을 기다리는 것, 뒤의 `✓1`은 종료 제안 1건입니다(예시 상태, [03 §2](03-screen-and-keys.md#2-탭-바)). 막 만든 탭은 `◌`(시작 중)에서 시작합니다.*

6. 확인: `config.json`의 `tabs`에 항목이 생겼습니다(키 순서는 다를 수 있습니다).

   ```json
   { "name": "billing", "role": "manager", "dir": "billing", "template": "manager" }
   ```

   config.json에 기록되므로 앱을 다시 시작해도 업무 탭이 돌아옵니다.

### 6.2 dispatcher에게 말로

1. dispatcher 창에 예를 들어 「billing 폴더로 상시업무 탭 만들어 줘」라고 씁니다.
2. 폴더가 없으면 dispatcher가 만들지 먼저 묻습니다. 폴더가 있어야 탭을 만들 수 있습니다.
3. 새 탭은 `defaultGroup`(정해 두었다면 그 그룹)에 열리고, 포커스는 옮겨지지 않습니다.
4. 처음 쓰는 폴더면 그 탭으로 가서 폴더 신뢰 질문에 답합니다.
5. 확인: §6.1의 5·6과 같습니다.

## 7. handover 탭 붙이기 (선택)

슬랙·메일을 자동으로 확인하려면 handover 탭을 하나 둡니다. 마법사에는 없고 config.json으로 붙입니다.

1. `<작업 루트>\.agentboard\templates\handover.json`을 엽니다. `"prompt": "/loop 10m {확인 작업}"`의 `{확인 작업}`을 **직접 고칩니다**. 예:

   ```json
   "prompt": "/loop 10m holla로 새 슬랙 멘션과 메일을 확인해 새 메시지만 dispatcher에게 전달"
   ```

2. `config.json`의 `tabs`에 handover 항목을 넣습니다. handover 탭은 **하나만**, `dir`은 `""`(작업 루트)입니다.

   ```json
   {
     "dispatcher": { "agent": "claude", "template": "dispatcher-inbox" },
     "tabs": [
       { "name": "billing",  "role": "manager",  "dir": "billing", "template": "manager" },
       { "name": "handover", "role": "handover", "dir": "",        "template": "handover" }
     ]
   }
   ```

3. 팔레트(`Alt+;`) 「설정 다시 읽기」를 고릅니다.
   - 확인: `handover` 탭이 새로 뜹니다. 포커스는 그대로입니다.
   - 오류가 하나라도 있으면 아무것도 바뀌지 않고 오류가 보입니다. 그 줄을 고치고 다시 합니다.
4. 폴더 신뢰 질문이 나오면 그 창에서 답합니다.
5. 확인: handover 창에 고친 `/loop …`가 들어가 주기 확인을 시작합니다.

handover가 슬랙을 보려면 holla가 설치·로그인돼 있어야 합니다(§4의 3).

## 8. config.json 다듬기

자주 쓰는 키만 적습니다. 전체 예와 설명은 [README 「설정 예 (config.json)」](../../README.md#설정-예-configjson)에 있습니다.

- `groups`·`defaultGroup`: 그룹 배치(예: 왼쪽 `control`에 dispatcher·handover, 오른쪽 `work`에 업무 탭)와 새 탭이 열릴 그룹. `groups`는 처음 배치에만 쓰입니다(저장된 배치가 없을 때).
- `nightlyRefresh`: 야간 정리 시각. 기본 `"03:00"`, `null`이면 끕니다.
- `roles`: 역할별 지시 파일·인자·팀원 상한(예: `"lead": { "args": ["--model", "opus"] }`).
- `envRequire`·`envSkip`: 환경 점검 항목과 건너뛴 항목(§4).
- `memo`: `{"vi": true}`이면 메모를 vi 키로 편집합니다.

반영 방법:

1. 고친 뒤 팔레트 「설정 다시 읽기」. config.json·템플릿·에이전트 프로필·키 설정을 다시 읽고, config에만 있는 역할 탭을 띄웁니다. 다른 창은 재시작하지 않습니다.
2. 이것으로 바뀌지 않는 것:
   - 작업 루트 — 앱 재시작.
   - 이미 떠 있는 창의 시작 프롬프트 — 그 창의 다음 재시작이나 야간 정리 때부터.
   - config에서 뺀 역할 탭 — 닫지 않고 알려만 줍니다. 팔레트 「현재 탭 닫기」로 닫습니다.
   - 저장된 그룹 배치 — `groups`를 고쳐도 지금 배치는 그대로입니다.

## 9. 템플릿·역할 지시 고치기

모두 `<작업 루트>\.agentboard` 아래에 있습니다.

- **템플릿** `templates\<이름>.json`: 탭 안 창 배치와 창마다 띄울 프로그램·시작 프롬프트. 새 파일을 넣고 「설정 다시 읽기」를 하면 새 탭 마법사 ③에 나옵니다. 형식은 [README 「templates/backend-team.json」](../../README.md#templatesbackend-teamjson), 기본 템플릿 목록은 [「기본 템플릿」](../../README.md#기본-템플릿).
- **역할 지시** `roles\<역할>.md`: 그 역할 창에 붙는 지시입니다. 고치면 **다음에 뜨는 세션부터** 적용됩니다. 수천 자 이내로 짧게 두세요.
- **에이전트 프로필** `agents\<이름>.json`: 창에서 실행할 프로그램과 입력 방식. [README 「agents/claude.json」](../../README.md#agentsclaudejson).
- **키** `keybindings.json`: [03. 화면 구성과 기본 조작 §9](03-screen-and-keys.md#9-키-바꾸기).

**기본값으로 되돌리기**: 앱을 끈 상태에서 그 파일을 지우고 다시 시작하면 기본값이 복사됩니다. 직접 고친 내용이 있으면 먼저 옮겨 두세요. 업데이트 뒤 새 기본값을 받을 때도 같은 방법입니다([01 §4.1](01-install.md#41-업데이트해도-바뀌지-않는-것)).

## 10. 첫 시작 확인 목록

하나씩 봅니다.

1. `settings.json`에 정한 작업 루트가 있습니다(§2).
2. `<작업 루트>\.agentboard`에 `config.json`·`templates`·`agents`·`roles`가 있습니다(§3).
3. dispatcher가 폴더 신뢰를 지나 시작 리뷰를 보고했습니다(§4).
4. 상태 표시줄에 `[설정 오류 N]`이 없고, `[환경: …]`이 없거나 `(건너뜀)`만 있습니다(§4).
5. 업무 탭이 하나 이상 있고, 그 Manager가 시작 리뷰를 마쳤습니다(§6).
6. (선택) handover 탭이 주기 확인을 시작했습니다(§7).
7. (선택) 팔레트 「로그인 시 자동 실행 켜기」로 로그인할 때 저절로 뜨게 했습니다.
8. (선택) 역할 없이 띄운 Claude 창의 ⚠를 보려면 Claude Code 알림을 터미널 벨로 바꿉니다: [README 「Claude Code 터미널 벨 설정」](../../README.md#claude-code-터미널-벨-설정).

다음은 [03. 화면 구성과 기본 조작](03-screen-and-keys.md), [04. 하루 업무 흐름](04-daily-workflow.md)입니다. 막히면 [06. 자주 묻는 것·문제 해결](06-faq-troubleshooting.md)을 보세요.
