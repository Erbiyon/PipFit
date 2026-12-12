param(
    [string]$Url = "https://www.youtube.com/watch?v=LXb3EKWsInQ",
    [int]$StartupRuns = 3,
    [int]$SettleSeconds = 15,
    [int]$SampleSeconds = 30
)

$ErrorActionPreference = "Stop"

$pipfitExe = "d:\devme\PipFit\target\release\pipfit.exe"
$edgeExe = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
if (-not (Test-Path $edgeExe)) {
    $edgeExe = "${env:ProgramFiles}\Microsoft\Edge\Application\msedge.exe"
}
if (-not (Test-Path $pipfitExe)) { throw "Missing $pipfitExe" }
if (-not (Test-Path $edgeExe)) { throw "Missing Microsoft Edge executable" }

$appData = Join-Path $env:LOCALAPPDATA "PipFit"
$stateFile = Join-Path $appData "state.json"
$stateBackup = if (Test-Path $stateFile) { Get-Content $stateFile -Raw } else { $null }
$edgeTempProfile = Join-Path $env:TEMP ("pipfit_edge_bench_" + [guid]::NewGuid().ToString("N"))
$logicalCores = (Get-CimInstance Win32_ComputerSystem).NumberOfLogicalProcessors

function Set-PipFitBenchState([bool]$gamingMode, [bool]$alwaysOnTop) {
    New-Item -ItemType Directory -Force -Path $appData | Out-Null
    $obj = @{
        schema_version = 1
        last_url = $Url
        window = @{
            normal_bounds = @{ x = 100; y = 100; width = 1280; height = 760 }
            compact_bounds = @{ x = 100; y = 100; width = 640; height = 390 }
            maximized = $false
            compact_mode = $false
            always_on_top = $alwaysOnTop
        }
        preferences = @{
            gaming_mode = $gamingMode
            click_through_opacity = 230
            global_hotkeys_enabled = $true
        }
    }
    [System.IO.File]::WriteAllText($stateFile, ($obj | ConvertTo-Json -Depth 6))
}

function Get-TreeProcesses([string]$kind, [int]$rootPid, [string]$needle) {
    $wmi = Get-CimInstance Win32_Process | Where-Object {
        if ($kind -eq "pipfit") {
            $_.ProcessId -eq $rootPid -or ($_.Name -eq "msedgewebview2.exe" -and $_.CommandLine -like "*$needle*")
        } else {
            $_.Name -eq "msedge.exe" -and $_.CommandLine -like "*$needle*"
        }
    }
    $pids = @($wmi | Select-Object -ExpandProperty ProcessId)
    if ($pids.Count -eq 0) { return @() }
    return @(Get-Process -Id $pids -ErrorAction SilentlyContinue)
}

function Stop-TargetTree([string]$kind, [int]$rootPid, [string]$needle) {
    $procs = Get-TreeProcesses $kind $rootPid $needle
    if ($kind -eq "pipfit") {
        $main = $procs | Where-Object { $_.Id -eq $rootPid } | Select-Object -First 1
        if ($main -and -not $main.HasExited) {
            $null = $main.CloseMainWindow()
            $null = $main.WaitForExit(6000)
        }
    } else {
        foreach ($p in ($procs | Where-Object { $_.MainWindowHandle -ne [IntPtr]::Zero })) {
            $null = $p.CloseMainWindow()
        }
        Start-Sleep -Milliseconds 1500
    }
    $remaining = Get-TreeProcesses $kind $rootPid $needle
    foreach ($r in $remaining) {
        Stop-Process -Id $r.Id -Force -ErrorAction SilentlyContinue
    }
    Start-Sleep -Milliseconds 800
}

