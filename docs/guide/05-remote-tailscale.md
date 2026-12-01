[← 설명서 목차](README.md)

# 05. 원격 접속 — Tailscale로 다른 기기에서 쓰기

폰이나 다른 PC의 브라우저로 이 PC의 AgentBoard를 그대로 씁니다. 이 문서는 동작 원리, 한 번만 하는 설정, 매번 쓰는 법, 문제가 생겼을 때 볼 곳을 순서대로 설명합니다.

- 이 문서의 `<PC이름>.<tailnet>.ts.net`, `me@example.com`은 자리표시입니다. 자기 값으로 바꿔 읽으세요.
- 기술 참조(설정 키, 한도)는 저장소 `README.md`의 「원격 접속 (Tailscale)」 절에 있습니다.

## 1. 어떻게 동작하나

### 1.1 본체는 이 PC 하나

- 터미널, 에이전트, 인박스, 파일은 **이 PC에만** 있습니다. 다른 기기에는 아무것도 설치하지 않습니다.
- 다른 기기의 브라우저는 **화면만** 그립니다. 이 PC의 화면을 사진(픽셀)으로 보내는 방식이 아닙니다. 요청·응답, 알림, 터미널 출력 같은 **데이터**만 오가고, 화면은 브라우저가 이 PC와 같은 프런트 코드로 직접 그립니다.
  - **WebSocket**: 브라우저와 서버가 연결 하나를 열어 두고 양쪽에서 수시로 데이터를 보내는 방식. 이 데이터가 오가는 길입니다.
- **미러**: 모든 기기가 같은 화면 하나를 봅니다. 폰에서 탭을 바꾸면 이 PC 화면도 바뀌고, 그 반대도 같습니다.
- 터미널 크기(열·행)는 이 PC 창을 따릅니다. 폰은 그 크기에 맞춰 글꼴을 줄이고, 그래도 넘치면 가로로 스크롤합니다.

### 1.2 Tailscale — 내 기기끼리만 잇는 사설망

- **Tailscale**: 내 계정으로 로그인한 기기들을 하나의 사설망으로 잇는 프로그램입니다. 기기가 집·회사·카페 어디에 있든 인터넷만 되면 서로 닿습니다. 오가는 데이터는 암호화됩니다(WireGuard).
- **tailnet**: 그렇게 이어진 내 기기들의 망. 공개 인터넷에서는 보이지 않습니다.
- **MagicDNS**: tailnet 안의 기기를 이름으로 부르게 해 주는 기능. 이 PC 주소가 `<PC이름>.<tailnet>.ts.net`이 됩니다.

### 1.3 Serve — tailnet 주소를 이 PC 안쪽으로 넘겨 주는 문지기

