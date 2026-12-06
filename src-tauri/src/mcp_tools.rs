//! MCP tools of the control server (spec §4): definitions, the per-role permission table and
//! dispatch. `control.rs` authenticates the caller and turns `call`'s `Err` into an MCP
//! `isError: true` result whose text is the (Korean) message.
//!
//! Adding a tool (Tasks 6·8·9·11·12): give it a `ToolDef` in [`implemented`] (its roles come
//! from [`PERMISSIONS`], so a tool missing there is never listed) and an arm in [`call`]. A
//! tool body may take `ws` / `loaded` briefly and must go through `launcher::execute` for any
//! model change (R13); it runs on a blocking thread, never inside the async runtime.

use crate::config::{self, ConfigEdit, TabSpec};
use crate::control::Caller;
use crate::inbox::{self, AskChange, AskKind, ItemState, NewItem};
use crate::issues;
use crate::launcher;
use crate::roles::Role;
use crate::workspace::{valid_team_id, PaneId, WsCommand, TEAM_ID_MAX};
use crate::AppState;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use Role::{Dispatcher as D, Handover as H, Lead as L, Manager as M, Member as Mb};

/// Spec §4 permission table (+ `create_manager_tab`): tool → roles allowed to call it.
/// Per-item ownership ("담당 Manager", "자기 팀원") is checked inside the tool.
pub const PERMISSIONS: &[(&str, &[Role])] = &[
    ("inbox_post", &[M]),
    ("inbox_note", &[M]),
    ("inbox_propose_close", &[M]),
    ("inbox_ask", &[M]),
    ("inbox_list", &[D, H, M, L, Mb]),
    ("issue_create", &[M]),
    ("hire_lead", &[M]),
    ("hire_member", &[L]),
    ("dismiss", &[M, L]),
    ("dismiss_team", &[M, L]),
    ("list_team", &[M, L]),
    ("handoff_done", &[M, D, H]),
    ("create_manager_tab", &[D]),
    ("close_manager_tab", &[D]),
    ("need_user", &[D, H, M, L, Mb]),
    ("env_status", &[D, H, M, L, Mb]),
    ("env_skip", &[D]),
    ("env_set_source", &[D]),
    ("config_reload", &[D]),
    ("focus_set", &[D]),
    ("focus_status", &[D]),
    ("todo_add", &[D]),
    ("todo_start", &[D]),
    ("todo_done", &[D]),
    ("todo_move", &[D]),
    ("todo_hold", &[D]),
    ("todo_resume", &[D]),
    ("todo_remove", &[D]),
    ("todo_clear", &[D]),
    ("todo_list", &[D]),
    ("inbox_delete", &[D]),
    ("inbox_confirm_done", &[D]),
];

/// Whether `role` may call `tool` (per [`PERMISSIONS`]; unknown tools: no).
pub fn allowed(tool: &str, role: Role) -> bool {
    PERMISSIONS.iter().any(|(n, roles)| *n == tool && roles.contains(&role))
}

/// One MCP tool as listed by `tools/list`.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    /// JSON Schema of `arguments` (`{"type":"object",…}`).
    pub input_schema: Value,
}

impl ToolDef {
    /// MCP wire shape: `{"name","description","inputSchema"}`.
    pub fn to_json(&self) -> Value {
        json!({ "name": self.name, "description": self.description, "inputSchema": self.input_schema })
    }
}