function Measure-ColdStartup([string]$kind) {
    $times = @()
    for ($i = 1; $i -le $StartupRuns; $i++) {
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        if ($kind -eq "pipfit") {
            $proc = Start-Process -FilePath $pipfitExe -PassThru
            $needle = "PipFit\UserData"
            for ($k = 0; $k -lt 400; $k++) {
                $proc.Refresh()
                if ($proc.MainWindowHandle -ne [IntPtr]::Zero) {
                    $times += [double]$sw.ElapsedMilliseconds
                    break
                }
                Start-Sleep -Milliseconds 20
            }
            Stop-TargetTree "pipfit" $proc.Id $needle
        } else {
            New-Item -ItemType Directory -Force -Path $edgeTempProfile | Out-Null
            $edgeArgs = "--user-data-dir=`"$edgeTempProfile`" --no-first-run --no-default-browser-check --new-window `"$Url`""
            $proc = Start-Process -FilePath $edgeExe -ArgumentList $edgeArgs -PassThru
            for ($k = 0; $k -lt 400; $k++) {
                $tree = Get-TreeProcesses "edge" $proc.Id $edgeTempProfile
                $withWin = $tree | Where-Object { $_.MainWindowHandle -ne [IntPtr]::Zero } | Select-Object -First 1
                if ($withWin) {
                    $times += [double]$sw.ElapsedMilliseconds
                    break
                }
                Start-Sleep -Milliseconds 20
            }
            Stop-TargetTree "edge" $proc.Id $edgeTempProfile
        }
    }
    $stats = $times | Measure-Object -Average -Minimum -Maximum
    return [pscustomobject]@{
        runs_ms = $times
        avg_ms = [math]::Round($stats.Average, 1)
        min_ms = [math]::Round($stats.Minimum, 1)
        max_ms = [math]::Round($stats.Maximum, 1)
    }
}

function Measure-SteadyState([string]$label, [string]$kind, [bool]$gamingMode) {
    Write-Output ("Running steady-state benchmark: {0} ({1}s settle + {2}s sample)..." -f $label, $SettleSeconds, $SampleSeconds)
    if ($kind -eq "pipfit") {
        Set-PipFitBenchState $gamingMode $false
        $proc = Start-Process -FilePath $pipfitExe -PassThru
        $needle = "PipFit\UserData"
    } else {
        New-Item -ItemType Directory -Force -Path $edgeTempProfile | Out-Null
        $edgeArgs = "--user-data-dir=`"$edgeTempProfile`" --no-first-run --no-default-browser-check --new-window `"$Url`""
        $proc = Start-Process -FilePath $edgeExe -ArgumentList $edgeArgs -PassThru
        $needle = $edgeTempProfile
    }

    try {
        Start-Sleep -Seconds $SettleSeconds

        $privSamples = @()
        $wsSamples = @()
        $cpuSamples = @()
        $gpu3dSamples = @()
        $gpuDecSamples = @()
        $procCountSamples = @()
        $luids = @{}

        $prevTree = Get-TreeProcesses $kind $proc.Id $needle
        $prevCpu = ($prevTree | Measure-Object -Property CPU -Sum).Sum
        $prevTime = Get-Date

        for ($s = 0; $s -lt $SampleSeconds; $s++) {
            Start-Sleep -Seconds 1
            $curTree = Get-TreeProcesses $kind $proc.Id $needle
            $curTime = Get-Date
            $dt = ($curTime - $prevTime).TotalSeconds
            $curCpu = ($curTree | Measure-Object -Property CPU -Sum).Sum

            $cpuPct = [math]::Max(0.0, (($curCpu - $prevCpu) / ($dt * $logicalCores)) * 100.0)
            $privMB = (($curTree | Measure-Object -Property PrivateMemorySize64 -Sum).Sum) / 1MB
            $wsMB = (($curTree | Measure-Object -Property WorkingSet64 -Sum).Sum) / 1MB

            $prevCpu = $curCpu
            $prevTime = $curTime

            $pids = @($curTree | Select-Object -ExpandProperty Id)
            $s3d = 0.0
            $sdec = 0.0
            try {
                $gpuCounter = (Get-Counter "\GPU Engine(*)\Utilization Percentage" -ErrorAction SilentlyContinue).CounterSamples
                foreach ($c in $gpuCounter) {
                    if ($c.InstanceName -match "pid_(\d+)_luid_([0-9a-fA-FxX_]+)_phys_\d+_eng_\d+_engtype_(.+)$") {
                        $cpid = [int]$Matches[1]
                        $luid = $Matches[2]
                        $eng = $Matches[3]
                        if ($pids -contains $cpid) {
                            if ($eng -eq "3D") { $s3d += $c.CookedValue; if ($c.CookedValue -gt 0.1) { $luids["3D:$luid"] = $true } }
                            if ($eng -like "VideoDecode*") { $sdec += $c.CookedValue; if ($c.CookedValue -gt 0.1) { $luids["VideoDecode:$luid"] = $true } }
                        }
                    }
                }
            } catch {}

            $privSamples += $privMB
            $wsSamples += $wsMB
            $cpuSamples += $cpuPct
            $gpu3dSamples += $s3d
            $gpuDecSamples += $sdec
            $procCountSamples += $curTree.Count
        }

        $privStats = $privSamples | Measure-Object -Average -Maximum
        $wsStats = $wsSamples | Measure-Object -Average -Maximum
        $cpuStats = $cpuSamples | Measure-Object -Average -Maximum
        $g3dStats = $gpu3dSamples | Measure-Object -Average -Maximum
        $gdecStats = $gpuDecSamples | Measure-Object -Average -Maximum
        $pcStats = $procCountSamples | Measure-Object -Average -Maximum

        return [pscustomobject]@{
            label = $label
            processes_avg = [math]::Round($pcStats.Average, 1)
            processes_max = [int]$pcStats.Maximum
            private_mb_avg = [math]::Round($privStats.Average, 2)
            private_mb_peak = [math]::Round($privStats.Maximum, 2)
            working_set_mb_avg = [math]::Round($wsStats.Average, 2)
            working_set_mb_peak = [math]::Round($wsStats.Maximum, 2)
            cpu_pct_avg = [math]::Round($cpuStats.Average, 2)
            cpu_pct_peak = [math]::Round($cpuStats.Maximum, 2)
            gpu_3d_pct_avg = [math]::Round($g3dStats.Average, 2)
            gpu_3d_pct_peak = [math]::Round($g3dStats.Maximum, 2)
            gpu_decode_pct_avg = [math]::Round($gdecStats.Average, 2)
            gpu_decode_pct_peak = [math]::Round($gdecStats.Maximum, 2)
            active_gpu_luids = @($luids.Keys)
        }
    } finally {
        Stop-TargetTree $kind $proc.Id $needle
    }
}

