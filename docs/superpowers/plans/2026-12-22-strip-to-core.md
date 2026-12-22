# Strip Grail to record, transcribe, summarize: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Reduce Grail to a free, local Windows app that records meetings, transcribes them live with on-device Whisper, and summarizes them with the user's Claude Code CLI.

**Architecture:** Prune the existing desktop app in place. First add a `claude_code` LLM adapter beside the existing `ProviderAdapter` implementations and switch Whisper to live mode, then delete feature areas one phase at a time, building and committing after each.

**Tech Stack:** Rust (GPUI desktop app in `apps/desktop`, its own Cargo workspace), shared crates under `crates/`, whisper.cpp through `crates/whisper-local`, the `claude` CLI 2.1.354.

**Spec:** `docs/superpowers/specs/2026-12-22-strip-to-core-design.md`

## Global Constraints

- Windows 11 x86_64 only; macOS, Linux, mobile, watch, and web code is deleted.
- No network calls except the Whisper model download from `models.anarlog.so` and the `claude` CLI's own traffic.
- Never use Claude Code's OAuth client ID or identity string; the `claude` subscription provider is removed.
- Nothing kept is paywalled: remove Pro checks on kept features.
- No breaking SQLite migrations; the schema stays.
- `CLAUDE.md`: no fallback values or placeholder labels, format changed files with `corepack pnpm exec dprint fmt --allow-no-files <files>`, keep the names that must not be renamed.
- Build from the VS 2022 x64 developer environment (`vcvars64.bat`) with `LIBCLANG_PATH=C:\Program Files\LLVM\bin`.

## Review Focus

- `claude` not on `PATH`: the summary shows a clear error naming the missing CLI, with no fallback provider. Test in Task 1.
- `claude` exits non-zero or reports `"is_error": true` (for example, signed out or rate-limited): its message reaches the summary error slot. Test in Task 1.
- A long transcript sent on stdin: the full prompt is written before stdout is read, so a large transcript does not deadlock. Test in Task 1 with a prompt over 1 MB against a fake CLI.
- Cancelling a summary mid-stream kills the `claude` process. Test in Task 1.
- A Whisper model that has not been downloaded yet when recording starts: the existing setup notice still appears instead of a silent empty transcript. Checked manually in Task 2.

---

### Task 0: Commit the i18n magic fix

**Files:**

- Modify: `apps/desktop/build.rs:395`, `apps/desktop/src/i18n.rs:91`, `CLAUDE.md` (already edited)

- [ ] Run `cargo test --locked -p desktop-gpui i18n` in `apps/desktop`. Expected: the i18n tests pass.
- [ ] Commit with the message "Fix i18n catalog magic to 4 bytes".

### Task 1: Claude Code LLM provider

**Files:**

- Create: `apps/desktop/src/meeting/claude_code.rs`
- Modify: `apps/desktop/src/meeting/mod.rs` (module declaration), `apps/desktop/src/meeting/provider.rs` (`ai_resolver`), `apps/desktop/src/product/provider_catalog.rs` (LLM list), `apps/desktop/src/product/providers.rs` (no key or base URL needed for `claude_code`)

**Interfaces:**

- Produces: `pub const PROVIDER: &str = "claude_code";`, `pub struct ClaudeCodeModel { program: PathBuf }`, `pub fn resolve() -> Result<ClaudeCodeModel>`, `impl ProviderAdapter for ClaudeCodeModel`.
- Consumes: `meeting::ai::{ProviderAdapter, ProviderEvent, Request, Part, Role}`.

Behavior:

- `resolve()` finds `claude` on `PATH` (`claude.exe` on Windows). If it is missing, it returns `failure("Claude Code isn't installed. Install it and sign in, then try again.")`.
- `stream()` builds `(instructions, prompt)` the way `antigravity::prompt` does (copy the function, since antigravity is deleted later), then spawns `claude -p --output-format stream-json --include-partial-messages --verbose --tools "" --strict-mcp-config --no-session-persistence --disable-slash-commands --setting-sources "" --system-prompt <instructions>`. The working directory is a new empty temporary directory, removed when the stream ends. The prompt goes to stdin on a separate task, and stdin is closed after writing.
- For each stdout line parsed as JSON:
  - `{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":T}}}` yields `ProviderEvent::Text(T)`, or is buffered when `request.structured` is set. In that case yield one `Text` with the fenced JSON unwrapped at the end, like `antigravity::unfence`.
  - `{"type":"result","is_error":true,"result":M}` yields `Err(failure(M))`.
  - Ignore other lines.
- Non-zero exit with no `result` line yields `Err(failure(<last stderr line>))`.
- Cancellation (`request.cancellation`) kills the child (`kill_on_drop(true)` plus a drop guard, as in antigravity).
- Add `ProviderInfo { id: "claude_code", name: "Claude Code", badge: Some("Subscription"), base_url: "", needs_base_url: false, needs_api_key: false, subscription: false, built_in: true }` to the LLM list in `provider_catalog.rs`.
- In `ai_resolver`, when `current_llm_provider == claude_code::PROVIDER`, return `Arc::new(claude_code::resolve()?)`.

