param(
    [string]$Url = "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
    [int]$LoadSeconds = 9,
    [int]$BufferSeconds = 6,
    [int]$SampleSeconds = 30
)

$ErrorActionPreference = "Stop"

Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;

public class PlaybackBenchWin32 {
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern bool SetProcessDpiAwarenessContext(IntPtr value);

    [DllImport("user32.dll")]
    public static extern bool EnumChildWindows(IntPtr hWndParent, EnumWindowsProc lpEnumFunc, IntPtr lParam);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetClassNameW(IntPtr hWnd, StringBuilder lpClassName, int nMaxCount);

    [DllImport("user32.dll")]
    public static extern bool PostMessageW(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);

    public const uint WM_LBUTTONDOWN = 0x0201;
    public const uint WM_LBUTTONUP = 0x0202;

    public static IntPtr MakeLParam(int x, int y) {
        return (IntPtr)((y << 16) | (x & 0xFFFF));
    }
}
"@

[void][PlaybackBenchWin32]::SetProcessDpiAwarenessContext([IntPtr](-4))

if (Get-Process -Name pipfit -ErrorAction SilentlyContinue) {
    throw "Close existing pipfit.exe before running benchmark_active_playback.ps1"
}

$pipfitExe = "d:\devme\PipFit\target\release\pipfit.exe"
$edgeExe = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
if (-not (Test-Path $edgeExe)) {
    $edgeExe = "${env:ProgramFiles}\Microsoft\Edge\Application\msedge.exe"
}
if (-not (Test-Path $pipfitExe)) { throw "Missing $pipfitExe" }
if (-not (Test-Path $edgeExe)) { throw "Missing Microsoft Edge executable" }

$appData = Join-Path $env:LOCALAPPDATA "PipFit"
$stateFile = Join-Path $appData "state.json"
$stateBackup = if (Test-Path $stateFile) { [System.IO.File]::ReadAllText($stateFile) } else { $null }
$edgeTempProfile = Join-Path $env:TEMP ("pipfit_edge_play_" + [guid]::NewGuid().ToString("N"))
$logicalCores = (Get-CimInstance Win32_ComputerSystem).NumberOfLogicalProcessors

function Set-PipFitBenchState([bool]$gamingMode) {
    New-Item -ItemType Directory -Force -Path $appData | Out-Null
    $obj = @{
        schema_version = 1
        last_url = $Url
        window = @{
            normal_bounds = @{ x = 100; y = 100; width = 1280; height = 760 }
            compact_bounds = @{ x = 140; y = 140; width = 640; height = 360 }
            maximized = $false
            compact_mode = $false
            always_on_top = $false
        }
        preferences = @{
            gaming_mode = $gamingMode
            click_through_opacity = 230
            global_hotkeys_enabled = $true
        }
    }
    [System.IO.File]::WriteAllText($stateFile, ($obj | ConvertTo-Json -Depth 6), [System.Text.UTF8Encoding]::new($false))
}

