# PipFit

**PipFit** (`pipfit.exe`) is a Windows-first, ultra-lightweight YouTube gaming companion browser built with **Rust**, **Tauri 2**, and **Microsoft Edge WebView2**. It is engineered for watching guides, walkthroughs, and tutorials on a secondary monitor—or as a compact click-through overlay—while playing demanding PC games on your primary monitor.

---

## Core Architecture & Guarantees
* **True Single-WebView:** Instantiates strictly one WebView2 instance pointing directly to `https://www.youtube.com`—no secondary WebViews, no custom HTML/JS toolbar, and no bundled Chromium binary.
* **Zero Script / DOM Injection:** Preserves full YouTube compatibility, Google OAuth login, 1080p60/4K60 playback, DRM, native HTML5 fullscreen, and Picture-in-Picture without injecting custom JavaScript or CSS.
* **Hardware-Accelerated Media Pipeline:** Uses Evergreen WebView2 with GPU hardware decoding intact and conservative startup arguments (`--disable-background-networking`, `--disable-sync`, `--metrics-recording-only`, `--disable-features=msEdgeSmartScreen,msEdgeShoppingAssistant,msEdgeCollections,Translate`).
* **Single-Instance & Crash Recovery:** Enforces single-instance exclusivity over `%LOCALAPPDATA%\PipFit\UserData` and handles WebView2 `ProcessFailed` events with rate-limited reload / window recreation.

---

## Features, Menus & Default Global Hotkeys

All controls and preferences are exposed directly via PipFit's **single-row dark integrated Titlebar** (`PipFit | View | Media | Settings | ← → ↻` on the left, icon quick toggles for **Gaming Mode / Always on Top / Borderless Compact / Click-Through Overlay** + window controls on the right), the **Windows System Tray** (with mirrored **View**, **Media & Navigation**, and **Settings** submenus), and configurable **Global Hotkeys** (editable in `%LOCALAPPDATA%\PipFit\state.json`):

* **Native `Settings` Menu (TitleBar & System Tray):**
  * Toggle **Enable Global Hotkeys**
  * **Overlay Opacity** presets (`100%`, `90% Default`, `80%`, `70%`, `50%`) with active checkmark (`✓`)
  * **Compact Size Preset** (`Small 640x360`, `Medium 800x450`, `Large 960x540` — 16:9) with active checkmark (`✓`)
  * **Edit Config & Hotkeys (`state.json`)** in Notepad + **Reload Settings & Hotkeys** live without restarting
  * **Open Logs Folder** + **Reset Settings to Defaults**
* **Live `Media` & `Settings` Menu Indicators:**
  * `Media` shows live checkmarks (`✓`) for **Play / Pause** (`IsDocumentPlayingAudio`) and **Mute / Unmute** (`IsMuted`), live WASAPI per-app volume (`[XX%]`), `-10s` / `+10s` seek controls, and automatic Back/Forward history availability.
  * `Settings` shows active checkmarks (`✓`) for **Overlay Opacity**, **Compact Size Preset**, and **Enable Global Hotkeys**, plus live reload (`state.json`) and Notepad/Logs shortcuts.
* **YouTube Bookmarks (`PipFit → Bookmarks` / Tray):**
  * Save, remove, and switch between bookmarked YouTube guides/playlists stored in `state.json` without leaving the game or spawning extra tabs.
* **Corner Snap (`View → Snap to Corner` / Tray):**
  * Snap Normal or Compact windows cleanly to **Top-Left**, **Top-Right**, **Bottom-Left**, or **Bottom-Right** on the active monitor while reserving space for the floating handle.
  *(Note: the Window TitleBar hides automatically in Borderless Compact Mode and HTML5 Fullscreen; a PiP-style rounded floating icon pill (`Move | Menu | Expand/Unlock`) stays tucked cleanly inside the top-right corner of the video at subtle idle opacity and brightens on hover—and left/right-clicking the System Tray icon also opens the full menu).*

| Action | Default Hotkey | Notes |
|---|---|---|
| **Gaming Mode** | `Ctrl+Alt+Shift+G` | Switches `tracing` logs to `ERROR` only; suppresses non-essential disk writes; zero background timers/IPC; keeps Normal priority & full GPU decode |
| **Always on Top** | `Ctrl+Alt+Shift+T` | Toggles `WS_EX_TOPMOST` with `SWP_NOACTIVATE` (never steals game focus) |
| **Borderless Compact Mode** | `Ctrl+Alt+Shift+C` | Frameless resizable 16:9 compact window that auto-enters Video-Only HTML5 playback on YouTube video URLs while keeping `Move \| Menu \| Normal` visible for 1-click restore |
| **Click-Through Overlay** | `Ctrl+Alt+Shift+X` | Toggles `WS_EX_LAYERED \| WS_EX_TRANSPARENT` + Always-on-Top (never persisted across restarts) |
| **Open YouTube URL from Clipboard** | `Ctrl+Alt+Shift+V` | Validates HTTPS YouTube domains (`youtube.com`, `youtu.be`, `m.youtube.com`, `music.youtube.com`) |
| **Play / Pause** | `Ctrl+Alt+Shift+P` | Sends non-focus-stealing `VK_MEDIA_PLAY_PAUSE` |
| **Seek -10s / +10s** | `Ctrl+Alt+Shift+J` / `L` | Sends native `J` / `L` keys to YouTube without DOM/JS injection |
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

## Windows SmartScreen Note

Because `pipfit.exe` is an unsigned open-source release (no commercial EV Code Signing certificate), Windows Defender SmartScreen may display *"Windows protected your PC — Unknown publisher"* on the first launch after downloading from GitHub.

1. Verify the downloaded binary's SHA-256 hash against `SHA256SUMS.txt` on the Releases page:
   ```powershell
   Get-FileHash .\pipfit.exe -Algorithm SHA256
   ```
2. Click **More info → Run anyway** (or right-click `pipfit.exe` → **Properties** → check **Unblock** → **OK**).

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