try {
    Set-PipFitBenchState $false $false
    Write-Output "=== COLD STARTUP BENCHMARK ==="
    $pipfitStartup = Measure-ColdStartup "pipfit"
    $edgeStartup = Measure-ColdStartup "edge"

    Write-Output "=== STEADY-STATE RESOURCE BENCHMARK ==="
    $pipfitNormal = Measure-SteadyState "PipFit (Normal)" "pipfit" $false
    $pipfitGaming = Measure-SteadyState "PipFit (Gaming Mode)" "pipfit" $true
    $edgeSingle = Measure-SteadyState "Microsoft Edge (Single Tab)" "edge" $false

    $report = [pscustomobject]@{
        timestamp = (Get-Date).ToString("o")
        url = $Url
        logical_cores = $logicalCores
        edge_version = (Get-Item $edgeExe).VersionInfo.ProductVersion
        cold_startup = [pscustomobject]@{
            pipfit = $pipfitStartup
            edge = $edgeStartup
        }
        steady_state = @($pipfitNormal, $pipfitGaming, $edgeSingle)
    }

    New-Item -ItemType Directory -Force -Path "d:\devme\PipFit\docs" | Out-Null
    $jsonPath = "d:\devme\PipFit\docs\benchmark_vs_edge.json"
    [System.IO.File]::WriteAllText($jsonPath, ($report | ConvertTo-Json -Depth 6))

    Write-Output "=== SUMMARY ==="
    $report.cold_startup | Format-List | Out-String | Write-Output
    $report.steady_state | Format-Table label, processes_avg, private_mb_avg, working_set_mb_avg, cpu_pct_avg, cpu_pct_peak, gpu_3d_pct_avg, gpu_decode_pct_avg -AutoSize | Out-String | Write-Output
    Write-Output "Saved raw benchmark JSON to $jsonPath"
} finally {
    if ($null -ne $stateBackup) {
        [System.IO.File]::WriteAllText($stateFile, $stateBackup)
    }
    if (Test-Path $edgeTempProfile) {
        Remove-Item -Recurse -Force $edgeTempProfile -ErrorAction SilentlyContinue
    }
}
