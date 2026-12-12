# PipFit — Architecture & Technical Design (Milestone 1)

## 1. Host Environment Discovery

Verified on the target development machine before scaffolding:

| Component | Observed State | Notes |
|---|---|---|
| **OS** | Windows 11 Home Single Language `10.0.26300` (x64) | Supports DWM Flip Model / MPO & Per-Monitor DPI V2 |
| **GPUs** | NVIDIA GeForce RTX 3060 Laptop GPU + Intel(R) UHD Graphics (144 Hz) | Hybrid Graphics (Optimus); hardware decode engine assignment will be measured in M4 & M7 |
| **WebView2 Runtime** | Evergreen `158.0.4370.61` (HKLM) | Pre-installed and ready |
| **Node.js / npm** | `v24.18.1` / `11.16.0` | Not required — PipFit is pure Rust + Tauri 2 with zero JS frontend |
| **Rust Toolchain** | **Not installed** | Prerequisite for Milestone 2 (`Rustlang.Rustup`, `stable-x86_64-pc-windows-msvc`) |
| **MSVC Build Tools + Win SDK** | **Not installed** | Prerequisite for Milestone 2 (`Microsoft.VisualStudio.2022.BuildTools` + `VCTools` workload) |

---

## 2. Core Architectural Principles

1. **True Single-WebView**: Exactly one WebView2 instance, created programmatically via `WebviewWindowBuilder` pointing directly to `WebviewUrl::External("https://www.youtube.com")`. Zero secondary WebViews, zero custom HTML/CSS/JS chrome, zero Node build pipeline.
2. **Zero DOM / Script Injection**: No custom JavaScript or CSS is injected into YouTube. URL tracking, navigation, mute, volume, and media controls use native WebView2 COM APIs, Win32 APIs, WASAPI, and Windows SMTC.
3. **Zero Polling / Minimal Footprint**: Event-driven architecture built on the Tauri 2 / Win32 message loop. No background polling threads, no busy loops, and no IPC chatter during Gaming Mode.
4. **Hardware Pipeline Integrity**: WebView2 sandboxing, web security, certificate validation, Widevine/DRM, and GPU hardware video decoding (VP9/AV1/H.264) remain fully enabled. Process/thread priority remains `NORMAL_PRIORITY_CLASS`.

---

## 3. Crate & Module Layout

```text
PipFit/
├── Cargo.toml                  # Single binary crate: pipfit.exe
├── build.rs                    # tauri_build::build()
├── tauri.conf.json             # Minimal Tauri 2 config (windows: [], tray, bundle)
├── capabilities/
│   └── default.json            # Minimal capability scope (no remote JS IPC bridge)
├── icons/                      # Application & System Tray icons
├── docs/
│   └── ARCHITECTURE.md         # This specification
└── src/
    ├── main.rs                 # Windows subsystem entry point -> pipfit::run()
    ├── lib.rs                  # Tauri Builder wiring, setup, graceful shutdown hook
    ├── error.rs                # Typed PipFitError (thiserror)
    ├── state.rs                # JSON state persistence (%LOCALAPPDATA%\PipFit\state.json)
    ├── logging.rs              # tracing + rolling file appender + reloadable filter handle
    ├── webview/
    │   ├── mod.rs              # Single WebView2 init, UserDataFolder, conservative args
    │   ├── events.rs           # ICoreWebView2 SourceChanged (SPA URL) & ProcessFailed recovery
    │   └── controls.rs         # Native GoBack/GoForward/Reload/Navigate/IsMuted + clipboard URL
    ├── window/
    │   ├── mod.rs              # Window mode state machine (Normal, Compact, Topmost, Click-Through)
    │   ├── monitor.rs          # DPI-aware multi-monitor enumeration & bounds validation
    │   └── win32.rs            # Safe Win32 wrappers (WS_EX_TOPMOST, WS_EX_TRANSPARENT|LAYERED)
    ├── audio.rs                # Per-app WASAPI ISimpleAudioVolume & SMTC Play/Pause
    ├── gaming_mode.rs          # Gaming Mode coordinator (log filter -> ERROR, timer suppression)
    ├── hotkeys.rs              # Global hotkeys & focused accelerators
    └── tray.rs                 # Native System Tray menu exposing all controls
```

