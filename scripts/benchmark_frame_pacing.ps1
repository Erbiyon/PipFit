param(
    [string]$Url = "https://www.youtube.com/watch?v=LXb3EKWsInQ",
    [int]$DurationSeconds = 15
)

$ErrorActionPreference = "Stop"

Add-Type -AssemblyName PresentationFramework, PresentationCore, WindowsBase

$pipfitExe = "d:\devme\PipFit\target\release\pipfit.exe"
$edgeExe = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
$appData = Join-Path $env:LOCALAPPDATA "PipFit"
$stateFile = Join-Path $appData "state.json"
$stateBackup = if (Test-Path $stateFile) { Get-Content $stateFile -Raw } else { $null }
$edgeTempProfile = Join-Path $env:TEMP ("pipfit_edge_fps_" + [guid]::NewGuid().ToString("N"))

function Set-PipFitState([bool]$alwaysOnTop) {
    New-Item -ItemType Directory -Force -Path $appData | Out-Null
    $obj = @{
        schema_version = 1
        last_url = $Url
        window = @{
            normal_bounds = @{ x = 860; y = 120; width = 960; height = 560 }
            compact_bounds = @{ x = 860; y = 120; width = 640; height = 390 }
            maximized = $false
            compact_mode = $false
            always_on_top = $alwaysOnTop
        }
        preferences = @{
            gaming_mode = $true
            click_through_opacity = 230
            global_hotkeys_enabled = $true
        }
    }
    [System.IO.File]::WriteAllText($stateFile, ($obj | ConvertTo-Json -Depth 6))
}

function Measure-WpfRenderPacing([string]$label, [int]$seconds) {
    $win = New-Object System.Windows.Window
    $win.Title = "PipFit Frame Pacing Probe - $label"
    $win.Width = 960
    $win.Height = 600
    $win.Left = 40
    $win.Top = 60
    $win.Background = [System.Windows.Media.Brushes]::Black

    $canvas = New-Object System.Windows.Controls.Canvas
    $rect = New-Object System.Windows.Shapes.Rectangle
    $rect.Width = 80
    $rect.Height = 80
    $rect.Fill = [System.Windows.Media.Brushes]::Crimson
    $null = $canvas.Children.Add($rect)
    $win.Content = $canvas

    $deltas = New-Object System.Collections.Generic.List[double]
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $lastMs = 0.0
    $warmupMs = 1500.0
    $targetMs = $warmupMs + ($seconds * 1000.0)
    $x = 0.0

    $handler = [System.EventHandler]{
        param($sender, $e)
        $nowMs = $script:probeSw.Elapsed.TotalMilliseconds
        if ($script:probeLastMs -gt 0.0 -and $nowMs -ge $script:probeWarmupMs) {
            $dt = $nowMs - $script:probeLastMs
            if ($dt -gt 0.1) {
                $script:probeDeltas.Add($dt)
            }
        }
        $script:probeLastMs = $nowMs
        $script:probeX = ($script:probeX + 7.0) % 860.0
        [System.Windows.Controls.Canvas]::SetLeft($script:probeRect, $script:probeX)
        [System.Windows.Controls.Canvas]::SetTop($script:probeRect, 220.0)
        if ($nowMs -ge $script:probeTargetMs) {
            $script:probeWin.Close()
        }
    }

    $script:probeSw = $sw
    $script:probeLastMs = $lastMs
    $script:probeWarmupMs = $warmupMs
    $script:probeTargetMs = $targetMs
    $script:probeDeltas = $deltas
    $script:probeRect = $rect
    $script:probeWin = $win
    $script:probeX = $x

    [System.Windows.Media.CompositionTarget]::add_Rendering($handler)
    $null = $win.ShowDialog()
    [System.Windows.Media.CompositionTarget]::remove_Rendering($handler)

    if ($deltas.Count -lt 10) {
        throw "Insufficient frame samples collected for $label"
    }

    $sorted = $deltas.ToArray() | Sort-Object
    $totalMs = ($sorted | Measure-Object -Sum).Sum
    $avgFps = ($sorted.Count / ($totalMs / 1000.0))

    # 1% Low FPS = average FPS of the slowest 1% frames (top 1% highest frame times)
    $slowCount = [math]::Max(1, [int][math]::Ceiling($sorted.Count * 0.01))
    $slowSlice = $sorted[($sorted.Count - $slowCount)..($sorted.Count - 1)]
    $avgSlowFrameMs = ($slowSlice | Measure-Object -Average).Average
    $onePercentLowFps = 1000.0 / $avgSlowFrameMs
    $p99Idx = [math]::Min($sorted.Count - 1, [int][math]::Floor($sorted.Count * 0.99))
    $p99FrameMs = $sorted[$p99Idx]

    return [pscustomobject]@{
        condition = $label
        frames = $sorted.Count
        avg_fps = [math]::Round($avgFps, 2)
        one_percent_low_fps = [math]::Round($onePercentLowFps, 2)
        p99_frame_ms = [math]::Round($p99FrameMs, 2)
    }
}

