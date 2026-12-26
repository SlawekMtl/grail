# CLAUDE.md

Guidance for Claude Code in this repository. `AGENTS.md` holds the component map, per-component checks, and code style; this file adds the working rules that take precedence over it.

# MANDATORY PRE-TASK CHECKLIST

Before writing, editing, or deleting any file, run:

```bash
git branch --show-current
```

If the output is `main`, stop and create a branch first:

```bash
git checkout -b feature-<description>-$(date +%Y-%m-%d)
```

If you find mid-task that you are on `main` with uncommitted changes, run `git checkout -b fix-<description>-$(date +%Y-%m-%d)` immediately and tell the user. This applies to every file, including this one.

# Behavioral core

Accuracy and usefulness come before agreement.

- If unsure, say so. Never fabricate facts.
- If a request is ambiguous, ask one clarifying question first.
- No affirmations. Change position on new evidence, not on pushback alone.
- If an approach has a flaw, say so and offer a better one.
- Be concise; prefer prose over bullets unless structure helps.

## Project overview

Grail is a fork of the MIT community layer of [Anarlog](https://github.com/fastrepl/anarlog), cut down to a local Windows meeting notetaker. It is a Rust GPUI desktop app (`apps/desktop`, its own Cargo workspace) plus the crates it uses (`crates/`, the root workspace); see `AGENTS.md` for the component map. Sessions are the core entity, and notes are TipTap-dialect ProseMirror JSON.

The app records meeting audio. On command only, it transcribes a recording with on-device Whisper (STT provider `local_file`) and summarizes the transcript with the local Claude Code CLI (LLM provider `claude_code`, which runs `claude.exe` from `PATH`). It keeps the meeting list, the meeting view, typed notes, summary templates, nameable speakers, playback, and search.

Grail runs locally only. There are no accounts, cloud services, web, API, or mobile apps, no telemetry, no auto-updater, no published builds, no CI, and no deploy workflows; do not add any back without being asked. The only network traffic is the Whisper model download from `models.anarlog.so` and the `claude` CLI's own.

## Names that must not be renamed

The project was renamed from Anarlog (and `@anlg`, `com.hyprnote`) to Grail (`@grail`, `com.grail`). These old names are intentional:

- `anarlog.so` URLs: links to upstream docs and the website, and `models.anarlog.so`, which hosts the Whisper model downloads (`crates/whisper-local-model`).
- `github.com/fastrepl/anarlog`: credit to the upstream project.
- `anarlog-e2ee*` strings: encryption domain separation and test vectors in `crates/db-app`.
- `ANLGSNP1`: a fixed 8-byte snapshot magic in `crates/e2ee`.
- `com.hyprnote.Hyprnote` and the `hyprnote` aliases: the legacy Hyprnote app and its migration paths (`crates/desktop-identity`, the packaging configs).

Fixed-width byte magics must keep their length. The desktop i18n catalog magic `GRAL` is 4 bytes and must match in `apps/desktop/build.rs` and `apps/desktop/src/i18n.rs`; its value is free because the catalog is built into the same binary that reads it.

## Environment

The repository lives at `D:\Projects\grail` on Windows.

- Rust uses `rust-toolchain.toml` at the root and `apps/desktop/rust-toolchain.toml` for the desktop app.
- LLVM is installed, and the user-level `LIBCLANG_PATH` is `C:\Program Files\LLVM\bin`, for the crates that run bindgen (`whisper-rs-sys`, `libsqlite3-sys`, `knf-rs-sys`).
- The C/C++ toolchain is VS 2022 Build Tools 17.14 (MSVC 14.44). The prebuilt ONNX Runtime that `ort-sys` links needs MSVC 14.44 or newer. VS 2019 Build Tools (MSVC 14.29) is also installed; do not build with it.
- `apps/desktop/.cargo/config.toml` sets the MSVC flags Whisper is compiled with; without them it builds unoptimized and is several times slower. Cargo does not notice changes there: run `cargo clean -p whisper-rs-sys` (and `--release`) after editing them.
- Build from a VS 2022 x64 developer environment (`vcvars64.bat`). A plain shell has not been verified; if bindgen reports `'stdint.h' file not found`, run from that environment.
- Node is the Windows install and is only needed for dprint. Install it with `corepack pnpm install --frozen-lockfile`, then run `./node_modules/.bin/dprint`; `corepack pnpm exec dprint` fails on this machine.
- Summaries need Claude Code installed and signed in, with `claude.exe` on `PATH`. Transcription needs a downloaded Whisper model; onboarding offers it.

## Commands

```bash
# from apps/desktop
cargo build --locked
cargo run --locked                          # profile at %USERPROFILE%\.grail-gpui-sandbox
cargo run --locked -- --profile <DIRECTORY>
cargo test --locked

# from the repository root
cargo check --locked -p <package>
cargo test --locked -p <package>
cargo check --locked --workspace
python -m unittest discover -s apps/desktop/packaging
./node_modules/.bin/dprint fmt --allow-no-files <files>
./node_modules/.bin/dprint check --allow-no-files <files>
```

The desktop app is its own Cargo workspace; run its checks from `apps/desktop`. A root `cargo check` does not cover it.

## Validation

Before handing off a change, run the checks `AGENTS.md` lists for the affected component, format the changed files with `./node_modules/.bin/dprint fmt --allow-no-files <files>`, and report what you ran, what passed, and what could not run.

## Branch policy

This is a hard rule.

- Never change any file while on `main`.
- Branch names: `feature-<description>-<YYYY-MM-DD>` for new work, `fix-<description>-<YYYY-MM-DD>` for fixes.
- Ask before committing directly to `main`.
- A human must confirm the feature or fix works before you merge into `main` or delete the branch.

## Behaviour

- Prefer existing project patterns over new abstractions.
- Avoid unrelated refactors in a scoped change.
- Delete temporary scripts and debugging artifacts when done.

## Fallbacks

- Do not add fallback values or defensive defaults (`?? x`, `|| x`, `unwrap_or`) unless the missing case is proven to occur.
- If a value is present by contract, treat its absence as a bug.
- Do not substitute placeholder labels such as `"Unknown"` or `"N/A"` for required product data.
