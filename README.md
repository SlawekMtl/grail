<div align="center">

<img width="110" src="apps/desktop/packaging/icons/stable/128x128@2x.png" alt="Grail icon" />

<h1>Grail</h1>

<p><b>A local meeting notetaker for Windows.</b></p>

<p>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-black" alt="MIT license" /></a>
  </p>

<p><i>A fork of <a href="https://github.com/fastrepl/anarlog">Anarlog</a> by Fastrepl, Inc., cut down to a local app.</i></p>

</div>

<br />

Grail records your meeting audio without sending a bot to the call, transcribes it on your machine with Whisper when you ask, and summarizes it on request with your local [Claude Code](https://claude.com/claude-code) CLI. Notes, transcripts, and recordings stay in a local SQLite database.

What it does:

- A list of meetings, each with its recording, transcript, your typed notes, and AI summaries.
- Summary templates: pick a template per summary, manage them on the Templates page.
- Name the speakers in a transcript.
- Play back the recording.
- Search across meetings.

There are no accounts, cloud sync, sharing, chat, calendar, integrations, telemetry, or auto-updates, and no macOS, Linux, web, or mobile builds. There are no published builds; run Grail from source.

## Requirements

- Windows 11 x86_64.
- Rust; `apps/desktop/rust-toolchain.toml` pins the desktop toolchain.
- Visual Studio 2022 Build Tools 17.14 or later (MSVC 14.44 or newer). The prebuilt ONNX Runtime that `ort-sys` links needs MSVC 14.44.
- LLVM, with `LIBCLANG_PATH` set to its `bin` folder (for example `C:\Program Files\LLVM\bin`), for crates that use bindgen.
- For summaries: Claude Code installed and signed in, with `claude.exe` on `PATH`. Grail runs it as a subprocess; without it, summaries show an error naming the missing CLI.
- For transcription: a Whisper model. Onboarding offers the download (from `models.anarlog.so`); the model is stored in the app's profile.

## Build and run

From a VS 2022 x64 developer command prompt (`vcvars64.bat`):

```bat
cd apps\desktop
cargo build --locked
cargo run --locked
```

`cargo run` uses the profile at `%USERPROFILE%\.grail-gpui-sandbox`. Pass another directory with `cargo run --locked -- --profile <DIRECTORY>`.

## Repository map

| Path                     | What lives there                                                                                     |
| ------------------------ | ---------------------------------------------------------------------------------------------------- |
| `apps/desktop`           | The GPUI desktop app; its own Cargo workspace (`desktop-gpui` and `runtime/`)                        |
| `crates/*`               | Rust libraries the app uses: audio capture, Whisper transcription, diarization, SQLite storage, TipTap |
| `packages/design-system` | `tokens.css`, the color tokens `apps/desktop/build.rs` compiles into the theme                       |
| `docs/superpowers`       | Design specs and implementation plans                                                                |

## Name history

Grail is a fork of [Anarlog](https://github.com/fastrepl/anarlog), which started as **Hyprnote** and briefly used the **char** name. The upstream commercially licensed `enterprise/` components are not part of this repository. Links to the upstream website and documentation point at the Anarlog project.

## License

[MIT](LICENSE). See [LICENSING.md](LICENSING.md).

## Contributors

Grail builds on the work of the [Anarlog contributors](https://github.com/fastrepl/anarlog/graphs/contributors).
