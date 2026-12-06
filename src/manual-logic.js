// 「사용 설명서 열기」 (plan 261206 설치판 사용설명서 M4·M5): the app copies the bundled manual to
// <workspaceRoot>/.agentboard/manual at start (manual.rs); this command opens its guide README as a
// document pane. No DOM access: unit-tested in Node.

/** The guide's table of contents in the app-managed copy (relative to workspaceRoot). */
export const MANUAL_README = '.agentboard/manual/docs/guide/README.md';

/** Hidden palette search words of `app.manual`. */
export const MANUAL_WORDS = '사용설명서 설명서 도움말 매뉴얼 가이드 help guide manual';

/** Shown when this build carries no manual copy (`tauri dev`, a failed copy with none left). */
export const NO_MANUAL = '이 실행판에는 사용 설명서가 들어 있지 않습니다';

/**
 * `app.manual`: `read(path)` (doc_read) checks the copy is there, then `open(path)` (OpenDoc:
 * focuses the pane already showing it, else a new document pane). Without a copy only the notice
 * `notify(NO_MANUAL)` is shown, never the general 「파일을 찾을 수 없습니다」 error. Resolves true
 * when it opened.
 */
export async function openManual({ read, open, notify }) {
  try {
    await read(MANUAL_README);
  } catch (_) {
    notify(NO_MANUAL);
    return false;
  }
  open(MANUAL_README);
  return true;
}
