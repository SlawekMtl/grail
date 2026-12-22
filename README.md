<div align="center">

<img width="110" src="apps/desktop/packaging/icons/stable/128x128@2x.png" alt="Grail icon" />

<h1>Grail</h1>

<p><b>A local-first, open-source AI notepad for meetings.</b></p>

<p>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-black" alt="MIT license" /></a>
  </p>

<p><i>A fork of <a href="https://github.com/fastrepl/anarlog">Anarlog</a> by Fastrepl, Inc., without the commercially licensed enterprise components.</i></p>

<img width="100%" src="assets/readme/grail-2.0-demo.gif" alt="Grail demo: a sample meeting agenda, live transcript, and summary." />

</div>

<br />

Grail takes notes in your meetings without sending a bot to join the call. It listens to your device audio, transcribes it with the provider you choose, and keeps your notes in a local SQLite database.

There are no published builds. Run Grail from source on your own machine.

## Run it locally

You need Node.js 22 or later, pnpm 11.1.1, Rust (`rust-toolchain.toml` for the root workspace and `apps/desktop/rust-toolchain.toml` for the desktop app), and [process-compose](https://f1bonacc1.github.io/process-compose/installation/) 1.122.0 or later. Apple Silicon Macs also need Xcode with its Metal Toolchain component (`xcodebuild -downloadComponent MetalToolchain`). On Debian or Ubuntu, `bash scripts/setup-linux.sh` installs the required toolchains and system packages.

```bash
pnpm install --frozen-lockfile
pnpm dev:desktop
```

The desktop app's local notes, recording, and transcription need no backend. Sign-in, CloudSync, sharing, and the CLI's cloud commands use the API at `http://localhost:3001` and the web app at `http://localhost:3000`. Start the combined desktop, web, API, and local Supabase stack with `pnpm dev` (requires Docker and Task; see [CONTRIBUTING.md](CONTRIBUTING.md)). Set `VITE_API_URL` and `VITE_WEB_APP_URL` to point the desktop app elsewhere.

Automatic updates are turned off.

## How AI works

Grail keeps audio transcription separate from the language model used for summaries and chat, so you can change either one without changing the other.

| Stage                                       | App setting                 | Options                                                                                                                                         |
| ------------------------------------------- | --------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| Audio → transcript                          | **AI → Transcription**      | On-device models (Soniqo or Apple Speech on Apple Silicon, Whisper on Apple Silicon, Windows, and Linux) or a transcription provider's API key |
| Transcript + memo → summary, title, or chat | **AI → Summaries and chat** | A ChatGPT/Codex or Claude subscription, your own API key, an OpenAI-compatible server such as Ollama, or eligible Apple Intelligence          |

Subscriptions cover summaries and chat only. Transcription needs an on-device model or a transcription provider.

## CLI and MCP

The `grail` command is a CLI and a local MCP server in one executable. It reads the desktop app's local database, so agents can search and read your meetings without a cloud account.

```bash
cargo install --locked --path apps/cli
grail --version
```

To connect an MCP client over stdio:

```json
{
  "mcpServers": {
    "grail": {
      "command": "grail",
      "args": ["mcp"]
    }
  }
}
```

The local server opens no port and sends no meeting data anywhere.

## Repository map

| Path               | What lives there                                                                       |
| ------------------ | -------------------------------------------------------------------------------------- |
| `apps/desktop`     | Native Rust desktop app built on GPUI                                                  |
| `apps/web`         | Website, account portal, and shared-note pages; not the desktop notepad                |
| `apps/api`         | Optional services for AI, sync, sharing, and integrations                              |
| `apps/cli`         | Local CLI and MCP server                                                               |
| `apps/mobile`      | iOS and Android client source                                                          |
| `apps/stripe`      | Billing integration                                                                    |
| `apps/watch/apple` | watchOS companion source built with the mobile app                                     |
| `crates/*`         | Rust libraries for audio capture, transcription, diarization, storage, and services    |
| `packages/*`       | Shared TypeScript packages for the editor, mobile DB runtime, Supabase helpers, and UI |
| `supabase/`        | Authentication, sharing, sync, billing, and Cloud API data                             |
| `skills/grail`     | Agent skill for the CLI and MCP server                                                 |

Read [CONTRIBUTING.md](CONTRIBUTING.md) for backend setup, process controls, and validation commands.

## Name history

Grail is a fork of [Anarlog](https://github.com/fastrepl/anarlog), which started as **Hyprnote** and briefly used the **char** name. The upstream commercially licensed `enterprise/` components are not part of this repository. Links to the upstream website and documentation point at the Anarlog project.

## Contributing

Report bugs in [GitHub Issues](https://github.com/SlawekMtl/grail/issues). Contributions are distributed under the MIT license.

## License

[MIT](LICENSE). See [LICENSING.md](LICENSING.md).

## Contributors

Grail builds on the work of the [Anarlog contributors](https://github.com/fastrepl/anarlog/graphs/contributors).
