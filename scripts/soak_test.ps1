param(
    [int]$DurationSeconds = 7200,
    [int]$SampleIntervalSeconds = 10,
    [string]$OutputCsv = "d:\devme\PipFit\docs\soak_results.csv"
)

$ErrorActionPreference = "Stop"
$exe = "d:\devme\PipFit\target\release\pipfit.exe"
if (-not (Test-Path $exe)) { throw "Missing $exe" }

$needle = "PipFit\UserData"
$logicalCores = (Get-CimInstance Win32_ComputerSystem).NumberOfLogicalProcessors

New-Item -ItemType Directory -Force -Path (Split-Path $OutputCsv -Parent) | Out-Null
"elapsed_s,process_count,private_mb,working_set_mb,handles,cpu_pct" | Set-Content -Path $OutputCsv

$proc = Start-Process -FilePath $exe -PassThru
Write-Output ("Started soak test (PID {0}, duration={1}s, interval={2}s)..." -f $proc.Id, $DurationSeconds, $SampleIntervalSeconds)

Start-Sleep -Seconds 10 # initial settle

function Get-Tree([int]$rootPid) {
    $wmi = Get-CimInstance Win32_Process | Where-Object {
        $_.ProcessId -eq $rootPid -or ($_.Name -eq "msedgewebview2.exe" -and $_.CommandLine -like "*$needle*")
    }
    $pids = @($wmi | Select-Object -ExpandProperty ProcessId)
    if ($pids.Count -eq 0) { return @() }
    return @(Get-Process -Id $pids -ErrorAction SilentlyContinue)
}

$sw = [System.Diagnostics.Stopwatch]::StartNew()
$prevTree = Get-Tree $proc.Id
$prevCpu = ($prevTree | Measure-Object -Property CPU -Sum).Sum
$prevTime = Get-Date

$samples = @()
while ($sw.Elapsed.TotalSeconds -lt $DurationSeconds) {
    Start-Sleep -Seconds $SampleIntervalSeconds
    $proc.Refresh()
    if ($proc.HasExited) {
        throw "pipfit.exe crashed or exited unexpectedly during soak test (exit code $($proc.ExitCode))"
    }

    $tree = Get-Tree $proc.Id
    $now = Get-Date
    $dt = ($now - $prevTime).TotalSeconds
    $curCpu = ($tree | Measure-Object -Property CPU -Sum).Sum
    $cpuPct = [math]::Max(0.0, (($curCpu - $prevCpu) / ($dt * $logicalCores)) * 100.0)
    $prevCpu = $curCpu
    $prevTime = $now

    $privMB = (($tree | Measure-Object -Property PrivateMemorySize64 -Sum).Sum) / 1MB
    $wsMB = (($tree | Measure-Object -Property WorkingSet64 -Sum).Sum) / 1MB
    $handles = ($tree | Measure-Object -Property HandleCount -Sum).Sum
    $elapsed = [math]::Round($sw.Elapsed.TotalSeconds, 1)

    $row = "{0},{1},{2:N2},{3:N2},{4},{5:N2}" -f $elapsed, $tree.Count, $privMB, $wsMB, $handles, $cpuPct
    Add-Content -Path $OutputCsv -Value $row
    $samples += [pscustomobject]@{
        elapsed_s = $elapsed
        private_mb = $privMB
        working_set_mb = $wsMB
        handles = $handles
        cpu_pct = $cpuPct
    }
}

$null = $proc.CloseMainWindow()
$exited = $proc.WaitForExit(8000)
if (-not $exited) {
    Stop-Process -Id $proc.Id -Force
}

$first = $samples | Select-Object -First 1
$last = $samples | Select-Object -Last 1
$deltaPriv = $last.private_mb - $first.private_mb
$deltaWs = $last.working_set_mb - $first.working_set_mb
$hours = [math]::Max(0.001, $sw.Elapsed.TotalHours)

Write-Output "=== SOAK TEST SUMMARY ==="
Write-Output ("Duration:           {0:N1} s ({1} samples)" -f $sw.Elapsed.TotalSeconds, $samples.Count)
Write-Output ("Start Private/WS:   {0:N2} MB / {1:N2} MB (handles: {2})" -f $first.private_mb, $first.working_set_mb, $first.handles)
Write-Output ("End Private/WS:     {0:N2} MB / {1:N2} MB (handles: {2})" -f $last.private_mb, $last.working_set_mb, $last.handles)
Write-Output ("Memory Delta:       Private {0:+0.00;-0.00} MB ({1:+0.00;-0.00} MB/hr) | WS {2:+0.00;-0.00} MB" -f $deltaPriv, ($deltaPriv / $hours), $deltaWs)
Write-Output ("Graceful exit:      {0}" -f $exited)
Write-Output ("CSV written to:     {0}" -f $OutputCsv)