/// Every tool that has an implementation (whatever the caller's role).
fn implemented() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "inbox_post",
            description: "검토 결과를 사용자 인박스에 새 항목으로 올립니다(담당 = 호출한 Manager의 탭). 사용자의 답·승인이 필요하면 ask(한 줄)를 채웁니다 — 탭에 「결정 N」과 ⚠. 반환: 항목 id.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "항목 제목" },
                    "check": { "type": "array", "items": { "type": "string" }, "description": "사용자가 확인할 것" },
                    "risk": { "type": "array", "items": { "type": "string" }, "description": "리스크 포인트" },
                    "source": { "type": "string", "description": "출처(슬랙 채널·메일 제목, 시각)" },
                    "refs": { "type": "array", "items": { "type": "string" }, "description": "참고 경로·링크(선택)" },
                    "ask": { "type": "string", "description": ASK_DESC },
                    "ask_kind": { "type": "string", "enum": ["question", "approval"], "description": ASK_KIND_DESC }
                },
                "required": ["title", "check", "risk", "source"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "inbox_note",
            description: "자기 담당 인박스 항목의 타임라인에 진행 메모를 남깁니다.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "item": { "type": "string", "description": "항목 id" },
                    "text": { "type": "string", "description": "메모 내용" }
                },
                "required": ["item", "text"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "inbox_propose_close",
            description: "자기 담당 항목을 최종 의견과 함께 '종료 제안됨'으로 바꿉니다. 완료 확인은 사용자만 합니다.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "item": { "type": "string", "description": "항목 id" },
                    "final_opinion": { "type": "string", "description": "최종 의견" }
                },
                "required": ["item", "final_opinion"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "inbox_ask",
            description: "자기 담당 항목을 결정 대기로 표시하거나 바꿉니다(ask = 사용자의 답이 필요한 한 줄 질문, 또는 승인받을 것) — 탭에 「결정 N」과 ⚠. 답을 받으면 ask를 빈 글('')로 불러 끕니다. 종료 제안·사용자의 종료·「할일로」·삭제면 저절로 꺼집니다. 종료 제안된 항목에는 켤 수 없습니다.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "item": { "type": "string", "description": "항목 id" },
                    "ask": { "type": "string", "description": "한 줄 질문 또는 승인받을 것(최대 200자). 빈 글이면 끔" },
                    "ask_kind": { "type": "string", "enum": ["question", "approval"], "description": ASK_KIND_DESC }
                },
                "required": ["item", "ask"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "inbox_list",
            description: "인박스 항목을 조회합니다(Manager는 자기 담당, dispatcher는 전체). state를 주지 않으면 완료되지 않은 항목만 돌려줍니다.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "state": { "type": "string", "enum": ["new", "in_progress", "close_proposed", "done"], "description": "이 상태의 항목만" }
                },
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "issue_create",
            description: "자기 작업 폴더에 이슈 폴더(issues/<YYMMDD_요약>/{01.입수자료,03.산출물})를 만들고 issues/README.md 표에 한 줄(⏳ 진행)을 넣습니다. 항목을 주면 연결합니다. 반환: 이슈 id와 경로(input = 받은 자료 폴더, output = 산출물 폴더).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "item": { "type": "string", "description": "연결할 인박스 항목 id(선택, 자기 담당만)" },
                    "title": { "type": "string", "description": "이슈 제목(폴더 이름에 쓰임)" }
                },
                "required": ["title"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "hire_lead",
            description: "자기 탭에 팀을 만들고 팀 리드 창을 띄웁니다(팀 영역에 분할, 포커스는 바뀌지 않음). 먼저 팀 업무 문서(teams/<팀id>/brief.md)를 쓰고 그 경로를 넘기세요. 팀 수 제한은 없습니다. 이미 리드가 있는 팀이면 그 리드를 돌려줍니다.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "team": { "type": "string", "description": "팀 id: 영문 소문자·숫자·'-' 1~24자 (예: batch)" },
                    "brief_path": { "type": "string", "description": "팀 업무 문서 경로(이 탭 작업 폴더 기준 상대경로 또는 그 안의 절대경로)" },
                    "extra_prompt": { "type": "string", "description": "리드에게 줄 추가 지시(선택)" }
                },
                "required": ["team", "brief_path"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "hire_member",
            description: "자기 팀 영역에 팀원 창을 하나 추가합니다(팀당 상한 roles.member.maxPerTeam, 기본 4). 반환: 팀원의 세션 이름.",
            input_schema: json!({
                "type": "object",
                "properties": { "extra_prompt": { "type": "string", "description": "팀원에게 줄 추가 지시(선택)" } },
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "dismiss",
            description: "팀원 창 하나를 종료합니다. Manager는 자기 탭의 팀원, 팀 리드는 자기 팀원만. 리드는 dismiss_team으로 팀째 해산합니다.",
            input_schema: json!({
                "type": "object",
                "properties": { "agent": { "type": "string", "description": "팀원의 세션 이름(예: billing-batch-m1) 또는 창 id" } },
                "required": ["agent"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "dismiss_team",
            description: "Manager: 팀의 모든 창을 종료하고 팀 영역을 정리합니다. 팀 리드: 자기 팀원을 모두 종료합니다(리드는 남음).",
            input_schema: json!({
                "type": "object",
                "properties": { "team": { "type": "string", "description": "팀 id" } },
                "required": ["team"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "list_team",
            description: "이 탭에 있는 팀들(또는 지정한 한 팀)의 구성과 각 창의 상태를 돌려줍니다. 팀 리드는 자기 팀만 봅니다.",
            input_schema: json!({
                "type": "object",
                "properties": { "team": { "type": "string", "description": "팀 id. 생략하면 탭의 모든 팀" } },
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "handoff_done",
            description: "야간 정리에서 진행 내역 저장·보고를 마쳤다고 앱에 알립니다. 여러 번 불러도 한 번으로 칩니다. 야간 정리 중이 아니면 아무 일도 하지 않습니다.",
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        ToolDef {
            name: "create_manager_tab",
            description: "새 상시업무 탭과 Manager를 만들고 config.json의 tabs에 role manager로 추가합니다. 탭은 defaultGroup(없으면 포커스가 아닌 그룹)에 열리며 포커스·활성 탭은 바뀌지 않습니다. 폴더(dir)는 미리 있어야 합니다 — 없으면 만들지 사용자에게 먼저 확인하세요.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "탭 이름(= Manager 세션 이름), 중복·'dispatcher' 불가" },
                    "dir": { "type": "string", "description": "작업 폴더, workspaceRoot 기준 상대경로" },
                    "template": { "type": "string", "description": "템플릿 이름(선택, 기본 manager — 없으면 defaultTemplate)" }
                },
                "required": ["name", "dir"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "close_manager_tab",
            description: "사용자가 요구할 때만 상시업무(Manager) 탭을 닫습니다 — 창이 종료되고 config.json의 tabs에서 빠집니다. 작업 폴더·issues·teams와 완료된 인박스 항목은 남습니다. 끝나지 않은 인박스 항목이나 진행 중인 팀이 있으면 거부됩니다(이유와 정리 방법을 사용자에게 그대로 전하세요). handover·일반 탭은 닫지 않습니다.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "닫을 상시업무 탭 이름(= Manager 세션 이름)" }
                },
                "required": ["name"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "need_user",
            description: "사용자의 판단·결정이 필요할 때 호출합니다. 먼저 질문을 화면에 쓰고 이 도구를 부르면, 앱이 이 창의 탭에 ⚠ 표시와 사유를 띄웁니다(사용자가 이 창으로 오면 해제). 포커스는 옮기지 않습니다.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "reason": { "type": "string", "description": "한 줄 사유(최대 200자, 예: 배포 대상 서버 선택 필요)" }
                },
                "required": ["reason"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "env_status",
            description: "환경 점검 결과를 돌려줍니다: 항목마다 id, ok, detail(상태), why(필요 이유), missingFeatures(없으면 빠지는 기능), fix(설치·조치 방법), skipped, required, source. id: claude-version, git-bash, folder-trust:<탭>, 그리고 config.json envRequire의 사용자 정의 항목(기본 holla). 앱은 아무것도 설치하지 않습니다 — 설치·변경은 사용자 승인 후에만 하세요.",
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        ToolDef {
            name: "env_skip",
            description: "사용자가 '필요 없다'고 한 점검 항목을 config.json envSkip에 기록해 다시 묻지 않게 합니다(그 기능만 빠지고 앱은 계속 동작). required 항목은 건너뛸 수 없습니다.",
            input_schema: json!({
                "type": "object",
                "properties": { "item": { "type": "string", "description": "항목 id (env_status의 id)" } },
                "required": ["item"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "env_set_source",
            description: "사용자 정의 점검 항목(envRequire)의 설치 저장소 주소(source)를 config.json에 기록합니다. http(s) 주소만 됩니다. source가 비어 있으면 사용자에게 주소를 물어 이 도구로 기록한 뒤, 사용자 승인을 받아 설치하세요.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "item": { "type": "string", "description": "envRequire 항목 id (예: holla)" },
                    "url": { "type": "string", "description": "저장소 주소 (http:// 또는 https://)" }
                },
                "required": ["item", "url"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "config_reload",
            description: "config.json·templates·agents·keybindings를 다시 읽습니다. 앱과 다른 창은 재시작되지 않습니다. config에 있는데 열려 있지 않은 역할 탭(Manager·handover)을 새 세션으로 열고, 상시 창의 시작 프롬프트는 템플릿 값으로 바꿔 두며(다음 새 시작 때 적용), config에서 빠진 역할 탭은 닫지 않고 알려 줍니다. 결과: {added, keptMissing, promptsUpdated}. 설정 오류가 있으면 아무것도 바꾸지 않고 오류 줄(파일:줄:열)을 돌려줍니다 — 고친 뒤 다시 부르세요.",
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        ToolDef {
            name: "focus_status",
            description: "집중근무 모드를 돌려줍니다: {mode, since}. mode = normal(일반) | hold(전달 멈춤) | focus(집중근무), since = 모드 시작 시각(일반이면 null). 모드 중 규칙은 역할 지시의 집중근무 절을 따르세요.",
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        ToolDef {
            name: "focus_set",
            description: "사용자가 말로 요청했을 때만 집중근무 모드를 바꿉니다(팔레트와 같은 상태). mode = normal(해제) | hold(전달 멈춤) | focus(집중근무). 바뀌면 앱이 이 세션에 [AgentBoard] 알림을 보냅니다. 스스로 판단해 켜거나 끄지 마세요.",
            input_schema: json!({
                "type": "object",
                "properties": { "mode": { "type": "string", "enum": ["normal", "hold", "focus"] } },
                "required": ["mode"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "todo_add",
            description: "사용자가 말할 때만 할일을 대기로 추가합니다(목록 순서 = 우선순위). 담당 Manager에게 보내지 않고 인박스 항목 상태도 바꾸지 않습니다(타임라인에 등록만 기록). item을 주면 그 인박스 항목에 붙이고(담당이 owner와 같아야 함), 없으면 owner 이름으로 항목을 새로 만듭니다. top=true면 맨 위. 담당 상시업무 탭이 없으면 거부합니다. 반환: {todo, item, state:\"waiting\", position, total}.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "owner": { "type": "string", "description": "담당 상시업무 탭 이름(= Manager 세션 이름)" },
                    "title": { "type": "string", "description": "할일 제목(한 줄, 최대 200자)" },
                    "text": { "type": "string", "description": "지시(여러 줄 가능, 없으면 빈 문자열)" },
                    "item": { "type": "string", "description": "인박스 항목 id(선택)" },
                    "top": { "type": "boolean", "description": "맨 위에 넣기(선택)" }
                },
                "required": ["owner", "title", "text"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "todo_start",
            description: TODO_START_DESC.as_str(),
            input_schema: todo_id_schema(),
        },
        ToolDef {
            name: "todo_done",
            description: "사용자가 그 할일을 완료·종료라고 할 때만 할일을 완료로 바꿉니다(경과 고정). 대기·진행·보류 어디서든 완료하고 담당 Manager에게 「완료」 알림(마무리 정리, 항목 전체가 끝났으면 inbox_propose_close). 인박스 항목 상태는 바꾸지 않습니다. 반환: {todo, state:\"done\"}.",
            input_schema: todo_id_schema(),
        },
        ToolDef {
            name: "todo_move",
            description: "사용자가 말할 때만 할일 순서를 바꿉니다. position 1 = 맨 위(끝나지 않은 할일 기준, 넘으면 맨 아래). 진행 중인 할일을 맨 위로 올리면 담당 Manager에게 「먼저」 알림.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "todo": { "type": "string", "description": "할일 id" },
                    "position": { "type": "integer", "minimum": 1 }
                },
                "required": ["todo", "position"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "todo_hold",
            description: "사용자가 말할 때만 진행 중인 할일을 보류합니다(경과 시간이 멈춤, 담당 Manager에게 「보류」 알림). 대기 중인 할일은 보류하지 않습니다.",
            input_schema: todo_id_schema(),
        },
        ToolDef {
            name: "todo_resume",
            description: TODO_RESUME_DESC.as_str(),
            input_schema: todo_id_schema(),
        },
        ToolDef {
            name: "todo_remove",
            description: "사용자가 말할 때만 할일을 목록에서 뺍니다. 취소 알림은 진행·보류 중이던 할일만(담당 Manager에게 「취소」). 인박스 항목 상태는 바꾸지 않습니다.",
            input_schema: todo_id_schema(),
        },
        ToolDef {
            name: "todo_clear",
            description: "사용자에게 확인을 받은 뒤에만 할일 목록 전체를 비웁니다(완료 기록 포함). 취소 알림은 진행·보류 중이던 할일만(각 담당 Manager에게 「취소」). 반환: {removed, cancelled, warnings}.",
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        ToolDef {
            name: "todo_list",
            description: "할일 목록을 돌려줍니다: {version, todos}. 배열 순서 = 우선순위. state = waiting(대기)|active(진행)|held(보류)|done(완료), added = 등록, started = 시작(대기면 null), ended·heldMs·heldSince.",
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        },
        ToolDef {
            name: "inbox_delete",
            description: "사용자가 「삭제」라고 분명히 말할 때만 인박스 항목을 삭제합니다 — 기록이 완전히 지워지고 되돌릴 수 없습니다(종료와 다름: 종료는 완료로 남음). 상태와 상관없이 됩니다. 연결된 할일은 함께 빠지고, 끝나지 않은 항목이면 담당 Manager에게 「항목 삭제」 알림을 한 번 보냅니다. 이슈 폴더는 그대로. 반환: {deleted, cancelled, warnings}.",
            input_schema: json!({
                "type": "object",
                "properties": { "item": { "type": "string", "description": "인박스 항목 id" } },
                "required": ["item"],
                "additionalProperties": false
            }),
        },
        ToolDef {
            name: "inbox_confirm_done",
            description: "사용자가 그 항목을 종료하라고 이 창에서 말할 때만 씁니다(앱 인박스 「종료 (c)」와 같은 일). 종료 제안 전이어도 완료로 바뀝니다(완료된 항목은 거부). 그 항목의 끝나지 않은 할일도 완료됩니다. 집중근무 중 들어온 항목은 사용자 인박스에 보이지 않으니 이 도구로 받습니다. 바뀐 뒤 앱이 이 창에 「[AgentBoard] 인박스 종료 확인 …」 알림을 보내니 평소처럼 담당 Manager에게 전달합니다. 반환: {item, state, warning?}.",
            input_schema: json!({
                "type": "object",
                "properties": { "item": { "type": "string", "description": "인박스 항목 id" } },
                "required": ["item"],
                "additionalProperties": false
            }),
        },
    ]
}

/// `inbox_post`'s `ask` (결정 대기, 2026-12-04).
const ASK_DESC: &str = "사용자의 답이 필요한 한 줄 질문, 또는 승인받을 것(선택, 최대 200자). 채우면 결정 대기 — 탭에 「결정 N」과 ⚠. 답을 받으면 inbox_ask(item, '')로 끕니다";
/// `ask_kind` of `inbox_post` / `inbox_ask`.
const ASK_KIND_DESC: &str = "question(답·고를 것, 기본) 또는 approval(결과물 승인 요청). ask와 함께만";

/// 진행은 한 번에 하나 (contract §11.1), as [`crate::todo_ops::START_HOLDS_ACTIVE`] says.
fn one_active_rule() -> &'static str {
    if crate::todo_ops::START_HOLDS_ACTIVE {
        "진행은 한 번에 하나 — 다른 할일이 진행 중이면 그것을 먼저 보류합니다(그 담당 Manager에게 「보류」 알림, 반환 held = 보류한 할일 id)."
    } else {
        "진행은 한 번에 하나 — 다른 할일이 진행 중이면 거부합니다(「먼저 N번을 보류나 완료하세요」 — 그 안내를 사용자에게 그대로 전하세요)."
    }
}

/// `todo_start` / `todo_resume` descriptions: they follow the policies in `todo_ops`.
static TODO_START_DESC: LazyLock<String> = LazyLock::new(|| {
    let tell = if crate::todo_ops::START_NOTIFIES_MANAGER {
        "담당 Manager에게 [AgentBoard] 할일 메시지를 보냅니다 — 같은 지시를 따로 보내지 마세요(사용자가 덧붙인 조건만 전달). 담당 Manager 세션이 꺼져 있으면 거부합니다."
    } else {
        "앱은 담당 Manager에게 보내지 않습니다 — 사용자 지시로 직접 전달하세요."
    };
    format!(
        "사용자가 그 할일을 처리 시작·진행하라고 할 때만 부릅니다(예: 「6번 처리 시작」·「6번 진행」 — 번호는 제목 머리 번호, todo_list로 찾음). 대기 → 진행, 경과가 시작되고 인박스 항목은 진행 중이 됩니다. {} {tell} 대기 중인 할일만 시작합니다(보류는 todo_resume). 반환: {{todo, state:\"active\"}}.",
        one_active_rule()
    )
});
static TODO_RESUME_DESC: LazyLock<String> = LazyLock::new(|| {
    format!("사용자가 말할 때만 보류한 할일을 재개합니다(담당 Manager에게 「재개」 알림). {}", one_active_rule())
});

/// Arguments of `todo_start` / `todo_done` / `todo_hold` / `todo_resume` / `todo_remove`: the todo id.
fn todo_id_schema() -> Value {
    json!({
        "type": "object",
        "properties": { "todo": { "type": "string", "description": "할일 id" } },
        "required": ["todo"],
        "additionalProperties": false
    })
}

/// Tools `role` may use that are implemented, in definition order.
pub fn list(role: Role) -> Vec<ToolDef> {
    implemented().into_iter().filter(|t| allowed(t.name, role)).collect()
}

/// Run tool `name` for `caller`. `Ok` value: a string is sent as is, anything else as JSON text.
pub fn call(state: &AppState, caller: &Caller, name: &str, args: Value) -> Result<Value, String> {
    if !implemented().iter().any(|t| t.name == name) {
        return Err(format!("알 수 없는 도구입니다: {name}"));
    }
    if !allowed(name, caller.role) {
        return Err(format!("'{}' 역할은 {name} 도구를 쓸 수 없습니다", caller.role.as_str()));
    }
    let args = match args {
        Value::Null => json!({}),
        Value::Object(_) => args,
        _ => return Err("arguments는 객체여야 합니다".into()),
    };
    match name {
        "inbox_post" => inbox_post(state, caller, &args),
        "inbox_note" => {
            let text = req_str(&args, "text")?;
            cap_bytes("text", &text)?;
            state.inbox.note(caller, &req_str(&args, "item")?, &text)?;
            Ok(json!("메모를 기록했습니다."))
        }
        "inbox_propose_close" => {
            let opinion = req_str(&args, "final_opinion")?;
            cap_bytes("final_opinion", &opinion)?;
            let item = req_str(&args, "item")?;
            // the item's todos stay as they are: only the user ends a todo (contract §1)
            if let Some(q) = state.inbox.propose_close(caller, &item, &opinion)? {
                crate::attention::decision_answered(state, &caller.pane, &q);
            }
            Ok(json!("종료를 제안했습니다. 사용자가 확인하면 완료됩니다."))
        }
        "inbox_ask" => inbox_ask(state, caller, &args),
        "inbox_list" => {
            let filter = match opt_str(&args, "state")? {
                None => None,
                Some(s) => Some(ItemState::parse(&s).ok_or_else(|| format!("알 수 없는 상태입니다: {s}"))?),
            };
            Ok(json!(state.inbox.list_for(caller, filter)))
        }
        "issue_create" => issue_create(state, caller, &args),
        "list_team" => list_team(state, caller, &args),
        "handoff_done" => crate::nightly::handoff_done(state, caller),
        "hire_lead" => hire_lead(state, caller, &args),
        "hire_member" => hire_member(state, caller, &args),
        "dismiss" => dismiss(state, caller, &args),
        "dismiss_team" => dismiss_team(state, caller, &args),
        "create_manager_tab" => create_manager_tab(state, caller, &args),
        "close_manager_tab" => close_manager_tab(state, &args),
        "need_user" => crate::attention::need_user(state, caller, &args),
        "env_status" => Ok(json!({ "items": crate::envcheck::status(state) })),
        "env_skip" => env_skip(state, &args),
        "env_set_source" => env_set_source(state, &args),
        "config_reload" => config_reload(state),
        "focus_status" => serde_json::to_value(state.focus.status()).map_err(|e| e.to_string()),
        "focus_set" => {
            let m = req_str(&args, "mode")?;
            let mode = crate::focus::FocusMode::parse(&m)
                .ok_or_else(|| format!("mode는 normal(일반)·hold(전달 멈춤)·focus(집중근무) 중 하나여야 합니다: {m}"))?;
            serde_json::to_value(crate::focus::set(state, mode)?).map_err(|e| e.to_string())
        }
        "todo_add" => {
            let owner = req_str(&args, "owner")?;
            cap_chars("owner", &owner, NAME_MAX)?;
            let text = req_str(&args, "text")?;
            cap_bytes("text", &text)?;
            let item = opt_str(&args, "item")?;
            crate::todo_ops::add(
                state,
                &owner,
                &req_str(&args, "title")?,
                &text,
                item.as_deref(),
                opt_bool(&args, "top")?.unwrap_or(false),
            )
        }
        "todo_start" => {
            only_args(&args, &["todo"])?;
            crate::todo_ops::start(state, &req_str(&args, "todo")?)
        }
        "todo_done" => crate::todo_ops::done(state, &req_str(&args, "todo")?),
        "todo_move" => crate::todo_ops::move_to(state, &req_str(&args, "todo")?, req_position(&args, "position")?),
        "todo_hold" => crate::todo_ops::hold(state, &req_str(&args, "todo")?),
        "todo_resume" => crate::todo_ops::resume(state, &req_str(&args, "todo")?),
        "todo_remove" => crate::todo_ops::remove(state, &req_str(&args, "todo")?),
        "todo_clear" => crate::todo_ops::clear(state),
        "todo_list" => serde_json::to_value(state.todos.list()).map_err(|e| e.to_string()),
        "inbox_delete" => crate::todo_ops::delete_item(state, &req_str(&args, "item")?),
        "inbox_confirm_done" => {
            let id = req_str(&args, "item")?;
            let warning = crate::bridge::confirm_done(state, &id)?;
            let mut r = json!({"item": id, "state": "done"});
            if let Some(w) = warning {
                r["warning"] = json!(w);
            }
            Ok(r)
        }
        _ => Err(format!("알 수 없는 도구입니다: {name}")),
    }
}

/// Content caps of MCP inputs (characters, except `TEXT_MAX_BYTES`).
pub const TITLE_MAX: usize = 200;
pub const ENTRY_MAX: usize = 500;
pub const ENTRIES_MAX: usize = 20;
pub const TEXT_MAX_BYTES: usize = 8 * 1024;
/// Longest path / tab name argument (characters).
pub const PATH_MAX: usize = 1000;
pub const NAME_MAX: usize = 64;

fn cap_chars(key: &str, s: &str, max: usize) -> Result<(), String> {
    if s.chars().count() > max {
        return Err(format!("{key}이(가) 너무 깁니다(최대 {max}자)"));
    }
    Ok(())
}

fn cap_bytes(key: &str, s: &str) -> Result<(), String> {
    if s.len() > TEXT_MAX_BYTES {
        return Err(format!("{key}이(가) 너무 깁니다(최대 8KB)"));
    }
    Ok(())
}

/// Required array of strings: at most [`ENTRIES_MAX`] entries of at most [`ENTRY_MAX`] chars.
fn capped_list(args: &Value, key: &str, required: bool) -> Result<Vec<String>, String> {
    if required && matches!(args.get(key), None | Some(Value::Null)) {
        return Err(format!("{key}이(가) 필요합니다"));
    }
    let v = str_list(args, key)?;
    if v.len() > ENTRIES_MAX {
        return Err(format!("{key} 항목이 너무 많습니다(최대 {ENTRIES_MAX}개)"));
    }
    for e in &v {
        cap_chars(key, e, ENTRY_MAX)?;
    }
    Ok(v)
}

/// Owner tab's current workspace from `ws` (released before returning). A tab that no longer
/// exists is refused: stored issue paths are never trusted on their own.
pub fn tab_workspace(state: &AppState, tab: &str) -> Result<std::path::PathBuf, String> {
    let ws = state.ws.lock().unwrap();
    ws.tabs
        .get(tab)
        .map(|t| t.workspace.clone())
        .ok_or_else(|| "담당 탭이 없어 이슈 폴더를 확인할 수 없습니다".to_string())
}

/// Workspace of the inbox owner tab (by name, R29).
pub fn owner_workspace(state: &AppState, owner_name: &str) -> Result<std::path::PathBuf, String> {
    let ws = state.ws.lock().unwrap();
    ws.tabs
        .values()
        .find(|t| t.name == owner_name && t.role.is_some())
        .map(|t| t.workspace.clone())
        .ok_or_else(|| format!("담당 탭 '{owner_name}'이(가) 없어 이슈 폴더를 확인할 수 없습니다"))
}

fn opt_str(args: &Value, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("{key}은(는) 문자열이어야 합니다")),
    }
}

fn req_str(args: &Value, key: &str) -> Result<String, String> {
    opt_str(args, key)?.ok_or_else(|| format!("{key}이(가) 필요합니다"))
}

fn opt_bool(args: &Value, key: &str) -> Result<Option<bool>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("{key}은(는) true 또는 false여야 합니다")),
    }
}

/// Refuse an argument the tool does not take (its schema says `additionalProperties: false`)
/// where a removed one must not be silently ignored — `todo_start`'s old `notify` (2026-12-02).
fn only_args(args: &Value, keys: &[&str]) -> Result<(), String> {
    match args.as_object().and_then(|o| o.keys().find(|k| !keys.contains(&k.as_str()))) {
        Some(k) => Err(format!("알 수 없는 인자입니다: {k} — 받는 인자: {}", keys.join(", "))),
        None => Ok(()),
    }
}

/// A 1-based position (`todo_move`).
fn req_position(args: &Value, key: &str) -> Result<usize, String> {
    match args.get(key).and_then(Value::as_i64) {
        Some(n) if n >= 1 => Ok(n as usize),
        Some(_) => Err(format!("{key}은(는) 1 이상이어야 합니다")),
        None => Err(format!("{key}은(는) 1 이상의 정수여야 합니다")),
    }
}

/// Optional array of strings (missing / null → empty).
fn str_list(args: &Value, key: &str) -> Result<Vec<String>, String> {
    let bad = || format!("{key}은(는) 문자열 배열이어야 합니다");
    match args.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => a.iter().map(|v| v.as_str().map(str::to_string).ok_or_else(bad)).collect(),
        Some(_) => Err(bad()),
    }
}

/// Name and workspace of the caller's tab; `ws` is released before the inbox is used.
fn caller_tab(state: &AppState, caller: &Caller) -> Result<(String, std::path::PathBuf), String> {
    let ws = state.ws.lock().unwrap();
    let tab = ws.tabs.get(&caller.tab).ok_or("호출한 창의 탭을 찾을 수 없습니다")?;
    Ok((tab.name.clone(), tab.workspace.clone()))
}

/// Returns the new item's id as plain text.
fn inbox_post(state: &AppState, caller: &Caller, args: &Value) -> Result<Value, String> {
    let title = req_str(args, "title")?;
    cap_chars("title", &title, TITLE_MAX)?;
    let source = req_str(args, "source")?;
    cap_chars("source", &source, ENTRY_MAX)?;
    let ask = ask_arg(args)?;
    let question = ask.as_ref().map(|(q, _)| q.clone());
    let new = NewItem {
        title,
        check: capped_list(args, "check", true)?,
        risk: capped_list(args, "risk", true)?,
        source,
        refs: capped_list(args, "refs", false)?,
        ask,
    };
    let (id, created) = state.inbox.post_new(caller, new)?;
    if let (true, Some(q)) = (created, question) {
        // the reply stays the bare id; a ⚠ that cannot be shown is logged only
        if let Err(e) = crate::attention::decision_asked(state, &caller.pane, &q) {
            eprintln!("[agentboard] 인박스 항목 {id}의 ⚠를 띄우지 못했습니다 — {e}");
        }
    }
    Ok(json!(id))
}

/// `ask` / `ask_kind` of `inbox_post` and `inbox_ask` (결정 대기): the cleaned question
/// ([`inbox::clean_ask`]) and its kind (default question); `None` when `ask` is missing or
/// blank. `ask_kind` needs a non-blank `ask`.
fn ask_arg(args: &Value) -> Result<Option<(String, AskKind)>, String> {
    let raw = opt_str(args, "ask")?;
    if let Some(r) = &raw {
        cap_bytes("ask", r)?;
    }
    let kind = match opt_str(args, "ask_kind")? {
        None => None,
        Some(k) => {
            cap_chars("ask_kind", &k, NAME_MAX)?;
            Some(AskKind::parse(&k).ok_or_else(|| format!("ask_kind는 question(질문) 또는 approval(승인)이어야 합니다: {k}"))?)
        }
    };
    match (raw.as_deref().and_then(inbox::clean_ask), kind) {
        (None, Some(_)) => Err("ask_kind는 ask(한 줄 질문)와 함께만 씁니다".into()),
        (None, None) => Ok(None),
        (Some(q), k) => Ok(Some((q, k.unwrap_or(AskKind::Question)))),
    }
}

/// `inbox_ask(item, ask, ask_kind?)` (결정 대기): the owner Manager turns the item's ask on,
/// changes it or — with a blank `ask` — turns it off (the answer came). On or changed: the ⚠ on
/// the caller's pane (held in a focus mode); off: a ⚠ still held for it is dropped.
fn inbox_ask(state: &AppState, caller: &Caller, args: &Value) -> Result<Value, String> {
    let item = req_str(args, "item")?;
    req_str(args, "ask")?; // required; blank = off
    let ask = ask_arg(args)?;
    let asked = ask.clone();
    let reply = match state.inbox.set_ask(caller, &item, ask)? {
        AskChange::Set => {
            let (q, k) = asked.expect("set means an ask was given");
            let shown = match crate::attention::decision_asked(state, &caller.pane, &q) {
                Ok(true) => "탭에 「결정 N」과 ⚠가 표시됩니다.".to_string(),
                Ok(false) => "사용자가 집중근무(또는 전달 멈춤) 중이라 ⚠는 해제될 때 표시됩니다.".into(),
                Err(e) => format!("⚠를 띄우지 못했습니다 — {e} (결정 대기는 기록됨)."),
            };
            format!("결정 대기({})로 표시했습니다. {shown} 답을 받으면 inbox_ask(item, '')로 끄세요.", k.label())
        }
        AskChange::Unchanged => "이미 같은 결정 대기입니다(바뀐 것 없음).".into(),
        AskChange::Cleared(q) => {
            crate::attention::decision_answered(state, &caller.pane, &q);
            "결정 대기를 껐습니다.".into()
        }
        AskChange::NotSet => "결정 대기가 아닌 항목입니다(바뀐 것 없음).".into(),
    };
    Ok(json!(reply))
}

/// `{"issue": id, "path", "input", "output", "readme"}` — `input` / `output` are the issue's
/// received-material and output folders (`01.입수자료` / `03.산출물`, or `input` / `output` of an
/// old-layout issue); a new issue also gets its `issues/README.md` row (`readme`), and when only
/// that row failed the folder stays and `warning` says so. With `item`: the caller must own it,
/// and an item that already has an issue gets that issue back (a retried call makes no new
/// folder, no new row).
fn issue_create(state: &AppState, caller: &Caller, args: &Value) -> Result<Value, String> {
    let title = req_str(args, "title")?;
    if title.trim().is_empty() {
        return Err("title이(가) 비어 있습니다".into());
    }
    cap_chars("title", &title, TITLE_MAX)?;
    let reply = |id: &str, path: &std::path::Path| {
        let layout = issues::Layout::of(path);
        json!({ "issue": id, "path": path, "input": path.join(layout.input()), "output": path.join(layout.output()) })
    };
    let item = opt_str(args, "item")?;
    if let Some(item_id) = &item {
        let it = state.inbox.get(item_id).ok_or_else(|| format!("인박스 항목을 찾을 수 없습니다: {item_id}"))?;
        inbox::check_owner(caller, &it)?;
        if it.state == ItemState::Done {
            return Err(format!("완료된 항목입니다: {item_id}"));
        }
        if let Some(id) = &it.issue {
            // re-derived and validated from the tab's current workspace, never the stored path
            let path = issues::resolve(&tab_workspace(state, &caller.tab)?, id)?;
            return Ok(reply(id, &path));
        }
    }
    let (_, workspace) = caller_tab(state, caller)?;
    let (id, path) = issues::create(&workspace, &title, chrono::Local::now().date_naive())?;
    let mut out = reply(&id, &path);
    match issues::add_to_readme(&workspace, &id, &title) {
        Ok(readme) => out["readme"] = json!(readme),
        Err(e) => out["warning"] = json!(format!("이슈 폴더({id})는 만들었지만 issues/README.md 표에 넣지 못했습니다 — {e}")),
    }
    if let Some(item_id) = &item {
        state
            .inbox
            .link_issue(caller, item_id, &id, &path)
            .map_err(|e| format!("이슈 폴더({id})는 만들었지만 항목에 연결하지 못했습니다: {e}"))?;
    }
    Ok(out)
}

/// `{"tab": <tab name>, "teams": [{"team", "panes": [{"pane","name","role","sessionName","status"}]}]}`;
/// teams sorted by id, the lead first, then members by session name. A lead gets its own team
/// only (asking for another one is an error).
fn list_team(state: &AppState, caller: &Caller, args: &Value) -> Result<Value, String> {
    let mut filter = match args.get("team") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => return Err("team은 문자열이어야 합니다".into()),
    };
    if caller.role == Role::Lead {
        // a lead sees its own team only
        let own = caller.team.clone().ok_or("팀이 없는 리드입니다")?;
        if filter.as_ref().is_some_and(|f| *f != own) {
            return Err("팀 리드는 자기 팀만 볼 수 있습니다".into());
        }
        filter = Some(own);
    }
    let ws = state.ws.lock().unwrap();
    let tab = ws.tabs.get(&caller.tab).ok_or("호출한 창의 탭을 찾을 수 없습니다")?;
    let mut teams: BTreeMap<String, Vec<(u8, String, Value)>> = BTreeMap::new();
    for p in ws.panes.values().filter(|p| p.tab == caller.tab) {
        let Some(team) = &p.team else { continue };
        if filter.as_ref().map_or(false, |f| f != team) {
            continue;
        }
        let session = p.session_name.clone().unwrap_or_default();
        let rank = if p.role == Some(Role::Lead) { 0 } else { 1 };
        let entry = json!({
            "pane": p.id,
            "name": p.name,
            "role": p.role,
            "sessionName": p.session_name,
            "status": p.status,
        });
        teams.entry(team.clone()).or_default().push((rank, session, entry));
    }
    if let Some(f) = &filter {
        if !teams.contains_key(f) {
            return Err(format!("팀 '{f}'이(가) 이 탭에 없습니다"));
        }
    }
    let teams: Vec<Value> = teams
        .into_iter()
        .map(|(team, mut panes)| {
            panes.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
            json!({ "team": team, "panes": panes.into_iter().map(|p| p.2).collect::<Vec<_>>() })
        })
        .collect();
    Ok(json!({ "tab": tab.name, "teams": teams }))
}

// ───────────────────────── teams (Task 8) ─────────────────────────

/// `{"team","pane","sessionName","existing"}` of the lead of `team` in `tab`, if any.
fn lead_of(state: &AppState, tab: &str, team: &str) -> Option<Value> {
    let ws = state.ws.lock().unwrap();
    let p = ws.team_panes(tab, team).into_iter().find(|p| p.role == Some(Role::Lead))?;
    Some(json!({ "team": team, "pane": p.id, "sessionName": p.session_name, "existing": true }))
}

/// One line (a prompt is typed into the PTY; a newline would submit early) without control
/// characters (an ESC sequence or ^C would leave the paste and act as keystrokes — review #7):
/// line breaks and tabs become spaces, every other control character is dropped.
fn one_line(s: &str) -> String {
    s.split(['\r', '\n'])
        .map(|l| l.chars().filter_map(|c| if c == '\t' { Some(' ') } else if c.is_control() { None } else { Some(c) }).collect::<String>())
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Most characters of a pane's `note` (the sidebar's 「하는 일」 fallback).
pub const NOTE_MAX: usize = 200;

/// `s` as a note: control characters dropped, trimmed, at most [`NOTE_MAX`] characters.
fn note_of(s: &str) -> Option<String> {
    let t: String = s.chars().filter(|c| !c.is_control()).collect();
    let t: String = t.trim().chars().take(NOTE_MAX).collect();
    let t = t.trim_end();
    (!t.is_empty()).then(|| t.to_string())
}

/// A member's note: the first non-empty line of its hiring instruction.
fn first_line_note(extra: Option<&str>) -> Option<String> {
    extra?.lines().map(str::trim).find(|l| !l.is_empty()).and_then(note_of)
}

/// A lead's note: the first `# ` heading of its team brief (the first 64 KiB read; a BOM
/// dropped). None without one, or when the file cannot be read (the lead is hired anyway).
fn brief_title(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(path).ok()?.take(64 * 1024).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    text.lines().find_map(|l| l.strip_prefix("# ")).and_then(note_of)
}

fn with_extra(base: String, extra: Option<&str>) -> String {
    match extra.map(one_line).filter(|e| !e.is_empty()) {
        Some(e) => format!("{base} 추가 지시: {e}"),
        None => base,
    }
}

/// `brief_path` (relative to the tab workspace, or absolute) resolved and checked at use time:
/// it must be an existing file whose canonical path (junctions/symlinks resolved) lies inside
/// the canonical workspace. Returns `<workspace>/<path inside it>`.
pub fn resolve_brief(workspace: &Path, brief: &str) -> Result<PathBuf, String> {
    if brief.trim().is_empty() {
        return Err("brief_path가 비어 있습니다".into());
    }
    let given = Path::new(brief);
    let full = if given.is_absolute() { given.to_path_buf() } else { workspace.join(given) };
    let ws_real = std::fs::canonicalize(workspace).map_err(|_| "이 탭의 작업 폴더를 찾을 수 없습니다".to_string())?;
    let real = std::fs::canonicalize(&full).map_err(|_| format!("팀 업무 문서를 찾을 수 없습니다: {brief}"))?;
    let inside = real.strip_prefix(&ws_real).map_err(|_| format!("팀 업무 문서는 이 탭의 작업 폴더 안에 있어야 합니다: {brief}"))?;
    if !real.is_file() {
        return Err(format!("팀 업무 문서가 파일이 아닙니다: {brief}"));
    }
    Ok(workspace.join(inside))
}

/// `hire_lead(team, brief_path, extra_prompt?)` (Manager). Idempotent per (tab, team): a team
/// that already has a lead gets that lead back (`existing: true`), so a retry after a tool
/// timeout never makes a second one.
fn hire_lead(state: &AppState, caller: &Caller, args: &Value) -> Result<Value, String> {
    let team = req_str(args, "team")?;
    if !valid_team_id(&team) {
        return Err(format!("팀 id '{team}'이(가) 올바르지 않습니다 — 영문 소문자·숫자·'-'로 1~{TEAM_ID_MAX}자"));
    }
    let brief = req_str(args, "brief_path")?;
    cap_chars("brief_path", &brief, PATH_MAX)?;
    let extra = opt_str(args, "extra_prompt")?;
    if let Some(e) = &extra {
        cap_bytes("extra_prompt", e)?;
    }
    if let Some(v) = lead_of(state, &caller.tab, &team) {
        return Ok(v);
    }
    let (tab_name, workspace) = caller_tab(state, caller)?;
    let brief_path = resolve_brief(&workspace, &brief)?;
    let sname = crate::roles::session_name(&tab_name, Role::Lead, Some(&team), 0);
    let prompt = with_extra(
        format!(
            "당신은 팀 '{team}'의 팀 리드입니다(세션 이름 {sname}). 팀 업무 문서 {} 를 먼저 읽고 그 기준으로 일하세요. \
             팀원은 hire_member로 채용해 일을 나누고, 결과물을 검증한 뒤 Manager 세션 '{}'에게 보고하세요.",
            brief_path.display(),
            caller.session_name
        ),
        extra.as_deref(),
    );
    let note = brief_title(&brief_path);
    let cmd = WsCommand::AddTeamPane { tab: caller.tab.clone(), team: team.clone(), role: Role::Lead, prompt: Some(prompt), note };
    match launcher::execute(state, cmd) {
        Ok(_) => {
            let mut v = lead_of(state, &caller.tab, &team).ok_or("팀 리드 창을 만들지 못했습니다")?;
            v["existing"] = json!(false);
            v["briefPath"] = json!(brief_path);
            Ok(v)
        }
        // an identical concurrent call won the race
        Err(e) => lead_of(state, &caller.tab, &team).ok_or(e),
    }
}

/// `hire_member(extra_prompt?)` (Lead): a member of the caller's team.
/// `{"team","pane","sessionName"}`. Not idempotent (a retry hires another member, up to the cap).
fn hire_member(state: &AppState, caller: &Caller, args: &Value) -> Result<Value, String> {
    let team = caller.team.clone().ok_or("팀이 없는 리드입니다")?;
    let extra = opt_str(args, "extra_prompt")?;
    if let Some(e) = &extra {
        cap_bytes("extra_prompt", e)?;
    }
    let before: BTreeSet<PaneId> = state.ws.lock().unwrap().panes.keys().cloned().collect();
    let prompt = with_extra(
        format!(
            "당신은 팀 '{team}'의 팀원입니다. 팀 리드 세션 '{}'의 지시를 따르고, 결과는 팀 리드에게만 보고하세요.",
            caller.session_name
        ),
        extra.as_deref(),
    );
    let note = first_line_note(extra.as_deref());
    let cmd = WsCommand::AddTeamPane { tab: caller.tab.clone(), team: team.clone(), role: Role::Member, prompt: Some(prompt), note };
    launcher::execute(state, cmd)?;
    let ws = state.ws.lock().unwrap();
    let p = ws
        .team_panes(&caller.tab, &team)
        .into_iter()
        .filter(|p| p.role == Some(Role::Member) && !before.contains(&p.id))
        .last()
        .ok_or("팀원 창을 만들지 못했습니다")?;
    Ok(json!({ "team": team, "pane": p.id, "sessionName": p.session_name }))
}

/// `dismiss(agent)`: one member (session name or pane id) of the caller's tab. A Manager may
/// dismiss any member there; a lead only its own team's. Leads go with their team
/// (`dismiss_team`), so members are never left without one.
fn dismiss(state: &AppState, caller: &Caller, args: &Value) -> Result<Value, String> {
    let agent = req_str(args, "agent")?;
    let (pane, role, team) = {
        let ws = state.ws.lock().unwrap();
        let p = ws
            .panes
            .get(&agent)
            .or_else(|| ws.panes.values().find(|p| p.session_name.as_deref() == Some(agent.as_str())))
            .filter(|p| p.tab == caller.tab)
            .ok_or_else(|| format!("이 탭에서 '{agent}' 창을 찾을 수 없습니다(이미 해고되었을 수 있습니다)"))?;
        (p.id.clone(), p.role, p.team.clone())
    };
    match (caller.role, role) {
        (Role::Lead, Some(Role::Member)) if team == caller.team => {}
        (Role::Lead, _) => return Err("팀 리드는 자기 팀원만 해고할 수 있습니다".into()),
        (_, Some(Role::Member)) => {}
        (_, Some(Role::Lead)) => {
            return Err(format!("팀 리드는 따로 해고할 수 없습니다 — dismiss_team으로 팀 '{}'을(를) 해산하세요", team.unwrap_or_default()))
        }
        _ => return Err("팀 리드·팀원 창만 해고할 수 있습니다".into()),
    }
    launcher::execute(state, WsCommand::ClosePane { pane })?;
    Ok(json!(format!("'{agent}'을(를) 해고했습니다.")))
}

/// `dismiss_team(team)`: a Manager removes the whole team (all panes, its column, an emptied
/// team area); a lead lets all of its own members go and stays itself.
fn dismiss_team(state: &AppState, caller: &Caller, args: &Value) -> Result<Value, String> {
    let team = req_str(args, "team")?;
    if caller.role == Role::Lead {
        if caller.team.as_deref() != Some(team.as_str()) {
            return Err("팀 리드는 자기 팀의 팀원만 정리할 수 있습니다".into());
        }
        let members: Vec<PaneId> = {
            let ws = state.ws.lock().unwrap();
            ws.team_panes(&caller.tab, &team).into_iter().filter(|p| p.role == Some(Role::Member)).map(|p| p.id.clone()).collect()
        };
        let mut n = 0;
        for pane in members {
            // a member closed meanwhile (user / another call) is simply skipped
            if launcher::execute(state, WsCommand::ClosePane { pane }).is_ok() {
                n += 1;
            }
        }
        return Ok(json!(format!("팀 '{team}'의 팀원 {n}명을 해고했습니다. 팀 리드는 남습니다.")));
    }
    launcher::execute(state, WsCommand::RemoveTeam { tab: caller.tab.clone(), team: team.clone() })?;
    Ok(json!(format!("팀 '{team}'을(를) 해산했습니다.")))
}

// ───────────────────────── create_manager_tab (Task 8) ─────────────────────────

/// `create_manager_tab(name, dir, template?)` (Dispatcher): a new standing-task tab with its
/// Manager, opened in the background (R12) in `defaultGroup` (else the first group that is not
/// focused, else the focused one), and appended to config.json `tabs` (all other keys kept).
/// The folder must already exist — creating it is the user's decision. Steps: validate on a
/// copy of the model → write config.json (under `loaded` write) → apply; a failed apply puts
/// config.json back. A retry for the same name + dir returns the existing tab.
fn create_manager_tab(state: &AppState, _caller: &Caller, args: &Value) -> Result<Value, String> {
    let name = req_str(args, "name")?;
    let dir = req_str(args, "dir")?;
    let template = opt_str(args, "template")?;
    create_manager_tab_with(state, name, dir, template, false)
}

/// `close_manager_tab(name)` (Dispatcher, remove-tab spec RC2 / R1 a — the role prompt says
/// "only when the user asks"): the name's Manager tab goes through the same `CloseTab` path as
/// the UI, so decision c's refusal (unfinished inbox items, running teams) comes back word for
/// word and config.json loses the entry (R27). The handover tab closes only from the UI with a
/// Y/N (R3 a); plain and Dispatcher tabs are not standing tasks.
fn close_manager_tab(state: &AppState, args: &Value) -> Result<Value, String> {
    let name = req_str(args, "name")?;
    cap_chars("name", &name, NAME_MAX)?;
    let (tab, role) = {
        let ws = state.ws.lock().unwrap();
        let t = ws.tabs.values().find(|t| t.name == name).ok_or_else(|| format!("'{name}' 탭이 없습니다"))?;
        (t.id.clone(), t.role)
    };
    match role {
        Some(Role::Manager) => {}
        Some(Role::Handover) => {
            return Err(format!(
                "'{name}'은(는) handover 탭이라 close_manager_tab으로 닫지 않습니다 — 사용자가 그 탭에서 팔레트의 '현재 탭 닫기'(Y/N)로 닫습니다"
            ))
        }
        _ => return Err(format!("'{name}'은(는) 상시업무(Manager) 탭이 아닙니다 — close_manager_tab은 상시업무 탭만 닫습니다")),
    }
    launcher::execute(state, WsCommand::CloseTab { tab })?;
    Ok(Value::String(format!(
        "'{name}' 상시업무를 닫았습니다 — 작업 폴더·issues·teams와 완료된 인박스 항목은 남습니다(같은 이름·dir로 다시 만들면 이어집니다)"
    )))
}

/// The new-tab wizard's "Manager" choice (Task 12): the same checks and config.json entry as
/// `create_manager_tab`, but a user action — the tab opens in the focused group and takes the
/// focus (`CreateTab{group: None}`). Template: `manager` if present, else defaultTemplate (R2).
pub fn create_manager_tab_ui(state: &AppState, name: String, dir: String) -> Result<Value, String> {
    create_manager_tab_with(state, name, dir, None, true)
}

/// `focused`: place in the focused group and focus it (UI) instead of the background (MCP, R12).
fn create_manager_tab_with(state: &AppState, name: String, dir: String, template: Option<String>, focused: bool) -> Result<Value, String> {
    cap_chars("name", &name, NAME_MAX)?;
    cap_chars("dir", &dir, PATH_MAX)?;
    if dir.trim().is_empty() {
        return Err("상시업무 탭에는 전용 작업 폴더(dir)가 필요합니다".into());
    }
    // normalized parts only: an alias like `billing.` (Win32 strips the dot) or `a/../billing`
    // would record a second dir string for an existing folder
    if let Err(m) = crate::launcher::check_rel_dir(&dir) {
        return Err(format!("디렉토리 '{dir}': {m}"));
    }
    let (root, tpl, spec_template, default_group) = {
        let l = state.loaded.read().unwrap();
        let (tpl, spec_template) = match &template {
            Some(t) => (t.clone(), Some(t.clone())),
            None if l.templates.contains_key("manager") => ("manager".to_string(), Some("manager".to_string())),
            None => (l.config.default_template.clone(), None), // R2
        };
        (l.settings.workspace_root.clone(), tpl, spec_template, l.config.default_group.clone())
    };
    let reply = |id: &str, group: &str, existing: bool| {
        json!({ "tab": id, "name": name, "dir": dir, "template": tpl, "group": group, "existing": existing })
    };
    // a retried call (tool timeout) finds its tab already there
    {
        let ws = state.ws.lock().unwrap();
        if let Some(t) = ws.tabs.values().find(|t| t.name == name) {
            if t.role == Some(Role::Manager) && t.dir == dir {
                let g = ws.group_of_tab(&t.id).map(|g| ws.groups[g].name.clone()).unwrap_or_default();
                return Ok(reply(&t.id, &g, true));
            }
        }
    }
    let full = root.join(&dir);
    if !full.is_dir() {
        return Err(format!(
            "폴더 '{dir}'이(가) 없습니다 — 폴더를 만들지 사용자에게 먼저 확인하고, 사용자가 원하면 만든 뒤 다시 호출하세요"
        ));
    }
    let inside = match (std::fs::canonicalize(&root), std::fs::canonicalize(&full)) {
        (Ok(r), Ok(f)) => f.starts_with(&r) && f != r,
        _ => false,
    };
    if !inside {
        return Err(format!("폴더 '{dir}'이(가) workspaceRoot 밖을 가리킵니다"));
    }
    let (group, group_name) = {
        let ws = state.ws.lock().unwrap();
        let leaves = ws.group_layout.leaves();
        let by_name = default_group.and_then(|n| leaves.iter().find(|g| ws.groups[*g].name == n).cloned());
        let g = if focused {
            ws.focus.group_id.clone()
        } else {
            by_name
                .or_else(|| leaves.iter().find(|g| **g != ws.focus.group_id).cloned())
                .unwrap_or_else(|| ws.focus.group_id.clone())
        };
        let n = ws.groups[&g].name.clone();
        (g, n)
    };
    let cmd = WsCommand::CreateTab {
        name: name.clone(),
        dir: dir.clone(),
        template: Some(tpl.clone()),
        group: if focused { None } else { Some(group.clone()) },
        role: Some(Role::Manager),
    };
    // dry run: refuse before anything is written (name/dir rules, template, group)
    {
        let ws = state.ws.lock().unwrap();
        let l = state.loaded.read().unwrap();
        ws.clone().apply(cmd.clone(), &l)?;
    }
    let spec = TabSpec { name: name.clone(), dir: dir.clone(), template: spec_template, role: Some(Role::Manager) };
    let cfg_path = config::config_path(&root);
    // held through append → apply → rollback: no other config write can land in between, so
    // restoring the previous text undoes exactly this call's entry
    let _cfg = config::CONFIG_WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let (edit, pushed) = {
        let mut l = state.loaded.write().unwrap();
        let edit = config::append_config_tab(&cfg_path, &spec)?;
        let pushed = !l.config.tabs.iter().any(|t| t.name == spec.name);
        if pushed {
            l.config.tabs.push(spec.clone());
        }
        (edit, pushed)
    };
    if let Err(e) = launcher::execute(state, cmd) {
        let mut l = state.loaded.write().unwrap();
        if pushed {
            l.config.tabs.retain(|t| t.name != spec.name);
        }
        if let ConfigEdit::Written(prev) = &edit {
            if let Err(re) = config::restore_config_file(&cfg_path, prev.as_deref()) {
                return Err(format!("{e} (config.json을 되돌리지 못했습니다: {re} — 탭 '{name}' 항목을 직접 지우세요)"));
            }
        }
        return Err(e);
    }
    let id = {
        let ws = state.ws.lock().unwrap();
        ws.tabs.values().find(|t| t.name == name).map(|t| t.id.clone()).unwrap_or_default()
    };
    Ok(reply(&id, &group_name, false))
}

// ───────────────────────── config reload ─────────────────────────

/// `config_reload` (dispatcher): the palette's "설정 다시 읽기" (`launcher::reload_config`).
fn config_reload(state: &AppState) -> Result<Value, String> {
    match launcher::reload_config(state) {
        Ok(report) => serde_json::to_value(report).map_err(|e| e.to_string()),
        Err(lines) => Err(format!("설정을 다시 읽지 않았습니다(바뀐 것 없음):\n{}", lines.join("\n"))),
    }
}

// ───────────────────────── environment (Task 12) ─────────────────────────

/// Every id `env_skip` accepts right now (built-ins, folder-trust items, custom items).
fn known_env_ids(state: &AppState) -> Vec<String> {
    let mut ids: Vec<String> = config::ENV_BUILTIN_IDS.iter().map(|s| s.to_string()).collect();
    {
        let ws = state.ws.lock().unwrap();
        for t in ws.tabs.values() {
            if ws.standing_pane(&t.id).is_some() {
                ids.push(format!("{}{}", config::ENV_TRUST_PREFIX, t.name));
            }
        }
    }
    ids.extend(state.loaded.read().unwrap().config.env_require.iter().map(|e| e.id.clone()));
    ids
}

/// `env_skip(item)` (Dispatcher): record the item in config.json `envSkip` (other keys kept)
/// and in the loaded config. Required custom items are refused. Idempotent.
fn env_skip(state: &AppState, args: &Value) -> Result<Value, String> {
    let item = req_str(args, "item")?;
    cap_chars("item", &item, NAME_MAX + config::ENV_TRUST_PREFIX.len())?;
    let required = state.loaded.read().unwrap().config.env_require.iter().any(|e| e.id == item && e.required);
    if required {
        return Err(format!("'{item}'은(는) 필수 항목이라 건너뛸 수 없습니다 — 해결될 때까지 사용자에게 설치·조치를 안내하세요"));
    }
    if !known_env_ids(state).contains(&item) {
        return Err(format!("알 수 없는 점검 항목입니다: {item} — env_status의 id를 쓰세요"));
    }
    let root = state.loaded.read().unwrap().settings.workspace_root.clone();
    let _cfg = config::CONFIG_WRITE.lock().unwrap_or_else(|e| e.into_inner());
    {
        let mut l = state.loaded.write().unwrap();
        config::add_env_skip(&config::config_path(&root), &item)?;
        if !l.config.env_skip.contains(&item) {
            l.config.env_skip.push(item.clone());
        }
    }
    state.ui.env_changed();
    Ok(json!(format!("'{item}' 점검을 건너뛰도록 config.json envSkip에 기록했습니다. 이 항목의 기능만 빠지고 다시 묻지 않습니다.")))
}

/// `env_set_source(item, url)` (Dispatcher): the repository URL (http(s) only) of a custom
/// `envRequire` item, written to config.json (the default list is written out first when the
/// file has no `envRequire`) and to the loaded config.
fn env_set_source(state: &AppState, args: &Value) -> Result<Value, String> {
    let item = req_str(args, "item")?;
    let url = req_str(args, "url")?.trim().to_string();
    config::check_source_url(&url)?;
    let (root, defaults) = {
        let l = state.loaded.read().unwrap();
        if !l.config.env_require.iter().any(|e| e.id == item) {
            return Err(format!("'{item}'은(는) config.json envRequire의 사용자 정의 항목이 아닙니다"));
        }
        (l.settings.workspace_root.clone(), l.config.env_require.clone())
    };
    let _cfg = config::CONFIG_WRITE.lock().unwrap_or_else(|e| e.into_inner());
    {
        let mut l = state.loaded.write().unwrap();
        config::set_env_source(&config::config_path(&root), &item, &url, &defaults)?;
        if let Some(e) = l.config.env_require.iter_mut().find(|e| e.id == item) {
            e.source = Some(url.clone());
        }
    }
    state.ui.env_changed();
    Ok(json!(format!("'{item}'의 설치 저장소를 {url} 로 기록했습니다. 설치는 사용자 승인을 받은 뒤에 하세요.")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_table_matches_spec() {
        assert!(allowed("inbox_list", Role::Member));
        assert!(allowed("create_manager_tab", Role::Dispatcher));
        assert!(!allowed("create_manager_tab", Role::Manager));
        assert!(allowed("hire_member", Role::Lead) && !allowed("hire_member", Role::Manager));
        assert!(allowed("dismiss", Role::Lead) && !allowed("dismiss", Role::Member));
        assert!(!allowed("nope", Role::Dispatcher));
        // 결정 대기: the owner Manager's tool only
        assert!(allowed("inbox_ask", Role::Manager));
        for r in [Role::Dispatcher, Role::Handover, Role::Lead, Role::Member] {
            assert!(!allowed("inbox_ask", r), "{}", r.as_str());
        }
        // every implemented tool has a permission row
        for t in implemented() {
            assert!(PERMISSIONS.iter().any(|(n, _)| *n == t.name), "{}", t.name);
        }
    }

    #[test]
    fn list_filters_by_role() {
        let names = |r| list(r).into_iter().map(|t| t.name).collect::<Vec<_>>();
        assert_eq!(
            names(Role::Manager),
            [
                "inbox_post", "inbox_note", "inbox_propose_close", "inbox_ask", "inbox_list", "issue_create", "hire_lead",
                "dismiss", "dismiss_team", "list_team", "handoff_done", "need_user", "env_status"
            ]
        );
        assert_eq!(
            names(Role::Dispatcher),
            [
                "inbox_list", "handoff_done", "create_manager_tab", "close_manager_tab", "need_user", "env_status", "env_skip",
                "env_set_source", "config_reload", "focus_status", "focus_set", "todo_add", "todo_start", "todo_done",
                "todo_move", "todo_hold", "todo_resume", "todo_remove", "todo_clear", "todo_list", "inbox_delete",
                "inbox_confirm_done"
            ]
        );
        assert_eq!(names(Role::Lead), ["inbox_list", "hire_member", "dismiss", "dismiss_team", "list_team", "need_user", "env_status"]);
        assert_eq!(names(Role::Handover), ["inbox_list", "handoff_done", "need_user", "env_status"]);
        assert_eq!(names(Role::Member), ["inbox_list", "need_user", "env_status"]);
    }

    // ── team tools · create_manager_tab (Task 8) ──

    use crate::config::{ensure_dotdir, load_all};
    use crate::pty::{PtyManager, PtySink};
    use crate::workspace::{Effects, Workspace};
    use crate::{Snapshot, Ui};
    use std::sync::{mpsc, Arc};

    struct NullSink;
    impl PtySink for NullSink {
        fn output(&self, _: &str, _: u64, _: &[u8]) {}
        fn exited(&self, _: &str, _: u64, _: i32) {}
    }
    struct NullUi;
    impl Ui for NullUi {
        fn workspace_changed(&self, _: &Snapshot) {}
        fn drop_channel(&self, _: &str) {}
    }

    /// A Tauri-less AppState; effects are queued but never run (no process is started).
    struct Fx {
        state: AppState,
        root: PathBuf,
        appdata: PathBuf,
        _rx: mpsc::Receiver<Effects>,
        _keep: (tempfile::TempDir, tempfile::TempDir),
    }

    fn fx(config: &str) -> Fx {
        let root = tempfile::tempdir().unwrap();
        let appdata = tempfile::tempdir().unwrap();
        let s = json!({ "workspaceRoot": root.path().to_string_lossy() });
        std::fs::write(appdata.path().join("settings.json"), s.to_string()).unwrap();
        ensure_dotdir(root.path()).unwrap();
        std::fs::write(root.path().join(".agentboard/config.json"), config).unwrap();
        let loaded = load_all(appdata.path());
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let ws = Workspace::from_config(&loaded);
        for t in ws.tabs.values() {
            std::fs::create_dir_all(&t.workspace).unwrap();
        }
        let (tx, rx) = mpsc::channel();
        let pty = PtyManager::new_per_child_job(Arc::new(NullSink));
        let state = AppState::new(
            ws,
            loaded,
            pty,
            Arc::new(NullUi),
            tx,
            crate::persist::Saver::disabled(),
            Vec::new(),
            appdata.path().join("run"),
        );
        Fx { root: root.path().to_path_buf(), appdata: appdata.path().to_path_buf(), state, _rx: rx, _keep: (root, appdata) }
    }

    impl Fx {
        /// Caller of the pane with session name `s`.
        fn who(&self, s: &str) -> Caller {
            let ws = self.state.ws.lock().unwrap();
            let p = ws.panes.values().find(|p| p.session_name.as_deref() == Some(s)).unwrap_or_else(|| panic!("no session {s}"));
            let tab_name = ws.tabs[&p.tab].name.clone();
            Caller { pane: p.id.clone(), role: p.role.unwrap(), tab: p.tab.clone(), tab_name, team: p.team.clone(), session_name: s.into() }
        }
        fn call(&self, who: &str, tool: &str, args: Value) -> Result<Value, String> {
            call(&self.state, &self.who(who), tool, args)
        }
        fn sessions(&self) -> BTreeSet<String> {
            self.state.ws.lock().unwrap().panes.values().filter_map(|p| p.session_name.clone()).collect()
        }
        fn has(&self, s: &str) -> bool {
            self.sessions().contains(s)
        }
        fn brief(&self, rel: &str) {
            let p = self.root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "# brief\n").unwrap();
        }
        fn valid(&self) {
            let mut ws = self.state.ws.lock().unwrap().clone();
            assert_eq!(ws.normalize_and_validate(), Ok(()));
        }
        fn config_text(&self) -> String {
            std::fs::read_to_string(self.root.join(".agentboard/config.json")).unwrap()
        }
    }

    const TWO_MANAGERS: &str = r#"{"tabs":[{"name":"billing","role":"manager","dir":"billing"},{"name":"ops","role":"manager","dir":"ops"}]}"#;

    /// R29: renaming a Manager tab moves the owner of its inbox items in the same operation
    /// (config entry + items + model), so the renamed Manager keeps its items and nobody else
    /// gets them; closing a role tab orphans its items (owner unknown, dispatcher only) — only
    /// done ones since ④ decision c refuses to close a Manager tab with open items.
    #[test]
    fn rename_of_a_manager_tab_moves_its_inbox_items() {
        let f = fx(TWO_MANAGERS);
        let id = f.call("billing", "inbox_post", json!({"title":"정산","check":[],"risk":[],"source":"s"})).unwrap();
        let id = id.as_str().unwrap().to_string();
        f.call("dispatcher", "todo_add", json!({"owner": "billing", "title": "t", "text": "", "item": id})).unwrap();
        let b = f.who("billing").tab;
        crate::launcher::execute(&f.state, WsCommand::RenameTab { tab: b, name: "billing2".into() }).unwrap();
        assert_eq!(f.state.inbox.get(&id).unwrap().owner_name, "billing2");
        assert_eq!(f.state.todos.get("t1").unwrap().owner, "billing2", "its todos follow the name too");
        let v: Value = serde_json::from_str(&f.config_text()).unwrap();
        assert_eq!(v["tabs"][0]["name"], "billing2");
        // the live session keeps its name (R15) but owns the items through its tab
        f.call("billing", "inbox_note", json!({"item": id, "text": "확인"})).unwrap();
        assert_eq!(f.call("billing", "inbox_list", json!({})).unwrap().as_array().unwrap().len(), 1);
        assert!(f.call("ops", "inbox_note", json!({"item": id, "text": "x"})).is_err());
        // a refused rename changes neither config nor items
        let o = f.who("ops").tab;
        assert!(crate::launcher::execute(&f.state, WsCommand::RenameTab { tab: o.clone(), name: "billing2".into() }).is_err());
        assert_eq!(f.state.inbox.get(&id).unwrap().owner_name, "billing2");
        assert_eq!(f.state.todos.get("t1").unwrap().owner, "billing2");
        // closing the owner tab: refused while the item is open (④ decision c) …
        let b = f.who("billing").tab;
        let err = crate::launcher::execute(&f.state, WsCommand::CloseTab { tab: b.clone() }).unwrap_err();
        assert!(err.contains("끝나지 않은 인박스 항목 1개"), "{err}");
        // … and once it is done, the item stays, left to the dispatcher only
        f.call("billing", "inbox_propose_close", json!({"item": id, "final_opinion": "끝"})).unwrap();
        f.state.inbox.confirm_done(&id).unwrap();
        crate::launcher::execute(&f.state, WsCommand::CloseTab { tab: b }).unwrap();
        assert_eq!(f.call("ops", "inbox_list", json!({"state": "done"})).unwrap().as_array().unwrap().len(), 0);
        assert_eq!(f.call("dispatcher", "inbox_list", json!({"state": "done"})).unwrap().as_array().unwrap().len(), 1);
    }

    /// QA #16 (2단계): an item belongs to its Manager by tab name (R29), not by tab id. After a
    /// fresh start — workspace.json gone, tabs renumbered (here: config lists ops first) — the
    /// inbox read back from disk still belongs to the same Manager, and only to it.
    #[test]
    fn inbox_items_stay_with_the_manager_after_a_fresh_start() {
        let f = fx(TWO_MANAGERS);
        let id = f.call("billing", "inbox_post", json!({"title":"정산","check":[],"risk":[],"source":"s"})).unwrap();
        let id = id.as_str().unwrap().to_string();
        let old_tab = f.who("billing").tab;
        std::fs::write(
            f.root.join(".agentboard/config.json"),
            r#"{"tabs":[{"name":"ops","role":"manager","dir":"ops"},{"name":"billing","role":"manager","dir":"billing"}]}"#,
        )
        .unwrap();
        let loaded = load_all(&f.appdata);
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let (tx, _rx2) = mpsc::channel();
        let pty = PtyManager::new_per_child_job(Arc::new(NullSink));
        let state = AppState::new(
            Workspace::from_config(&loaded),
            loaded,
            pty,
            Arc::new(NullUi),
            tx,
            crate::persist::Saver::disabled(),
            Vec::new(),
            f.appdata.join("run"),
        );
        let who = |s: &str| {
            let ws = state.ws.lock().unwrap();
            let p = ws.panes.values().find(|p| p.session_name.as_deref() == Some(s)).unwrap();
            Caller { pane: p.id.clone(), role: p.role.unwrap(), tab: p.tab.clone(), tab_name: ws.tabs[&p.tab].name.clone(), team: None, session_name: s.into() }
        };
        assert_ne!(who("billing").tab, old_tab, "the tab ids were renumbered");
        let mine = call(&state, &who("billing"), "inbox_list", json!({})).unwrap();
        assert_eq!(mine.as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap()).collect::<Vec<_>>(), [id.as_str()]);
        assert!(call(&state, &who("ops"), "inbox_list", json!({})).unwrap().as_array().unwrap().is_empty());
        call(&state, &who("billing"), "inbox_note", json!({"item": id, "text": "이어서"})).unwrap();
        assert!(call(&state, &who("ops"), "inbox_note", json!({"item": id, "text": "x"})).is_err());
    }

    /// Review #7: an extra prompt typed into the new session's PTY carries no control
    /// characters (an ESC sequence such as end-of-paste or ^C would act as keystrokes).
    #[test]
    fn extra_prompt_loses_control_characters() {
        let p = with_extra("기본".into(), Some("a\x1b[201~b\x03c\r\nd\te"));
        assert_eq!(p, "기본 추가 지시: a[201~bc d e");
        assert!(!p.chars().any(char::is_control), "{p:?}");
        assert_eq!(with_extra("기본".into(), Some("\x1b\x03")), "기본");
    }

    /// Sidebar 「하는 일」 (plan 261204): a team pane keeps what it was hired for — a member the
    /// first line of its instruction, a lead its brief's first `# ` title — and workspace.json
    /// carries it.
    #[test]
    fn hired_panes_keep_a_note_of_their_job() {
        let f = fx(TWO_MANAGERS);
        let p = f.root.join("billing/teams/a/brief.md");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "\u{feff}메모 줄\n\n# 팀 a — 결제 오류 회신\n## 범위\n# 둘째 제목\n").unwrap();
        f.call("billing", "hire_lead", json!({"team":"a","brief_path":"teams/a/brief.md"})).unwrap();
        f.call("billing-a-lead", "hire_member", json!({"extra_prompt":"\n  회신 초안 작성 담당  \n둘째 줄은 빠짐"})).unwrap();
        f.call("billing-a-lead", "hire_member", json!({})).unwrap();
        f.brief("billing/teams/b/brief.md");
        std::fs::write(f.root.join("billing/teams/b/brief.md"), "제목 없음\n").unwrap();
        f.call("billing", "hire_lead", json!({"team":"b","brief_path":"teams/b/brief.md"})).unwrap();
        let ws = f.state.ws.lock().unwrap();
        let note = |s: &str| ws.panes.values().find(|p| p.session_name.as_deref() == Some(s)).unwrap().note.clone();
        assert_eq!(note("billing-a-lead").as_deref(), Some("팀 a — 결제 오류 회신"));
        assert_eq!(note("billing-a-m1").as_deref(), Some("회신 초안 작성 담당"));
        assert_eq!((note("billing-a-m2"), note("billing-b-lead"), note("billing")), (None, None, None));
        let v = serde_json::to_value(ws.panes.values().find(|p| p.session_name.as_deref() == Some("billing-a-m1")).unwrap()).unwrap();
        assert_eq!(v["note"], "회신 초안 작성 담당", "on the wire / in workspace.json");
        let none = serde_json::to_value(ws.panes.values().find(|p| p.session_name.as_deref() == Some("billing")).unwrap()).unwrap();
        assert!(none.get("note").is_none(), "absent when unset");
        drop(ws);
        assert_eq!(note_of(&"가".repeat(NOTE_MAX + 3)).unwrap().chars().count(), NOTE_MAX);
        assert_eq!(first_line_note(Some("a\x1b[2Jb")).as_deref(), Some("a[2Jb"));
    }

    #[test]
    fn handoff_done_only_for_standing_roles_and_harmless_outside_a_run() {
        let f = fx(TWO_MANAGERS);
        f.brief("billing/teams/a/brief.md");
        f.call("billing", "hire_lead", json!({"team":"a","brief_path":"teams/a/brief.md"})).unwrap();
        f.call("billing-a-lead", "hire_member", json!({})).unwrap();
        for who in ["billing-a-lead", "billing-a-m1"] {
            let e = f.call(who, "handoff_done", json!({})).unwrap_err();
            assert!(e.contains("handoff_done 도구를 쓸 수 없습니다"), "{who}: {e}");
        }
        for who in ["dispatcher", "billing", "ops", "billing"] {
            let r = f.call(who, "handoff_done", json!({})).unwrap();
            assert!(r.as_str().unwrap().contains("야간 정리 중이 아닙니다"), "{who}: {r}");
        }
        assert_eq!(f.state.nightly.phase(), crate::nightly::Phase::Idle, "no run started by the tool");
    }

    #[test]
    fn lead_can_only_dismiss_own_members() {
        let f = fx(TWO_MANAGERS);
        f.brief("billing/teams/a/brief.md");
        f.brief("billing/teams/b/brief.md");
        f.call("billing", "hire_lead", json!({"team":"a","brief_path":"teams/a/brief.md"})).unwrap();
        f.call("billing", "hire_lead", json!({"team":"b","brief_path":"teams/b/brief.md"})).unwrap();
        for _ in 0..2 {
            f.call("billing-a-lead", "hire_member", json!({})).unwrap();
        }
        let r = f.call("billing-b-lead", "hire_member", json!({"extra_prompt":"테스트 담당"})).unwrap();
        assert_eq!(r["sessionName"], "billing-b-m1", "{r}");
        assert!(f.has("billing-a-m2") && f.has("billing-b-m1"));
        {
            let ws = f.state.ws.lock().unwrap();
            let m = ws.panes.values().find(|p| p.session_name.as_deref() == Some("billing-b-m1")).unwrap();
            let prompt = m.prompt.as_deref().unwrap();
            assert!(prompt.contains("billing-b-lead") && prompt.contains("테스트 담당"), "{prompt}");
        }

        // a lead touches nothing outside its own members
        for (tool, args) in [
            ("dismiss", json!({"agent":"billing-b-m1"})),
            ("dismiss", json!({"agent":"billing-b-lead"})),
            ("dismiss", json!({"agent":"billing-a-lead"})),
            ("dismiss", json!({"agent":"billing"})),
            ("dismiss_team", json!({"team":"b"})),
        ] {
            let err = f.call("billing-a-lead", tool, args.clone()).unwrap_err();
            assert!(err.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)), "{tool} {args}: {err}");
        }
        assert!(f.has("billing-b-m1") && f.has("billing-b-lead"));
        // its own members: by session name or pane id
        f.call("billing-a-lead", "dismiss", json!({"agent":"billing-a-m1"})).unwrap();
        assert!(!f.has("billing-a-m1"));
        let m2 = f.who("billing-a-m2").pane;
        f.call("billing-a-lead", "dismiss", json!({"agent": m2})).unwrap();
        assert!(!f.has("billing-a-m2"));
        // a lead's dismiss_team on its own team lets the members go, the lead stays
        f.call("billing-a-lead", "hire_member", json!({})).unwrap();
        assert!(f.has("billing-a-m3"), "numbers are not reused: {:?}", f.sessions());
        f.call("billing-a-lead", "dismiss_team", json!({"team":"a"})).unwrap();
        assert!(f.has("billing-a-lead") && !f.has("billing-a-m3"));
        // list_team: a lead sees its own team only
        let v = f.call("billing-a-lead", "list_team", json!({})).unwrap();
        let teams: Vec<&str> = v["teams"].as_array().unwrap().iter().map(|t| t["team"].as_str().unwrap()).collect();
        assert_eq!(teams, ["a"]);
        assert!(f.call("billing-a-lead", "list_team", json!({"team":"b"})).is_err());
        let v = f.call("billing", "list_team", json!({})).unwrap();
        assert_eq!(v["teams"].as_array().unwrap().len(), 2, "{v}");

        // another tab's Manager cannot touch billing's teams
        assert!(f.call("ops", "dismiss", json!({"agent":"billing-b-m1"})).is_err());
        assert!(f.call("ops", "dismiss_team", json!({"team":"b"})).is_err());
        // the Manager: any member of its tab, never a lead alone, whole teams
        let err = f.call("billing", "dismiss", json!({"agent":"billing-b-lead"})).unwrap_err();
        assert!(err.contains("dismiss_team"), "{err}");
        f.call("billing", "dismiss", json!({"agent":"billing-b-m1"})).unwrap();
        assert!(!f.has("billing-b-m1"));
        f.call("billing", "dismiss_team", json!({"team":"b"})).unwrap();
        assert!(!f.has("billing-b-lead"));
        assert!(f.call("billing", "dismiss_team", json!({"team":"b"})).is_err());
        // members cannot dismiss at all
        f.call("billing-a-lead", "hire_member", json!({})).unwrap();
        assert!(f.call("billing-a-m4", "dismiss", json!({"agent":"billing-a-m4"})).is_err());
        f.valid();
    }

    #[test]
    fn brief_path_outside_tab_workspace_rejected() {
        let f = fx(TWO_MANAGERS);
        f.brief("billing/teams/a/brief.md");
        f.brief("other/brief.md");
        f.brief("ops/brief.md");
        std::fs::create_dir_all(f.root.join("billing/teams/empty")).unwrap();
        let outside_abs = f.root.join("other/brief.md").to_string_lossy().to_string();
        let mut bad = vec![
            json!("../other/brief.md"),
            json!("../ops/brief.md"),
            json!(outside_abs),
            json!(f.root.join(".agentboard/config.json").to_string_lossy()),
            json!("teams/a/missing.md"),
            json!("teams/empty"),
            json!(""),
            json!(3),
        ];
        // a junction inside the workspace pointing outside is refused too
        let link = f.root.join("billing").join("link"); // backslashes only: mklink reads "/x" as a switch
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(f.root.join("other"))
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if made {
            bad.push(json!("link/brief.md"));
        } else {
            eprintln!("mklink /J unavailable; junction case skipped");
        }
        for p in bad {
            let err = f.call("billing", "hire_lead", json!({"team":"a","brief_path":p})).unwrap_err();
            assert!(!err.is_empty(), "{p}");
            assert!(!f.has("billing-a-lead"), "{p} must be refused");
        }
        // inside the workspace: relative or absolute
        let r = f.call("billing", "hire_lead", json!({"team":"a","brief_path":"teams/a/brief.md"})).unwrap();
        assert_eq!((r["sessionName"].as_str(), r["existing"].as_bool()), (Some("billing-a-lead"), Some(false)), "{r}");
        let expect = f.root.join("billing").join("teams").join("a").join("brief.md").display().to_string();
        {
            let ws = f.state.ws.lock().unwrap();
            let lead = ws.panes.values().find(|p| p.session_name.as_deref() == Some("billing-a-lead")).unwrap();
            let prompt = lead.prompt.as_deref().unwrap();
            assert!(prompt.contains(&expect), "{prompt}");
            assert!(prompt.contains("billing"), "names the Manager session: {prompt}");
            assert!(!prompt.contains('\n'));
        }
        let abs = f.root.join("billing/teams/a/brief.md").to_string_lossy().to_string();
        f.call("billing", "hire_lead", json!({"team":"b","brief_path":abs})).unwrap();
        // a retried hire (e.g. after a timeout) returns the existing lead, never a second one
        let r = f.call("billing", "hire_lead", json!({"team":"a","brief_path":"teams/a/brief.md"})).unwrap();
        assert_eq!(r["existing"], true, "{r}");
        assert_eq!(f.sessions().iter().filter(|s| s.ends_with("-lead")).count(), 2);
        // bad team ids are refused before anything else
        assert!(f.call("billing", "hire_lead", json!({"team":"Bad Id","brief_path":"teams/a/brief.md"})).is_err());
        f.valid();
    }

    /// Win32 strips a trailing dot/space, so `billing.` would alias the existing `billing` folder
    /// under a second dir string; device names and non-normalized paths are refused as well.
    #[test]
    fn create_manager_tab_rejects_alias_and_reserved_dirs() {
        let cfg = r#"{"tabs": [{"name": "billing", "role": "manager", "dir": "billing"}]}
"#;
        let f = fx(cfg);
        std::fs::create_dir_all(f.root.join("billing")).unwrap();
        for dir in ["billing.", "billing ", "CON", "a/../billing", "./billing", "billing/"] {
            let err = f.call("dispatcher", "create_manager_tab", json!({"name": "ops", "dir": dir})).unwrap_err();
            assert!(err.contains(&format!("디렉토리 '{dir}'")), "{dir:?}: {err}");
            assert_eq!(f.config_text(), cfg, "{dir:?}");
        }
        assert!(!f.state.ws.lock().unwrap().tabs.values().any(|t| t.name == "ops"));
        f.valid();
    }

    #[test]
    fn create_manager_tab_persists_config_and_keeps_focus() {
        let cfg = r#"{
  "nightlyRefresh": "04:30",
  "tabs": [{"name": "billing", "role": "manager", "dir": "billing"}],
  "defaultGroup": "work",
  "groups": {"split": "horizontal", "children": [
    {"group": {"name": "control", "tabs": ["dispatcher"]}},
    {"group": {"name": "work", "tabs": ["billing"]}}]}
}
"#;
        let f = fx(cfg);
        let (focus, actives, last) = {
            let ws = f.state.ws.lock().unwrap();
            let actives: Vec<_> = ws.groups.values().map(|g| (g.id.clone(), g.active_tab_id.clone())).collect();
            (ws.focus.clone(), actives, ws.last_location.clone())
        };
        let tab_count = |name: &str| f.state.ws.lock().unwrap().tabs.values().filter(|t| t.name == name).count();

        // the folder must exist: creating it is the user's call
        let err = f.call("dispatcher", "create_manager_tab", json!({"name":"ops","dir":"ops"})).unwrap_err();
        assert!(err.contains("폴더") && err.contains("사용자"), "{err}");
        assert_eq!(tab_count("ops"), 0);
        assert_eq!(f.config_text(), cfg);
        std::fs::create_dir_all(f.root.join("ops")).unwrap();

        let r = f.call("dispatcher", "create_manager_tab", json!({"name":"ops","dir":"ops"})).unwrap();
        assert_eq!(r["name"], "ops", "{r}");
        {
            let ws = f.state.ws.lock().unwrap();
            let t = ws.tabs.values().find(|t| t.name == "ops").unwrap();
            assert_eq!(t.role, Some(Role::Manager));
            assert_eq!(t.workspace, f.root.join("ops"));
            let standing: Vec<_> = t.layout.leaves().into_iter().filter(|p| ws.panes[p].role == Some(Role::Manager)).collect();
            assert_eq!(ws.panes[&standing[0]].session_name.as_deref(), Some("ops"));
            // in defaultGroup "work", appended, in the background
            let work = ws.groups.values().find(|g| g.name == "work").unwrap();
            assert_eq!(work.tab_ids.last(), Some(&t.id));
            assert_eq!(ws.focus, focus);
            assert_eq!(ws.last_location, last);
            let now: Vec<_> = ws.groups.values().map(|g| (g.id.clone(), g.active_tab_id.clone())).collect();
            assert_eq!(now, actives, "no group's active tab changed");
        }
        f.valid();
        // config.json: the tab is appended, everything else kept (values and key order)
        let text = f.config_text();
        let v: Value = serde_json::from_str(&text).unwrap();
        // the shipped `manager` template (Task 13) is chosen and recorded
        assert_eq!(v["tabs"][1], json!({"name":"ops","dir":"ops","role":"manager","template":"manager"}), "{text}");
        assert_eq!(v["nightlyRefresh"], "04:30");
        assert_eq!(v["groups"]["children"][1]["group"]["tabs"], json!(["billing"]));
        let pos = |k: &str| text.find(k).unwrap();
        assert!(pos("nightlyRefresh") < pos("\"tabs\"") && pos("\"tabs\"") < pos("defaultGroup") && pos("defaultGroup") < pos("\"groups\""));
        assert!(f.state.loaded.read().unwrap().config.tabs.iter().any(|t| t.name == "ops" && t.role == Some(Role::Manager)));
        let reloaded = load_all(&f.appdata);
        assert!(reloaded.errors.is_empty(), "{:?}", reloaded.errors);
        assert!(reloaded.config.tabs.iter().any(|t| t.name == "ops" && t.role == Some(Role::Manager)));

        // a retried call returns the same tab, nothing is duplicated
        let r = f.call("dispatcher", "create_manager_tab", json!({"name":"ops","dir":"ops"})).unwrap();
        assert_eq!(r["existing"], true, "{r}");
        assert_eq!(tab_count("ops"), 1);
        assert_eq!(f.config_text(), text);

        // phase-1 name/dir rules; nothing written on refusal
        std::fs::create_dir_all(f.root.join("x")).unwrap();
        for args in [
            json!({"name":"dispatcher","dir":"x"}),
            json!({"name":"agentboard","dir":"x"}),
            json!({"name":"AgentBoard","dir":"x"}),
            json!({"name":"billing","dir":"x"}),
            json!({"name":"","dir":"x"}),
            json!({"name":"y","dir":"../out"}),
            json!({"name":"y","dir":f.root.join("x").to_string_lossy()}),
            json!({"name":"y","dir":""}),
            json!({"name":"y","dir":"x","template":"nope"}),
        ] {
            assert!(f.call("dispatcher", "create_manager_tab", args.clone()).is_err(), "{args}");
            assert_eq!(f.config_text(), text, "{args}");
        }
        assert_eq!(tab_count("y"), 0);
        // a renamed Manager keeps its session name: the old name is not free for a new Manager
        let b = f.who("billing").tab;
        crate::launcher::execute(&f.state, WsCommand::RenameTab { tab: b, name: "billing-old".into() }).unwrap();
        // R27: the rename itself is recorded in config.json
        let text = f.config_text();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["tabs"][0]["name"], "billing-old", "{text}");
        std::fs::create_dir_all(f.root.join("billing2")).unwrap();
        let err = f.call("dispatcher", "create_manager_tab", json!({"name":"billing","dir":"billing2"})).unwrap_err();
        assert!(err.contains("세션 이름"), "{err}");
        assert_eq!(f.config_text(), text, "nothing written");
        assert!(!f.state.loaded.read().unwrap().config.tabs.iter().any(|t| t.dir == "billing2"));
        f.valid();
        // control characters never reach a session name or a prompt
        assert!(f.call("dispatcher", "create_manager_tab", json!({"name":"a\nb","dir":"x"})).is_err());
        assert_eq!(f.config_text(), text);
        // only the dispatcher may create standing tabs
        assert!(f.call("billing", "create_manager_tab", json!({"name":"y","dir":"x"})).is_err());

        // one group only: the tab opens there, still without taking focus
        let f = fx(r#"{"tabs":[]}"#);
        std::fs::create_dir_all(f.root.join("solo-work")).unwrap();
        let here = |ws: &Workspace| (ws.focus.clone(), ws.groups[&ws.focus.group_id].active_tab_id.clone());
        let before = here(&f.state.ws.lock().unwrap());
        f.call("dispatcher", "create_manager_tab", json!({"name":"w","dir":"solo-work","template":"solo"})).unwrap();
        let ws = f.state.ws.lock().unwrap();
        assert_eq!(here(&ws), before);
        let v: Value = serde_json::from_str(&f.config_text()).unwrap();
        assert_eq!(v["tabs"][0], json!({"name":"w","dir":"solo-work","role":"manager","template":"solo"}));
    }

    // ── environment tools (Task 12) ──

    /// Cached probe results so `env_status` never runs real processes in tests.
    fn inject_probes(f: &Fx, checks: &[(&str, crate::envcheck::CheckOutcome)]) {
        f.state.env.set(crate::envcheck::ProbeResults {
            at: std::time::Instant::now(),
            claude: Ok("2.1.310 (Claude Code)".into()),
            git_bash: Err("Git for Windows(git)를 PATH에서 찾을 수 없습니다".into()),
            checks: checks.iter().map(|(c, o)| (c.to_string(), o.clone())).collect(),
        });
    }

    const ENV_CONFIG: &str = r#"{
  "nightlyRefresh": "04:30",
  "tabs": [{"name": "billing", "role": "manager", "dir": "billing"}],
  "envRequire": [
    {"id": "holla", "check": "holla slack version", "fix": "설치", "why": "슬랙", "required": true, "source": ""},
    {"id": "opt", "check": "opt --version", "fix": "", "why": "선택", "required": false}
  ],
  "defaultGroup": "main"
}
"#;

    #[test]
    fn env_status_for_every_role() {
        let f = fx(ENV_CONFIG);
        f.brief("billing/teams/a/brief.md");
        f.call("billing", "hire_lead", json!({"team":"a","brief_path":"teams/a/brief.md"})).unwrap();
        f.call("billing-a-lead", "hire_member", json!({})).unwrap();
        inject_probes(&f, &[("holla slack version", crate::envcheck::CheckOutcome::Exit(1)), ("opt --version", crate::envcheck::CheckOutcome::Ok)]);
        for who in ["dispatcher", "billing", "billing-a-lead", "billing-a-m1"] {
            let r = f.call(who, "env_status", json!({})).unwrap();
            let ids: Vec<&str> = r["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap()).collect();
            assert_eq!(ids, ["claude-version", "git-bash", "folder-trust:dispatcher", "folder-trust:billing", "holla", "opt"], "{who}");
        }
        let r = f.call("billing", "env_status", json!({})).unwrap();
        let holla = &r["items"][4];
        assert_eq!(holla["ok"], false);
        assert_eq!(holla["required"], true);
        assert_eq!(holla["source"], Value::Null, "no source yet → the dispatcher asks the user");
        assert_eq!(holla["missingFeatures"], "슬랙");
        assert_eq!(r["items"][1]["fix"], "winget install --id Git.Git -e");
        assert_eq!(r["items"][0]["ok"], true);
    }

    #[test]
    fn env_skip_persists_and_keeps_other_config_keys() {
        let f = fx(ENV_CONFIG);
        inject_probes(&f, &[]);
        let before = f.config_text();
        // dispatcher only
        let e = f.call("billing", "env_skip", json!({"item":"git-bash"})).unwrap_err();
        assert!(e.contains("env_skip 도구를 쓸 수 없습니다"), "{e}");
        // unknown items are refused, nothing written
        let e = f.call("dispatcher", "env_skip", json!({"item":"nope"})).unwrap_err();
        assert!(e.contains("알 수 없는 점검 항목"), "{e}");
        assert_eq!(f.config_text(), before);

        f.call("dispatcher", "env_skip", json!({"item":"git-bash"})).unwrap();
        f.call("dispatcher", "env_skip", json!({"item":"folder-trust:billing"})).unwrap();
        f.call("dispatcher", "env_skip", json!({"item":"git-bash"})).unwrap(); // idempotent
        let text = f.config_text();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["envSkip"], json!(["git-bash", "folder-trust:billing"]));
        // every other key kept, in order
        assert_eq!(v["nightlyRefresh"], "04:30");
        assert_eq!(v["envRequire"][0]["source"], "");
        assert_eq!(v["tabs"][0]["name"], "billing");
        let pos = |k: &str| text.find(k).unwrap();
        assert!(pos("nightlyRefresh") < pos("\"tabs\"") && pos("\"tabs\"") < pos("envRequire") && pos("envRequire") < pos("defaultGroup"));
        assert!(pos("defaultGroup") < pos("envSkip"), "new key appended at the end");
        // the loaded config and the items follow at once; the file reloads cleanly
        assert_eq!(f.state.loaded.read().unwrap().config.env_skip, ["git-bash", "folder-trust:billing"]);
        let r = f.call("dispatcher", "env_status", json!({})).unwrap();
        assert_eq!(r["items"][1]["skipped"], true);
        let reloaded = load_all(&f.appdata);
        assert!(reloaded.errors.is_empty(), "{:?}", reloaded.errors);
        assert_eq!(reloaded.config.env_skip, ["git-bash", "folder-trust:billing"]);
    }

    #[test]
    fn custom_required_item_cannot_be_skipped() {
        let f = fx(ENV_CONFIG);
        inject_probes(&f, &[]);
        let before = f.config_text();
        let e = f.call("dispatcher", "env_skip", json!({"item":"holla"})).unwrap_err();
        assert!(e.contains("필수 항목") && e.contains("건너뛸 수 없습니다"), "{e}");
        assert_eq!(f.config_text(), before, "nothing written");
        assert!(f.state.loaded.read().unwrap().config.env_skip.is_empty());
        // an optional custom item can be skipped
        f.call("dispatcher", "env_skip", json!({"item":"opt"})).unwrap();
        let r = f.call("dispatcher", "env_status", json!({})).unwrap();
        let by_id = |id: &str| r["items"].as_array().unwrap().iter().find(|i| i["id"] == id).unwrap().clone();
        assert_eq!(by_id("opt")["skipped"], true);
        assert_eq!(by_id("holla")["skipped"], false);
    }

    #[test]
    fn env_set_source_validates_url_and_persists() {
        // no envRequire key: the default (holla) list is written out with the source
        let cfg = "{\n  \"nightlyRefresh\": \"04:30\",\n  \"tabs\": []\n}\n";
        let f = fx(cfg);
        for bad in ["", "ftp://example.com/x", "javascript:alert(1)", "https://", "https://a b/c", "https://user@host/x", "file:///C:/x", "https://h/\"x"] {
            let e = f.call("dispatcher", "env_set_source", json!({"item":"holla","url":bad})).unwrap_err();
            assert!(e.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)), "{bad}: {e}");
            assert_eq!(f.config_text(), cfg, "{bad}");
        }
        // custom items only
        let e = f.call("dispatcher", "env_set_source", json!({"item":"git-bash","url":"https://h/x"})).unwrap_err();
        assert!(e.contains("사용자 정의 항목이 아닙니다"), "{e}");

        let url = "https://github.com/example-org/holla";
        f.call("dispatcher", "env_set_source", json!({"item":"holla","url":url})).unwrap();
        let text = f.config_text();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["nightlyRefresh"], "04:30");
        assert_eq!(v["tabs"], json!([]));
        let h = &v["envRequire"][0];
        assert_eq!(h["id"], "holla");
        assert_eq!(h["check"], "holla slack version");
        assert_eq!(h["required"], true);
        assert_eq!(h["source"], url);
        assert!(text.find("nightlyRefresh").unwrap() < text.find("envRequire").unwrap());
        assert_eq!(f.state.loaded.read().unwrap().config.env_require[0].source.as_deref(), Some(url));
        let reloaded = load_all(&f.appdata);
        assert!(reloaded.errors.is_empty(), "{:?}", reloaded.errors);
        assert_eq!(reloaded.config.env_require[0].source.as_deref(), Some(url));
        // an existing envRequire list is edited in place (other items untouched)
        let f = fx(ENV_CONFIG);
        f.call("dispatcher", "env_set_source", json!({"item":"opt","url":"http://intranet.example/opt.git"})).unwrap();
        let v: Value = serde_json::from_str(&f.config_text()).unwrap();
        assert_eq!(v["envRequire"][1]["source"], "http://intranet.example/opt.git");
        assert_eq!(v["envRequire"][0]["source"], "");
        let e = f.call("billing", "env_set_source", json!({"item":"opt","url":"https://h/x"})).unwrap_err();
        assert!(e.contains("env_set_source 도구를 쓸 수 없습니다"), "{e}");
    }

    #[test]
    fn wizard_manager_tab_persists_config_and_takes_focus() {
        let f = fx(r#"{"tabs":[]}"#);
        std::fs::create_dir_all(f.root.join("sales")).unwrap();
        let r = create_manager_tab_ui(&f.state, "sales".into(), "sales".into()).unwrap();
        assert_eq!(r["existing"], false, "{r}");
        let ws = f.state.ws.lock().unwrap().clone();
        let t = ws.tabs.values().find(|t| t.name == "sales").unwrap();
        assert_eq!(t.role, Some(Role::Manager));
        // user action: the new tab is the focused group's active tab
        assert_eq!(ws.groups[&ws.focus.group_id].active_tab_id, t.id);
        // the shipped `manager` template: the Manager pane in the team area (slot "team")
        let v: Value = serde_json::from_str(&f.config_text()).unwrap();
        assert_eq!(v["tabs"][0], json!({"name":"sales","dir":"sales","role":"manager","template":"manager"}));
        assert!(matches!(&t.layout, crate::layout::LayoutNode::Split { slot: Some(s), .. } if s == crate::workspace::TEAM_SLOT));
        drop(ws);
        // without a manager template → defaultTemplate, not written to config (R2)
        f.state.loaded.write().unwrap().templates.remove("manager");
        std::fs::create_dir_all(f.root.join("ops")).unwrap();
        create_manager_tab_ui(&f.state, "ops".into(), "ops".into()).unwrap();
        let v: Value = serde_json::from_str(&f.config_text()).unwrap();
        assert_eq!(v["tabs"][1], json!({"name":"ops","dir":"ops","role":"manager"}));
        // a missing folder is refused (the wizard creates it first)
        assert!(create_manager_tab_ui(&f.state, "x".into(), "nope".into()).is_err());
    }

    // ── R27: config-backed role tabs ──

    // ---- config_reload (dispatcher) ----

    #[test]
    fn config_reload_is_dispatcher_only() {
        assert!(allowed("config_reload", Role::Dispatcher));
        for r in [Role::Handover, Role::Manager, Role::Lead, Role::Member] {
            assert!(!allowed("config_reload", r), "{}", r.as_str());
        }
        let f = fx(TWO_MANAGERS);
        let e = f.call("billing", "config_reload", json!({})).unwrap_err();
        assert!(e.contains("config_reload"), "{e}");
    }

    /// The dispatcher edits config.json (e.g. adds the handover tab) and calls config_reload:
    /// the reply is the same report as the palette's, as JSON text; errors are a tool error.
    #[test]
    fn config_reload_over_mcp_returns_report() {
        let f = fx(TWO_MANAGERS);
        let path = f.root.join(".agentboard/config.json");
        let with_handover = TWO_MANAGERS.replace(r#"]}"#, r#",{"name":"handover","role":"handover","dir":""}]}"#);
        std::fs::write(&path, &with_handover).unwrap();
        let r = f.call("dispatcher", "config_reload", json!({})).unwrap();
        assert_eq!(r, json!({"added": ["handover"], "keptMissing": [], "promptsUpdated": 0}));
        assert!(f.has("handover"), "the handover session is there now");
        assert!(f._rx.try_recv().is_ok_and(|fx| fx.kill.is_empty() && !fx.spawn.is_empty()), "only the new tab starts");
        // a broken file: nothing changes, the lines come back as the tool error
        std::fs::write(&path, "{\n  \"tabs\": [\n").unwrap();
        let e = f.call("dispatcher", "config_reload", json!({})).unwrap_err();
        assert!(e.contains("설정을 다시 읽지 않았습니다") && e.contains("config.json"), "{e}");
        assert!(f.has("handover") && f.has("billing"));
    }

    const R27_CONFIG: &str = r#"{
  "tabs": [
    {"name": "billing", "role": "manager", "dir": "billing"},
    {"name": "api", "dir": "api"}
  ],
  "envSkip": ["folder-trust:billing", "git-bash"],
  "groups": {"split": "horizontal", "children": [
    {"group": {"name": "control", "tabs": ["dispatcher"]}},
    {"group": {"name": "work", "tabs": ["billing", "api"]}}]},
  "nightlyRefresh": "04:30"
}
"#;

    // ---- ④ removal (decision c): a Manager tab with unfinished work is not closed ----

    const REMOVE_CONFIG: &str = r#"{"tabs":[
  {"name":"billing","role":"manager","dir":"billing"},
  {"name":"ops","role":"manager","dir":"ops"},
  {"name":"api","dir":"api"},
  {"name":"handover","role":"handover","dir":""}]}
"#;

    fn close(f: &Fx, name: &str) -> Result<crate::Snapshot, String> {
        crate::launcher::execute(&f.state, WsCommand::CloseTab { tab: tab_of(f, name) })
    }

    fn post(f: &Fx, who: &str, title: &str) -> String {
        let id = f.call(who, "inbox_post", json!({"title": title, "check": [], "risk": [], "source": "s"})).unwrap();
        id.as_str().unwrap().to_string()
    }

    fn write(f: &Fx, rel: &str, text: &str) {
        let p = f.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn close_manager_tab_refused_with_open_inbox_items() {
        let f = fx(REMOVE_CONFIG);
        post(&f, "billing", "새 항목");
        let busy = post(&f, "billing", "진행 중 항목");
        f.state.inbox.todo_started(&busy, "이어서 해").unwrap();
        let proposed = post(&f, "billing", "종료 제안 항목");
        f.call("billing", "inbox_propose_close", json!({"item": proposed, "final_opinion": "끝"})).unwrap();
        post(&f, "ops", "다른 탭 항목"); // another Manager's item does not count
        let err = close(&f, "billing").unwrap_err();
        assert_eq!(
            err,
            "'billing' 상시업무를 닫지 않았습니다 — 끝나지 않은 인박스 항목 3개(새 1·진행 중 1·종료 제안 1). \
             항목을 완료(종료 확인)하고 다시 시도하세요."
        );
        // a closing proposal still counts until the user confirms it; confirmed = done
        for id in [&busy] {
            f.call("billing", "inbox_propose_close", json!({"item": id, "final_opinion": "끝"})).unwrap();
        }
        f.state.inbox.confirm_done(&busy).unwrap();
        let err = close(&f, "billing").unwrap_err();
        assert!(err.contains("인박스 항목 2개(새 1·종료 제안 1)"), "{err}");
    }

    #[test]
    fn close_manager_tab_refused_with_live_team_panes() {
        let f = fx(REMOVE_CONFIG);
        // the brief already says done: the running lead alone (criterion a) refuses
        write(&f, "billing/teams/a/brief.md", "상태: 완료\n# brief\n");
        f.call("billing", "hire_lead", json!({"team": "a", "brief_path": "teams/a/brief.md"})).unwrap();
        f.call("billing-a-lead", "hire_member", json!({})).unwrap();
        let err = close(&f, "billing").unwrap_err();
        assert_eq!(
            err,
            "'billing' 상시업무를 닫지 않았습니다 — 진행 중인 팀 1개(a: 리드 실행 중). \
             팀은 brief 첫 줄을 '상태: 완료'로 바꾼 뒤 해산(dismiss_team)하고 다시 시도하세요."
        );
        assert!(f.has("billing-a-lead") && f.has("billing-a-m1"), "the team keeps running");
    }

    #[test]
    fn close_manager_tab_refused_when_a_brief_is_not_done() {
        let f = fx(REMOVE_CONFIG);
        // criterion b: no team pane (e.g. right after a restart, before the Manager re-hires)
        write(&f, "billing/teams/rep/brief.md", "상태: 진행 중\n목표: 보고서\n");
        write(&f, "billing/teams/old/brief.md", "  상태: 완료  \r\n끝난 팀\n"); // trimmed first line: done
        write(&f, "billing/teams/notes/readme.md", "brief 없음 = 팀이 아님\n");
        let err = close(&f, "billing").unwrap_err();
        assert_eq!(
            err,
            "'billing' 상시업무를 닫지 않았습니다 — 진행 중인 팀 1개(rep: brief 첫 줄 '상태: 진행 중'). \
             팀은 brief 첫 줄을 '상태: 완료'로 바꾼 뒤 해산(dismiss_team)하고 다시 시도하세요."
        );
        // both kinds at once: one message, both remedies
        post(&f, "billing", "새 항목");
        let err = close(&f, "billing").unwrap_err();
        assert_eq!(
            err,
            "'billing' 상시업무를 닫지 않았습니다 — 끝나지 않은 인박스 항목 1개(새 1), \
             진행 중인 팀 1개(rep: brief 첫 줄 '상태: 진행 중'). \
             항목을 완료(종료 확인)하고, 팀은 brief 첫 줄을 '상태: 완료'로 바꾼 뒤 해산(dismiss_team)하고 다시 시도하세요."
        );
    }

    #[test]
    fn close_manager_tab_allowed_when_all_done_keeps_folders_and_items() {
        let f = fx(REMOVE_CONFIG);
        let done = post(&f, "billing", "끝난 항목");
        f.call("billing", "inbox_propose_close", json!({"item": done, "final_opinion": "끝"})).unwrap();
        f.state.inbox.confirm_done(&done).unwrap();
        write(&f, "billing/issues/20261026-x/input/a.txt", "자료");
        write(&f, "billing/teams/a/brief.md", "상태: 완료\n# brief\n");
        f.call("billing", "hire_lead", json!({"team": "a", "brief_path": "teams/a/brief.md"})).unwrap();
        f.call("billing", "dismiss_team", json!({"team": "a"})).unwrap();
        close(&f, "billing").unwrap();
        assert!(tab_of(&f, "billing").is_empty(), "the tab is gone");
        let v: Value = serde_json::from_str(&f.config_text()).unwrap();
        assert!(!v["tabs"].as_array().unwrap().iter().any(|t| t["name"] == "billing"));
        // what stays: the folder, its issues and teams, and the (done) item — owner unknown now
        assert!(f.root.join("billing/issues/20261026-x/input/a.txt").exists());
        assert!(f.root.join("billing/teams/a/brief.md").exists());
        let it = f.state.inbox.get(&done).unwrap();
        assert_eq!((it.owner_name.as_str(), it.state), ("billing", ItemState::Done));
        f.valid();
    }

    #[test]
    fn refused_close_changes_nothing() {
        let f = fx(REMOVE_CONFIG);
        let id = post(&f, "billing", "새 항목");
        write(&f, "billing/teams/rep/brief.md", "상태: 진행 중\n");
        let (text, ws, cfg, item) = (
            f.config_text(),
            f.state.ws.lock().unwrap().clone(),
            f.state.loaded.read().unwrap().config.clone(),
            f.state.inbox.get(&id).unwrap(),
        );
        assert!(close(&f, "billing").is_err());
        assert_eq!(f.config_text(), text, "config.json untouched");
        assert_eq!(*f.state.ws.lock().unwrap(), ws, "model untouched");
        assert_eq!(f.state.loaded.read().unwrap().config, cfg, "loaded config untouched");
        assert_eq!(f.state.inbox.get(&id).unwrap(), item, "item untouched");
        assert!(f._rx.try_recv().is_err(), "no process killed");
    }

    /// Decision c is about Manager tabs (they own inbox items and teams); plain and handover
    /// tabs close as before even with items or briefs under their folders.
    #[test]
    fn plain_and_handover_tabs_skip_the_inbox_team_check() {
        let f = fx(REMOVE_CONFIG);
        f.state.inbox.post_system("api", "이름이 같은 항목", vec![], vec![]).unwrap();
        write(&f, "api/teams/x/brief.md", "상태: 진행 중\n");
        close(&f, "api").unwrap();
        assert!(tab_of(&f, "api").is_empty());
        f.state.inbox.post_system("handover", "이름이 같은 항목", vec![], vec![]).unwrap();
        write(&f, "teams/y/brief.md", "상태: 진행 중\n"); // handover's folder is workspaceRoot
        close(&f, "handover").unwrap();
        assert!(tab_of(&f, "handover").is_empty());
        let v: Value = serde_json::from_str(&f.config_text()).unwrap();
        assert!(!v["tabs"].as_array().unwrap().iter().any(|t| t["name"] == "handover"));
        f.valid();
    }

    // ---- ④ RC2: the dispatcher closes a standing task on the user's word ----

    #[test]
    fn close_manager_tab_is_dispatcher_only() {
        assert!(allowed("close_manager_tab", Role::Dispatcher));
        for r in [Role::Handover, Role::Manager, Role::Lead, Role::Member] {
            assert!(!allowed("close_manager_tab", r), "{}", r.as_str());
        }
        let f = fx(REMOVE_CONFIG);
        let e = f.call("billing", "close_manager_tab", json!({"name": "ops"})).unwrap_err();
        assert!(e.contains("close_manager_tab"), "{e}");
        assert!(f.has("ops"), "nothing closed");
    }

    /// R3 a: the handover tab closes only from the UI (Y/N); plain, unknown and the dispatcher
    /// tab are refused in Korean and nothing changes.
    #[test]
    fn close_manager_tab_rejects_handover_plain_and_unknown() {
        let f = fx(REMOVE_CONFIG);
        let text = f.config_text();
        let e = f.call("dispatcher", "close_manager_tab", json!({"name": "handover"})).unwrap_err();
        assert!(e.contains("handover") && e.contains("현재 탭 닫기"), "{e}");
        let e = f.call("dispatcher", "close_manager_tab", json!({"name": "api"})).unwrap_err();
        assert!(e.contains("'api'") && e.contains("상시업무"), "{e}");
        let e = f.call("dispatcher", "close_manager_tab", json!({"name": "nope"})).unwrap_err();
        assert!(e.contains("'nope'") && e.contains("없습니다"), "{e}");
        let e = f.call("dispatcher", "close_manager_tab", json!({"name": "dispatcher"})).unwrap_err();
        assert!(e.contains("상시업무"), "{e}");
        assert!(f.call("dispatcher", "close_manager_tab", json!({})).is_err(), "name is required");
        for name in ["handover", "api", "dispatcher", "billing", "ops"] {
            assert!(!tab_of(&f, name).is_empty(), "{name} still there");
        }
        assert_eq!(f.config_text(), text);
    }

    /// The tool goes through the same `CloseTab` path: config.json loses the entry, its group
    /// listing and trust skip (R27); a refusal (decision c) comes back word for word.
    #[test]
    fn close_manager_tab_edits_config_like_close_tab() {
        let f = fx(R27_CONFIG);
        let r = f.call("dispatcher", "close_manager_tab", json!({"name": "billing"})).unwrap();
        assert!(r.as_str().is_some_and(|s| s.contains("'billing'") && s.contains("닫았습니다")), "{r}");
        assert!(tab_of(&f, "billing").is_empty());
        let v: Value = serde_json::from_str(&f.config_text()).unwrap();
        assert_eq!(v["tabs"], json!([{"name":"api","dir":"api"}]));
        assert_eq!(v["groups"]["children"][1]["group"]["tabs"], json!(["api"]));
        assert_eq!(v["envSkip"], json!(["git-bash"]));
        assert!(load_all(&f.appdata).errors.is_empty());
        f.valid();

        let f = fx(REMOVE_CONFIG);
        post(&f, "ops", "새 항목");
        let e = f.call("dispatcher", "close_manager_tab", json!({"name": "ops"})).unwrap_err();
        assert_eq!(e, close(&f, "ops").unwrap_err());
        assert!(f.has("ops"));
    }

    fn tab_of(f: &Fx, name: &str) -> String {
        f.state.ws.lock().unwrap().tabs.values().find(|t| t.name == name).map(|t| t.id.clone()).unwrap_or_default()
    }

    #[test]
    fn rename_and_close_of_role_tabs_edit_config() {
        let f = fx(R27_CONFIG);
        let billing = tab_of(&f, "billing");
        crate::launcher::execute(&f.state, WsCommand::RenameTab { tab: billing.clone(), name: "billing2".into() }).unwrap();
        let text = f.config_text();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["tabs"][0], json!({"name":"billing2","role":"manager","dir":"billing"}));
        assert_eq!(v["groups"]["children"][1]["group"]["tabs"], json!(["billing2", "api"]));
        assert_eq!(v["envSkip"], json!(["git-bash", "folder-trust:billing2"]), "the trust skip follows the rename");
        assert_eq!(v["nightlyRefresh"], "04:30");
        assert!(text.find("\"groups\"").unwrap() < text.find("nightlyRefresh").unwrap(), "key order kept");
        {
            let l = f.state.loaded.read().unwrap();
            assert!(l.config.tabs.iter().any(|t| t.name == "billing2" && t.role == Some(Role::Manager)));
            assert!(l.config.env_skip.contains(&"folder-trust:billing2".to_string()));
        }
        let reloaded = load_all(&f.appdata);
        assert!(reloaded.errors.is_empty(), "{:?}", reloaded.errors);
        // a plain tab's rename never touches config.json
        let api = tab_of(&f, "api");
        crate::launcher::execute(&f.state, WsCommand::RenameTab { tab: api, name: "api2".into() }).unwrap();
        assert_eq!(f.config_text(), text);
        // a refused rename (duplicate name) writes nothing
        assert!(crate::launcher::execute(&f.state, WsCommand::RenameTab { tab: billing.clone(), name: "api2".into() }).is_err());
        assert_eq!(f.config_text(), text);

        // close: the entry, its group listing and its trust skip go away
        crate::launcher::execute(&f.state, WsCommand::CloseTab { tab: billing }).unwrap();
        let v: Value = serde_json::from_str(&f.config_text()).unwrap();
        assert_eq!(v["tabs"], json!([{"name":"api","dir":"api"}]));
        assert_eq!(v["groups"]["children"][1]["group"]["tabs"], json!(["api"]));
        assert_eq!(v["envSkip"], json!(["git-bash"]));
        assert!(!f.state.loaded.read().unwrap().config.tabs.iter().any(|t| t.role.is_some()));
        assert!(load_all(&f.appdata).errors.is_empty());
        f.valid();
    }

    #[test]
    fn role_tab_rename_refused_when_config_cannot_be_written() {
        let f = fx(R27_CONFIG);
        let billing = tab_of(&f, "billing");
        f.call("dispatcher", "todo_add", json!({"owner": "billing", "title": "t", "text": ""})).unwrap();
        // config.json became unparseable meanwhile: the rename is refused, model unchanged
        std::fs::write(f.root.join(".agentboard/config.json"), "{ broken").unwrap();
        let e = crate::launcher::execute(&f.state, WsCommand::RenameTab { tab: billing.clone(), name: "b2".into() }).unwrap_err();
        assert!(e.contains("config.json") && e.contains("billing"), "{e}");
        assert_eq!(tab_of(&f, "billing"), billing);
        assert_eq!(f.state.todos.get("t1").unwrap().owner, "billing", "a refused rename keeps the todo's owner");
        assert_eq!(f.config_text(), "{ broken");
        let e = crate::launcher::execute(&f.state, WsCommand::CloseTab { tab: billing.clone() }).unwrap_err();
        assert!(e.contains("닫지 않았습니다"), "{e}");
        assert_eq!(tab_of(&f, "billing"), billing);
        assert!(f.state.loaded.read().unwrap().config.tabs.iter().any(|t| t.name == "billing"));
    }

    // ── 할일 (spec 2026-11-30 todo; states per the 2026-12-01 할일 상태 contract) ──

    use crate::inbox::{TimelineKind, TODO_SOURCE};
    use crate::todo::TodoState;
    use crate::workspace::PaneStatus;

    fn queued(f: &Fx, who: &str) -> Vec<String> {
        f.state.bridge.queued_texts(&f.who(who).pane)
    }
    fn set_status(f: &Fx, who: &str, st: PaneStatus) {
        let pane = f.who(who).pane;
        f.state.ws.lock().unwrap().panes.get_mut(&pane).unwrap().status = st;
    }
    fn todo_ids(f: &Fx) -> Vec<String> {
        f.state.todos.list().todos.into_iter().map(|t| t.id).collect()
    }
    fn add_todo(f: &Fx, owner: &str, title: &str, item: &str) -> String {
        let r = f.call("dispatcher", "todo_add", json!({"owner": owner, "title": title, "text": "", "item": item})).unwrap();
        r["todo"].as_str().unwrap().to_string()
    }
    fn start(f: &Fx, todo: &str) -> Value {
        f.call("dispatcher", "todo_start", json!({"todo": todo})).unwrap()
    }
    fn todo_state(f: &Fx, id: &str) -> TodoState {
        f.state.todos.get(id).unwrap().state
    }

    #[test]
    fn todo_tools_are_dispatcher_only() {
        for t in ["todo_add", "todo_start", "todo_done", "todo_move", "todo_hold", "todo_resume", "todo_remove", "todo_clear", "todo_list"] {
            assert!(allowed(t, Role::Dispatcher), "{t}");
            for r in [Role::Manager, Role::Handover, Role::Lead, Role::Member] {
                assert!(!allowed(t, r), "{t} {}", r.as_str());
            }
        }
        let f = fx(TWO_MANAGERS);
        let e = f.call("billing", "todo_add", json!({"owner": "billing", "title": "x", "text": ""})).unwrap_err();
        assert!(e.contains("todo_add"), "{e}");
        let e = f.call("billing", "todo_start", json!({"todo": "t1"})).unwrap_err();
        assert!(e.contains("todo_start"), "{e}");
    }

    /// Contract §1: 추가 = 대기 — recorded, the item's state stays, nothing is sent (0 messages).
    #[test]
    fn todo_add_records_a_waiting_todo_and_sends_nothing() {
        let f = fx(TWO_MANAGERS);
        let id = post(&f, "billing", "정산 배치");
        let r = f.call("dispatcher", "todo_add", json!({"owner": "billing", "title": "재실행", "text": "오늘 안에\n끝내기", "item": id})).unwrap();
        assert_eq!(r, json!({"todo": "t1", "item": id, "state": "waiting", "position": 1, "total": 1}));
        let it = f.state.inbox.get(&id).unwrap();
        assert_eq!(it.state, ItemState::New, "the item's state stays");
        let last = it.timeline.last().unwrap();
        assert_eq!((last.kind.clone(), last.who.as_str(), last.text.as_str()), (TimelineKind::Todo, "user", "등록: 재실행\n오늘 안에\n끝내기"));
        assert!(queued(&f, "billing").is_empty(), "add sends no message");
        assert!(queued(&f, "dispatcher").is_empty());
        let l = f.call("dispatcher", "todo_list", json!({})).unwrap();
        let t = &l["todos"][0];
        assert_eq!((t["state"].as_str(), t["owner"].as_str(), t["started"].is_null(), t["added"].is_string()), (Some("waiting"), Some("billing"), true, true));
    }

    #[test]
    fn todo_add_without_item_makes_one_and_top_goes_first() {
        let f = fx(TWO_MANAGERS);
        let a = f.call("dispatcher", "todo_add", json!({"owner": "billing", "title": "급한 슬랙 건", "text": ""})).unwrap();
        let item = f.state.inbox.get(a["item"].as_str().unwrap()).unwrap();
        assert_eq!((item.owner_name.as_str(), item.source.as_str(), item.state), ("billing", TODO_SOURCE, ItemState::New));
        assert!(item.check.is_empty() && item.risk.is_empty());
        assert_eq!(item.timeline.last().unwrap().text, "등록: 급한 슬랙 건");
        let b = f.call("dispatcher", "todo_add", json!({"owner": "ops", "title": "더 급함", "text": "지금", "top": true})).unwrap();
        assert_eq!((b["position"].as_u64(), b["total"].as_u64()), (Some(1), Some(2)));
        assert_eq!(todo_ids(&f), ["t2", "t1"]);
        assert!(queued(&f, "billing").is_empty() && queued(&f, "ops").is_empty());
    }

    #[test]
    fn todo_add_refusals_record_and_send_nothing() {
        let f = fx(TWO_MANAGERS);
        let mine = post(&f, "billing", "정산");
        let theirs = post(&f, "ops", "배포");
        let done = post(&f, "billing", "끝난 건");
        f.call("billing", "inbox_propose_close", json!({"item": done, "final_opinion": "끝"})).unwrap();
        f.state.inbox.confirm_done(&done).unwrap();
        let items_before = f.state.inbox.list(true).items.len();
        let snap = |id: &str| f.state.inbox.get(id).unwrap();
        let before = (snap(&mine), snap(&theirs));
        let add = |args: Value| f.call("dispatcher", "todo_add", args).unwrap_err();
        assert!(add(json!({"owner": "nope", "title": "x", "text": ""})).contains("담당 탭 'nope'"));
        assert!(add(json!({"owner": "nope", "title": "x", "text": "", "item": mine})).contains("담당 탭 'nope'"));
        assert!(add(json!({"owner": "billing", "title": "x", "text": "", "item": theirs})).contains("담당은 'ops'"));
        assert!(add(json!({"owner": "billing", "title": "x", "text": "", "item": done})).contains("완료된 항목"));
        assert!(add(json!({"owner": "billing", "title": "x", "text": "", "item": "nope"})).contains("찾을 수 없습니다"));
        assert!(add(json!({"owner": "billing", "title": " ", "text": "", "item": mine})).contains("비어"));
        assert!(add(json!({"owner": "billing", "title": "x", "item": mine})).contains("text"), "text is required (may be empty)");
        assert!(add(json!({"owner": "billing", "title": "x", "text": "", "top": "yes"})).contains("top"));
        assert_eq!(f.state.inbox.list(true).items.len(), items_before);
        assert_eq!((snap(&mine), snap(&theirs)), before);
        assert!(f.state.todos.list().todos.is_empty());
        assert!(queued(&f, "billing").is_empty() && queued(&f, "ops").is_empty());
    }

    /// Contract §1: the tab exists but its session is off — the add is taken (nothing to send).
    #[test]
    fn todo_add_takes_a_todo_for_a_manager_whose_session_is_off() {
        let f = fx(TWO_MANAGERS);
        let mine = post(&f, "billing", "정산");
        set_status(&f, "billing", PaneStatus::Exited { code: 0 });
        let r = f.call("dispatcher", "todo_add", json!({"owner": "billing", "title": "x", "text": "", "item": mine})).unwrap();
        assert_eq!(r["state"], "waiting");
        f.call("dispatcher", "todo_add", json!({"owner": "billing", "title": "y", "text": ""})).unwrap();
        assert_eq!(todo_ids(&f), ["t1", "t2"]);
        // … but it cannot start until the session runs again
        assert!(f.call("dispatcher", "todo_start", json!({"todo": "t1"})).unwrap_err().contains("실행 중이 아닙니다"));
        assert_eq!(todo_state(&f, "t1"), TodoState::Waiting);
    }

    /// Contract §1·§5: 대기 → 진행 — the item in progress (「시작: 제목」), one start message in
    /// the old todo_add form, straight to the owner (not via the dispatcher).
    #[test]
    fn todo_start_moves_the_item_and_tells_the_manager_once() {
        let f = fx(TWO_MANAGERS);
        let id = post(&f, "billing", "정산 배치");
        f.call("dispatcher", "todo_add", json!({"owner": "billing", "title": "먼저 할 것", "text": "", "item": id})).unwrap();
        f.call("dispatcher", "todo_add", json!({"owner": "billing", "title": "재실행", "text": "오늘 안에\n끝내기", "item": id})).unwrap();
        let r = start(&f, "t2");
        assert_eq!(r, json!({"todo": "t2", "state": "active"}));
        let it = f.state.inbox.get(&id).unwrap();
        assert_eq!(it.state, ItemState::InProgress);
        let last = it.timeline.last().unwrap();
        assert_eq!((last.kind.clone(), last.who.as_str(), last.text.as_str()), (TimelineKind::Todo, "user", "시작: 재실행"));
        assert_eq!(
            queued(&f, "billing"),
            [format!("[AgentBoard] 할일 — 항목 {id} (billing): 재실행\n지시: 오늘 안에\n끝내기\n우선순위: 2번째(전체 2건)\n진행 메모는 inbox_note, 끝나면 inbox_propose_close.")],
            "start = 1 message"
        );
        assert!(queued(&f, "dispatcher").is_empty(), "not through the dispatcher");
        let t = f.state.todos.get("t2").unwrap();
        assert_eq!((t.state, t.started.is_some()), (TodoState::Active, true));
        assert_eq!(todo_state(&f, "t1"), TodoState::Waiting, "only that todo starts");
        let l = f.call("dispatcher", "todo_list", json!({})).unwrap();
        assert_eq!(l["todos"][1]["state"], "active");
    }

    /// Contract §11.1 (Q3): `notify` is gone — the schema takes `todo` only and an old
    /// `notify` is refused (not ignored): nothing recorded, nothing sent.
    #[test]
    fn todo_start_takes_no_notify_argument() {
        let schema = list(Role::Dispatcher).into_iter().find(|t| t.name == "todo_start").unwrap().input_schema;
        assert_eq!(schema, todo_id_schema());
        let f = fx(TWO_MANAGERS);
        let id = post(&f, "billing", "정산");
        add_todo(&f, "billing", "a", &id);
        let before = f.state.inbox.get(&id).unwrap();
        for notify in [json!(false), json!(true)] {
            let e = f.call("dispatcher", "todo_start", json!({"todo": "t1", "notify": notify})).unwrap_err();
            assert_eq!(e, "알 수 없는 인자입니다: notify — 받는 인자: todo");
        }
        assert_eq!((todo_state(&f, "t1"), f.state.inbox.get(&id).unwrap()), (TodoState::Waiting, before));
        assert!(queued(&f, "billing").is_empty());
    }

    /// Contract §1 refusals: Korean errors, nothing recorded or sent.
    #[test]
    fn todo_start_refusals_record_and_send_nothing() {
        let f = fx(TWO_MANAGERS);
        let x = post(&f, "billing", "X");
        let gone = post(&f, "billing", "끝난 항목");
        for (title, item) in [("a", &x), ("b", &x), ("c", &x), ("d", &x), ("e", &gone)] {
            add_todo(&f, "billing", title, item);
        }
        start(&f, "t2");
        f.call("dispatcher", "todo_hold", json!({"todo": "t2"})).unwrap();
        f.call("dispatcher", "todo_done", json!({"todo": "t3"})).unwrap();
        start(&f, "t1");
        f.call("billing", "inbox_propose_close", json!({"item": gone, "final_opinion": "끝"})).unwrap();
        f.state.inbox.confirm_done(&gone).unwrap(); // the inbox alone: t5 stays waiting
        let snap = || (f.state.inbox.get(&x).unwrap(), f.state.todos.list().todos, queued(&f, "billing"));
        let before = snap();
        let start_err = |args: Value| f.call("dispatcher", "todo_start", args).unwrap_err();
        assert_eq!(start_err(json!({"todo": "t1"})), "이미 진행 중인 할일입니다: t1");
        assert_eq!(start_err(json!({"todo": "t2"})), "보류 중인 할일입니다 — todo_resume으로 재개하세요: t2");
        assert_eq!(start_err(json!({"todo": "t3"})), "끝난 할일입니다: t3");
        assert!(start_err(json!({"todo": "t5"})).contains("완료된 항목"), "a done item before the one-active rule");
        assert!(start_err(json!({"todo": "nope"})).contains("찾을 수 없습니다"));
        assert!(start_err(json!({})).contains("todo"));
        assert!(start_err(json!({"todo": "t4"})).starts_with("먼저 t1 할일을"), "t1 is active");
        assert_eq!(snap(), before, "no record, no message");
        f.call("dispatcher", "todo_hold", json!({"todo": "t1"})).unwrap();
        let before = snap();
        set_status(&f, "billing", PaneStatus::Exited { code: 0 });
        assert!(start_err(json!({"todo": "t4"})).contains("실행 중이 아닙니다"));
        assert_eq!(snap(), before, "no record, no message");
        assert_eq!(todo_state(&f, "t5"), TodoState::Waiting);
    }

    /// Contract §11.1 (Q1 = 거부): one 진행 at a time. todo_start / todo_resume refuse while
    /// another todo is active — 「먼저 N번을 보류나 완료하세요」 (N = its head number, else its id)
    /// — and record nothing (no 「시작」 line, no state) and send nothing.
    #[test]
    fn todo_start_and_resume_refuse_while_another_is_active() {
        let desc = |n: &str| list(Role::Dispatcher).into_iter().find(|t| t.name == n).unwrap().description;
        for n in ["todo_start", "todo_resume"] {
            assert!(desc(n).contains("진행은 한 번에 하나 — 다른 할일이 진행 중이면 거부합니다"), "{n}: {}", desc(n));
        }
        let f = fx(TWO_MANAGERS);
        let x = post(&f, "billing", "X");
        let o = post(&f, "ops", "O");
        add_todo(&f, "billing", "6. Keep-alive", &x);
        add_todo(&f, "ops", "OTA 정리", &o);
        add_todo(&f, "billing", "c", &x);
        start(&f, "t1");
        let snap = || {
            let l = f.state.todos.list();
            (f.state.inbox.get(&x).unwrap(), f.state.inbox.get(&o).unwrap(), l.todos, l.version, queued(&f, "billing"), queued(&f, "ops"))
        };
        let before = snap();
        let busy = "먼저 6번을 보류나 완료하세요 (진행 중: t1 6. Keep-alive)";
        assert_eq!(f.call("dispatcher", "todo_start", json!({"todo": "t2"})).unwrap_err(), busy, "another owner's todo too");
        assert_eq!(f.call("dispatcher", "todo_start", json!({"todo": "t3"})).unwrap_err(), busy);
        assert_eq!(snap(), before, "nothing recorded, nothing sent");
        // held, another starts; the held one cannot resume while it runs
        f.call("dispatcher", "todo_hold", json!({"todo": "t1"})).unwrap();
        start(&f, "t2");
        let before = snap();
        let busy = "먼저 t2 할일을 보류나 완료하세요 (진행 중: t2 OTA 정리)";
        assert_eq!(f.call("dispatcher", "todo_resume", json!({"todo": "t1"})).unwrap_err(), busy, "no head number: the id");
        assert_eq!(f.call("dispatcher", "todo_start", json!({"todo": "t3"})).unwrap_err(), busy);
        assert_eq!(snap(), before, "no 「재개」, no 「시작」");
        // done, the held one resumes
        f.call("dispatcher", "todo_done", json!({"todo": "t2"})).unwrap();
        assert_eq!(f.call("dispatcher", "todo_resume", json!({"todo": "t1"})).unwrap(), json!({"todo": "t1", "state": "active"}));
        assert_eq!(queued(&f, "billing").last().unwrap(), &format!("[AgentBoard] 할일 재개 — 항목 {x}: 6. Keep-alive"));
    }

    /// START_HOLDS_ACTIVE = true (off by default): the running todo is held first — its owner
    /// hears 「보류」 — and the return names it in `held`.
    #[test]
    fn hold_active_policy_holds_the_running_todo_and_tells_its_owner() {
        let f = fx(TWO_MANAGERS);
        let x = post(&f, "billing", "X");
        let o = post(&f, "ops", "O");
        add_todo(&f, "billing", "a", &x);
        add_todo(&f, "ops", "b", &o);
        start(&f, "t1");
        let (nb, no) = (queued(&f, "billing").len(), queued(&f, "ops").len());
        let r = crate::todo_ops::start_with(&f.state, "t2", true).unwrap();
        assert_eq!(r, json!({"todo": "t2", "state": "active", "held": ["t1"]}));
        assert_eq!((todo_state(&f, "t1"), todo_state(&f, "t2")), (TodoState::Held, TodoState::Active));
        assert_eq!(queued(&f, "billing")[nb..], [format!("[AgentBoard] 할일 보류 — 항목 {x}: a")]);
        assert_eq!(queued(&f, "ops").len(), no + 1, "the start message");
        // resume the other way round: t2 held, t1 back
        let r = crate::todo_ops::resume_with(&f.state, "t1", true).unwrap();
        assert_eq!(r, json!({"todo": "t1", "state": "active", "held": ["t2"]}));
        assert_eq!(queued(&f, "ops").last().unwrap(), &format!("[AgentBoard] 할일 보류 — 항목 {o}: b"));
        assert_eq!(queued(&f, "billing").last().unwrap(), &format!("[AgentBoard] 할일 재개 — 항목 {x}: a"));
        assert_eq!(f.state.todos.active().map(|t| t.id), Some("t1".into()));
    }

    /// Adding to a close_proposed item keeps it there; starting the todo reopens it.
    #[test]
    fn todo_start_on_a_close_proposed_item_reopens_it() {
        let f = fx(TWO_MANAGERS);
        let id = post(&f, "billing", "정산");
        f.call("billing", "inbox_propose_close", json!({"item": id, "final_opinion": "끝"})).unwrap();
        add_todo(&f, "billing", "하나 더", &id);
        assert_eq!(f.state.inbox.get(&id).unwrap().state, ItemState::CloseProposed, "added only");
        start(&f, "t1");
        let it = f.state.inbox.get(&id).unwrap();
        assert_eq!(it.state, ItemState::InProgress);
        let n = it.timeline.len();
        assert_eq!((it.timeline[n - 2].kind.clone(), it.timeline[n - 1].kind.clone()), (TimelineKind::Reopened, TimelineKind::Todo));
        assert_eq!(it.timeline[n - 1].text, "시작: 하나 더");
    }

    /// Contract §1: a Manager's close proposal changes no todo (it shows on the card).
    #[test]
    fn propose_close_keeps_the_items_todos() {
        let f = fx(TWO_MANAGERS);
        let x = post(&f, "billing", "X");
        for t in ["a", "b", "c"] {
            add_todo(&f, "billing", t, &x);
        }
        start(&f, "t2");
        f.call("dispatcher", "todo_hold", json!({"todo": "t2"})).unwrap();
        start(&f, "t1");
        let before = f.state.todos.list();
        f.call("billing", "inbox_propose_close", json!({"item": x, "final_opinion": "끝"})).unwrap();
        assert_eq!(f.state.inbox.get(&x).unwrap().state, ItemState::CloseProposed);
        let after = f.state.todos.list();
        assert_eq!((after.todos, after.version), (before.todos, before.version), "the todos as they were");
        assert_eq!([todo_state(&f, "t1"), todo_state(&f, "t2"), todo_state(&f, "t3")], [TodoState::Active, TodoState::Held, TodoState::Waiting]);
    }

    /// Contract §7 (CONFIRM_ENDS_TODOS): the user's 완료 확인 ends every open todo of the item —
    /// waiting ones too — silently (the done notice goes to the dispatcher as before).
    #[test]
    fn confirm_done_ends_the_items_open_todos() {
        let f = fx(TWO_MANAGERS);
        let x = post(&f, "billing", "X");
        let y = post(&f, "billing", "Y");
        for (t, item) in [("a", &x), ("b", &x), ("c", &x), ("d", &y)] {
            add_todo(&f, "billing", t, item);
        }
        start(&f, "t2");
        f.call("dispatcher", "todo_hold", json!({"todo": "t2"})).unwrap();
        start(&f, "t1");
        f.call("billing", "inbox_propose_close", json!({"item": x, "final_opinion": "끝"})).unwrap();
        let n = queued(&f, "billing").len();
        crate::bridge::confirm_done_with(&f.state, &x, true).unwrap();
        assert_eq!(f.state.inbox.get(&x).unwrap().state, ItemState::Done);
        for id in ["t1", "t2", "t3"] {
            let t = f.state.todos.get(id).unwrap();
            assert_eq!((t.state, t.held_since.is_none(), t.ended.is_some()), (TodoState::Done, true, true), "{id}");
        }
        assert!(f.state.todos.get("t3").unwrap().started.is_none(), "done straight from waiting");
        assert_eq!(todo_state(&f, "t4"), TodoState::Waiting, "another item's todo stays");
        assert_eq!(queued(&f, "billing").len(), n, "no todo notice to the Manager");
        // the other policy: the item done, its todos untouched
        start(&f, "t4");
        f.call("billing", "inbox_propose_close", json!({"item": y, "final_opinion": "끝"})).unwrap();
        crate::bridge::confirm_done_with(&f.state, &y, false).unwrap();
        assert_eq!((f.state.inbox.get(&y).unwrap().state, todo_state(&f, "t4")), (ItemState::Done, TodoState::Active));
    }

    /// Contract §11.1 (Q2 완료 = 종료): todo_done from any open state, and the owner hears the
    /// two-line 「완료」 every time — a waiting todo too; the item untouched.
    #[test]
    fn todo_done_tells_the_owner_from_any_state() {
        let desc = list(Role::Dispatcher).into_iter().find(|t| t.name == "todo_done").unwrap().description;
        assert!(desc.contains("완료·종료") && desc.contains("대기·진행·보류 어디서든"), "{desc}");
        let f = fx(TWO_MANAGERS);
        let x = post(&f, "billing", "X");
        for t in ["a", "b", "c"] {
            add_todo(&f, "billing", t, &x);
        }
        start(&f, "t3");
        f.call("dispatcher", "todo_hold", json!({"todo": "t3"})).unwrap();
        start(&f, "t2");
        let n = queued(&f, "billing").len();
        let r = f.call("dispatcher", "todo_done", json!({"todo": "t1"})).unwrap();
        assert_eq!(r, json!({"todo": "t1", "state": "done"}));
        let done = |title: &str| format!("[AgentBoard] 할일 완료 — 항목 {x}: {title}\n사용자가 이 할일을 완료로 처리했다. 마무리 정리하고, 항목 전체가 끝났으면 inbox_propose_close.");
        assert_eq!(queued(&f, "billing")[n..], [done("a")], "waiting: 1 notice");
        f.call("dispatcher", "todo_done", json!({"todo": "t2"})).unwrap();
        assert_eq!(queued(&f, "billing")[n + 1..], [done("b")], "active: 1 notice");
        f.call("dispatcher", "todo_done", json!({"todo": "t3"})).unwrap();
        assert_eq!(queued(&f, "billing")[n + 2..], [done("c")], "held: 1 notice");
        assert!(queued(&f, "dispatcher").is_empty(), "straight to the owner");
        assert_eq!(f.state.inbox.get(&x).unwrap().state, ItemState::InProgress, "the item is the user's 완료 확인");
        assert_eq!(f.call("dispatcher", "todo_done", json!({"todo": "t1"})).unwrap_err(), "끝난 할일입니다: t1");
        assert!(f.call("dispatcher", "todo_done", json!({"todo": "nope"})).unwrap_err().contains("찾을 수 없습니다"));
        // finished todos refuse move/hold/resume/start
        for (tool, args) in [
            ("todo_move", json!({"todo": "t1", "position": 1})),
            ("todo_hold", json!({"todo": "t1"})),
            ("todo_resume", json!({"todo": "t1"})),
            ("todo_start", json!({"todo": "t1"})),
        ] {
            let e = f.call("dispatcher", tool, args).unwrap_err();
            assert!(e.contains("끝난 할일"), "{tool}: {e}");
        }
    }

    #[test]
    fn move_hold_resume_remove_clear_tell_the_owner() {
        let f = fx(TWO_MANAGERS);
        let b = post(&f, "billing", "B");
        let o = post(&f, "ops", "O");
        for (owner, title, item) in [("billing", "b1", &b), ("billing", "b2", &b), ("ops", "o1", &o), ("ops", "o2", &o)] {
            add_todo(&f, owner, title, item);
        }
        // one 진행 at a time: t1, t2 held, t3 active
        for t in ["t1", "t2"] {
            start(&f, t);
            f.call("dispatcher", "todo_hold", json!({"todo": t})).unwrap();
        }
        start(&f, "t3");
        let n_b = || queued(&f, "billing").len();
        let n_o = || queued(&f, "ops").len();
        // 「먼저」: only an active todo that newly becomes the top
        let before = n_o();
        f.call("dispatcher", "todo_move", json!({"todo": "t4", "position": 1})).unwrap();
        assert_eq!(n_o(), before, "a waiting todo to the top: no 「먼저」");
        assert_eq!(todo_ids(&f), ["t4", "t1", "t2", "t3"]);
        let r = f.call("dispatcher", "todo_move", json!({"todo": "t3", "position": 1})).unwrap();
        assert_eq!(r["position"].as_u64(), Some(1));
        assert_eq!(queued(&f, "ops").last().unwrap(), &format!("[AgentBoard] 할일 먼저 — 항목 {o}: o1 — 다른 일보다 먼저 하라."));
        assert_eq!(n_o(), before + 1);
        assert_eq!(todo_ids(&f), ["t3", "t4", "t1", "t2"]);
        f.call("dispatcher", "todo_move", json!({"todo": "t3", "position": 1})).unwrap();
        f.call("dispatcher", "todo_move", json!({"todo": "t1", "position": 99})).unwrap();
        assert_eq!(n_o(), before + 1, "only a new top is told");
        assert_eq!(todo_ids(&f), ["t3", "t4", "t2", "t1"]);
        assert!(f.call("dispatcher", "todo_move", json!({"todo": "t1", "position": 0})).unwrap_err().contains("1 이상"));
        // hold / resume
        f.call("dispatcher", "todo_hold", json!({"todo": "t3"})).unwrap();
        assert_eq!(queued(&f, "ops").last().unwrap(), &format!("[AgentBoard] 할일 보류 — 항목 {o}: o1"));
        assert!(f.call("dispatcher", "todo_hold", json!({"todo": "t3"})).unwrap_err().contains("이미 보류"));
        let no = n_o();
        assert!(f.call("dispatcher", "todo_hold", json!({"todo": "t4"})).unwrap_err().contains("대기 중인 할일입니다"));
        assert!(f.call("dispatcher", "todo_resume", json!({"todo": "t4"})).unwrap_err().contains("보류 중인 할일이 아닙니다"));
        assert_eq!((n_o(), todo_state(&f, "t4")), (no, TodoState::Waiting));
        f.call("dispatcher", "todo_resume", json!({"todo": "t3"})).unwrap();
        assert_eq!(queued(&f, "ops").last().unwrap(), &format!("[AgentBoard] 할일 재개 — 항목 {o}: o1"));
        // remove: 「취소」 only for an underway todo
        let no = n_o();
        f.call("dispatcher", "todo_remove", json!({"todo": "t4"})).unwrap();
        assert_eq!(n_o(), no, "a waiting todo: removed silently");
        f.call("dispatcher", "todo_remove", json!({"todo": "t2"})).unwrap();
        assert_eq!(queued(&f, "billing").last().unwrap(), &format!("[AgentBoard] 할일 취소 — 항목 {b}: b2"));
        assert_eq!(f.state.inbox.get(&b).unwrap().state, ItemState::InProgress, "removing does not touch the item");
        // clear: 「취소」 for the underway ones only
        add_todo(&f, "billing", "b3", &b);
        let (nb, no) = (n_b(), n_o());
        let r = f.call("dispatcher", "todo_clear", json!({})).unwrap();
        assert_eq!((r["removed"].as_u64(), r["cancelled"].as_u64()), (Some(3), Some(2)));
        assert_eq!((n_b(), n_o()), (nb + 1, no + 1));
        assert!(f.state.todos.list().todos.is_empty());
    }

    // ── 할일 칸에서 직접 바꾸기 (2026-12-02 todo-actions §1·§2): `todo_ops::user_change` ──

    fn change(f: &Fx, id: &str, action: &str) -> Result<Value, String> {
        crate::todo_ops::user_change(&f.state, id, action)
    }

    /// s on a waiting todo = todo_start: 진행, the item in progress with 「시작: …」 last, one start
    /// message straight to the owner (not via the dispatcher).
    #[test]
    fn user_change_start_on_a_waiting_todo_is_todo_start() {
        let f = fx(TWO_MANAGERS);
        let id = post(&f, "billing", "정산 배치");
        add_todo(&f, "billing", "6. 재실행", &id);
        assert_eq!(change(&f, "t1", "start").unwrap(), json!({"todo": "t1", "state": "active"}));
        assert_eq!(todo_state(&f, "t1"), TodoState::Active);
        let it = f.state.inbox.get(&id).unwrap();
        assert_eq!(it.state, ItemState::InProgress);
        let last = it.timeline.last().unwrap();
        assert_eq!((last.kind.clone(), last.who.as_str(), last.text.as_str()), (TimelineKind::Todo, "user", "시작: 6. 재실행"));
        let q = queued(&f, "billing");
        assert_eq!(q.len(), 1, "start = 1 message: {q:?}");
        assert!(q[0].starts_with(&format!("[AgentBoard] 할일 — 항목 {id} (billing): 6. 재실행")), "{}", q[0]);
        assert!(queued(&f, "dispatcher").is_empty(), "not through the dispatcher");
    }

    /// s on a held todo = todo_resume (the app picks by the state): 진행 and the owner hears 「재개」.
    #[test]
    fn user_change_start_on_a_held_todo_resumes_it() {
        let f = fx(TWO_MANAGERS);
        let x = post(&f, "billing", "X");
        add_todo(&f, "billing", "a", &x);
        change(&f, "t1", "start").unwrap();
        change(&f, "t1", "hold").unwrap();
        let n = queued(&f, "billing").len();
        assert_eq!(change(&f, "t1", "start").unwrap(), json!({"todo": "t1", "state": "active"}));
        assert_eq!(todo_state(&f, "t1"), TodoState::Active);
        assert_eq!(queued(&f, "billing")[n..], [format!("[AgentBoard] 할일 재개 — 항목 {x}: a")]);
    }

    /// One 진행 at a time: s while another todo is active is the core's busy refusal — nothing
    /// recorded (todo list and version, the item) and nothing sent; the same for a held one.
    #[test]
    fn user_change_start_refuses_while_another_is_active_and_records_nothing() {
        let f = fx(TWO_MANAGERS);
        let x = post(&f, "billing", "X");
        let o = post(&f, "ops", "O");
        add_todo(&f, "billing", "6. Keep-alive", &x);
        add_todo(&f, "ops", "b", &o);
        add_todo(&f, "ops", "c", &o);
        change(&f, "t3", "start").unwrap();
        change(&f, "t3", "hold").unwrap();
        change(&f, "t1", "start").unwrap();
        let snap = || {
            let l = f.state.todos.list();
            (f.state.inbox.get(&x).unwrap(), f.state.inbox.get(&o).unwrap(), l.todos, l.version, queued(&f, "billing"), queued(&f, "ops"))
        };
        let before = snap();
        let busy = "먼저 6번을 보류나 완료하세요 (진행 중: t1 6. Keep-alive)";
        assert_eq!(change(&f, "t2", "start").unwrap_err(), busy, "waiting");
        assert_eq!(change(&f, "t3", "start").unwrap_err(), busy, "held");
        assert_eq!(change(&f, "t1", "start").unwrap_err(), "이미 진행 중인 할일입니다: t1");
        assert_eq!(snap(), before, "nothing recorded, nothing sent");
    }

    /// b = todo_hold: 진행 → 보류 and the owner hears 「보류」; a waiting todo is the core's refusal.
    #[test]
    fn user_change_hold_holds_an_active_todo_and_refuses_a_waiting_one() {
        let f = fx(TWO_MANAGERS);
        let x = post(&f, "billing", "X");
        add_todo(&f, "billing", "a", &x);
        add_todo(&f, "billing", "b", &x);
        change(&f, "t1", "start").unwrap();
        let n = queued(&f, "billing").len();
        assert_eq!(change(&f, "t1", "hold").unwrap(), json!({"todo": "t1", "state": "held"}));
        assert_eq!(todo_state(&f, "t1"), TodoState::Held);
        assert_eq!(queued(&f, "billing")[n..], [format!("[AgentBoard] 할일 보류 — 항목 {x}: a")]);
        let before = (f.state.todos.list(), queued(&f, "billing"));
        assert!(change(&f, "t2", "hold").unwrap_err().contains("대기 중인 할일입니다"));
        assert!(change(&f, "t1", "hold").unwrap_err().contains("이미 보류"));
        let after = f.state.todos.list();
        assert_eq!((after.todos, after.version, queued(&f, "billing")), (before.0.todos, before.0.version, before.1));
    }

    /// c = todo_done from 대기·진행·보류, the owner hears 「완료」 each time; a done one is refused.
    #[test]
    fn user_change_done_ends_a_todo_from_any_open_state() {
        let f = fx(TWO_MANAGERS);
        let x = post(&f, "billing", "X");
        for t in ["a", "b", "c"] {
            add_todo(&f, "billing", t, &x);
        }
        change(&f, "t3", "start").unwrap();
        change(&f, "t3", "hold").unwrap();
        change(&f, "t2", "start").unwrap();
        let n = queued(&f, "billing").len();
        for (i, id) in ["t1", "t2", "t3"].into_iter().enumerate() {
            assert_eq!(change(&f, id, "done").unwrap(), json!({"todo": id, "state": "done"}));
            assert_eq!(todo_state(&f, id), TodoState::Done);
            assert_eq!(queued(&f, "billing").len(), n + i + 1, "{id}: 1 notice");
            assert!(queued(&f, "billing").last().unwrap().starts_with(&format!("[AgentBoard] 할일 완료 — 항목 {x}: ")));
        }
        assert_eq!(change(&f, "t1", "done").unwrap_err(), "끝난 할일입니다: t1");
        assert_eq!(change(&f, "t1", "start").unwrap_err(), "끝난 할일입니다: t1");
        assert!(change(&f, "t1", "hold").unwrap_err().contains("끝난 할일"));
        assert_eq!(f.state.inbox.get(&x).unwrap().state, ItemState::InProgress, "the item is the user's 종료 (c in the inbox)");
    }

    /// Only start / hold / done; an unknown id is the core's not_found. Nothing recorded.
    #[test]
    fn user_change_refuses_an_unknown_action_or_todo() {
        let f = fx(TWO_MANAGERS);
        let x = post(&f, "billing", "X");
        add_todo(&f, "billing", "a", &x);
        let before = f.state.todos.list();
        for a in ["x", "resume", "remove", "", "START"] {
            assert_eq!(change(&f, "t1", a).unwrap_err(), format!("알 수 없는 동작입니다: {a}"));
        }
        for a in ["start", "hold", "done"] {
            assert_eq!(change(&f, "nope", a).unwrap_err(), "할일을 찾을 수 없습니다: nope", "{a}");
        }
        let after = f.state.todos.list();
        assert_eq!((after.todos, after.version), (before.todos, before.version));
        assert!(queued(&f, "billing").is_empty());
    }

    /// The Tauri command body (`todo_change_in`) returns the warning only: None when the owner
    /// was told, Some(reason) when the notice could not be queued (the change stands).
    #[test]
    fn todo_change_command_returns_the_warning_only() {
        let f = fx(TWO_MANAGERS);
        let x = post(&f, "billing", "X");
        add_todo(&f, "billing", "a", &x);
        assert_eq!(crate::todo_change_in(&f.state, "t1", "start"), Ok(None));
        set_status(&f, "billing", PaneStatus::Exited { code: 0 });
        let w = crate::todo_change_in(&f.state, "t1", "hold").unwrap().expect("a warning");
        assert!(w.contains("담당 Manager에게 알리지 못했습니다"), "{w}");
        assert_eq!(todo_state(&f, "t1"), TodoState::Held, "the hold stands");
        assert!(crate::todo_change_in(&f.state, "t1", "x").unwrap_err().contains("알 수 없는 동작입니다"));
    }

    /// Remote rpc (plan §3): `todo_change` runs the same body from a remote client — a waiting
    /// todo goes 진행, the reply is the warning (null), refusals come back as the Korean text.
    #[test]
    fn remote_rpc_todo_change_runs_the_same_body() {
        use crate::remote::rpc;
        let f = fx(TWO_MANAGERS);
        let x = post(&f, "billing", "X");
        add_todo(&f, "billing", "a", &x);
        add_todo(&f, "billing", "b", &x);
        let r = rpc::dispatch(&f.state, "todo_change", &json!({"id": "t1", "action": "start"})).unwrap();
        assert_eq!(r, Value::Null);
        assert_eq!(todo_state(&f, "t1"), TodoState::Active);
        assert_eq!(queued(&f, "billing").len(), 1);
        let e = rpc::dispatch(&f.state, "todo_change", &json!({"id": "t2", "action": "start"})).unwrap_err();
        assert_eq!(e, json!("먼저 t1 할일을 보류나 완료하세요 (진행 중: t1 a)"));
        let e = rpc::dispatch(&f.state, "todo_change", &json!({"id": "t2"})).unwrap_err();
        assert_eq!(e, json!("인자가 잘못되었습니다: action"));
    }

    /// 인박스 항목 삭제 (2026-11-30; 기록 완전 삭제 12-02): dispatcher-only `inbox_delete`
    /// removes the item's record (no archive copy), takes its todos out and tells the owner
    /// Manager once (the underway todos named — a waiting one was never sent) — a done item with
    /// no underway todo is deleted silently.
    #[test]
    fn inbox_delete_removes_the_record_cancels_todos_and_tells_the_owner_once() {
        assert!(allowed("inbox_delete", Role::Dispatcher));
        for r in [Role::Manager, Role::Handover, Role::Lead, Role::Member] {
            assert!(!allowed("inbox_delete", r), "{}", r.as_str());
        }
        let desc = list(Role::Dispatcher).into_iter().find(|t| t.name == "inbox_delete").unwrap().description;
        assert!(desc.contains("기록이 완전히 지워지고 되돌릴 수 없습니다") && !desc.contains("보관"), "{desc}");
        let f = fx(TWO_MANAGERS);
        let b = post(&f, "billing", "B 항목");
        let o = post(&f, "ops", "O");
        for (owner, title, item) in [("billing", "b1", &b), ("ops", "o1", &o), ("billing", "b2", &b), ("billing", "b3", &b)] {
            add_todo(&f, owner, title, item);
        }
        start(&f, "t3");
        f.call("dispatcher", "todo_hold", json!({"todo": "t3"})).unwrap();
        start(&f, "t1");
        let n = queued(&f, "billing").len();
        let r = f.call("dispatcher", "inbox_delete", json!({"item": b})).unwrap();
        assert_eq!((r["deleted"].as_str(), r["cancelled"].as_u64()), (Some(b.as_str()), Some(2)));
        assert_eq!(r["warnings"].as_array().unwrap().len(), 0, "{r}");
        assert!(f.state.inbox.get(&b).is_none());
        let dir = f.state.inbox.dir().to_path_buf();
        assert!(!dir.join(format!("{b}.json")).exists(), "the record is gone");
        let archived = std::fs::read_dir(dir.join(crate::inbox::ARCHIVE_DIR)).map(|d| d.count()).unwrap_or(0);
        assert_eq!(archived, 0, "no archive copy");
        assert_eq!(todo_ids(&f), ["t2"], "the waiting t4 left too");
        let q = queued(&f, "billing");
        assert_eq!(q.len(), n + 1, "one notice");
        assert_eq!(
            q.last().unwrap(),
            &format!("[AgentBoard] 인박스 항목 삭제 — 항목 {b} (billing): B 항목\n사용자가 이 항목을 삭제했다(기록 삭제). 이 항목 일은 멈춘다.\n함께 취소된 할일: t1 b1, t3 b2")
        );
        assert!(queued(&f, "dispatcher").is_empty());
        // a done item with only a waiting todo: deleted, nobody told
        f.call("ops", "inbox_propose_close", json!({"item": o, "final_opinion": "끝"})).unwrap();
        f.state.inbox.confirm_done(&o).unwrap();
        let n_o = queued(&f, "ops").len();
        let r = f.call("dispatcher", "inbox_delete", json!({"item": o})).unwrap();
        assert_eq!(r["cancelled"].as_u64(), Some(0));
        assert_eq!(queued(&f, "ops").len(), n_o, "done item: no notice");
        assert!(todo_ids(&f).is_empty(), "its todo left too");
        assert!(f.call("dispatcher", "inbox_delete", json!({"item": o})).unwrap_err().contains(&o));
        assert!(f.call("billing", "inbox_delete", json!({"item": b})).unwrap_err().contains("inbox_delete"));
    }

    /// 종료를 사용자 말로 (2026-12-01, expense 항목; 직접 종료 12-02): dispatcher-only
    /// `inbox_confirm_done` does what the inbox's 「종료 (c)」 does — any open state → `done`
    /// (recorded as the user's), the item's unfinished todos done too, one 「인박스 종료 확인」
    /// notice to the dispatcher for the owner (「종료 제안 전」 when the Manager had not proposed)
    /// — and refuses a done item.
    #[test]
    fn inbox_confirm_done_is_the_users_close_through_the_dispatcher() {
        assert!(allowed("inbox_confirm_done", Role::Dispatcher));
        for r in [Role::Manager, Role::Handover, Role::Lead, Role::Member] {
            assert!(!allowed("inbox_confirm_done", r), "{}", r.as_str());
        }
        let desc = list(Role::Dispatcher).into_iter().find(|t| t.name == "inbox_confirm_done").unwrap().description;
        assert!(desc.contains("「종료 (c)」") && desc.contains("종료 제안 전이어도 완료로 바뀝니다"), "{desc}");
        assert!(!desc.contains("종료 제안된 항목만"), "{desc}");
        let f = fx(TWO_MANAGERS);
        let b = post(&f, "billing", "B 항목");
        let o = post(&f, "ops", "O 항목");
        add_todo(&f, "billing", "b1", &b);
        add_todo(&f, "billing", "b2", &b);
        add_todo(&f, "ops", "o1", &o);
        // not proposed yet (new, todos waiting): closed all the same
        assert_eq!(f.state.inbox.get(&b).unwrap().state, ItemState::New);
        let r = f.call("dispatcher", "inbox_confirm_done", json!({"item": b})).unwrap();
        assert_eq!(r, json!({"item": b, "state": "done"}));
        let it = f.state.inbox.get(&b).unwrap();
        assert_eq!(it.state, ItemState::Done);
        assert!(it.read);
        let last = it.timeline.last().unwrap();
        assert_eq!((last.who.as_str(), &last.kind), (crate::inbox::WHO_USER, &TimelineKind::Done));
        assert_eq!([todo_state(&f, "t1"), todo_state(&f, "t2")], [TodoState::Done, TodoState::Done], "its open todos end too");
        assert_eq!(todo_state(&f, "t3"), TodoState::Waiting, "another item's todo stays");
        let q = queued(&f, "dispatcher");
        assert_eq!(q.len(), 1, "the app's own close notice, as after 「종료 (c)」");
        assert!(q[0].contains("인박스 종료 확인") && q[0].contains(&b) && q[0].contains("@billing"), "{}", q[0]);
        assert!(q[0].contains("사용자가 종료 처리했다(종료 제안 전)"), "{}", q[0]);
        // proposed: the usual wording
        f.call("ops", "inbox_propose_close", json!({"item": o, "final_opinion": "끝"})).unwrap();
        f.call("dispatcher", "inbox_confirm_done", json!({"item": o})).unwrap();
        let q = queued(&f, "dispatcher");
        assert_eq!(q.len(), 2);
        assert!(q[1].contains("사용자가 종료를 확인했다") && !q[1].contains("종료 제안 전"), "{}", q[1]);
        // done already: refused, nothing sent; unknown id, wrong role, missing argument
        assert_eq!(f.call("dispatcher", "inbox_confirm_done", json!({"item": b})).unwrap_err(), "이미 완료된 항목입니다");
        assert_eq!(queued(&f, "dispatcher").len(), 2);
        assert!(f.call("dispatcher", "inbox_confirm_done", json!({"item": "20990101-000000-0000"})).is_err());
        assert!(f.call("billing", "inbox_confirm_done", json!({"item": b})).unwrap_err().contains("inbox_confirm_done"));
        assert!(f.call("dispatcher", "inbox_confirm_done", json!({})).unwrap_err().contains("item"));
    }

    #[test]
    fn notices_that_cannot_be_sent_come_back_as_warnings() {
        let f = fx(TWO_MANAGERS);
        let b = post(&f, "billing", "B");
        add_todo(&f, "billing", "b1", &b);
        add_todo(&f, "billing", "b2", &b);
        start(&f, "t2");
        f.call("dispatcher", "todo_hold", json!({"todo": "t2"})).unwrap();
        start(&f, "t1");
        set_status(&f, "billing", PaneStatus::Exited { code: 0 });
        let r = f.call("dispatcher", "todo_hold", json!({"todo": "t1"})).unwrap();
        assert!(r["warning"].as_str().is_some_and(|w| w.contains("알리지 못했습니다")), "{r}");
        assert_eq!(todo_state(&f, "t1"), TodoState::Held, "the change stays");
        let r = f.call("dispatcher", "todo_done", json!({"todo": "t2"})).unwrap();
        assert!(r["warning"].as_str().is_some_and(|w| w.contains("알리지 못했습니다")), "{r}");
        assert_eq!(todo_state(&f, "t2"), TodoState::Done, "the change stays");
        let r = f.call("dispatcher", "todo_clear", json!({})).unwrap();
        assert_eq!(r["warnings"].as_array().unwrap().len(), 1);
    }

    // ── 결정 대기 (inbox ask, 2026-12-04) ──

    use crate::workspace::AttentionKind;

    /// (attention, reason, kind) of `who`'s pane.
    fn att(f: &Fx, who: &str) -> (bool, Option<String>, Option<AttentionKind>) {
        let pane = f.who(who).pane;
        let ws = f.state.ws.lock().unwrap();
        let p = &ws.panes[&pane];
        (p.attention, p.attention_reason.clone(), p.attention_kind)
    }
    fn clear_att(f: &Fx, who: &str) {
        let pane = f.who(who).pane;
        launcher::execute(&f.state, WsCommand::SetAttention { pane, on: false, reason: None, kind: None }).unwrap();
    }
    fn post_asking(f: &Fx, who: &str, title: &str) -> String {
        let args = json!({"title": title, "check": [], "risk": [], "source": "s", "ask": format!("{title}?")});
        f.call(who, "inbox_post", args).unwrap().as_str().unwrap().to_string()
    }

    /// inbox_post with `ask` and inbox_ask: the item waits for a decision and the caller's pane
    /// gets the ⚠ 「결정 대기: …」 (kind question) once per change — not for a retry or the
    /// same ask again. Turning it off leaves a ⚠ already shown. inbox_list carries the fields.
    #[test]
    fn inbox_post_and_inbox_ask_mark_the_item_and_flag_the_managers_pane() {
        let f = fx(TWO_MANAGERS);
        let args = json!({"title": "배포", "check": [], "risk": [], "source": "s", "ask": "오늘\n배포할까요?"});
        let id = f.call("billing", "inbox_post", args.clone()).unwrap();
        let id = id.as_str().expect("the reply stays the bare id").to_string();
        let it = f.state.inbox.get(&id).unwrap();
        assert_eq!((it.ask.as_deref(), it.ask_kind), (Some("오늘 배포할까요?"), Some(AskKind::Question)));
        assert_eq!(att(&f, "billing"), (true, Some("결정 대기: 오늘 배포할까요?".into()), Some(AttentionKind::Question)));
        assert!(!att(&f, "ops").0);
        // a retried post: the same id, no ⚠ again
        clear_att(&f, "billing");
        assert_eq!(f.call("billing", "inbox_post", args).unwrap(), json!(id));
        assert!(!att(&f, "billing").0);
        // inbox_list: the fields as in the file (camelCase)
        let l = f.call("billing", "inbox_list", json!({})).unwrap();
        assert_eq!((&l[0]["ask"], &l[0]["askKind"]), (&json!("오늘 배포할까요?"), &json!("question")));
        assert!(l[0]["askedAt"].is_string(), "{l}");
        // a change: ⚠ with the new question
        let r = f.call("billing", "inbox_ask", json!({"item": id, "ask": "v2 배포 승인", "ask_kind": "approval"})).unwrap();
        let r = r.as_str().unwrap().to_string();
        assert!(r.starts_with("결정 대기(승인)로 표시했습니다.") && r.contains("⚠") && r.contains("inbox_ask(item, '')"), "{r}");
        assert_eq!(att(&f, "billing").1.as_deref(), Some("결정 대기: v2 배포 승인"));
        // the same again: nothing, no ⚠
        clear_att(&f, "billing");
        let r = f.call("billing", "inbox_ask", json!({"item": id, "ask": "v2 배포 승인", "ask_kind": "approval"})).unwrap();
        assert!(r.as_str().unwrap().contains("바뀐 것 없음"), "{r}");
        assert!(!att(&f, "billing").0);
        // off with a blank ask: the ask goes, the ⚠ shown stays (looking at the pane clears it)
        f.call("billing", "inbox_ask", json!({"item": id, "ask": "다시 물음?"})).unwrap();
        assert!(att(&f, "billing").0);
        assert_eq!(f.call("billing", "inbox_ask", json!({"item": id, "ask": " \n"})).unwrap(), json!("결정 대기를 껐습니다."));
        assert!(att(&f, "billing").0, "a ⚠ already shown stays");
        let it = f.state.inbox.get(&id).unwrap();
        assert_eq!((it.ask.clone(), it.timeline.last().unwrap().text.as_str()), (None, "결정 답함(Manager): 다시 물음?"));
        let r = f.call("billing", "inbox_ask", json!({"item": id, "ask": ""})).unwrap();
        assert!(r.as_str().unwrap().contains("결정 대기가 아닌 항목"), "{r}");
        let l = f.call("billing", "inbox_list", json!({})).unwrap();
        assert!(l[0].get("ask").is_none() && l[0].get("askKind").is_none() && l[0].get("askedAt").is_none(), "{l}");
        // an ask_kind given with the post
        let a = f.call("billing", "inbox_post", json!({"title": "PR", "check": [], "risk": [], "source": "s", "ask": "PR 올려도 될까요", "ask_kind": "approval"})).unwrap();
        assert_eq!(f.state.inbox.get(a.as_str().unwrap()).unwrap().ask_kind, Some(AskKind::Approval));
    }

    /// inbox_ask is the owner Manager's; arguments are checked before anything changes.
    #[test]
    fn inbox_ask_checks_its_arguments_and_the_owner() {
        let f = fx(TWO_MANAGERS);
        let id = post(&f, "billing", "정산");
        for (args, want) in [
            (json!({"item": id}), "ask"),
            (json!({"ask": "x"}), "item"),
            (json!({"item": id, "ask": 3}), "문자열"),
            (json!({"item": id, "ask": "x", "ask_kind": "maybe"}), "ask_kind"),
            (json!({"item": id, "ask": " ", "ask_kind": "approval"}), "와 함께만"),
            (json!({"item": id, "ask": "x".repeat(TEXT_MAX_BYTES + 1)}), "너무 깁니다"),
            (json!({"item": "20990101-000000-0000", "ask": "x"}), "20990101-000000-0000"),
        ] {
            let e = f.call("billing", "inbox_ask", args.clone()).unwrap_err();
            assert!(e.contains(want), "{args}: {e}");
        }
        // inbox_post: ask_kind without an ask is refused, nothing posted
        let e = f.call("billing", "inbox_post", json!({"title": "t", "check": [], "risk": [], "source": "s", "ask_kind": "approval"})).unwrap_err();
        assert!(e.contains("와 함께만"), "{e}");
        assert_eq!(f.state.inbox.list(true).items.len(), 1);
        // another Manager's item, a role without the tool
        assert!(f.call("ops", "inbox_ask", json!({"item": id, "ask": "x"})).unwrap_err().contains("담당"));
        assert!(f.call("dispatcher", "inbox_ask", json!({"item": id, "ask": "x"})).unwrap_err().contains("inbox_ask"));
        assert!(!att(&f, "billing").0 && !att(&f, "ops").0);
        assert_eq!(f.state.inbox.get(&id).unwrap().timeline.len(), 1, "nothing recorded");
        // a close-proposed item refuses it, no ⚠
        f.call("billing", "inbox_propose_close", json!({"item": id, "final_opinion": "끝"})).unwrap();
        let e = f.call("billing", "inbox_ask", json!({"item": id, "ask": "x"})).unwrap_err();
        assert!(e.contains("종료 제안"), "{e}");
        assert!(!att(&f, "billing").0);
    }

    /// The user's answers turn the ask off through the real paths — 종료 (inbox_confirm_done,
    /// the same body as 「종료 (c)」), 「할일로 (i)」 (todo_ops::request), delete — and so does
    /// the Manager's close proposal. Afterwards nothing waits for a decision.
    #[test]
    fn every_answer_path_turns_the_ask_off() {
        let f = fx(TWO_MANAGERS);
        let a = post_asking(&f, "billing", "a");
        f.call("dispatcher", "inbox_confirm_done", json!({"item": a})).unwrap();
        let it = f.state.inbox.get(&a).unwrap();
        assert!(it.ask.is_none() && it.timeline.iter().any(|e| e.who == "user" && e.text == "결정 답함(종료 확인): a?"), "{it:?}");
        let b = post_asking(&f, "billing", "b");
        crate::todo_ops::request(&f.state, &b, "할일", "").unwrap();
        let it = f.state.inbox.get(&b).unwrap();
        assert!(it.ask.is_none() && it.timeline.iter().any(|e| e.who == "user" && e.text == "결정 답함(할일로): b?"), "{it:?}");
        let c = post_asking(&f, "billing", "c");
        f.call("dispatcher", "inbox_delete", json!({"item": c})).unwrap();
        assert!(f.state.inbox.get(&c).is_none());
        let d = post_asking(&f, "billing", "d");
        f.call("billing", "inbox_propose_close", json!({"item": d, "final_opinion": "끝"})).unwrap();
        let it = f.state.inbox.get(&d).unwrap();
        assert!(it.ask.is_none() && it.timeline.iter().any(|e| e.who == "billing" && e.text == "결정 답함(종료 제안): d?"), "{it:?}");
        assert!(f.state.inbox.list(true).items.iter().all(|i| !i.awaits_decision()));
    }
}