### Planned Dependencies (Minimal Footprint)
* `tauri = { version = "2", features = ["tray-icon"] }`
* `tauri-plugin-global-shortcut = "2"` (added in M6)
* `webview2-com` & `windows` (versions pinned to match `wry` so Cargo compiles a single copy; `windows` features strictly scoped to `Win32_UI_WindowsAndMessaging`, `Win32_Graphics_Gdi`, `Win32_Media_Audio`, `Win32_System_Com`, `Win32_System_Threading`, `Win32_System_Diagnostics_ToolHelp`, `Media_Control`)
* `serde`, `serde_json` — lightweight state serialization
* `thiserror`, `anyhow` — explicit typed and top-level error handling
* `tracing`, `tracing-subscriber` (`env-filter`, `fmt`), `tracing-appender` — structured rolling file logs
* `url` — strict YouTube URL parsing and validation

---

## 4. WebView2 Environment & Tuning

* **Profile Isolation**: `UserDataFolder` is explicitly set to `%LOCALAPPDATA%\PipFit\UserData` via `WebviewWindowBuilder::data_directory(...)`, preserving Google/YouTube login, cookies, subscriptions, and playback preferences across restarts.
* **Conservative `additional_browser_args`** (applied via `WebviewWindowBuilder::additional_browser_args(...)` and validated in Milestone 4):
  * `--disable-background-networking` — suppresses Chromium background component/SafeBrowsing/UMA fetches (to be verified against Google auth & DRM in M4).
  * `--disable-sync` — disables browser-level profile sync without affecting Google web authentication.
  * `--metrics-recording-only` — disables telemetry uploads.
  * `--disable-features=msEdgeSmartScreen,msEdgeShoppingAssistant,msEdgeCollections,Translate` — disables unused Edge shell features.
* **Forbidden Flags**: No `--disable-gpu`, no `--no-sandbox`, no `--disable-web-security`, no `--renderer-process-limit`, and no frame-rate throttling flags.
* **SPA URL Tracking (Zero JS Injection)**: YouTube navigates between videos via `history.pushState`. Tauri's `on_navigation` only fires on full document loads, so we attach `ICoreWebView2::add_SourceChanged` in Rust to capture YouTube SPA URL transitions natively and update `state.last_url` in memory.
* **Crash Recovery (`ProcessFailed`)**: Attach `ICoreWebView2::add_ProcessFailed`. Log `COREWEBVIEW2_PROCESS_FAILED_KIND` and reason at `ERROR` level:
  * Renderer / GPU / Utility failure -> clean `ICoreWebView2::Reload()` (with backoff guard to prevent infinite reload loops).
  * Browser process exit -> notify via tray / recreate WebView window cleanly.

---

## 5. Win32 Window, Multi-Monitor & Overlay Architecture

* **DPI Awareness**: Per-Monitor V2 (`PerMonitorV2`). Bounds are persisted in physical pixels (`x: i32`, `y: i32`, `width: u32`, `height: u32`) alongside the monitor identifier.
* **Multi-Monitor Restore & Validation**:
  * On startup, enumerate active monitors and their work areas (`rcWork`).
  * Validate that the persisted window rectangle intersects a currently attached monitor with sufficient visible area (and minimum usable size >= `320x200`).
  * If a secondary monitor was disconnected or resolution changed, clamp dimensions and fall back cleanly to the primary monitor's work area.
* **Borderless Compact Mode**:
  * Stores Normal window bounds prior to entering Compact Mode.
  * Removes titlebar/chrome (`set_decorations(false)`) while retaining resizable frame behavior (`WS_THICKFRAME`) so resizing triggers YouTube's natural responsive compact/theater layout without CSS/JS injection.
  * Exiting Compact Mode restores decorations and Normal bounds.
* **Always-on-Top Mode**:
  * Toggles `WS_EX_TOPMOST` via `SetWindowPos(hwnd, HWND_TOPMOST | HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)`.
  * `SWP_NOACTIVATE` guarantees toggling never steals focus from a running game.
* **Click-Through Overlay Mode**:
  * Toggles `WS_EX_LAYERED | WS_EX_TRANSPARENT` via `GetWindowLongPtrW` / `SetWindowLongPtrW` on `GWL_EXSTYLE` (with configurable opacity via `SetLayeredWindowAttributes`).
  * Forces `WS_EX_TOPMOST` while Click-Through is active and restores the prior topmost state on exit.
  * Never persisted across restarts so the user always launches into an interactive window.

---

## 6. Native Media & Navigation Controls (Zero JS Injection)

