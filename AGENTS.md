# Overview

Grail is a Windows-only local meeting notetaker: a Rust desktop app built on GPUI plus the Rust crates it uses. It records meeting audio and, on command only, transcribes it with on-device Whisper (STT provider `local_file`) and summarizes it through the local Claude Code CLI (LLM provider `claude_code`). Read the nearest `AGENTS.md` before changing a component.

- `apps/desktop/`: the desktop app, its own Cargo workspace (`desktop-gpui` and `runtime/`, package `desktop-runtime`) with its own `Cargo.lock`, `rust-toolchain.toml`, locales, and Windows packaging (`apps/desktop/packaging/`).
  - `src/meeting/`: capture, live transcription, playback, speakers, and summaries; `claude_code.rs` runs `claude.exe`.
  - `src/workspace/`: meeting list, meeting view, search, and templates.
  - `src/editor/`: the TipTap JSON note editor and transcript pane.
  - `src/product/`: settings, onboarding (Whisper model download and the Claude Code check), and the provider catalog.
  - `runtime/`: the database runtime (Tokio executor, admission queue, reactive queries, shutdown drain).
- `crates/`: the root Cargo workspace. `db-app` owns the canonical SQLite schema and migrations, `db-core` runtime initialization, `db-migrate` migration execution, `tiptap` document conversion and validation, `whisper-local`/`whisper-local-model` on-device Whisper and its model list, `listener-core` live capture and transcription, `listener2-core` batch transcription of a recording, and `audio*` capture and processing.
- `packages/design-system/src/tokens.css`: color tokens read by `apps/desktop/build.rs`.

Sessions are the core entity: every meeting note is a session. Documents use TipTap-dialect ProseMirror JSON, with converters and validation in `crates/tiptap`.

## Commands

Run Rust builds from a VS 2022 x64 developer environment (`vcvars64.bat`) with `LIBCLANG_PATH` pointing at LLVM's `bin`.

- Desktop build and run, from `apps/desktop`: `cargo build --locked`, `cargo run --locked` (add `-- --profile <DIRECTORY>` for a separate profile).
- Desktop tests, from `apps/desktop`: `cargo test --locked`.
- Root crates, from the repository root: `cargo check --locked -p <package>`, `cargo test --locked -p <package>`, or `cargo check --locked --workspace`. A root `cargo check` does not cover `apps/desktop`.
- Format: `./node_modules/.bin/dprint fmt --allow-no-files <changed-files>`; check: `./node_modules/.bin/dprint check --allow-no-files <changed-files>`. Install dprint once with `corepack pnpm install --frozen-lockfile`. dprint formats Rust (through `rustfmt`), Markdown, JSON, TOML, YAML, and SQL.

## Pre-commit verification

There is no CI; run the checks below locally before committing.

| Changed component                       | Validation                                                                                                                                                |
| --------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Desktop app (`apps/desktop`)            | From `apps/desktop`: `cargo build --locked` and `cargo test --locked`. Launch the app and confirm it opens to the meeting list.                         |
| Desktop packaging (`apps/desktop/packaging`) | From the repository root: `python -m unittest discover -s apps/desktop/packaging`.                                                                   |
| Root crates (`crates/*`, `Cargo.toml`)  | `cargo test --locked -p <crate>` for the changed crates and `cargo check --locked --workspace` at the root, then the desktop checks, since the desktop depends on them by path. |
| Any text file                           | `dprint check` on the changed files.                                                                                                                      |

Decide what to test, delete, or leave untested with `.agents/skills/testing/SKILL.md`: one regression test per fix, no tests for CSS, copy, mock call counts, private state, or file layout.

If an existing unrelated failure or unavailable hardware prevents a check, record the exact command, result, and reason in the handoff.

### Generated files and data compatibility

- Desktop locales live in `apps/desktop/locales/*/messages.po` and are compiled at build time by `apps/desktop/build.rs` alongside `apps/desktop/i18n_native_overlay.rs`.
- Keep shipped SQLite migration IDs and SQL append-only. New migrations must be downgrade-safe (additive only, new columns nullable or with a DEFAULT); a migration that cannot be marks its `.sql` file with a `-- breaking` line in the leading comment block. Tables no kept feature uses stay in the schema.
- Regenerate generated output with its owning generator; do not hand-edit it.

## Code style

- Avoid creating types unless shared.
- Do not add code comments; they go stale. Keep only comments a tool reads or a license requires: lint, format, and test-runner directives, Rust doc comments that become CLI, schema, or GPUI action text, `// SAFETY:` comments and `/// # Safety` sections where a lint requires them, license headers and third-party provenance or modification notices (see `LICENSING.md`), and the migration `-- breaking` marker. Generated files, vendored or copied third-party files, fixtures, snapshots, migrations, and `.po` catalogs are outside this rule.
- Commit messages: the title summarizes intent, not the diff. The body is a short summary of what changed, not a file-by-file recap.

## Misc

- Do not create summary docs or example code files unless requested.
