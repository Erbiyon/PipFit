# PipFit Performance & Benchmark Report (Milestone 7)

## 1. Test Environment

| Component | Measured Host Specification |
|---|---|
| **OS** | Microsoft Windows 11 Home Single Language `10.0.26300` (x64) |
| **CPU** | 12 logical processors |
| **GPUs** | NVIDIA GeForce RTX 3060 Laptop GPU (`32.0.16.2147`) + Intel(R) UHD Graphics (`32.0.101.7095`, `144 Hz`) |
| **WebView2 Runtime** | Evergreen `158.0.4370.61` |
| **Microsoft Edge Baseline** | `158.0.4370.61` (single tab, isolated temp `--user-data-dir`) |
| **Test URL** | `https://www.youtube.com/watch?v=LXb3EKWsInQ` |

---

## 2. Cold Startup & Steady-State Resource Comparison (PipFit vs. Microsoft Edge)

Measured via `scripts/benchmark_vs_edge.ps1` (`StartupRuns = 3`, `SettleSeconds = 15`, `SampleSeconds = 30`; raw data in `docs/benchmark_vs_edge.json`).

### Cold Startup (Process Start → Main Window Handle Ready)

| Target | Run 1 | Run 2 | Run 3 | Average |
|---|---:|---:|---:|---:|
| **PipFit (`pipfit.exe`)** | `83 ms` | `32 ms` | `31 ms` | **`48.7 ms`** |
| **Microsoft Edge (`msedge.exe`, single tab)** | `609 ms` | `525 ms` | `465 ms` | **`533.0 ms`** |

*Note: PipFit's first launch after cold WebView2 initialization (`217–325 ms` in earlier milestones) caches WebView2 binaries in OS page cache; subsequent launches open the native Win32/Tauri window in `31–32 ms`.*

### Combined Process-Tree Memory & CPU (30s Steady-State Sampling)

| Configuration | Avg Processes | Private Bytes (Avg / Peak) | Working Set (Avg / Peak) | CPU % (Avg / Peak) |
|---|---:|---:|---:|---:|
| **PipFit (Normal Mode)** | `9` (`1 + 8`) | **`532.06 MB`** / `748.82 MB` | **`903.49 MB`** / `1108.67 MB` | **`0.14%`** / `0.80%` |
| **PipFit (Gaming Mode)** | `9` (`1 + 8`) | **`539.53 MB`** / `819.58 MB` | **`907.47 MB`** / `1176.16 MB` | **`0.16%`** / `0.98%` |
| **Microsoft Edge (Single Tab)** | `10.9` (max `11`) | `738.48 MB` / `877.11 MB` | `1114.39 MB` / `1238.78 MB` | `0.38%` / `2.40%` |

**Observed Deltas (PipFit Normal vs. Microsoft Edge Single Tab):**
* **Private Bytes:** `-206.42 MB` (`-28.0%` lower memory footprint)
* **Working Set:** `-210.90 MB` (`-18.9%` lower working set)
* **Average CPU:** `-0.24%` (`0.14%` vs `0.38%`, `~2.7x` lower average CPU; `~3x` lower peak CPU)
* **Process Count:** `9` vs. `10.9` average (`11` peak)

### GPU 3D vs. Video Decode Observation
* During the unattended 30-second steady-state sampling above, YouTube's autoplay policy paused playback on the watch page without an interactive play click, yielding `0.00%` `GPU 3D` and `0.00%` `GPU VideoDecode` across all three runs.
* In Milestone 3 (initial load playback burst), active hardware decode on the `VideoDecode` engine was observed at `0.50%` with `0.00%` `3D` usage, and Milestone 4 confirmed `--type=gpu-process` is active with zero `swiftshader` software fallback.
* **Interactive 1080p60/4K60 Verification:** To inspect live hardware decode and dropped frames in PipFit without script injection, right-click the YouTube player → **Stats for Nerds** while playing 1080p60/4K60 video, and check Windows Task Manager / `GPU Engine` counters for `engtype_VideoDecode`.

---

## 3. Foreground Frame-Pacing Impact (144 Hz Display)

Measured via `scripts/benchmark_frame_pacing.ps1` using a hardware-composited WPF `CompositionTarget.Rendering` render-loop probe (`15 s` per condition after `1.5 s` warmup; raw data in `docs/benchmark_frame_pacing.json`).

| Condition | Frames Sampled | Average FPS | 1% Low FPS | P99 Frame Time |
|---|---:|---:|---:|---:|
| **Baseline (No Companion)** | `2159` | `143.90 FPS` | `108.24 FPS` | `7.79 ms` |
| **PipFit Normal Window (Gaming Mode)** | `2156` | `143.68 FPS` | `102.52 FPS` | `7.75 ms` |
| **PipFit Always-on-Top (`WS_EX_TOPMOST`)** | `2162` | `144.02 FPS` | `126.73 FPS` | `7.71 ms` |
| **Microsoft Edge (Single Tab)** | `2158` | `143.82 FPS` | `115.60 FPS` | `7.67 ms` |

**Interpretation:** Neither PipFit Normal Mode nor PipFit Always-on-Top (`WS_EX_TOPMOST`) degraded average refresh pacing (`143.68–144.02 FPS`) or `P99` frame time (`7.71–7.75 ms` vs. `7.79 ms` baseline). Note that true DX11/DX12/Vulkan games on mixed-refresh-rate multi-monitor setups may exhibit driver-specific MPO behavior; run `scripts/benchmark_frame_pacing.ps1` or your preferred game benchmark (CapFrameX / PresentMon) alongside active 4K60 video to verify your specific monitor pairing.

---

## 4. Stability Soak Test (`soak_results.csv`)

Measured via `scripts/soak_test.ps1 -DurationSeconds 120 -SampleIntervalSeconds 10` (`121.7 s` total elapsed, `12` samples after `10 s` initial settle):

| Sample Window | Processes | Private Bytes | Working Set | OS Handles | CPU % |
|---|---:|---:|---:|---:|---:|
| **Start (`10.3 s`)** | `9` | `500.46 MB` | `860.59 MB` | `4418` | `0.26%` |
| **Midpoint (`60.9 s`)** | `9` | `402.10 MB` | `773.56 MB` | `4434` | `0.04%` |
| **End (`121.6 s`)** | `9` | `397.25 MB` | `769.67 MB` | `4414` | `0.03%` |
| **Net Delta** | `0` | **`-103.21 MB`** | **`-90.92 MB`** | **`-4`** | — |

* **Graceful Shutdown:** `True` (clean exit after `CloseMainWindow()`).
* **Full 2-Hour Soak Command:** To execute a full 2-hour (`7200 s`) continuous active-playback soak test locally (start a 1080p60/4K60 video after launch):
  ```powershell
  powershell -ExecutionPolicy Bypass -File "d:\devme\PipFit\scripts\soak_test.ps1" -DurationSeconds 7200 -SampleIntervalSeconds 30
  ```