| Action | Mechanism | Focus-Stealing? |
|---|---|---|
| **Back / Forward / Reload** | `ICoreWebView2::GoBack()`, `GoForward()`, `Reload()` | No |
| **Open YouTube URL from Clipboard** | Win32 clipboard read (`CF_UNICODETEXT`) -> strict `url::Url` allowlist (`youtube.com`, `www.youtube.com`, `m.youtube.com`, `youtu.be`, `https` only) -> `ICoreWebView2::Navigate()` | No |
| **Mute / Unmute** | `ICoreWebView2_8::SetIsMuted(!current)` | No |
| **Volume Up / Down** | WASAPI `IAudioSessionManager2` -> enumerate sessions matching `pipfit.exe` descendant `msedgewebview2.exe` PIDs -> `ISimpleAudioVolume::SetMasterVolume` (5% steps, clamped `0.0..=1.0`) | No |
| **Play / Pause** | Windows SMTC (`GlobalSystemMediaTransportControlsSessionManager`) targeting PipFit's WebView2 media session (`TryTogglePlayPauseAsync`), with fallback to `VK_MEDIA_PLAY_PAUSE` only when explicitly invoked | No |

---

## 7. Gaming Mode Design

Gaming Mode is controlled by an `AtomicBool` and a `tracing_subscriber::reload::Handle`:

* **Enabled**:
  * Switches `tracing` filter dynamically to `ERROR` (eliminates log formatting & disk I/O during gameplay).
  * Suspends debounced `state.json` writes while active (state is held in memory and flushed on Gaming Mode exit or graceful shutdown).
  * Suppresses non-essential app UI transitions/notifications.
  * Emits zero Rust-to-WebView IPC messages and runs zero background timers.
* **Invariants**:
  * Never throttles WebView2 video playback or frame rate.
  * Never disables GPU hardware acceleration.
  * Never lowers process or thread priority below `NORMAL`.
  * Never modifies system-wide HAGS or MPO settings.

---

## 8. State Persistence (`%LOCALAPPDATA%\PipFit\state.json`)

```json
{
  "schema_version": 1,
  "last_url": "https://www.youtube.com/",
  "window": {
    "normal_bounds": { "x": 100, "y": 100, "width": 1280, "height": 760 },
    "compact_bounds": { "x": 100, "y": 100, "width": 640, "height": 390 },
    "maximized": false,
    "compact_mode": false,
    "always_on_top": false
  },
  "preferences": {
    "gaming_mode": false,
    "click_through_opacity": 230,
    "global_hotkeys_enabled": true
  }
}
```

* **Atomic Writes**: Write to `state.json.tmp`, flush to disk, and replace `state.json` atomically so crashes or forced logoffs cannot corrupt saved state.
* **Graceful Shutdown**: On `RunEvent::ExitRequested` / `WindowEvent::CloseRequested`, capture final window bounds + `last_url`, flush `state.json` synchronously, and allow Tauri/WebView2 to release COM controllers cleanly.

---

## 9. Known Platform Quirks & Risks (Windows DWM / MPO / Hybrid GPU)

1. **Mixed-Refresh-Rate Monitors & DWM/MPO**: Playing a 60 FPS video on a secondary 60 Hz monitor while gaming at 144 Hz on the primary display can cause DWM composition overhead if Multi-Plane Overlay (MPO) planes are exhausted—particularly with `WS_EX_TOPMOST` overlays. Milestone 7 will benchmark Normal vs. Always-on-Top `Average FPS` and `1% Low FPS` directly.
2. **Hybrid GPU (Optimus) Routing**: On this machine (Intel UHD + RTX 3060), Windows may route `msedgewebview2.exe` to the Intel iGPU (Quick Sync Video decode) while games run on the RTX 3060. Offloading video decode to the iGPU can reduce dGPU contention, but cross-adapter presentation to a dGPU-wired external monitor can incur DWM copy overhead. Milestone 4 & 7 will explicitly record which GPU handles 3D and Video Decode.
3. **Fullscreen Exclusive (FSE) Games & Click-Through**: True DX11 Fullscreen Exclusive games bypass DWM composition and cannot display `WS_EX_TOPMOST` overlays on the same monitor. Single-monitor Click-Through overlay mode requires Borderless Windowed / DX12 Flip Model.
4. **WebView2 Memory Floor**: Because WebView2 runs a full Chromium multi-process pipeline (Browser, GPU, Network, Storage, Renderer), idle/playback RAM has a fixed Chromium baseline. Our goal in Milestone 7 is to verify PipFit matches or beats single-tab Microsoft Edge (which also carries browser chrome, extensions, sidebar, and background services) while preserving 100% YouTube compatibility.
