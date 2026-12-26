# `desktop-gpui`

Conventions for state and async work in the native desktop app. Commands and checks are in the root `AGENTS.md`.

## State and async work

- A GPUI `Task` that serves a piece of state lives in that state's field or enum variant, so replacing or dropping the state cancels the work. Detach only work that must outlive its view.
- Don't detach a `Task<Result<_>>` or drop a fallible call with `let _ =` without logging the error. Log lost audio, lost transcript text, or a failed save at `error!`.
- Log a failure you otherwise drop with `crate::log_err!(result)`; inside a task, log with `log_err!` before it ends.
- Store what a worker reports and filter by phase or mode when rendering. A projection that drops data while a capture is starting loses it for good.
- The summary provider runs `claude.exe` as a child process (`src/meeting/claude_code.rs`). It writes the prompt to stdin on its own task while stdout is read, so a long transcript cannot deadlock the pipes, and it kills the process when the summary is cancelled.

## Tests

- Wait on a condition or an explicit completion signal, never on a fixed number of sleeps or loop rounds. The database and capture run on tokio threads that `run_until_parked` doesn't drain.
- `tests/screens.rs` is a headless screenshot harness (`harness = false`); it writes PNGs to `GRAIL_SCREENS_DIR` and does nothing without it. `GRAIL_SCREENS_ONLY=<name>` renders one scene.