- AgentBoard의 원격 서버는 `127.0.0.1:47615`에만 열립니다. `127.0.0.1`은 「이 PC 자신」이라는 주소라서 다른 기기는 여기에 직접 닿지 못합니다.
- **Tailscale Serve**: tailnet에서 `https://<PC이름>.<tailnet>.ts.net`으로 들어온 요청을 이 PC의 `http://127.0.0.1:47615`로 넘겨 줍니다.
  - https 인증서는 Tailscale이 자동으로 받습니다.
  - 넘길 때 **신원 헤더**를 붙입니다. 「이 요청은 tailnet의 어느 계정에서 왔다」는 꼬리표입니다(`Tailscale-User-Login`). 밖에서 같은 이름의 헤더를 넣어 보내면 Serve가 지웁니다([kb/1312](https://tailscale.com/kb/1312/serve)).
- 이 PC에서 보면 Serve의 연결은 `tailscaled.exe`(Tailscale 본체 프로세스)가 `127.0.0.1:47615`로 붙는 것으로 보입니다.

### 1.4 인증은 두 겹

1. **Tailscale 계정 확인**: 신원 헤더의 계정이 `remote.json`의 허용 목록(`allowedLogins`)에 있어야 합니다. 목록이 비어 있으면 모두 거부합니다.
2. **앱 토큰**: AgentBoard가 만든 긴 비밀번호입니다. 이 PC 화면에서만 볼 수 있습니다. 처음 접속할 때 한 번 넣으면(또는 QR을 찍으면) 브라우저에 로그인이 남습니다.

같은 PC에서 `http://127.0.0.1:47615`로 들어오는 시험 접속은 신원 헤더가 없으니 토큰만 확인합니다. 그 밖에 주소(Host)와 출처(Origin)도 검사해서, 다른 웹사이트가 내 브라우저를 이용해 몰래 붙는 것을 막습니다.

### 1.5 에이전트용 제어 서버는 따로

AgentBoard에는 에이전트가 쓰는 제어 서버(`/mcp`, `/hook`)가 따로 있습니다. 원격 서버와는 다른 포트, 다른 프로그램 경로라서 원격 접속으로는 닿지 않습니다. 원격으로는 사람이 쓰는 화면만 열립니다.

### 1.6 ngrok·Funnel을 쓰지 않는 이유

- **ngrok**, **Tailscale Funnel**은 이 PC를 **공개 인터넷 주소**로 엽니다. 주소만 알면 세상 누구나 문 앞까지 올 수 있고, 남는 방어는 토큰 하나뿐입니다.
- **Serve**는 tailnet 안의 내 기기만 닿습니다. 그 위에 계정 확인과 토큰이 더 있습니다.
- 그래서 Serve만 씁니다. 앱은 Funnel로 들어온 요청을 거부합니다. 그래도 `tailscale funnel`은 켜지 마세요.

### 1.7 그림: 구성

```mermaid
flowchart LR
    subgraph DEV["다른 기기 (Tailscale 로그인됨)"]
        P["폰 크롬"]
        Q["다른 PC 브라우저"]
    end
    subgraph TN["tailnet — 내 기기끼리만 (암호화)"]
        SV["Tailscale Serve<br/>https://PC이름.tailnet.ts.net<br/>인증서 자동 · 신원 헤더"]
    end
    subgraph PC["이 PC"]
        R["원격 서버<br/>127.0.0.1:47615<br/>(원격을 켰을 때만)"]
        A["AgentBoard 본체<br/>터미널 · 인박스 · 파일"]
        W["이 PC 창"]
        C["제어 서버 /mcp · /hook<br/>(에이전트용, 따로)"]
    end
    X["공개 인터넷"]
    P -->|"https · WebSocket"| SV
    Q -->|"https · WebSocket"| SV
    SV -->|"http 127.0.0.1:47615"| R
    R -->|"같은 본체 함수"| A
    W --> A
    C --- A
    X -.-|"열려 있지 않음"| SV
    R -.-|"닿는 길 없음"| C
```

### 1.8 그림: 접속 흐름

```mermaid
sequenceDiagram
    participant B as 폰 브라우저
    participant S as Tailscale Serve
    participant R as 원격 서버 (이 PC)
    participant U as 이 PC 화면
    U->>R: 팔레트 「원격 접속 켜기」 (이때 remote.json 을 읽음)
    B->>S: https://PC이름.tailnet.ts.net 열기
    S->>R: 요청 + 신원 헤더 (로그인 이름)
    R->>R: 주소(tsHost) · 계정(allowedLogins) 확인
    alt 허용되지 않음
        R-->>B: 403 「허용되지 않은 주소입니다 / 계정입니다」
    else 허용됨
        R-->>B: 로그인 화면
        Note over U,B: 이 PC 「원격 접속 정보」의 QR 을 폰으로 찍거나 토큰을 입력
        B->>R: 토큰
        R-->>B: 로그인 쿠키 (최대 30일)
        B->>R: WebSocket 연결
        R-->>B: 화면 데이터 · 알림 · 터미널 내용
        R-->>U: 상태 표시줄 「원격 1」
    end
```

## 2. 설정 (한 번만)

순서대로 하세요. 단계마다 「확인」으로 됐는지 봅니다.

### 2.1 이 PC에 Tailscale 설치·로그인

1. [tailscale.com/download](https://tailscale.com/download)에서 Windows 판을 받아 설치합니다.
2. 작업 표시줄 알림 영역의 Tailscale 아이콘에서 로그인합니다. 브라우저가 열리면 쓸 계정(예: 개인 Google 계정)을 고릅니다. 개인 용도는 무료 Personal 요금제로 됩니다.

   > 그림 자리: 05-tailscale-tray.png — 알림 영역의 Tailscale 메뉴(로그인 상태) (촬영 예정, 선택)
3. 확인: **새** PowerShell 창에서

   ```powershell
   tailscale status
   ```

   이 PC가 `100.`으로 시작하는 주소와 함께 보이면 됩니다.

### 2.2 폰에 Tailscale 설치·로그인

1. Play 스토어에서 Tailscale 앱을 설치합니다.
2. **이 PC와 같은 계정**으로 로그인합니다. 안드로이드가 VPN 연결을 허락할지 물으면 허락합니다.
3. 확인: 이 PC에서 `tailscale status`를 다시 실행해 폰이 목록에 보이는지 봅니다.

다른 PC에서 접속하려면 그 PC에도 같은 방법으로 Tailscale을 설치·로그인합니다(AgentBoard는 설치하지 않습니다 — §6 참고).

### 2.3 관리 콘솔에서 MagicDNS·HTTPS 켜기

1. [관리 콘솔 DNS 페이지](https://login.tailscale.com/admin/dns)를 엽니다.
2. **MagicDNS**가 켜져 있는지 봅니다. 새 tailnet은 보통 이미 켜져 있습니다.
3. **HTTPS Certificates**에서 「Enable HTTPS」를 누릅니다. 이것은 따로 켜야 합니다([kb/1153](https://tailscale.com/kb/1153/enabling-https)).

   > 그림 자리: 05-admin-dns.png — 관리 콘솔 DNS 페이지의 MagicDNS·HTTPS Certificates (촬영 예정)
   - 기기 이름이 공개 인증서 기록(**CT 로그**: 발급된 모든 https 인증서를 누구나 볼 수 있게 남기는 공개 장부)에 남습니다. 기기 이름에 민감한 내용이 있으면 먼저 바꾸세요.
4. 확인:

   ```powershell
   (tailscale status --json | ConvertFrom-Json).CertDomains
   ```

   `<PC이름>.<tailnet>.ts.net`이 나오면 됩니다. 이 값이 뒤에서 쓸 **tsHost**입니다.

### 2.4 Serve 켜기

1. 이 PC에서

   ```powershell
   tailscale serve --bg 47615
   ```

   - `--bg`: 뒤에서 계속 돌게 합니다. 재부팅 뒤에도 유지됩니다([kb/1242](https://tailscale.com/kb/1242/tailscale-serve)).
   - `47615`: AgentBoard 원격 서버 포트. `remote.json`의 `port`와 같아야 합니다.
2. 이런 출력이 나오면 됩니다.

   ```text
   Available within your tailnet:

   https://<PC이름>.<tailnet>.ts.net/
   |-- proxy http://127.0.0.1:47615

   Serve started and running in the background.
   To disable the proxy, run: tailscale serve --https=443 off
   ```

3. 확인:

   ```powershell
   tailscale serve status
   ```

   같은 주소와 `(tailnet only)`가 보이면 됩니다. `tailnet only`는 공개 인터넷에는 열리지 않았다는 뜻입니다.

Serve는 AgentBoard 원격이 꺼져 있어도 켜 둬도 됩니다. 원격이 꺼져 있으면 넘겨 줄 곳이 없어 접속이 안 될 뿐입니다.

### 2.5 remote.json 쓰기

`%APPDATA%\agentboard\remote.json`에 접속 허락 설정을 적습니다.

1. 내 로그인 이름을 확인합니다. Tailscale에 로그인할 때 고른 계정입니다(Google 계정이면 그 메일 주소).

   ```powershell
   (tailscale status --json | ConvertFrom-Json).User.PSObject.Properties.Value.LoginName
   ```

2. 파일을 엽니다. 없으면 메모장이 새로 만들지 묻습니다.

   ```powershell
   notepad "$env:APPDATA\agentboard\remote.json"
   ```

3. 이렇게 적고 저장합니다.

   ```json
   {
     "port": 47615,
     "tsHost": "<PC이름>.<tailnet>.ts.net",
     "allowedLogins": ["me@example.com"]
   }
   ```

   - `tsHost`: §2.3에서 본 주소. `https://`, 포트, `/`를 붙이지 않습니다.
   - `allowedLogins`: 접속을 허락할 로그인 이름. 보통 내 것 하나만 둡니다.
   - 원격을 한 번 켜면 이 파일이 빈 값으로 저절로 생깁니다. 그 전에 직접 만들어 둬도 그대로 읽습니다.

⚠ AgentBoard는 **원격을 켤 때만** 이 파일을 읽습니다. 원격이 켜진 상태에서 고쳤으면 「원격 접속 끄기」 → 「원격 접속 켜기」를 해야 반영됩니다.

### 2.6 원격 켜고 첫 접속

1. 이 PC의 AgentBoard 팔레트에서 「원격 접속 켜기」를 고릅니다.
   - 확인: 알림 `원격 접속을 켰습니다 — http://127.0.0.1:47615`, 상태 표시줄 오른쪽에 `원격 켜짐`.

   > 그림 자리: 05-palette-remote.png — 이 PC 창 팔레트의 「원격 접속 켜기·정보·토큰 새로 만들기」 (촬영 예정)
2. 팔레트 「원격 접속 정보」를 엽니다.
   - 확인: `Tailscale 주소: https://<PC이름>.<tailnet>.ts.net`, `허용 계정: me@example.com`. 「비어 있음」이나 「없음」이 보이면 §2.5로 돌아갑니다.

   > 그림 자리: 05-remote-info.png — 「원격 접속 정보」 창, 토큰을 가린 상태 (촬영 예정)
3. 「원격 접속 정보」에서 토큰 「보기」를 누르면 토큰과 QR이 나옵니다.
4. 폰 카메라로 QR을 찍어 주소를 엽니다. 곧바로 로그인되고 이 PC와 같은 화면이 뜹니다.
   - QR 대신 폰 크롬에서 `https://<PC이름>.<tailnet>.ts.net`을 열고 토큰을 입력해도 됩니다(64자라 「복사」로 옮기는 편이 낫습니다).

   ![원격 접속 로그인 화면: 토큰 입력칸과 접속 단추](images/05-login.png)
   *그림: 토큰을 넣는 로그인 화면(폰 폭). QR로 열면 이 화면을 거치지 않고 바로 로그인됩니다.*
5. 확인: 이 PC 상태 표시줄이 `원격 1`로 바뀝니다. 마우스를 올리면 접속한 계정과 시각이 보입니다.

> Serve를 켠 직후 첫 https 접속이 연결 실패로 끝나고, 바로 다시 열면 정상인 경우가 있었습니다. 인증서를 처음 받는 동안이라 그런 것으로 **추정**합니다. 한 번 실패하면 잠시 뒤 다시 열어 보세요.

## 3. 쓰기 (매번)

### 3.1 켜기

- 원격은 **앱을 시작할 때 늘 꺼져 있습니다.** 쓸 때마다 팔레트 「원격 접속 켜기」.
- 원격을 끄거나, 토큰을 새로 만들거나, 앱을 다시 시작하면 접속한 기기의 로그인이 풀립니다. 그때는 「원격 접속 정보」의 QR을 다시 찍습니다.

### 3.2 접속

- 폰: 홈 화면 아이콘(아래) 또는 크롬에서 `https://<PC이름>.<tailnet>.ts.net`.
- 다른 PC: 그 PC 브라우저에서 같은 주소.
- 같은 PC에서 시험: `http://127.0.0.1:47615` (Tailscale 없이 토큰만).

### 3.3 앱처럼 쓰기

- **PWA**: 웹 페이지를 앱처럼 설치해 주소창 없이 여는 방식. AgentBoard 원격 화면은 이것을 지원합니다.
- 안드로이드 크롬: 메뉴 → 「홈 화면에 추가」. 아이콘으로 열면 전체 화면으로 뜹니다.

  > 그림 자리: 05-phone-home.png — 안드로이드 크롬 메뉴의 「홈 화면에 추가」 (촬영 예정, 선택)
- PC 크롬·엣지: 메뉴의 「앱으로 설치」 계열 항목(브라우저 판마다 이름과 위치가 조금 다릅니다).
- 앱처럼 쓰면 `Ctrl+W`·`Ctrl+T` 같은 브라우저 단축키에 덜 걸립니다.

### 3.4 원격에서 다르게 동작하는 것

- 문서·할일의 링크는 **그 기기의** 브라우저에서 열립니다.
- 인박스 「자료 저장」(`s`)은 경로 입력 대신 파일 선택 → 업로드입니다. 파일당 25MB까지.
- 원격에서 할 수 없는 것: 앱 종료, 로그인 시 자동 실행, 창 닫기, 원격 접속 켜기·끄기·정보·토큰. 팔레트에도 나오지 않습니다.
- 입력 잠금은 없습니다. 이 PC와 원격에서 같은 터미널에 동시에 치면 입력이 섞입니다. 원격에서 무언가 바꾸면 이 PC 상태 표시줄에 3초 동안 `원격 입력 중`이 보입니다.
- 연결이 끊기면 상태 표시줄에 `원격 연결 끊김 — 다시 연결 중`이 보이고 저절로 다시 붙습니다. 터미널 내용은 다시 받아 그립니다.

### 3.5 끄기

- 다 썼으면 이 PC 팔레트에서 「원격 접속 끄기」. 접속한 기기는 바로 끊기고, 원격 서버 포트도 닫힙니다.
- 확인: 상태 표시줄에서 `원격 켜짐`/`원격 N` 표시가 사라집니다.

## 4. 되돌리기

필요한 만큼만 하세요.

1. **원격 끄기**: 팔레트 「원격 접속 끄기」. 평소에는 이것으로 충분합니다.
2. **토큰 새로 만들기**: 팔레트 「원격 접속 토큰 새로 만들기」 → 확인창에서 `Y`(`Enter`로는 실행되지 않습니다). 옛 토큰과 모든 로그인이 무효가 되고, 접속 중인 기기는 끊깁니다. 토큰이 남에게 보였거나 QR 사진이 남았을 때 씁니다.
3. **Serve 끄기**:

   ```powershell
   tailscale serve --https=443 off
   tailscale serve status    # 확인: 아까의 주소가 더는 나오지 않음
   ```

   `tailscale serve reset`은 이 PC의 Serve 설정을 **전부** 지웁니다. AgentBoard 말고 다른 Serve 설정이 있으면 쓰지 마세요.
4. **허용 계정 빼기**: `remote.json`의 `allowedLogins`에서 지우고 원격을 껐다 켭니다.

## 5. 문제 해결

**`tailscale` 명령을 찾을 수 없다고 나온다**
- Tailscale을 설치하기 전에 열어 둔 PowerShell 창은 새 PATH를 모릅니다. 새 창을 여세요.
- 급하면 전체 경로로 실행합니다: `& "C:\Program Files\Tailscale\tailscale.exe" status`

**403 「허용되지 않은 주소입니다」**
- `remote.json`의 `tsHost`가 비었거나 접속한 주소와 다릅니다. §2.3의 CertDomains 값과 글자 그대로 같은지 봅니다.
- 원격을 켠 **뒤에** `remote.json`을 고쳤다면 반영되지 않았습니다. 원격을 껐다 켭니다. (실제로 겪은 경우: 켠 뒤 고쳐서 403 → 껐다 켜니 정상.)

**403 「허용되지 않은 계정입니다」**
- `allowedLogins`가 비었거나, 접속한 기기의 Tailscale 계정이 목록에 없습니다. §2.5의 LoginName 값을 넣고 원격을 껐다 켭니다.
- 태그 기기(tagged device: 사람 계정 대신 태그로 등록한 기기)는 신원 헤더가 없어 접속할 수 없습니다.

**주소가 아예 열리지 않는다 / 오류 화면**
- Serve를 막 켰다면 한 번 더 열어 봅니다(§2.6 끝의 메모).
- 폰 Tailscale 앱이 연결돼 있는지(VPN 켜짐) 봅니다. 이 PC `tailscale status`에 폰이 보여야 합니다.
- `tailscale serve status`에 주소와 `proxy http://127.0.0.1:47615`가 있는지 봅니다.
- AgentBoard 원격이 켜져 있는지 봅니다(상태 표시줄 `원격 켜짐`). 앱을 다시 시작했다면 원격은 꺼져 있습니다.

**원격 켜기가 실패한다**
- `포트 47615를 열 수 없습니다`: 다른 프로그램이 그 포트를 쓰고 있습니다. `remote.json`의 `port`를 바꾸고, Serve도 같은 포트로 다시 겁니다(`tailscale serve --https=443 off` → `tailscale serve --bg <새 포트>`).
- `remote.json:줄:열 — …`: JSON 문법 오류입니다. 따옴표·쉼표를 확인합니다. `tsHost`에 `https://`나 `/`가 들어가도 거부됩니다.

**상태 표시줄 `원격 연결 끊김 — 다시 연결 중`이 계속된다**
- 이 PC에서 원격을 껐거나 앱이 다시 시작됐습니다. 원격을 켜고 다시 로그인합니다.
- 동시에 접속한 브라우저 탭·기기가 8개를 넘었습니다. 안 쓰는 탭을 닫습니다.
- 로그인이 풀렸으면 로그인 화면으로 바뀝니다. QR을 다시 찍습니다.

**연결이 자주 끊긴다**
- 2026-12-01 실제 연결에서 Tailscale Serve를 거친 WebSocket이 6분 넘게 같은 연결로 끊김 없이 유지되는 것을 확인했습니다. 오래 켜 둘 때와 폰 잠금 뒤 다시 붙는 모습은 실사용으로 확인 중입니다.
- 끊겨도 저절로 다시 붙습니다(§3.4). 계속 끊기면 위 「다시 연결 중이 계속된다」 항목을 봅니다.

**QR 대신 안내 문구가 나온다**
- `tsHost`가 비어 있습니다. 폰은 `127.0.0.1`에 닿을 수 없어서 QR을 만들지 않습니다. §2.5를 채우고 원격을 껐다 켭니다.

## 6. 자주 묻는 것

**다른 PC에 AgentBoard를 설치해서 이 PC에 붙을 수 있나요?**
지금은 안 됩니다. 설치한 AgentBoard 앱은 늘 **자기 PC가 본체**입니다. 원격 연결은 브라우저에서 열었을 때만 씁니다(앱 창이 아닐 때만 원격 모드). 다른 PC에서는 브라우저로 접속하고 「앱으로 설치」를 하면 앱처럼 쓸 수 있습니다(§3.3).

**폰 전용 화면이 있나요?**
아직 없습니다. 지금은 이 PC와 같은 화면을 폰 폭에 맞춰 보여 줍니다. 배치(그룹·탭·창 비율)도 이 PC와 같아서 창이 좁게 보이고, 터미널은 글꼴을 줄이고 가로로 스크롤합니다.

![폰 폭(390px)에서 본 원격 화면: 이 PC와 같은 배치가 좁게 보인다](images/05-phone-view.png)
*그림: 폰 폭에서 본 원격 화면(예시 환경). 이 PC 화면과 같은 배치입니다.*

**이 PC가 꺼지거나 잠자기에 들어가면요?**
접속할 수 없습니다. 이 PC가 켜져 있고, Tailscale이 연결돼 있고, AgentBoard 원격이 켜져 있어야 합니다.

**회사 밖(집·이동 중)에서도 되나요?**
두 기기 모두 인터넷에 연결돼 있고 Tailscale이 켜져 있으면 됩니다. 다만 회사 네트워크나 보안 정책이 Tailscale을 막거나 금지할 수 있으니 먼저 확인하세요.

**돈이 드나요?**
개인 용도는 Tailscale 무료 Personal 요금제로 됩니다.

## 7. 보안 주의

- **`tailscale funnel`은 쓰지 마세요.** 공개 인터넷에 열립니다(앱은 Funnel 요청을 거부하지만, 열지 않는 것이 먼저입니다).
- 허용 계정은 최소로 두고, 토큰은 남에게 주지 말고, 안 쓸 때는 원격을 끄세요.
- QR 스캐너 앱이 읽은 주소(토큰 포함)를 기록에 남길 수 있습니다. 걱정되면 로그인한 뒤 「원격 접속 토큰 새로 만들기」를 하세요. 토큰은 주소의 `#` 뒤에 있어 서버로 가지 않고, 로그인 화면이 곧바로 주소창에서 지웁니다.
- HTTPS를 켜면 기기 이름이 공개 인증서 기록(CT 로그)에 남습니다. 기기 이름에 민감한 내용을 넣지 마세요.
- 공용 PC에서 접속하지 마세요.
- 터미널 내용이 이 PC 밖의 기기로 나갑니다. **회사 보안 정책**에서 허용되는지 확인하세요.
- 원격 서버는 `127.0.0.1`에만 열리고(`0.0.0.0`·사내망 주소에 열지 않음), 에이전트용 제어 서버와 섞이지 않습니다. 같은 PC에서 `127.0.0.1`로 접속해도 토큰이 필요합니다. 토큰은 `%APPDATA%\agentboard\remote-token`에 있습니다.

## 참고

- Tailscale Serve와 신원 헤더: https://tailscale.com/kb/1312/serve
- `tailscale serve` 명령: https://tailscale.com/kb/1242/tailscale-serve
- HTTPS 켜기: https://tailscale.com/kb/1153/enabling-https
- 이 문서의 명령 출력은 Windows Tailscale 1.104.7에서 확인했습니다.
