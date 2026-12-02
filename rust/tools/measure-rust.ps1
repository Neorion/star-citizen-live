<#
  GoonCitizen (Rust): read-only measurement of the Rust app, the counterpart
  of measure-electron.ps1.

  What it does: runs gc-app.exe twice in its headless measurement mode
  (--perf-report: no window, no Fabric sidecar unless -WithSidecar) against
  this PC's real Star Citizen logs, with a NEW data folder under %TEMP%, and
  records for each launch:
    - time from launch to the live feed being available,
    - time until the log archive is caught up (the first launch reads the
      whole archive into the temp folder; this can take minutes),
    - peak and steady memory (working set),
    - CPU over -IdleSeconds with no new lines (best with the game closed),
    - CPU over -ActiveSeconds while the game writes lines (only meaningful
      while you are playing; 0 skips it),
    - whether the second launch read any archive file again (it should not).
  Then it writes the results as JSON and prints a table, side by side with
  the Electron numbers if you pass the file measure-electron.ps1 wrote.

  What it does NOT do: it never writes to the game folder or the logs, never
  touches %APPDATA%\GoonCitizen or %APPDATA%\GoonCitizen-rs, the registry or
  startup entries, and installs nothing. The only files it writes are the
  temp data folder (deleted at the end unless -KeepData) and the JSON file.

  How to use (close the Electron app first, so the two do not compete):
    powershell -ExecutionPolicy Bypass -File .\measure-rust.ps1 -Exe .\gc-app.exe
    powershell -ExecutionPolicy Bypass -File .\measure-rust.ps1 -Exe .\gc-app.exe -ElectronResults .\gooncitizen-baseline.txt

  Output: printed, and saved as gooncitizen-rs-perf.json in the current
  folder. It holds numbers only (no paths, names or log lines), but keep it
  to yourself or share the numbers only; do not commit it.
#>
param(
  [string]$Exe = '.\gc-app.exe',
  [int]$IdleSeconds = 60,
  [int]$ActiveSeconds = 0,
  [int]$SettleSeconds = 5,
  [int]$CatchUpTimeoutSeconds = 3600,
  [string]$ElectronResults = '',
  [string]$Out = 'gooncitizen-rs-perf.json',
  [switch]$WithSidecar,
  [switch]$KeepData
)

$ErrorActionPreference = 'Stop'
$LiveFeedLimitMs = 3000
$SteadyLimitMb = 150
$IdleCpuLimitPct = 1

if (-not (Test-Path $Exe)) {
  Write-Host "gc-app.exe not found at '$Exe'. Pass -Exe with the path of the Rust app (the CI artifact gc-app-windows-x64)."
  exit 2
}
$Exe = (Resolve-Path $Exe).Path

# A new, empty data folder in %TEMP%, used by both launches.
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$dataName = "GoonCitizen-rs-perf-$stamp"
$data = Join-Path $env:TEMP $dataName
if (Test-Path $data) { Write-Host "%TEMP%\$dataName already exists; try again in a second."; exit 2 }
New-Item -ItemType Directory -Path $data | Out-Null
# Sidecar off unless asked; web server on a free port (the Electron app may hold 3041).
$settings = @{ sidecar = [bool]$WithSidecar; serverPort = 0 }
$settings | ConvertTo-Json | Set-Content -Path (Join-Path $data 'app-settings.json') -Encoding ASCII

Write-Host "GoonCitizen (Rust) measurement  $(Get-Date -Format s)"
Write-Host ("{0} logical CPUs; data folder %TEMP%\{1} (deleted at the end unless -KeepData)" -f [Environment]::ProcessorCount, $dataName)

