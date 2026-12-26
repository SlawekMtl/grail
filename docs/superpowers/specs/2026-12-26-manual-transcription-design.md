# Transcribe and summarize on command

Approved in conversation on 2026-12-26.

## Intent

Live transcription fell behind a 21-minute meeting, and the repair that followed blocked the summary. Recording should only save audio. Transcription and summaries run when the user asks for them.

## Behavior

- Recording saves audio only. No live text appears, and no speech model runs.
- Stopping saves the audio and starts nothing else.
- **Transcribe now** creates the transcript and does not start a summary.
- **Generate summary** is the only way a summary starts.
- Imported audio is attached to the note and waits for **Transcribe now**. An imported transcript file loads and is not summarized.
- After an interrupted recording, the next launch saves the audio without transcribing it. This covers interrupted recordings made by earlier versions that kept their audio.
- The "Summarize meetings automatically" setting is removed.
- With "Don't save" chosen for audio, recording is refused with a message that says to change that setting.
- Whisper is compiled with `/O2`. The `cmake` crate replaces MSVC's release flags and drops the optimization level unless `CMAKE_<LANG>_FLAGS_<CONFIG>` is already defined, so `apps/desktop/.cargo/config.toml` defines it.

## Exceptions

An interrupted recording from an earlier version that was set not to keep its audio is still transcribed at launch, because its audio is then deleted.

## Approaches

- **Record only, always (chosen).** Reuses the existing audio-only capture path.
- **Settings for live transcription and automatic summaries.** Rejected: the request was for command only, and it keeps the fragile path in use.
- **Transcribe live, hide the result.** Rejected: it keeps the processing cost and the repair step.

The live transcription code and the automatic summary queue stay in the repository, reachable only from tests, to keep this change small.

## Plan

1. `apps/desktop/.cargo/config.toml`: Whisper optimization flags. Check: generated project files show `MaxSpeed`; time a real one-minute chunk.
2. `meeting/config.rs`: the start resolver returns an audio-only configuration (`Setup::OnCommand`) without contacting the speech model. It still reports a missing provider or model.
3. `application.rs`, `meeting/live.rs`, `editor/transcript.rs`: no setup warning for `OnCommand`; the transcript pane says the recording can be transcribed after it stops, and existing words stay visible.
4. `application.rs`, `workspace/open_note.rs`, `product/pages.rs`, `product/navigation.rs`: remove the automatic summary triggers and the setting.
5. `meeting/upload.rs`: audio import ends after the file is attached.
6. `meeting/recovery.rs`, `application/lock.rs`: launch recovery saves retained audio without transcribing.
7. README and CLAUDE.md descriptions.
