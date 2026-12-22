<div align="center">

<img width="110" src="apps/desktop/packaging/icons/stable/128x128@2x.png" alt="Grail icon" />

<h1>Grail</h1>

<p><b>The local-first, open-source AI notepad for meetings.</b></p>

<p>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-black" alt="MIT license" /></a>
  </p>

<p><i>A fork of <a href="https://github.com/fastrepl/anarlog">Anarlog</a> by Fastrepl, Inc., without the commercially licensed enterprise components.</i></p>

<img width="100%" src="assets/readme/anarlog-2.0-demo.gif" alt="Grail demo: a sample meeting agenda, live transcript, and summary. The team will launch the beta Friday. Mina will send invites by noon." />

</div>

<br />

Grail is an open-source alternative to Granola. It takes notes in your meetings without sending a bot to join the call: it listens to your device audio, can transcribe on your machine, and keeps your notes in a local SQLite database.

On macOS 15 or later:

```bash
brew install --cask anarlog
```

Windows and Linux builds (beta) and the macOS DMG are on [anarlog.so/download](https://anarlog.so/download). Every option is under [Install](#install).

<a id="get-started"></a>

## Install

| Platform                                     | How to install                                                                                                                       | Status |
| -------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------ | ------ |
| macOS 15 or later (Apple Silicon or Intel)   | `brew install --cask anarlog`, or the DMG from [anarlog.so/download](https://anarlog.so/download)                                     |        |
| Linux: Debian, Ubuntu                        | Signed APT repository, [commands below](#apt-repository-debian-and-ubuntu)                                                           | Beta   |
| Linux: AppImage, `.deb`, Arch Linux PKGBUILD | [anarlog.so/download](https://anarlog.so/download) and the [desktop installation guide](https://docs.anarlog.so/desktop-installation) | Beta   |
| Windows x64                                  | Installer or Microsoft Store from [anarlog.so/download](https://anarlog.so/download)                                                 | Beta   |

Every release, with a SHA-256 checksum for each build, is on [GitHub Releases](https://github.com/fastrepl/anarlog/releases/latest).

Live on-device transcription (Soniqo, Apple Speech) needs a supported Apple Silicon Mac. Built-in Whisper models also transcribe on your device on Apple Silicon, Windows, and Linux (on x86-64, a CPU with AVX2, FMA, F16C, and BMI2), in batches rather than live. On Intel Macs, use a local transcription server or a provider you choose.

### APT repository (Debian and Ubuntu)

```bash
sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL https://anarlog.so/apt/anarlog-archive-keyring.asc \
  | sudo tee /etc/apt/keyrings/anarlog.asc > /dev/null
sudo chmod a+r /etc/apt/keyrings/anarlog.asc

sudo tee /etc/apt/sources.list.d/anarlog.sources > /dev/null <<'EOF'
Types: deb
URIs: https://anarlog.so/apt
Suites: stable
Components: main
Signed-By: /etc/apt/keyrings/anarlog.asc
EOF

sudo apt update && sudo apt install anarlog
```

New releases then arrive through `apt upgrade`. Next, [record your first meeting](https://docs.anarlog.so/quickstart).

## Why Grail

- **No bot joins your call.** anarlog captures audio directly on your device. Nothing appears in the participant list.
- **Local when you choose it.** Built-in transcription models run on-device: live on supported Apple Silicon Macs, and Whisper in batches on Apple Silicon, Windows, and Linux. With a local model server such as Ollama or LM Studio, summaries and chat run on your computer too; if a signed-in chat uses web search, the search query goes to Grail's hosted service.
- **Your data, in a format you can read.** Notes and transcripts live in local SQLite, recordings are local files, and you can export Markdown whenever you want.
- **Bring your own AI.** Use your own API key with a supported provider, or any OpenAI-compatible local server.
- **Cloud is optional.** Local recording and notes don't require an account. Hosted AI, encrypted CloudSync, and sharing are Grail Pro features, and Grail Cloud runs in the US. CloudSync is on by default for Pro and starts once encryption setup finishes; you can turn it off in **Settings → Sync**.
- **MIT-licensed.** Fork it, audit it, or build it yourself.

## Grail, Granola, and Otter

All three write AI meeting notes. They differ in where your meetings are stored and processed, and in whether you can read the code.

|                      | anarlog                                                                                         | Granola                                                                                 | Otter                                                                                                              |
| -------------------- | ----------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| Bot in the call      | None. It captures your device audio                                                             | None. It captures device audio for real-time transcription and doesn't keep a recording | Optional. Otter Notetaker joins Zoom, Google Meet, or Teams as a visible guest; the desktop app records without it |
| Where meetings live  | Local SQLite on your computer                                                                   | Your Granola account, on AWS in the US, with a local cache for offline viewing          | Your Otter workspace, hosted on AWS                                                                                |
| Transcription and AI | Your choice: on-device models, a local server, your own API key, or optional Grail Cloud (US) | Granola's cloud. Bring-your-own models aren't available                                 | Otter's cloud. Desktop and offline recordings upload for transcription                                             |
| Source code          | MIT-licensed, on GitHub                                                                         | No open-source license listed                                                           | No open-source license listed                                                                                      |

They're ahead of anarlog in places: Otter Notetaker can attend a call you skip, Granola runs a managed workspace for shared, AI-enhanced notes, and both have SOC 2 Type II reports. anarlog claims no SOC 2, ISO 27001, or HIPAA, and its optional cloud runs in the US.

Vendor details were checked against their public pages in December 2026: Granola [security](https://www.granola.ai/security), [transcription](https://docs.granola.ai/help-center/taking-notes/transcription), and [data FAQ](https://docs.granola.ai/help-center/consent-security-privacy/security-privacy-data-faqs); Otter [Notetaker](https://help.otter.ai/hc/en-us/articles/4425393298327-Otter-Notetaker-Overview), [desktop app](https://help.otter.ai/hc/en-us/articles/35973988280215-Otter-Desktop-App-Mac-Windows), [offline recording](https://help.otter.ai/hc/en-us/articles/44008744581271-Record-with-Otter-offline-or-without-an-internet-connection), and [privacy and security](https://otter.ai/privacy-security). The full comparisons are [anarlog vs Granola](https://anarlog.so/blog/anarlog-vs-granola/) and [anarlog vs Otter](https://anarlog.so/blog/anarlog-vs-otter/).

If anarlog fits how you work, [star the repository](https://github.com/fastrepl/anarlog). It helps other people find it.

## Grail 2.0: rebuilt in GPUI

Grail 2.0 replaces the Tauri and system WebView shell with a native Rust UI built on [GPUI](https://www.gpui.rs/). Your notes stay in the same local SQLite database. On macOS, compared with 1.4.35:

| Measurement (macOS)           | 1.4.35     | 2.0      |
| ----------------------------- | ---------- | -------- |
| Cold launch (5,000-note list) | 4,404.8 ms | 248.7 ms |
| Idle memory (window visible)  | 985.1 MiB  | 52.2 MiB |

Linux and Windows results, the test fixture, and caveats are in [Rebuilding Grail in GPUI](https://anarlog.so/blog/rebuilding-anarlog-in-gpui/). Release notes live in the [changelog](https://anarlog.so/changelog).

## What runs where

| Part of the workflow         | Where it happens                                                                                                                                                                                                                                                                                                                                                                                                           |
| ---------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Audio capture and recording  | Your device                                                                                                                                                                                                                                                                                                                                                                                                                |
| Transcription                | Your device with an on-device model or local server, or the provider you select                                                                                                                                                                                                                                                                                                                                            |
| Notes and transcript storage | Local SQLite plus local files                                                                                                                                                                                                                                                                                                                                                                                              |
| AI summaries and chat        | Your choice: local model, your own API key, or optional Grail Cloud (US)                                                                                                                                                                                                                                                                                                                                                 |
| Sync                         | Local only without Pro. With Pro, CloudSync is on by default and starts once encryption setup finishes; turn it off in **Settings → Sync**                                                                                                                                                                                                                                                                       |
| Sharing                      | Only when you share, or set a folder to share new notes. A note share sends the title, meeting time, participants, and summary, keeps the summary updated while shared, and adds the recording only if you turn on **Share audio**. A folder share sends its instructions and every note inside it (the summary, or the note text when there is none), without recordings. See [Sharing](https://docs.anarlog.so/sharing). |

## How AI works

anarlog keeps audio transcription separate from the language model used for summaries and chat. You can change either one without changing the other.

| Stage                                       | App setting                 | Grail Cloud (optional, runs in the US)                                                                                                                                     | Local or bring your own                                                                                                                                                |
| ------------------------------------------- | --------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Audio → transcript                          | **AI → Transcription**      | Managed **Pro (Cloud)** prefers Soniox 6 for live and batch transcription, with Deepgram Nova 3 as primary fallback and other eligible fallbacks based on language and mode. | Soniqo or Apple Speech (live) on supported Apple Silicon Macs, Whisper (batch) on Apple Silicon, Windows, and Linux, or your selected transcription provider and model |
| Transcript + memo → summary, title, or chat | **AI → Summaries and chat** | Managed **Auto** (also shown as Pro (Cloud)) currently uses the latest Claude Sonnet alias through OpenRouter.                                                               | Your selected API, subscription, OpenAI-compatible server such as Ollama, or eligible Apple Intelligence                                                               |

Your selected provider and model, or the managed route, are always visible under **Settings → Voice** and **Settings → Intelligence**. Read [Models and providers](https://docs.anarlog.so/models-and-providers) for the current routes, local model list, and privacy boundaries.

## CLI and MCP

The `anarlog` command is a CLI and a local MCP server in one executable. It reads the desktop app's local database, so agents can search and read your meetings without a cloud account. Install it from **Settings → Integrations** (under **Advanced**, then **CLI & MCP**) in direct-download builds of the desktop app. The Mac App Store build doesn't include it, so build it from source there:

```bash
cargo install --locked --path apps/cli
anarlog --version
```

To connect an MCP client over stdio:

```json
{
  "mcpServers": {
    "anarlog": {
      "command": "anarlog",
      "args": ["mcp"]
    }
  }
}
```

The local server opens no port and sends no meeting data to Grail's servers. See [CLI installation](https://docs.anarlog.so/installation) and [MCP for agents](https://docs.anarlog.so/agents/mcp).

## Bug reports and feedback

Report bugs in [GitHub Issues](https://github.com/fastrepl/anarlog/issues), and include your operating system and Grail version. Ask questions and share ideas in [GitHub Discussions](https://github.com/fastrepl/anarlog/discussions), or join us on [Discord](https://anarlog.so/discord).

Please report security vulnerabilities privately through [GitHub private vulnerability reporting](https://github.com/fastrepl/anarlog/security/advisories/new), not in a public issue. See [SECURITY.md](SECURITY.md).

## Repository map

| Path                | What lives there                                                                       |
| ------------------- | -------------------------------------------------------------------------------------- |
| `apps/desktop`      | Native Rust desktop app built on GPUI                                                  |
| `apps/web`          | anarlog.so website, account portal, and shared-note pages; not the desktop notepad     |
| `apps/api`          | Optional hosted services for AI, sync, sharing, and integrations                       |
| `apps/cli`          | Local CLI and MCP server                                                               |
| `apps/mobile`       | iOS and Android client source                                                          |
| `apps/stripe`       | Billing integration                                                                    |
| `apps/watch/apple`  | watchOS companion source built with the mobile app                                     |
| `crates/*`          | Rust libraries for audio capture, transcription, diarization, storage, and services    |
| `packages/*`        | Shared TypeScript packages for the editor, mobile DB runtime, Supabase helpers, and UI |
| `supabase/`         | Hosted authentication, sharing, sync, billing, and Cloud API data                      |
| `skills/anarlog`    | Published agent skill for the CLI and MCP server                                       |

## Local development

The local-first desktop app and website start without secrets. Hosted AI, CloudSync, authentication, billing, and connected integrations need their optional local services and configuration.

You need Node.js 22 or later, pnpm 11.1.1, Rust (`rust-toolchain.toml` for the root workspace and `apps/desktop/rust-toolchain.toml` for the desktop app), and [process-compose](https://f1bonacc1.github.io/process-compose/installation/) 1.122.0 or later (`brew install process-compose` on macOS). Apple Silicon Macs also need Xcode with its Metal Toolchain component to compile the MLX shader library (Xcode 26 and later: `DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer xcodebuild -downloadComponent MetalToolchain`); the Command Line Tools alone are not enough. On Debian or Ubuntu, the repository can install the required toolchains and system packages:

```bash
bash scripts/setup-linux.sh
```

Install the workspace and start the app you want to work on:

```bash
pnpm install --frozen-lockfile
pnpm dev:desktop
# or
pnpm dev:web
```

Process Compose builds shared UI first, manages the app processes, and saves logs under `.process-compose/`. Use `pnpm dev` for the combined desktop, web, API, and local Supabase stack after configuring the optional backend.

Read [CONTRIBUTING.md](CONTRIBUTING.md) for backend setup, process controls, validation commands, code ownership, and the contribution workflow. Ask [DeepWiki](https://deepwiki.com/fastrepl/anarlog) for a code-indexed explanation of a subsystem.

## Name history

Grail is a fork of [Anarlog](https://github.com/fastrepl/anarlog), which started as **Hyprnote** and briefly used the **char** name. The upstream commercially licensed `enterprise/` components are not part of this repository. Install instructions, download links, and hosted services referenced in this repository still point at the upstream Anarlog project.

## Contributing

Pull requests and docs fixes are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request, and report bugs in [GitHub Issues](https://github.com/SlawekMtl/grail/issues). Contributions are distributed under the MIT license.

## License

[MIT](LICENSE). See [LICENSING.md](LICENSING.md).

## Contributors

Grail builds on the work of the [Anarlog contributors](https://github.com/fastrepl/anarlog/graphs/contributors).