function Stop-PipFitTree([int]$rootPid) {
    $wmi = Get-CimInstance Win32_Process | Where-Object {
        $_.ProcessId -eq $rootPid -or ($_.Name -eq "msedgewebview2.exe" -and $_.CommandLine -like "*PipFit\UserData*")
    }
    $main = Get-Process -Id $rootPid -ErrorAction SilentlyContinue
    if ($main -and -not $main.HasExited) {
        $null = $main.CloseMainWindow()
        $null = $main.WaitForExit(6000)
    }
    foreach ($p in $wmi) {
        Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue
    }
    Start-Sleep -Milliseconds 800
}

function Stop-EdgeTree([string]$profileNeedle) {
    $wmi = Get-CimInstance Win32_Process | Where-Object {
        $_.Name -eq "msedge.exe" -and $_.CommandLine -like "*$profileNeedle*"
    }
    foreach ($p in $wmi) {
        Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue
    }
    Start-Sleep -Milliseconds 800
}

try {
    $results = @()

    Write-Output "1/4 Measuring Baseline (no companion open)..."
    $results += Measure-WpfRenderPacing "Baseline (No Companion)" $DurationSeconds

    Write-Output "2/4 Measuring PipFit Normal Window (Gaming Mode)..."
    Set-PipFitState $false
    $p1 = Start-Process -FilePath $pipfitExe -PassThru
    Start-Sleep -Seconds 10
    $results += Measure-WpfRenderPacing "PipFit Normal Window" $DurationSeconds
    Stop-PipFitTree $p1.Id

    Write-Output "3/4 Measuring PipFit Always-on-Top (WS_EX_TOPMOST)..."
    Set-PipFitState $true
    $p2 = Start-Process -FilePath $pipfitExe -PassThru
    Start-Sleep -Seconds 10
    $results += Measure-WpfRenderPacing "PipFit Always-on-Top" $DurationSeconds
    Stop-PipFitTree $p2.Id

    Write-Output "4/4 Measuring Microsoft Edge (Single Tab)..."
    New-Item -ItemType Directory -Force -Path $edgeTempProfile | Out-Null
    $edgeArgs = "--user-data-dir=`"$edgeTempProfile`" --no-first-run --no-default-browser-check --new-window `"$Url`""
    $null = Start-Process -FilePath $edgeExe -ArgumentList $edgeArgs -PassThru
    Start-Sleep -Seconds 10
    $results += Measure-WpfRenderPacing "Microsoft Edge (Single Tab)" $DurationSeconds
    Stop-EdgeTree $edgeTempProfile

    $outPath = "d:\devme\PipFit\docs\benchmark_frame_pacing.json"
    [System.IO.File]::WriteAllText($outPath, ($results | ConvertTo-Json -Depth 4))
    $results | Format-Table -AutoSize | Out-String | Write-Output
    Write-Output "Saved frame pacing JSON to $outPath"
} finally {
    if ($null -ne $stateBackup) {
        [System.IO.File]::WriteAllText($stateFile, $stateBackup)
    }
    if (Test-Path $edgeTempProfile) {
        Remove-Item -Recurse -Force $edgeTempProfile -ErrorAction SilentlyContinue
    }
}
