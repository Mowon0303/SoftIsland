# SoftIsland

A native, hardware-accelerated Dynamic Island for **Windows 11**, written in pure Rust (`D3D11` + `Direct2D 1.1` + `DirectComposition` + `DwmFlush` VSync).

Built for high-refresh multi-monitor setups (165Hz / 280Hz, mixed 4K/2K DPI) to monitor desktop **Coding Agents**, **Global Media Playback (SMTC)**, **NVIDIA GPU telemetry (NVML)**, and **iPhone / Windows notifications** in a fluid, zero-clutter floating capsule.

## Features

- **Hardware-Accelerated High-Refresh Rendering**
  - Direct3D 11 + Direct2D 1.1 + Flip-Model Premultiplied-Alpha DXGI SwapChain + DirectComposition.
  - Native `DwmFlush()` VSync pacing with 2nd-order damped spring physics (smoothly locks to 165Hz / 280Hz during animations and drops to ~0% CPU when settled).
  - Dual-HWND click-through architecture: visual window never steals focus or occludes clicks outside the capsule; rounded hit-test input window tracks capsule bounds dynamically across mixed-DPI monitors.
- **Two Switchable Layouts**
  - **Top Horizontal Dynamic Island (`HorizontalTop`)**: classic iOS-style floating top pill.
  - **Side Vertical Glass Dock (`VerticalDock`)**: slim vertical capsule with circular quota/context rings and **hover-to-expand** (automatically flips expansion direction based on left/right monitor side, with top-edge lock when switching tabs).
- **Desktop Coding Agent Monitoring**
  - **Antigravity**: live progress via official hooks + local transcripts + official `agy usage --json` remaining quota (`5h` & `weekly`, plus 3P bucket).
  - **Codex**: live session rollout tracking, context window, cache hit rate, `5h` / `7d` remaining quota & reset countdowns.
  - **Claude Code**: hook events (`PreToolUse`, `PostToolUse`, `Notification`, `Stop`) + local session context & token usage.
  - **Grok Bot**: desktop notification integration + weekly remaining quota + multi-sub-bot live roster (running / waiting / unread status).
  - **Per-Item Visibility Toggles**: every Agent, Grok sub-bot list, Recent Stream, Media Player, and GPU strip can be toggled individually and persisted to `%APPDATA%\SoftIsland\config.json`.
- **Global Media Player (Windows SMTC)**
  - Automatically detects Spotify, NetEase Cloud Music, Apple Music, QQ Music, Chrome/Edge (YouTube / Bilibili), VLC, PotPlayer, etc.
  - Local WIC album-art decoding + dominant accent color extraction for ambient glass glow, live 4-bar audio equalizer, progress bar, and interactive `Previous / Play-Pause / Next` controls.
- **Native NVIDIA GPU Telemetry (NVML)**
  - Dynamically loads `nvml.dll` in-process (no `nvidia-smi` subprocesses) to display GPU utilization, VRAM usage, temperature, and power draw. Gracefully hides if no NVIDIA GPU is present.
- **iPhone (Phone Link) & Windows Notifications**
  - Shared-read snapshot of Windows notification history (`wpndatabase.db` + WAL) with automatic OTP verification code detection and one-click copy.

## Architecture

| File | Responsibility |
| --- | --- |
| `src/main.rs` | Single-instance mutex & CLI flags (`--silent`, `--agents`, `--vertical`, `--horizontal`, `--preview`) |
| `src/window.rs` | Dual-HWND Win32 lifecycle, `DwmFlush` VSync driver, spring state machine, hover-expand & cross-DPI drag |
| `src/renderer.rs` | Direct3D 11 / Direct2D 1.1 / DirectComposition GPU renderer, vector icons, circular quota rings, media & GPU UI |
| `src/agents.rs` | Tiered low-overhead monitor for Antigravity, Codex, Claude Code, and Grok Bot |
| `src/media.rs` | WinRT SMTC session manager, WIC album-art decoder, dominant color extraction & transport commands |
| `src/gpu.rs` | Dynamic `nvml.dll` FFI telemetry reader |
| `src/notifications.rs` | Shared-read snapshot of Windows notifications + Phone Link classifier + OTP extractor |
| `src/sqlite_win.rs` | Dynamic `winsqlite3.dll` FFI wrapper |
| `src/spring.rs` | 2nd-order damped harmonic spring solver |
| `src/bin/hook.rs` | Fast lightweight CLI hook reporter (`softisland-hook.exe`) |

## Build from Source

Requires Windows 11 and a Rust toolchain (`rustc` + `cargo`).

```powershell
cargo build --release
```

This produces two standalone native binaries in `target/release/`:
- `softisland.exe` — main Dynamic Island app
- `softisland-hook.exe` — lightweight hook reporter for Antigravity and Claude Code

### Run

```powershell
# Launch in saved layout mode (default: top pill)
.\target\release\softisland.exe

# Launch directly in vertical hover-to-expand dock mode
.\target\release\softisland.exe --vertical

# Launch with Agent Dashboard expanded
.\target\release\softisland.exe --agents
```

### Optional: Wire Official Agent Hooks

Place `softisland-hook.exe` somewhere permanent (e.g., `D:\Tools\SoftIsland\softisland-hook.exe`), then configure:

- **Antigravity** (`%USERPROFILE%\.gemini\config\hooks.json`): invoke `softisland-hook.exe --agent agy --event <EventName>` on `SessionStart`, `PreInvocation`, `PreToolUse`, `PostToolUse`, and `Stop`. (`softisland-hook.exe` strictly outputs `{}` so permission prompts are never altered.)
- **Claude Code** (`%USERPROFILE%\.claude\settings.json`): invoke `softisland-hook.exe --agent claude --event <EventName>` on `PreToolUse`, `PostToolUse`, `Notification`, and `Stop`.

If `agy` is not on your `PATH`, set `AGY_CLI_PATH` to the full path of `agy.exe`.

## License

[MIT](LICENSE)
