# Grail desktop (`desktop-gpui`)

The Grail app: a native Windows desktop app built on GPUI. It records meeting audio, shows a live on-device Whisper transcript, keeps the user's typed notes beside it, and writes summaries through the local Claude Code CLI.

## Run

The app is its own Cargo workspace (`desktop-gpui` and `runtime/`) with its own lockfile and `rust-toolchain.toml`, because upstream GPUI needs a newer Rust than the root workspace. Run cargo from this directory, in a VS 2022 x64 developer environment (`vcvars64.bat`) with `LIBCLANG_PATH` set to LLVM's `bin`:

```bat
cargo build --locked
cargo run --locked
cargo run --locked -- --profile D:\path\to\profile
```

Without `--profile`, a build that has no compiled-in channel uses `%USERPROFILE%\.grail-gpui-sandbox` (database `library.sqlite`). `--profile` names a directory, not a database file. Only point it at an isolated directory or a consistent SQLite backup; do not copy a live WAL database's main file alone.

A build with `GRAIL_CHANNEL=stable|staging|nightly|dev` set at compile time runs in channel mode instead and opens that channel's data folder (`crates/desktop-identity`, `src/launch.rs`). Stable and nightly need a release build, dev a debug build; `--profile` always selects a profile directory. A channel run waits up to a minute for another running instance's locks.

## What the app needs at runtime

- Summaries run `claude.exe` from `PATH` (`src/meeting/claude_code.rs`), signed in to the user's Claude account. If it is missing, the summary shows an error naming the missing CLI; there is no other summary provider.
- Transcription uses on-device Whisper (provider `local_file`). The model is downloaded from `models.anarlog.so` (`crates/whisper-local-model`) into the profile, through onboarding or the Voice settings.
- A fresh profile defaults to Whisper Small and Claude Sonnet.

## Architecture

- `launch.rs` owns launch arguments and profile or channel selection; `main.rs` resolves the data locations and opens the window.
- `application.rs`, `application_services.rs`, `native_events.rs` and `note_window.rs` own service construction, pane and window routing, shared capture and playback, recovery, the tray, menus and shortcuts, and the close/drain flow.
- `meeting/` owns capture, live transcription, playback, speaker naming, and summaries. `workspace/` owns the meeting list, the meeting view, search, and templates. `editor/` is the TipTap JSON note editor and transcript pane. `product/` holds settings and onboarding.
- `ui/` provides the light/dark HSL tokens, the font policy, embedded Hugeicons, focus restoration, and a bounded text input with UTF-16/IME entry points and clipboard operations.
- `desktop-runtime` (`runtime/`) runs a two-thread Tokio executor on a separate coordinator thread, a 64-item FIFO admission queue, and the database services. SQL, disk I/O, and document-save parsing happen there, never in rendering. Accepted writes survive dropped receivers; queue saturation is an explicit `Busy` result and never drops a write silently.
- Data reads reuse `db-app`, atomic writes and CAS use `db-execute`, and reactive queries use `db-reactive`. `QueryWatch` coalesces snapshots in one watch slot; at most 32 watches can be live per runtime. `shutdown().await` rejects new work, drains accepted work, runs flush participants, and closes the pool before acknowledging; window close awaits it.

### Assets and theme

`build.rs` derives the HSL colors from `../../packages/design-system/src/tokens.css` and compiles the locale catalogs (`locales/*/messages.po`) into the binary. Hugeicons SVGs are generated from the `@hugeicons/core-free-icons` package by `scripts/export-icons.mjs` and checked in, so Rust builds do not need Node.

## Package

`packaging/bundle.py` packages a prebuilt release binary as a Windows NSIS installer (`makensis`) from `packaging/config/desktop.conf*.json` and the resources in `packaging/`. Its tests run with `python -m unittest discover -s apps/desktop/packaging` from the repository root. There is no auto-updater.

## Tests

```bat
cargo test --locked
```

The runtime tests use temporary databases only. `tests/screens.rs` is a headless screenshot harness that runs only when `GRAIL_SCREENS_DIR` is set.
