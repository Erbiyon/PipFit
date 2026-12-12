# PipFit

**PipFit** (`pipfit.exe`) is a Windows-first, ultra-lightweight YouTube gaming companion browser built with **Rust**, **Tauri 2**, and **Microsoft Edge WebView2**. It is engineered for watching guides, walkthroughs, and tutorials on a secondary monitor—or as a compact click-through overlay—while playing demanding PC games on your primary monitor.

---

## Core Architecture & Guarantees
* **True Single-WebView:** Instantiates strictly one WebView2 instance pointing directly to `https://www.youtube.com`—no secondary WebViews, no custom HTML/JS toolbar, and no bundled Chromium binary.
* **Zero Script / DOM Injection:** Preserves full YouTube compatibility, Google OAuth login, 1080p60/4K60 playback, DRM, native HTML5 fullscreen, and Picture-in-Picture without injecting custom JavaScript or CSS.
* **Hardware-Accelerated Media Pipeline:** Uses Evergreen WebView2 with GPU hardware decoding intact and conservative startup arguments (`--disable-background-networking`, `--disable-sync`, `--metrics-recording-only`, `--disable-features=msEdgeSmartScreen,msEdgeShoppingAssistant,msEdgeCollections,Translate`).
* **Single-Instance & Crash Recovery:** Enforces single-instance exclusivity over `%LOCALAPPDATA%\PipFit\UserData` and handles WebView2 `ProcessFailed` events with rate-limited reload / window recreation.

---

## Features & Default Global Hotkeys

All controls are exposed through the **Windows System Tray** and configurable **Global Hotkeys** (editable in `%LOCALAPPDATA%\PipFit\state.json`):

| Action | Default Hotkey | Notes |
|---|---|---|
| **Gaming Mode** | `Ctrl+Alt+Shift+G` | Switches `tracing` logs to `ERROR` only; suppresses non-essential disk writes; zero background timers/IPC; keeps Normal priority & full GPU decode |
| **Always on Top** | `Ctrl+Alt+Shift+T` | Toggles `WS_EX_TOPMOST` with `SWP_NOACTIVATE` (never steals game focus) |
| **Borderless Compact Mode** | `Ctrl+Alt+Shift+C` | Frameless resizable window triggering YouTube's responsive compact layout |
| **Click-Through Overlay** | `Ctrl+Alt+Shift+X` | Toggles `WS_EX_LAYERED \| WS_EX_TRANSPARENT` + Always-on-Top (never persisted across restarts) |
| **Open YouTube URL from Clipboard** | `Ctrl+Alt+Shift+V` | Validates HTTPS YouTube domains (`youtube.com`, `youtu.be`, `m.youtube.com`, `music.youtube.com`) |
| **Play / Pause** | `Ctrl+Alt+Shift+P` | Sends non-focus-stealing `VK_MEDIA_PLAY_PAUSE` |
| **Mute / Unmute** | `Ctrl+Alt+Shift+M` | Native `ICoreWebView2_8::SetIsMuted` |
| **Volume +5% / -5%** | `Ctrl+Alt+Shift+ArrowUp` / `ArrowDown` | Per-app WASAPI `ISimpleAudioVolume` targeting PipFit's process tree |
| **Back / Forward / Reload** | `Ctrl+Alt+Shift+ArrowLeft` / `ArrowRight` / `R` | Native `ICoreWebView2` navigation |
| **Reset Window Position** | *Tray Menu* | Exits compact/maximized/click-through and centers window on primary monitor |

---

## Data & Configuration Locations
* **State & Preferences:** `%LOCALAPPDATA%\PipFit\state.json` (atomic `.tmp` + rename writes)
* **WebView2 Profile & Cookies:** `%LOCALAPPDATA%\PipFit\UserData`
* **Rolling Logs:** `%LOCALAPPDATA%\PipFit\logs\pipfit.log.YYYY-MM-DD`

---

## Building, Testing & Benchmarking

### Prerequisites
* Windows 10 / 11 (x64) with **Microsoft Edge WebView2 Runtime** (pre-installed on Windows 11)
* Rust stable (`x86_64-pc-windows-msvc`) + Visual Studio 2022 C++ Build Tools

### Commands
```powershell
cargo check --all-targets
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```

### Benchmark & Soak Scripts
* `scripts/benchmark_vs_edge.ps1` — Compares PipFit (Normal & Gaming Mode) vs. Microsoft Edge (single tab) on cold startup, Private Bytes, Working Set, CPU %, and GPU engines.
* `scripts/benchmark_frame_pacing.ps1` — Measures foreground `Average FPS`, `1% Low FPS`, and `P99` frame time across Baseline, Normal, Always-on-Top, and Edge.
* `scripts/soak_test.ps1` — Continuous memory/handle/CPU stability soak test (supports `-DurationSeconds 7200` for 2-hour verification).

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [docs/BENCHMARKS.md](docs/BENCHMARKS.md) for full technical design and measured results.
