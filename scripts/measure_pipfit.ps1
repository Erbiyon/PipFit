param(
    [string]$ExePath = "d:\devme\PipFit\target\release\pipfit.exe",
    [int]$SettleSeconds = 10
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path $ExePath)) {
    throw "Binary not found: $ExePath"
}

$exeInfo = Get-Item $ExePath
Write-Output ("Binary: {0} ({1:N2} MB)" -f $exeInfo.FullName, ($exeInfo.Length / 1MB))

$sw = [System.Diagnostics.Stopwatch]::StartNew()
$proc = Start-Process -FilePath $ExePath -PassThru

# Wait for main window handle to appear
$windowReadyMs = $null
for ($i = 0; $i -lt 200; $i++) {
    $proc.Refresh()
    if ($proc.HasExited) {
        throw "pipfit.exe exited prematurely with code $($proc.ExitCode)"
    }
    if ($proc.MainWindowHandle -ne [IntPtr]::Zero) {
        $windowReadyMs = $sw.ElapsedMilliseconds
        break
    }
    Start-Sleep -Milliseconds 25
}

Write-Output ("Window handle ready: {0} ms" -f $windowReadyMs)
Write-Output ("Settling for {0}s while YouTube loads..." -f $SettleSeconds)
Start-Sleep -Seconds $SettleSeconds

# Collect pipfit.exe + all msedgewebview2.exe processes belonging to PipFit's UserData folder
$userDataNeedle = "PipFit\UserData"
$allWmi = Get-CimInstance Win32_Process | Where-Object {
    $_.ProcessId -eq $proc.Id -or
    ($_.Name -eq "msedgewebview2.exe" -and $_.CommandLine -like "*$userDataNeedle*")
}

$pids = $allWmi | Select-Object -ExpandProperty ProcessId
$procs = Get-Process -Id $pids -ErrorAction SilentlyContinue

$totalPrivateBytes = ($procs | Measure-Object -Property PrivateMemorySize64 -Sum).Sum
$totalWorkingSet = ($procs | Measure-Object -Property WorkingSet64 -Sum).Sum
$totalCpuSec = ($procs | Measure-Object -Property CPU -Sum).Sum

Write-Output "=== PROCESS BREAKDOWN ==="
$procs | Sort-Object WorkingSet64 -Descending | Format-Table `
    Id,
    ProcessName,
    @{Label="PrivateMB"; Expression={[math]::Round($_.PrivateMemorySize64 / 1MB, 2)}},
    @{Label="WorkingSetMB"; Expression={[math]::Round($_.WorkingSet64 / 1MB, 2)}},
    @{Label="CPU_s"; Expression={[math]::Round($_.CPU, 2)}} -AutoSize | Out-String | Write-Output

Write-Output ("Total Processes:    {0} (1 pipfit.exe + {1} msedgewebview2.exe)" -f $procs.Count, ($procs.Count - 1))
Write-Output ("Total PrivateBytes: {0:N2} MB" -f ($totalPrivateBytes / 1MB))
Write-Output ("Total WorkingSet:   {0:N2} MB" -f ($totalWorkingSet / 1MB))
Write-Output ("Total CPU Time:     {0:N2} s (over ~{1}s uptime)" -f $totalCpuSec, $SettleSeconds)

# Graceful close to verify state.json flush and clean exit
$closed = $proc.CloseMainWindow()
$exited = $proc.WaitForExit(8000)
if (-not $exited) {
    Write-Output "WARNING: CloseMainWindow did not exit within 8s; forcing stop."
    Stop-Process -Id $proc.Id -Force
} else {
    Write-Output ("Graceful shutdown:  OK (exit code {0})" -f $proc.ExitCode)
}

$appData = Join-Path $env:LOCALAPPDATA "PipFit"
$stateFile = Join-Path $appData "state.json"
$logDir = Join-Path $appData "logs"
$userDataDir = Join-Path $appData "UserData"

Write-Output "=== PERSISTENCE VERIFICATION ==="
Write-Output ("UserData exists:    {0}" -f (Test-Path $userDataDir))
Write-Output ("state.json exists:  {0}" -f (Test-Path $stateFile))
if (Test-Path $stateFile) {
    Write-Output "--- state.json ---"
    Get-Content $stateFile -Raw | Write-Output
}
if (Test-Path $logDir) {
    $latestLog = Get-ChildItem $logDir | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($latestLog) {
        Write-Output ("--- latest log: {0} ---" -f $latestLog.FullName)
        Get-Content $latestLog.FullName -Tail 20 | Write-Output
    }
}
