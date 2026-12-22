# Zebot

A locally hosted, AI-friendly Discord bot written in Rust that streams YouTube audio into Discord voice channels and exposes a unified local API so both the host and AI agents operate the bot the same way.

## Project Principles

- **Local-first:** Runs on the host's machine with local configuration and no external database.
- **YouTube audio streaming:** Streams audio directly through `yt-dlp` and `ffmpeg` into Discord voice channels without downloading full files to disk.
- **AI-friendly:** Every capability exposed to humans is available to AI agents through the same underlying `AppCore`.
- **Strict safety guardrails:** `unsafe` code (`unsafe_code = "forbid"`), panicking shortcuts in production code (`unwrap`/`expect`/`panic`), and Rust source comments (`build.rs`) are denied at compile/lint time.

## Prerequisites

- **Rust toolchain (`rustup`):** with `rustfmt` and `clippy` components.
- **C/C++ Build Tools + `cmake`:** required to compile native Discord voice/Opus dependencies (`songbird` / `opus2`). On Windows, install Visual Studio Build Tools (*Desktop development with C++*) and `cmake` (for example `winget install Kitware.CMake`).
- **`yt-dlp` and `ffmpeg`:** on `PATH` (for example `winget install yt-dlp.yt-dlp` and `winget install Gyan.FFmpeg`), or configured via `YT_DLP_PATH` / `FFMPEG_PATH` in `.env`.

## Discord Setup & Configuration

1. In the [Discord Developer Portal](https://discord.com/developers/applications), create an application, copy the bot token (`DISCORD_TOKEN`), and invite the bot with scopes `bot` + `applications.commands` and permissions `View Channels`, `Send Messages`, `Connect`, `Speak` (no privileged gateway intents are required).
2. Enable Developer Mode in Discord and copy your server ID (`DISCORD_GUILD_ID`) and the single text channel ID where slash commands are allowed (`ALLOWED_CHANNEL_ID`).
3. Copy `.env.example` to `.env` (ignored by Git) and fill in the values:

| Variable | Required | Default | Description |
| --- | --- | --- | --- |
| `DISCORD_TOKEN` | Yes | — | Discord bot token |
| `DISCORD_GUILD_ID` | Yes | — | Target Discord server (guild) ID |
| `ALLOWED_CHANNEL_ID` | Yes | — | Text channel ID where `/status`, `/play`, `/stop`, `/leave` are accepted |
| `API_TOKEN` | Yes | — | Random Bearer token for the local `127.0.0.1` HTTP API |
| `API_PORT` | No | `8080` | Port for the local HTTP/JSON API on `127.0.0.1` |
| `YT_DLP_PATH` | No | `yt-dlp` | Path or executable name for `yt-dlp` |
| `FFMPEG_PATH` | No | `ffmpeg` | Path or executable name for `ffmpeg` |

Generate a strong `API_TOKEN` in PowerShell:

```powershell
[Convert]::ToBase64String((1..32 | ForEach-Object { Get-Random -Maximum 256 }))
```

## Running Zebot

### Windows Launcher (`launch.bat`)

- **Interactive (Explorer):** Double-click `launch.bat` to build and run Zebot in a live console (press `Enter` or close the window to stop cleanly). If Zebot is already running, it prompts whether to stop it.
- **Non-interactive CLI (hosts and AI agents):**

```powershell
.\launch.bat start
.\launch.bat status
.\launch.bat stop
.\launch.bat help
```

Exit codes: `0` success/running, `1` prerequisite or runtime error, `2` invalid arguments, `3` stopped (`status` only). Runtime PID and logs are stored strictly inside `temp\launcher\`.

### Foreground (`cargo run`)

```powershell
cargo run
```

## Local HTTP/JSON API

Zebot serves a loopback-only (`127.0.0.1:<API_PORT>`) HTTP/JSON API backed directly by `AppCore` (`src/api.rs`). Every request requires `Authorization: Bearer <API_TOKEN>` (validated in constant time); JSON bodies are capped at 16 KiB, unknown fields are rejected, and Discord snowflake IDs are serialized as strings.

- `GET /status` — current Discord state, active voice channel, playback state, and active track.
- `GET /voice-channels` — voice/stage channels and members in `DISCORD_GUILD_ID`.
- `POST /play` — JSON `{ "url": "<YouTube URL>", "voice_channel_id": "..." }` (or `"user_id": "..."`).
- `POST /stop` — stop active playback or cancel loading while staying in voice (idempotent).
- `POST /leave` — stop playback and leave the voice channel (idempotent).

Example (PowerShell):

```powershell
$Headers = @{ Authorization = "Bearer $env:API_TOKEN" }
Invoke-RestMethod -Method Get -Uri "http://127.0.0.1:8080/status" -Headers $Headers
Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:8080/play" -Headers $Headers `
  -ContentType "application/json" `
  -Body '{"url":"https://youtu.be/dQw4w9WgXcQ","voice_channel_id":"222333444555666777"}'
Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:8080/leave" -Headers $Headers
```

## Development & Verification

Zebot follows Issues Driven Development (see [AGENTS.md](AGENTS.md) and GitHub Issues). Run all checks before opening a PR:

```powershell
cargo check
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## License

Licensed under [CC BY-NC-SA 4.0](LICENSE).