function Get-TreeProcesses([string]$kind, [int]$rootPid, [string]$needle) {
    $allCim = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name, CommandLine
    $treeIds = New-Object 'System.Collections.Generic.HashSet[int]'
    [void]$treeIds.Add($rootPid)
    do {
        $added = $false
        foreach ($p in $allCim) {
            if ($treeIds.Contains([int]$p.ParentProcessId) -and -not $treeIds.Contains([int]$p.ProcessId)) {
                [void]$treeIds.Add([int]$p.ProcessId)
                $added = $true
            }
        }
    } while ($added)

    foreach ($p in $allCim) {
        if ($p.CommandLine -and $p.CommandLine.IndexOf($needle, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
            [void]$treeIds.Add([int]$p.ProcessId)
        }
    }

    $live = Get-Process -ErrorAction SilentlyContinue | Where-Object { $treeIds.Contains($_.Id) }
    return @($live)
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

function Trigger-PlayerClick([IntPtr]$mainHwnd) {
    if ($mainHwnd -eq [IntPtr]::Zero) { return $false }
    $script:renderHwnd = [IntPtr]::Zero
    $cb = [PlaybackBenchWin32+EnumWindowsProc]{
        param($hWnd, $lParam)
        $sb = New-Object System.Text.StringBuilder 64
        [void][PlaybackBenchWin32]::GetClassNameW($hWnd, $sb, 64)
        if ($sb.ToString() -eq "Chrome_RenderWidgetHostHWND") {
            $script:renderHwnd = $hWnd
            return $false
        }
        return $true
    }
    [void][PlaybackBenchWin32]::EnumChildWindows($mainHwnd, $cb, [IntPtr]::Zero)
    if ($script:renderHwnd -eq [IntPtr]::Zero) {
        return $false
    }
    $lp = [PlaybackBenchWin32]::MakeLParam(400, 300)
    [void][PlaybackBenchWin32]::PostMessageW($script:renderHwnd, [PlaybackBenchWin32]::WM_LBUTTONDOWN, [IntPtr]1, $lp)
    Start-Sleep -Milliseconds 60
    [void][PlaybackBenchWin32]::PostMessageW($script:renderHwnd, [PlaybackBenchWin32]::WM_LBUTTONUP, [IntPtr]0, $lp)
    return $true
}

function Measure-ActivePlayback([string]$label, [string]$kind, [bool]$gamingMode) {
    Write-Host ("Running active playback benchmark: {0} ({1}s load + click + {2}s buffer + {3}s sample)..." -f $label, $LoadSeconds, $BufferSeconds, $SampleSeconds)
    if ($kind -eq "pipfit") {
        Set-PipFitBenchState $gamingMode
        $proc = Start-Process -FilePath $pipfitExe -PassThru
        $needle = "PipFit\UserData"
    } else {
        New-Item -ItemType Directory -Force -Path $edgeTempProfile | Out-Null
        $edgeArgs = "--user-data-dir=`"$edgeTempProfile`" --no-first-run --no-default-browser-check --new-window --window-size=1280,760 `"$Url`""
        $proc = Start-Process -FilePath $edgeExe -ArgumentList $edgeArgs -PassThru
        $needle = $edgeTempProfile
    }

    try {
        Start-Sleep -Seconds $LoadSeconds

        $tree = Get-TreeProcesses $kind $proc.Id $needle
        $winProc = $tree | Where-Object { $_.MainWindowHandle -ne [IntPtr]::Zero } | Select-Object -First 1
        $mainHwnd = if ($winProc) { $winProc.MainWindowHandle } else { [IntPtr]::Zero }
        $clicked = Trigger-PlayerClick $mainHwnd
        Write-Host ("  Playback click target hwnd={0} clicked={1}" -f $mainHwnd, $clicked)

        Start-Sleep -Seconds $BufferSeconds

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
            playback_clicked = $clicked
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
    $pipfitGaming = Measure-ActivePlayback "PipFit v0.1.1 (Gaming Mode)" "pipfit" $true
    $edgeSingle = Measure-ActivePlayback "Microsoft Edge (Single Tab)" "edge" $false

    $report = [pscustomobject]@{
        timestamp = (Get-Date).ToString("o")
        url = $Url
        logical_cores = $logicalCores
        edge_version = (Get-Item $edgeExe).VersionInfo.ProductVersion
        results = @($pipfitGaming, $edgeSingle)
    }

    New-Item -ItemType Directory -Force -Path "d:\devme\PipFit\docs" | Out-Null
    $jsonPath = "d:\devme\PipFit\docs\benchmark_active_playback.json"
    [System.IO.File]::WriteAllText($jsonPath, ($report | ConvertTo-Json -Depth 6), [System.Text.UTF8Encoding]::new($false))

    Write-Output "=== ACTIVE PLAYBACK SUMMARY ==="
    $report.results | Format-Table label, playback_clicked, processes_avg, private_mb_avg, working_set_mb_avg, cpu_pct_avg, gpu_3d_pct_avg, gpu_decode_pct_avg, gpu_decode_pct_peak -AutoSize | Out-String | Write-Output
    Write-Output "Saved active playback JSON to $jsonPath"
} finally {
    if ($null -ne $stateBackup) {
        [System.IO.File]::WriteAllText($stateFile, $stateBackup, [System.Text.UTF8Encoding]::new($false))
    }
    if (Test-Path $edgeTempProfile) {
        Remove-Item -Recurse -Force $edgeTempProfile -ErrorAction SilentlyContinue
    }
}
