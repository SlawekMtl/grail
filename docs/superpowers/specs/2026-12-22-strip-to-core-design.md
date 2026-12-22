# Strip Grail to record, transcribe, summarize

Status: draft for approval. Date: 2026-12-22. Branch: `feature-strip-to-core-2026-12-22`.

## Intent

Grail should be a single-purpose, local meeting tool for one person on Windows. It captures meeting audio, transcribes it on the device, and summarizes the transcript with the user's own Claude Code subscription. The only cost is that subscription. There is no account, no cloud service, no billing, and nothing else. Code that does not serve those three steps is deleted, not hidden.

## Goals

- **Record:** capture works as it does today (microphone and system audio, start and stop, recording stored locally).
- **Transcribe:** on-device Whisper (the existing `local_file` provider), free. The model downloads once from `models.anarlog.so`, and audio never leaves the machine. The transcript appears **live while recording** (user decision), phrase by phrase.
- **Notes:** the user can type their own notes in the meeting view during a meeting, and those notes feed the summary along with the transcript, as they do today (user decision).
- **Templates:** summary templates stay: the template picker, one summary tab per template, and the Templates page (user decision).
- **Speakers:** speakers in the transcript can be named per meeting (user decision). That needs a minimal people store; the rest of contacts goes.
- **Nothing kept is paywalled:** every feature that stays works without an account or Pro. Remove the Pro checks on kept features rather than leaving them locked.
- **Summarize:** a new **Claude Code** LLM provider that runs the user's installed `claude` CLI headless (`claude -p`). It is the only LLM provider. Auto-summary after a meeting keeps working.
- **GUI:** one window with record and stop, a list of meetings, and a meeting view that shows the transcript and the summary. Settings keep only what these need: audio devices, the Whisper model, and the Claude Code provider.
- The app builds and launches after every phase, and each phase is a commit.

## Non-goals

- macOS, Linux, mobile, watch, and web support. Code that exists only for them is deleted.
- Calendar, contact screens, chat, dictation, folders, automations, integrations (Zoom, Slack, Notion, and others), imports, sharing, teams, sync, E2EE, CRM, insights, telemetry, the updater, the changelog, and the onboarding account step.
- Cloud transcription and every paid or API-key provider, STT or LLM.
- Cleaning the SQLite schema. Unused tables and columns stay; there are no breaking migrations.

## Anti-goals

These would make the work a failure even if it compiles:

- Breaking recording, transcription, or summary at any phase. The pipeline has not yet run end to end on this machine, so phase 0 establishes it before anything is deleted, and every later phase must keep it working.
- Any network call other than the Whisper model download and the `claude` CLI's own traffic. That rules out telemetry, the Grail API, Supabase, and provider catalogs.
- Using Claude Code's OAuth client ID or identity string. The existing `claude` subscription provider (`apps/desktop/src/meeting/subscription.rs`) presents Grail as Claude Code and is removed. Summaries go only through the real CLI.
- Losing existing local recordings, transcripts, or summaries.

## Approaches

- **A. Prune the existing desktop app in place (chosen).** Delete one feature area at a time and rebuild and relaunch after each. It keeps the working capture, transcript, and summary UI, and the app works at every step. It is slow, because the code is about 405k lines and heavily cross-wired, and some leftovers (schema, settings keys) remain.
- **B. Write a new small GUI from the shared crates.** All new, easy-to-follow code, but it rebuilds the capture, transcription, and playback wiring that works today, and loses the player, speaker labels, and rich editor unless they are ported. Rejected: it puts the risk on the pipeline the user cares about.
- **C. New app shell with copied modules.** Copied modules bring their dependencies, so it turns back into A. Rejected.

The user picked A.

## Decided by the user

- Delete the code; do not hide it.
- Keep a GUI with record, transcript, and summary.
- No cost other than the Claude Code subscription. No account.
- Summaries come from Claude Code.
- The transcript shows live while recording.
- Summary templates stay.
- The user's typed notes stay and feed the summary.
- Speakers can be named.

## Calls made by Claude (open to correction)

- Phase 0 adds the Claude Code provider and proves the pipeline before anything is deleted.
- Live transcription reuses the existing local Whisper streaming endpoint instead of a new engine.
- Pro checks on kept features (templates included) are removed, not left locked.
- Claude Code runs in an empty working directory with no tools, MCP servers, settings sources, or saved session. The model is picked in Settings from the CLI aliases opus, sonnet, and haiku (the summary needs a model value to count as configured).

## Constraints

- Windows 11, x86_64, Intel i5-13600K (AVX2). Whisper's `unavailable()` check passes on this CPU.
- Claude Code CLI 2.1.354 at `C:\Users\slawe\.local\bin\claude.exe`.
- Building needs VS 2022 Build Tools 17.14 (MSVC 14.44) and LLVM with `LIBCLANG_PATH`; see `CLAUDE.md`.
- `CLAUDE.md` rules apply: branch naming, no fallbacks or placeholder labels, format changed files with dprint, and the names that must not be renamed.
- `apps/desktop/build.rs` reads `packages/design-system/src/tokens.css` and `packages/changelog/content/desktop`. Keep the tokens file. Drop the changelog read together with the changelog feature.

## Design

### Claude Code provider

