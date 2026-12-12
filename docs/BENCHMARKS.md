# PipFit Performance & Benchmark Report (`v0.1.1`)

## 1. Test Environment

| Component | Measured Host Specification |
|---|---|
| **App Version** | `PipFit v0.1.1` (`pipfit.exe` release build, Win32 single-row TitleBar + CompactBar) |
| **OS** | Microsoft Windows 11 Home Single Language `10.0.26300` (x64) |
| **CPU** | 12 logical processors |
| **GPUs** | NVIDIA GeForce RTX 3060 Laptop GPU + Intel(R) UHD Graphics (`144 Hz`) |
| **Microsoft Edge / WebView2** | `159.0.4402.55` (single tab, isolated temp `--user-data-dir`) |
| **Steady-State URL** | `https://www.youtube.com/watch?v=LXb3EKWsInQ` |
| **Active Playback URL** | `https://www.youtube.com/watch?v=aqz-KE-bpKQ` |

---

## 2. Cold Startup & Steady-State Resource Comparison (PipFit `v0.1.1` vs. Microsoft Edge)

Measured via [`scripts/benchmark_vs_edge.ps1`](../scripts/benchmark_vs_edge.ps1) (`StartupRuns = 3`, `SettleSeconds = 15`, `SampleSeconds = 30`; raw data in [`docs/benchmark_vs_edge.json`](benchmark_vs_edge.json)).

### Cold Startup (Process Start → Main Window Handle Ready)

| Target | Run 1 | Run 2 | Run 3 | Average |
|---|---:|---:|---:|---:|
| **PipFit `v0.1.1` (`pipfit.exe`)** | `216 ms` | `48 ms` | `47 ms` | **`103.7 ms`** (`min 47 ms`) |
| **Microsoft Edge (`msedge.exe`, single tab)** | `738 ms` | `476 ms` | `413 ms` | **`542.3 ms`** (`min 413 ms`) |

* **Warm-cache launches:** After first WebView2 page-cache warm-up, `PipFit v0.1.1` opens its native Win32/Tauri window in `47–48 ms` (`~5.2x` faster average startup than Edge).

### Steady-State Process-Tree Memory & CPU (30s Sampling, Autoplay-Paused Watch Page)

| Configuration | Avg Processes | Private Bytes (Avg / Peak) | Working Set (Avg / Peak) | CPU % (Avg / Peak) |
|---|---:|---:|---:|---:|
| **PipFit `v0.1.1` (Normal Mode)** | `9` (`max 9`) | **`521.71 MB`** / `742.44 MB` | **`895.52 MB`** / `1105.93 MB` | **`0.09%`** / `0.63%` |
| **PipFit `v0.1.1` (Gaming Mode)** | `9` (`max 9`) | **`553.16 MB`** / `771.83 MB` | **`925.05 MB`** / `1132.52 MB` | **`0.47%`** / `8.64%` |
| **Microsoft Edge (Single Tab)** | `11.1` (`max 12`) | `1593.43 MB` / `1935.05 MB` | `1977.90 MB` / `2308.64 MB` | `4.82%` / `15.61%` |

* **Architectural takeaway:** Adding the native Win32 integrated single-row TitleBar and floating `CompactBar` in `v0.1.1` added **zero extra processes** (`9` vs `11.1–12` for Edge) and saved `>1,040 MB` Private Bytes (`~65–67%` lower) on the steady-state watch page compared to single-tab Edge.

---

## 3. Active Video Playback & GPU Hardware Decode (PipFit `v0.1.1` vs. Edge)

Measured via [`scripts/benchmark_active_playback.ps1`](../scripts/benchmark_active_playback.ps1) (`9s` load + programmatic click on `Chrome_RenderWidgetHostHWND` to engage live playback + `6s` buffer + `30s` sampling at `1280x760`; raw data in [`docs/benchmark_active_playback.json`](benchmark_active_playback.json)).

*Note: During this benchmark, we also fixed a multi-`0x` LUID regex bug (`pid_\d+_luid_0x00000000_0x0000f7c2...`) in both `benchmark_active_playback.ps1` and `benchmark_vs_edge.ps1` so Windows `\GPU Engine(*)\Utilization Percentage` counters capture `engtype_3d` and `engtype_videodecode` accurately.*

