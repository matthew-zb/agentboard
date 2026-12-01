[← 설명서 목차](README.md)

# 01. 설치·업데이트·되돌리기

AgentBoard를 이 PC에 설치하고, 새 판으로 올리고, 이전 판으로 돌리거나 지우는 방법입니다. 설치가 끝나면 [02. 첫 셋업](02-first-setup.md)으로 넘어갑니다.

- 이 문서의 `<작업 루트>`는 자리표시입니다. 자기 값으로 바꿔 읽으세요.
- 기술 참조(빌드 명령, 개발 도구)는 저장소 [README 「설치·개발·빌드」](../../README.md#설치개발빌드)에 있습니다.

## 1. 설치 전에 준비할 것

AgentBoard는 Claude Code를 [창](README.md#용어)마다 띄우는 앱입니다. 앱 자체는 아무것도 설치하지 않습니다. 아래는 직접 준비합니다.

1. **Windows 11.**
2. **Claude Code 2.1.234 이상.** 평소처럼 PowerShell에서 `claude`가 실행되는 상태여야 합니다.

   ```powershell
   claude --version
   ```

   확인: `2.1.234` 이상이 나오면 됩니다. 낮으면 `claude update`로 올립니다.
3. **Git for Windows**(Git Bash). [역할 창](README.md#용어)의 hook을 Claude Code가 Git Bash로 돌립니다.

   ```powershell
   git --version
   ```

   확인: 판 번호가 나오면 됩니다. 없으면 `winget install --id Git.Git -e`로 설치합니다.
4. (handover로 슬랙을 볼 때만) **holla** CLI. 설치는 첫 시작 때 [dispatcher](README.md#용어)가 안내합니다([02 §4](02-first-setup.md#4-환경-점검과-폴더-신뢰)).

빠진 것이 있어도 앱은 뜹니다. 빠지면 어떤 기능이 안 되는지는 [README 「사전 요구사항」](../../README.md#사전-요구사항)에 있습니다.

## 2. 설치 파일 구하기

설치 파일은 두 가지가 나옵니다. **하나만** 씁니다.

- `…-setup.exe` (NSIS): 지금 Windows 사용자에게만 설치합니다. 관리자 권한이 필요 없습니다. 설치 위치는 `%LOCALAPPDATA%\AgentBoard`입니다.
- `….msi` (MSI): 이 PC 전체에 설치합니다. 관리자 권한을 묻습니다.

특별한 이유가 없으면 `…-setup.exe`를 쓰세요. 이 문서의 화면 설명은 `…-setup.exe` 기준입니다.

2026-12-01 현재 GitHub Releases에 올라온 판은 없습니다. 그래서 직접 빌드하는 것이 기본입니다.

### 2.1 직접 빌드 (기본)

1. 개발 도구를 준비합니다: Node.js 22 이상, Rust stable(MSVC 툴체인), Visual Studio Build Tools(C++ 데스크톱 개발 워크로드), WebView2 런타임. 자세한 것은 [README 「설치·개발·빌드」](../../README.md#설치개발빌드).
2. 소스를 받습니다.

   ```powershell
   git clone https://github.com/matthew-zb/agentboard.git
   cd agentboard
   ```

3. 의존성을 설치하고 빌드합니다.

   ```powershell
   npm install
   npx tauri build
   ```

4. 확인: 아래 두 폴더에 설치 파일이 하나씩 생깁니다.
   - `src-tauri\target\release\bundle\nsis\` — `…-setup.exe`
   - `src-tauri\target\release\bundle\msi\` — `….msi`

빌드 전에 테스트를 돌리려면 `npm run test:js`와 `cargo test --manifest-path src-tauri/Cargo.toml`을 실행합니다.

### 2.2 Release에서 받기 (태그가 생긴 뒤)

- 저장소에 `agentboard-v*` 태그를 푸시하면 GitHub Actions 「AgentBoard Build」가 테스트 → 빌드를 돌리고, 위 두 파일을 Release에 올립니다.
- 태그 없이 Actions에서 「AgentBoard Build」를 수동 실행하면 Release는 생기지 않습니다. 그 실행 결과의 `agentboard-windows` 묶음(artifact)으로 받습니다.

## 3. 설치하기

1. `…-setup.exe`를 실행합니다(파일 아이콘이 AgentBoard 아이콘입니다). 설치 마법사는 영어로 나옵니다.
2. 화면을 차례로 넘깁니다. 처음 설치할 때 나오는 화면은 넷입니다.
   1. 환영 화면: 「Next」.
   2. 「Choose Install Location」(설치 폴더): 바꿀 일이 없으면 그대로 「Next」.
   3. 「Choose Start Menu Folder」(시작 메뉴 폴더): 그대로 「Install」. 설치 진행 막대가 지나갑니다.
   4. 마지막 화면: 체크 상자 둘 — 「Run AgentBoard」(지금 실행)와 「Create desktop shortcut」(바탕화면 바로 가기). **처음 설치라면 「Run AgentBoard」를 끄고** 「Finish」를 누릅니다. 바로 가기는 원하는 대로 둡니다.
   - 이유: 처음 실행할 때 [작업 루트](README.md#용어)가 정해지고 그 안에 파일이 생깁니다. 먼저 [02 §2](02-first-setup.md#2-작업-루트-정하기)로 작업 루트를 정해 두는 편이 깔끔합니다.
   - 확인: 시작 메뉴에 AgentBoard가 보입니다.
   - 이미 설치된 판이 있으면 「Already Installed」 화면이 하나 더 나옵니다(§4의 4).

3. [02 §2](02-first-setup.md#2-작업-루트-정하기)대로 작업 루트를 정한 뒤 시작 메뉴에서 AgentBoard를 실행합니다.
   - 확인: AgentBoard 창이 뜨고 `dispatcher` [탭](README.md#용어)이 보입니다. 나머지 확인은 [02 §3](02-first-setup.md#3-첫-실행)에서 합니다.

**작업 루트를 정하기 전에 실행해 버렸다면**: 앱이 `C:/workspace`를 작업 루트로 쓰고 `C:\workspace\.agentboard`와 `C:\workspace\MEMO.md`를 만들었습니다. 앱을 끄고 [02 §2](02-first-setup.md#2-작업-루트-정하기)대로 작업 루트를 고친 뒤 다시 실행합니다. `C:\workspace`에 생긴 그 두 개는 필요 없으면 지웁니다(그 폴더의 다른 파일은 건드리지 마세요).

## 4. 업데이트

1. 바뀐 점을 봅니다: 저장소의 [History.md](../../History.md).
2. 새 설치 파일을 [§2](#2-설치-파일-구하기)대로 구합니다.
3. AgentBoard를 끕니다. 창을 닫고, 실행 중인 에이전트가 있다고 물으면 `Y`를 누릅니다(`Enter`로는 닫히지 않습니다).
   - 앱이 켜진 채 설치 파일을 실행하면 마법사가 「AgentBoard is running! Click OK to kill it」을 띄웁니다. 「Cancel」을 누르고 앱 창에서 직접 끄는 편이 낫습니다. 직접 끄면 앱이 배치를 저장하고 창의 프로세스를 정리한 뒤 끝납니다.
   - 확인: 작업 표시줄에 AgentBoard가 없습니다.
4. 새 `…-setup.exe`를 실행합니다. 이미 설치돼 있으면 「Uninstall before installing」(기본 선택)과 「Do not uninstall」 중 고르는 화면이 나옵니다. 어느 쪽이든 설정 폴더와 작업 루트는 그대로 남습니다.
   - 기본 선택이면 옛 판 제거 화면이 한 번 뜹니다. 「Delete the application data」는 체크하지 않아도 됩니다. 이 상자가 지우는 곳(`%APPDATA%\com.agentboard.app`, `%LOCALAPPDATA%\com.agentboard.app`)은 AgentBoard 설정 폴더(`%APPDATA%\agentboard`)가 아닙니다.
   - 기본 선택으로 옛 판을 지우면 「로그인 시 자동 실행」 등록도 함께 지워집니다(설치 마법사 코드 기준). 아래 5에서 다시 켭니다.
5. AgentBoard를 실행합니다.
   - 확인: 창이 뜨고 쓰던 탭이 돌아옵니다.
   - 로그인 시 자동 실행을 쓰고 있었다면 [팔레트](README.md#용어)(`Alt+;`)를 엽니다. 「로그인 시 자동 실행 켜기 — 현재: 꺼짐」이 보이면 골라서 다시 켭니다.
6. 설치된 판을 확인합니다(`…-setup.exe`로 설치한 경우). 앱 화면에는 판 번호를 보여 주는 곳이 없습니다.

   ```powershell
   (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentBoard').DisplayVersion
   ```

   확인: 새 판 번호(예: `0.2.0`)가 나옵니다.

### 4.1 업데이트해도 바뀌지 않는 것

새 판을 깔아도 사용자가 가진 파일은 덮어쓰지 않습니다. 그래서 새 판의 기본값이 저절로 들어오지 않는 것이 있습니다.

- **역할 지시·[템플릿](README.md#용어) 사본**(`<작업 루트>\.agentboard\roles\*.md`, `templates\*.json`): 첫 실행 때 복사된 것을 계속 씁니다. 새 기본값을 쓰려면 앱을 끈 상태에서 그 파일을 지우고 다시 시작합니다. 직접 고친 내용이 있으면 먼저 옮겨 두세요. → [README 「설정 예」](../../README.md#설정-예-configjson)
- **저장된 배치**(`%APPDATA%\agentboard\workspace.json`): dispatcher 탭을 예전 모양으로 되살립니다. 새 판에서 dispatcher 옆에 생긴 창([할일](README.md#용어)·[메모](README.md#용어))을 붙이는 절차는 [README 「할일」](../../README.md#할일)·[「메모」](../../README.md#메모) 절에 있습니다.
- **config.json**: 그대로 둡니다.

## 5. 되돌리기

### 5.1 이전 판으로

1. 이전 판 설치 파일을 구합니다. 이전 판으로 빌드하려면 그 판의 커밋을 체크아웃한 뒤 [§2.1](#21-직접-빌드-기본)의 3·4를 합니다.
2. `<작업 루트>\.agentboard\config.json`을 다른 이름으로 복사해 둡니다.
3. 새 판에서 생긴 config.json 키를 지웁니다. config.json은 **모르는 키가 하나라도 있으면 파일 전체를 쓰지 않고** 기본값으로 시작합니다. 그러면 업무 탭이 역할 탭으로 뜨지 않습니다.
   - V0.2.0으로 돌아갈 때 지울 키: `memo`(메모 vi 편집).
   - 다른 판이면 그 판을 실행했을 때 상태 표시줄 `[설정 오류 N]`에 `config.json:줄:열 — JSON 오류: unknown field …`처럼 나오는 키를 지웁니다.
4. AgentBoard를 끄고 이전 판 `…-setup.exe`를 실행합니다. 「A newer version of AgentBoard is already installed!」 화면이 나오면 그대로 진행합니다(이전 판 설치는 막혀 있지 않습니다).
5. 확인: 실행 뒤 상태 표시줄에 `[설정 오류 N]`이 없습니다. 있으면 팔레트 「설정 오류 보기」로 줄을 찾아 고친 뒤 「설정 다시 읽기」를 합니다.

역할 지시·템플릿 사본은 새 판의 것이 아니라 사용자가 가진 사본이므로 되돌릴 필요가 없습니다.

### 5.2 지우기

1. 로그인 시 자동 실행을 쓰고 있었다면 먼저 팔레트 「로그인 시 자동 실행 끄기」를 고릅니다.
   - 이유: 자동 실행은 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`의 `AgentBoard` 값입니다. `…-setup.exe`의 제거 프로그램은 이 값을 지우지만, `….msi`의 제거는 지우지 않습니다(Tauri 설치 파일 코드 기준).
   - 확인: 팔레트에 「로그인 시 자동 실행 켜기 — 현재: 꺼짐」이 보입니다.
2. AgentBoard를 끕니다.
3. Windows 「설정 → 앱 → 설치된 앱」에서 AgentBoard를 제거합니다.
   - 확인: 시작 메뉴에서 AgentBoard가 사라집니다.
4. 남은 데이터를 정리합니다. 제거 프로그램은 아래 폴더를 **지우지 않는다고 보세요.** 필요할 때만 직접 지웁니다. 무엇이 어디 있는지는 [02 §1](02-first-setup.md#1-무엇이-어디에-생기나).
   - `%APPDATA%\agentboard` — settings.json, 저장된 배치, 원격 접속 설정·토큰 등.
   - `<작업 루트>\.agentboard` — config.json, 템플릿, 역할 지시, 인박스 항목, 할일.
   - `<작업 루트>\MEMO.md`와 업무 폴더 — 사용자의 작업물입니다. 보통은 남겨 둡니다.

다시 설치하면 남겨 둔 폴더를 그대로 읽어 이어서 씁니다.