- Provider id `claude_code`, name "Claude Code", built in, with no API key and no base URL.
- It runs `claude -p` with the full prompt (system instructions and transcript) on stdin, in text output mode, and uses stdout as the summary. Stream stdout into the summary view if the existing streaming path accepts incremental text; otherwise show the finished text.
- It finds `claude` on `PATH`. If `claude` is missing or exits non-zero, show its stderr as the summary error, using the existing error slot in `workspace/open_note/summary.rs`. Do not fall back to another provider.
- Run it with an empty temporary working directory and no tools, so the CLI does not read the repository or the user's files. Use the CLI's own flags for this; check the CLI's `--help` for the current flag names.
- Model choice: the CLI aliases `opus`, `sonnet`, and `haiku`, passed as `--model`.

### Live Whisper transcription

- The desktop app already serves a local Whisper server (`product/local/whisper.rs`, `serve_loadable`), built from `crates/transcribe-whisper-local`. That crate has a WebSocket streaming endpoint, `LISTEN_PATH = "/v1/listen"` in `service/streaming.rs`, which splits audio into speech chunks with voice-activity detection (`grail_audio_chunking`) and transcribes each chunk.
- Today `meeting/config.rs` (around lines 505-512) forces `TranscriptionMode::Batch` whenever the provider is `local_file`. Switch Whisper to `TranscriptionMode::Live` and point the live listener at the local server's `/v1/listen`.
- Confirm in phase 0 that the live listener's protocol matches this endpoint and that text appears during a recording. If it does not work, stop and report to the user; do not silently fall back to batch.
- Keep the batch path as well: it covers re-transcribing a finished recording and any segment live mode missed, if the existing code already does that.

### What stays in `apps/desktop`

- Capture: `meeting/capture.rs`, `meeting/live.rs`, `meeting/persistence.rs`, `meeting/recovery.rs`, `meeting/playback.rs` and `meeting/player_view.rs`, `meeting/speaker.rs`, and the audio crates they use.
- Transcription: the Whisper path (`product/local/whisper.rs`, `product/local/models.rs`, `meeting/config.rs` batch provider `WhisperLocal`) and `crates/transcribe-whisper-local`, `whisper-local`, `whisper-local-model`, `model-downloader`, `model-manager`.
- Summary: `workspace/open_note/summary.rs` with its template tabs and picker, `meeting/ai.rs` (summary and `template_output` generation), the templates store and the Templates page, and the editor that renders summaries and the user's notes.
- Notes: the meeting's notes editor, and the user's notes as summary input (`EnhanceUser`).
- Speakers: `meeting/speaker.rs` and the minimal people store behind speaker naming (`participant_human_ids`, `self_human_id`). Contact screens, contact import, and CRM go.
- The meeting list and the meeting view (`workspace/library.rs`, `workspace/notes.rs`, `workspace/open_note.rs` and the parts of `open_note/` that the transcript and summary need).
- Storage: `db-*` crates and `storage`, unchanged schema.
- Settings: audio devices, Whisper model download and selection, and the Claude Code provider.

### What goes

Everything else, in roughly this order. Each line is a phase that ends with build, launch, and commit.

0. Baseline (builder's call): add the Claude Code provider first, then confirm on this machine that a recording gets a Whisper transcript and a Claude Code summary. Nothing is deleted until this works. (This is the former phase 4, moved up so summaries never break between phases.)
1. Repo level: `apps/web`, `apps/api`, `apps/cli`, `apps/mobile`, `apps/watch`, `apps/stripe`, `browser-meeting-extension`, `agent-plugins`, `skills`, `supabase`, `otel`, `tools`, `docs` (the upstream product docs, not `docs/superpowers`), process-compose files, `Taskfile.yaml`, and every JS package except `packages/design-system`. Shrink the root Cargo workspace to the crates the desktop app still uses.
2. Cloud and account: `product/cloud`, `product/account*`, `product/trial.rs`, `product/sharing`, Supabase sign-in, the Grail-hosted STT and LLM providers, Plan and billing, Team, Sync, and the onboarding Login step.
3. Paid and API providers: every STT provider except Whisper, every LLM provider (the `claude` subscription provider included), OpenRouter, LiteLLM, Antigravity (`apps/desktop/antigravity`), and the provider catalog download.
4. Make Claude Code the default and only LLM provider (it was added in phase 0).
5. Features: chat, dictation, calendar, contacts (except the people store for speaker naming), CRM, folders, automations, integrations, Zoom, imports, insights, exports, developers and skills, hooks, webhooks. Templates stay.
6. Platform: macOS and Linux-only code, Swift helpers, telemetry, the updater, the changelog.
7. Unused crates: delete every crate under `crates/` that nothing still depends on.
8. Onboarding: reduce it to choosing and downloading the Whisper model and checking that `claude` is installed.

### Checks after every phase

- `cargo build --locked` in `apps/desktop`, from the VS 2022 developer environment.
- `cargo test --locked` for the desktop workspace, where the remaining tests can run here.
- Launch the app, record about 30 seconds, see a Whisper transcript, and get a Claude Code summary. Claude cannot see the screen; the user does this check, or a phase is reported as built but not checked.
- Report what ran, what passed, and what could not run.

## Left to the builder

- The exact module-by-module order within a phase, and splitting a phase into smaller commits.
- How to cut each feature's wiring (settings keys, navigation entries, event handlers), as long as no placeholder UI or fallback values are left behind.
- Whether a shared helper used only by deleted code goes with it.
- Tests that cover deleted code are deleted with it; tests for kept code stay and must pass.
- Updating `AGENTS.md`, `CLAUDE.md`, and `README.md` to describe the stripped app.