| Configuration | Avg Processes (`Max`) | Private Bytes (Avg / Peak) | Working Set (Avg / Peak) | CPU % (Avg / Peak) | GPU 3D % (Avg / Peak) | GPU Video Decode % (Avg / Peak) |
|---|---:|---:|---:|---:|---:|---:|
| **PipFit `v0.1.1` (Gaming Mode)** | **`9`** (`9`) | **`753.86 MB`** / `867.98 MB` | **`1117.52 MB`** / `1232.02 MB` | **`1.45%`** / `2.90%` | **`0.00%`** / `0.07%` | **`19.58%`** / `24.39%` |
| **Microsoft Edge (Single Tab)** | `11.5` (`15`) | `766.50 MB` / `961.86 MB` | `1158.70 MB` / `1402.18 MB` | `1.60%` / `3.13%` | `0.00%` / `0.00%` | `3.23%` / `3.77%` |

* **Hardware Video Decode Verified:** Active playback on `PipFit v0.1.1` ran cleanly on the dedicated GPU `VideoDecode` engine (`0x00000000_0x0000f7c2` at `19.58%` avg / `24.39%` peak), with **`0.00%` avg GPU 3D** usage (`0.07%` peak) and only **`1.45%` avg CPU** (`9` processes vs `11.5` avg / `15` peak on Edge, and lower peak Private Bytes / Working Set).
* **Interactive 1080p60/4K60 Dropped-Frame Check:** Right-click the YouTube player → **Stats for Nerds** while playing 1080p60/4K60 video to inspect live dropped frames without DOM/JS injection.

---

## 4. Foreground Frame-Pacing Impact (`v0.1.1`, 144 Hz Display)

Measured via [`scripts/benchmark_frame_pacing.ps1`](../scripts/benchmark_frame_pacing.ps1) using a hardware-composited WPF `CompositionTarget.Rendering` render-loop probe (`15 s` per condition after `1.5 s` warmup; raw data in [`docs/benchmark_frame_pacing.json`](benchmark_frame_pacing.json)).

| Condition | Frames Sampled | Average FPS | 1% Low FPS | P99 Frame Time |
|---|---:|---:|---:|---:|
| **Baseline (No Companion)** | `2159` | `143.88 FPS` | `98.51 FPS` | `8.50 ms` |
| **PipFit `v0.1.1` Normal Window (Gaming Mode)** | `2161` | **`144.03 FPS`** | **`108.40 FPS`** | `8.86 ms` |
| **PipFit `v0.1.1` Always-on-Top (`WS_EX_TOPMOST`)** | `2162` | **`144.02 FPS`** | **`110.52 FPS`** | `8.82 ms` |
| **Microsoft Edge (Single Tab)** | `2161` | `144.02 FPS` | `123.08 FPS` | `7.71 ms` |

* **Interpretation:** Neither `PipFit v0.1.1` Normal Mode nor Always-on-Top (`WS_EX_TOPMOST`) degraded average refresh pacing (`144.02–144.03 FPS` vs `143.88 FPS` baseline) or lowered `1% Low FPS` (`108.40–110.52 FPS` vs `98.51 FPS` baseline). For game-specific DX11/DX12/Vulkan verification on mixed-refresh-rate multi-monitor setups, measure in-game with CapFrameX or PresentMon alongside active 4K60 video playback.

---

## 5. Stability Soak Test (`soak_test.ps1`)

Measured via [`scripts/soak_test.ps1`](../scripts/soak_test.ps1) (`-DurationSeconds 120 -SampleIntervalSeconds 10`, `121.7 s` total elapsed, `12` samples after `10 s` initial settle):

| Sample Window | Processes | Private Bytes | Working Set | OS Handles | CPU % |
|---|---:|---:|---:|---:|---:|
| **Start (`10.3 s`)** | `9` | `500.46 MB` | `860.59 MB` | `4418` | `0.26%` |
| **Midpoint (`60.9 s`)** | `9` | `402.10 MB` | `773.56 MB` | `4434` | `0.04%` |
| **End (`121.6 s`)** | `9` | `397.25 MB` | `769.67 MB` | `4414` | `0.03%` |
| **Net Delta** | `0` | **`-103.21 MB`** | **`-90.92 MB`** | **`-4`** | — |

* **Graceful Shutdown:** `True` (clean exit after `CloseMainWindow()`).
* **Full 2-Hour Soak Command:**
  ```powershell
  powershell -ExecutionPolicy Bypass -File "d:\devme\PipFit\scripts\soak_test.ps1" -DurationSeconds 7200 -SampleIntervalSeconds 30
  ```
