# CLAUDE.md

Guidance for Claude Code in this repository. `AGENTS.md` holds the detailed component map, per-component checks, and code style; this file adds the working rules that take precedence over it.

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

Grail is a fork of the MIT community layer of [Anarlog](https://github.com/fastrepl/anarlog): a local-first meeting notetaker. It is a pnpm and Rust monorepo; see `AGENTS.md` for the component map. Sessions are the core entity, and notes are TipTap-dialect ProseMirror JSON.

Grail runs locally only. There are no published builds, no CI, and no deploy workflows; do not add any back without being asked.

- The desktop app defaults to the local API at `http://localhost:3001` and the web app at `http://localhost:3000` (override with `VITE_API_URL` and `VITE_WEB_APP_URL`).
- The auto-updater is off on every channel (`apps/desktop/packaging/config/desktop.conf*.json`).
- Summaries and chat use a ChatGPT/Codex or Claude subscription. Subscriptions do not transcribe; transcription needs an on-device model or a provider API key.

## Names that must not be renamed

The project was renamed from Anarlog (and `@anlg`, `com.hyprnote`) to Grail (`@grail`, `com.grail`). These old names are intentional:

- `anarlog.so` URLs: links to upstream docs and the website, and `models.anarlog.so`, which hosts on-device model downloads.
- `github.com/fastrepl/anarlog`: credit to the upstream project.
- `anarlog-e2ee*` strings and `x-anarlog-e2ee-*` headers: encryption domain separation and test vectors.
- `ANLGSNP1`: a fixed 8-byte snapshot magic.
- `com.hyprnote.Hyprnote` and the `hyprnote` aliases: the legacy Hyprnote app and its migration paths.

Fixed-width byte magics must keep their length. The desktop i18n catalog magic `GRAL` is 4 bytes and must match in `apps/desktop/build.rs` and `apps/desktop/src/i18n.rs`; its value is free because the catalog is built into the same binary that reads it.

## Environment

The repository lives at `D:\Projects\grail` on Windows.

- Node is the Windows install; run pnpm through corepack: `corepack pnpm <command>` (pnpm 11.1.1).
- Rust uses `rust-toolchain.toml` at the root and `apps/desktop/rust-toolchain.toml` for the desktop app.
- LLVM is installed, and the user-level `LIBCLANG_PATH` is `C:\Program Files\LLVM\bin`, for crates that use bindgen (`grail-cli`, `listener2-core`, anything on `libsqlite3-sys`).
- The C/C++ toolchain is VS 2022 Build Tools 17.14 (MSVC 14.44). The prebuilt ONNX Runtime that `ort-sys` links needs MSVC 14.44 or newer. VS 2019 Build Tools (MSVC 14.29) is also installed; do not build with it.
- `cargo build --locked` in `apps/desktop` succeeds from a VS 2022 x64 developer environment (`vcvars64.bat`). A plain shell has not been verified; if bindgen reports `'stdint.h' file not found`, run from that environment.
- The root `scripts/dev.test.mjs` and `scripts/security-dependencies.test.mjs` tests fail on this machine; they failed the same way before the fork.

## Commands

```bash
corepack pnpm install --frozen-lockfile
corepack pnpm dev:desktop        # desktop app
corepack pnpm dev:web            # web app on :3000
corepack pnpm dev                # desktop, web, API, and local Supabase (needs Docker and Task)
corepack pnpm -F <package> typecheck
cargo check --locked -p <package>
cargo test --locked -p <package>
```

Build `@grail/ui` before web checks: `corepack pnpm -F @grail/ui build`. The desktop app is its own Cargo workspace; run its checks from `apps/desktop`.

## Validation

Before handing off a change, run the checks `AGENTS.md` lists for the affected component, format the changed files with `corepack pnpm exec dprint fmt --allow-no-files <files>`, and report what you ran, what passed, and what could not run.

## Branch policy

This is a hard rule.

- Never change any file while on `main`.
- Branch names: `feature-<description>-<YYYY-MM-DD>` for new work, `fix-<description>-<YYYY-MM-DD>` for fixes. This replaces the branch prefixes in `AGENTS.md`.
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