function Invoke-Launch([int]$n) {
  $report = Join-Path $data "perf-launch-$n.json"
  $argList = @(
    '--perf-report', "`"$report`"",
    '--perf-settle-secs', $SettleSeconds,
    '--perf-idle-secs', $IdleSeconds,
    '--perf-active-secs', $ActiveSeconds,
    '--perf-catchup-timeout-secs', $CatchUpTimeoutSeconds
  )
  if ($WithSidecar) { $argList += '--perf-sidecar' }
  $psi = New-Object System.Diagnostics.ProcessStartInfo
  $psi.FileName = $Exe
  $psi.Arguments = ($argList -join ' ')
  $psi.UseShellExecute = $false
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  $psi.CreateNoWindow = $true
  $psi.EnvironmentVariables['GC_DATA_DIR'] = $data
  Write-Host ""
  Write-Host "Launch $n..."
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  $p = [System.Diagnostics.Process]::Start($psi)
  $errTask = $p.StandardError.ReadToEndAsync()
  $events = [ordered]@{}
  while ($null -ne ($line = $p.StandardOutput.ReadLine())) {
    if ($line -match '^PERF (\S+)') {
      $ms = $sw.ElapsedMilliseconds
      $events[$Matches[1]] = $ms
      Write-Host ("  {0,-20} {1,8:N0} ms" -f $Matches[1], $ms)
    }
  }
  $p.WaitForExit()
  $wall = $sw.ElapsedMilliseconds
  $stderr = $errTask.Result
  if (-not (Test-Path $report)) {
    if ($stderr) { Write-Host $stderr }
    throw "launch $n wrote no report (exit code $($p.ExitCode))"
  }
  $r = Get-Content $report -Raw | ConvertFrom-Json
  $ext = [pscustomobject]@{
    live_feed_ms         = $events['live-feed-ready']
    history_caught_up_ms = $events['history-caught-up']
    wall_ms              = $wall
    exit_code            = $p.ExitCode
    events_ms            = [pscustomobject]$events
  }
  $r | Add-Member -NotePropertyName external -NotePropertyValue $ext -Force
  return $r
}

function Get-Num($v) { if ($null -eq $v) { return $null } else { return [double]$v } }

try {
  $launches = @()
  $launches += Invoke-Launch 1
  $launches += Invoke-Launch 2

  # Targets (rust/PLAN.md), the same rules as gc-perf's CI check.
  $rows = @()
  for ($i = 0; $i -lt $launches.Count; $i++) {
    $l = $launches[$i]; $n = $i + 1
    $live = Get-Num $l.external.live_feed_ms
    if ($null -eq $live) { $live = Get-Num $l.launch.live_feed_ms }
    $rows += [pscustomobject]@{ target = 'launch_to_live_feed'; launch = $n; value = $live; limit = $LiveFeedLimitMs; unit = 'ms'; pass = ($null -ne $live -and $live -lt $LiveFeedLimitMs) }
    $mem = Get-Num $l.memory.steady_rss_mb
    $rows += [pscustomobject]@{ target = 'steady_memory'; launch = $n; value = $mem; limit = $SteadyLimitMb; unit = 'MB'; pass = ($null -ne $mem -and $mem -lt $SteadyLimitMb) }
    $cpu = Get-Num $l.idle.cpu_pct
    $rows += [pscustomobject]@{ target = 'idle_cpu'; launch = $n; value = $cpu; limit = $IdleCpuLimitPct; unit = '%'; pass = ($null -ne $cpu -and $cpu -lt $IdleCpuLimitPct) }
    if ($n -gt 1) {
      $opens = $l.reads.archive_opens; $bytes = $l.reads.archive_bytes
      $rows += [pscustomobject]@{ target = 'no_archive_reread'; launch = $n; value = [pscustomobject]@{ archive_opens = $opens; archive_bytes = $bytes }; limit = 0; unit = 'files and bytes'; pass = ($opens -eq 0 -and $bytes -eq 0) }
    }
    if ($null -eq $l.launch.history_caught_up_ms) {
      $rows += [pscustomobject]@{ target = 'history_caught_up'; launch = $n; value = $null; limit = 'before the catch-up timeout'; unit = 'ms'; pass = $false }
    }
  }
  $pass = (@($rows | Where-Object { -not $_.pass }).Count -eq 0)

  $result = [pscustomobject]@{
    schema   = 1
    label    = 'measure-rust.ps1'
    machine  = [pscustomobject]@{ os = 'windows'; version = (Get-CimInstance Win32_OperatingSystem).Version; logical_cpus = [Environment]::ProcessorCount }
    run      = [pscustomobject]@{ launches = 2; settle_secs = $SettleSeconds; idle_secs = $IdleSeconds; active_secs = $ActiveSeconds; sidecar = [bool]$WithSidecar; real_logs = $true }
    launches = $launches
    targets  = $rows
    pass     = $pass
  }
  $result | ConvertTo-Json -Depth 12 | Set-Content -Path $Out -Encoding UTF8

  Write-Host ""
  Write-Host "Targets"
  foreach ($r in $rows) {
    $v = if ($null -eq $r.value) { 'missing' } elseif ($r.value -is [double]) { "{0:N2} {1}" -f $r.value, $r.unit } else { ($r.value | ConvertTo-Json -Compress) }
    Write-Host ("  {0,-20} launch {1}  {2,-40} {3}" -f $r.target, $r.launch, $v, $(if ($r.pass) { 'pass' } else { 'MISSED' }))
  }
  Write-Host $(if ($pass) { 'All targets met.' } else { 'Some targets missed.' })

  # Side by side with the Electron baseline (measure-electron.ps1's text file).
  $l1 = $launches[0]; $l2 = $launches[1]
  $e = @{ avg = 'n/a'; peak = 'n/a'; mem = 'n/a' }
  if ($ElectronResults) {
    if (Test-Path $ElectronResults) {
      $txt = Get-Content $ElectronResults -Raw
      if ($txt -match 'Average CPU\s+([\d.,]+)%\s+peak\s+([\d.,]+)%\s+peak memory\s+([\d.,]+)\s*MB') {
        $e.avg = "$($Matches[1]) %"; $e.peak = "$($Matches[2]) %"; $e.mem = "$($Matches[3]) MB"
      } else { Write-Host "(the Electron file has no 'Average CPU ... peak memory' line; was the app running when it was measured?)" }
    } else { Write-Host "(Electron results file not found: $ElectronResults)" }
  }
  $fmt = '{0,-36} {1,-14} {2,-14} {3,-14} {4}'
  Write-Host ""
  Write-Host ($fmt -f 'Measure', 'Electron', 'Rust launch 1', 'Rust launch 2', 'Target')
  Write-Host ($fmt -f 'Launch to live feed', 'n/a', ("{0:N0} ms" -f (Get-Num $l1.external.live_feed_ms)), ("{0:N0} ms" -f (Get-Num $l2.external.live_feed_ms)), '< 3000 ms')
  Write-Host ($fmt -f 'History caught up', 'n/a', ("{0:N0} ms" -f (Get-Num $l1.external.history_caught_up_ms)), ("{0:N0} ms" -f (Get-Num $l2.external.history_caught_up_ms)), '')
  Write-Host ($fmt -f 'CPU, idle (all CPUs)', $e.avg, ("{0:N2} %" -f (Get-Num $l1.idle.cpu_pct)), ("{0:N2} %" -f (Get-Num $l2.idle.cpu_pct)), '< 1 %')
  Write-Host ($fmt -f 'CPU, highest 1 s sample', $e.peak, ("{0:N2} %" -f (Get-Num $l1.idle.max_sample_cpu_pct)), ("{0:N2} %" -f (Get-Num $l2.idle.max_sample_cpu_pct)), '')
  if ($ActiveSeconds -gt 0) {
    Write-Host ($fmt -f 'CPU while the game writes', 'n/a', ("{0:N2} %" -f (Get-Num $l1.active.cpu_pct)), ("{0:N2} %" -f (Get-Num $l2.active.cpu_pct)), '')
  }
  Write-Host ($fmt -f 'Memory, peak', $e.mem, ("{0:N0} MB" -f (Get-Num $l1.memory.peak_rss_mb)), ("{0:N0} MB" -f (Get-Num $l2.memory.peak_rss_mb)), '')
  Write-Host ($fmt -f 'Memory, steady', 'n/a', ("{0:N0} MB" -f (Get-Num $l1.memory.steady_rss_mb)), ("{0:N0} MB" -f (Get-Num $l2.memory.steady_rss_mb)), '< 150 MB')
  Write-Host ($fmt -f 'Archive read at launch', 'see baseline', ("{0:N0} MB" -f ((Get-Num $l1.reads.archive_bytes) / 1MB)), ("{0:N0} MB" -f ((Get-Num $l2.reads.archive_bytes) / 1MB)), '0 on launch 2')
  Write-Host ""
  Write-Host "Notes: Electron figures are its whole process tree (and the push-to-talk helper); Rust figures are the gc-app process only, without a window (no GPU work) and without the Fabric sidecar unless -WithSidecar. Launch 1 reads the whole archive into a new database on purpose; launch 2 is what every later start costs."
  Write-Host "Saved to $Out"
}
finally {
  if ($KeepData) {
    Write-Host "Data folder kept: %TEMP%\$dataName"
  } elseif (Test-Path $data) {
    Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
  }
}