- [ ] Write the failing tests in `claude_code.rs`: `prompt_joins_system_and_turns` (same assertions as the antigravity prompt test), `parses_text_deltas_into_text_events`, `result_error_becomes_failure`, `missing_program_reports_install_message`, `large_prompt_does_not_deadlock`, and `cancellation_kills_the_child`. The last three run a fake CLI: a small script written to a temp directory and passed as `program`.
- [ ] Run `cargo test --locked -p desktop-gpui claude_code`. Expected: FAIL (module missing).
- [ ] Implement as above.
- [ ] Run the same tests. Expected: PASS.
- [ ] Run `cargo build --locked`. Expected: success.
- [ ] Commit with the message "Add Claude Code CLI summary provider".

### Task 2: Live Whisper transcription and baseline

**Files:**

- Modify: `apps/desktop/src/meeting/config.rs:505-512`

- [ ] Remove `connection.provider == "local_file"` and `connection.model == "local-file"` from the batch condition, so Whisper runs in `TranscriptionMode::Live`. The local server URL (`http://127.0.0.1:<port>/v1`) maps to the Deepgram adapter, which connects to the server's `/v1/listen`.
- [ ] Update the test that asserts Whisper is batch, if one exists (`grep -rn "local_file" apps/desktop/src/meeting/tests.rs apps/desktop/src/meeting/config.rs`), so it asserts live.
- [ ] Run `cargo test --locked -p desktop-gpui meeting::`. Expected: PASS.
- [ ] Build, then launch the app. Ask the user to record about 30 seconds and confirm: text appears while recording, and a Claude Code summary appears after stop. If live text does not appear, check `%APPDATA%`/the log for `listen_ws_connect_failed`, fix the URL path, and report. Do not fall back to batch.
- [ ] Commit with the message "Run Whisper transcription live".

### Tasks 3-10: Deletion phases

Each phase follows the same steps:

- [ ] Delete the listed code. Then follow compiler errors outward: remove the callers, settings keys, navigation entries, onboarding steps, and tests that belong only to the deleted feature. Where kept code calls into deleted code, remove the call. Never stub it with a placeholder.
- [ ] Run `cargo build --locked` and `cargo test --locked` in `apps/desktop`. Expected: both succeed (or report tests that cannot run here).
- [ ] Run `cargo check --locked` at the repo root for the root workspace, when it changed.
- [ ] Launch the app and confirm it opens to the meeting list without a panic within 15 seconds.
- [ ] Format the changed text files with dprint, then commit with the message "Remove <phase>".

| Task | Phase             | Deletes                                                                                                                                                                                                                                                                                                                                                                                                |
| ---- | ----------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 3    | Repo level        | `apps/{web,api,cli,mobile,watch,stripe}`, `browser-meeting-extension`, `agent-plugins`, `skills`, `supabase`, `otel`, `tools`, `docs/` except `docs/superpowers`, `process-compose*.yaml`, `Taskfile.yaml`, `packages/*` except `packages/design-system`, root workspace members `apps/api` and `apps/cli`. Keep `package.json`, `pnpm-workspace.yaml`, and `dprint.json` so dprint still runs.        |
| 4    | Cloud and account | `product/cloud`, `product/account*`, `product/trial.rs`, `product/sharing`, `product/ticket.rs`, Supabase sign-in in `application_services.rs`, the `grail` STT and LLM providers, Plan and billing, Team, Sync, the onboarding Login step, and `is_pro` gates on kept features.                                                                                                                       |
| 5    | Providers         | Every STT provider except `local_file`, every LLM provider except `claude_code`, `meeting/subscription*`, `meeting/openrouter.rs`, `meeting/litellm.rs`, `meeting/antigravity.rs`, `apps/desktop/antigravity`, `product/catalog_remote.rs`, `meeting/foundation.rs`. Set `claude_code` as the default LLM and `local_file` as the default STT.                                                         |
| 6    | Features          | `chat/`, `dictation/`, `workspace/{calendar*,contacts (except the speaker people store),folders*,automation*,automations,chat_folders,proposals,edit_review,changelog}`, `product/{crm,insights*,integrations,local/{calendar,imports*,developers*,webhooks,export}}`, `zoom*`, `meeting/{hooks,schedule,automation,browser,camera,upload,tool_search,tools}` (keep what transcript or summary needs). |
| 7    | Platform          | macOS and Linux code paths and crates (`shortcut-macos`, `dictation-ui-macos`, `notification-macos`, `notification-linux`, `tcc`, `am`, `transcribe-soniqo`, `transcribe-speechanalyzer`, Swift under `apps/desktop/swift`), `telemetry/`, the updater, the changelog read in `build.rs`.                                                                                                              |
| 8    | Unused crates     | Every crate under `crates/` that no remaining `Cargo.toml` depends on; prune `[workspace.dependencies]` in the root `Cargo.toml`.                                                                                                                                                                                                                                                                      |
| 9    | Onboarding        | Reduce onboarding to the Whisper model download and selection, plus a check that `claude` is on `PATH` (using `claude_code::resolve`).                                                                                                                                                                                                                                                                 |
| 10   | Docs              | Rewrite `README.md`, `AGENTS.md`, `apps/desktop/AGENTS.md`, and `CLAUDE.md` for the stripped app. Remove references to deleted components and their checks.                                                                                                                                                                                                                                            |

### Task 11: Final review

- [ ] Dispatch one fresh reviewer on the whole branch against the spec.
- [ ] Fix confirmed findings, then build, test, and commit.
- [ ] Ask the user to run the end-to-end check: record, live transcript, Claude Code summary, templates, notes, speaker naming.
