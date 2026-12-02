<#
  GoonCitizen baseline: read-only measurement of the current Electron app.

  What it does: samples CPU and memory of GoonCitizen and its helper
  processes for a few minutes, and checks the files that decide whether the
  app re-reads the whole log archive at launch. It changes nothing: no
  settings, no files, no startup entries.

  How to use (best right after a reboot, before opening the game):
    powershell -ExecutionPolicy Bypass -File .\measure-electron.ps1
    powershell -ExecutionPolicy Bypass -File .\measure-electron.ps1 -Minutes 5

  Output: printed, and saved as gooncitizen-baseline.txt in the current
  folder. Paths are shown as %APPDATA% rather than your user folder. Keep the
  file to yourself or share the numbers only; do not commit it.
#>
param([int]$Minutes = 3, [int]$IntervalSeconds = 5)

$out = New-Object System.Collections.Generic.List[string]
function Say($s) { $script:out.Add($s); Write-Host $s }

Say "GoonCitizen baseline  $(Get-Date -Format s)"
$os = Get-CimInstance Win32_OperatingSystem
$boot = $os.LastBootUpTime
Say ("Windows {0}, booted {1:N0} min ago, {2} logical CPUs" -f $os.Version, ((Get-Date) - $boot).TotalMinutes, [Environment]::ProcessorCount)

# 1. Files that control the archive re-read at launch
$store = Join-Path $env:APPDATA 'GoonCitizen\stores\gooncitizen'
Say ""
Say "Store folder: %APPDATA%\GoonCitizen\stores\gooncitizen"
if (Test-Path $store) {
  foreach ($name in 'history.json', 'log-cursors.json') {
    $f = Join-Path $store $name
    if (Test-Path $f) {
      $i = Get-Item $f
      $since = if ($i.LastWriteTime -lt $boot) { 'BEFORE this boot' } else { 'after this boot' }
      Say ("  {0,-17} {1,10:N0} KB  last written {2:s} ({3})" -f $name, ($i.Length / 1KB), $i.LastWriteTime, $since)
    } else {
      Say ("  {0,-17} MISSING" -f $name)
    }
  }
  $tmp = Get-ChildItem $store -Filter '*.tmp' -ErrorAction SilentlyContinue
  Say ("  leftover .tmp files: {0}" -f @($tmp).Count)
  if (@($tmp).Count -gt 0) { Say "  (a leftover .tmp suggests a save failed, which would make the app re-read the archive at launch)" }
} else {
  Say "  not found (the app may store data elsewhere on this machine)"
}

# 2. Startup entry
Say ""
$run = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -ErrorAction SilentlyContinue
$entry = $run.PSObject.Properties | Where-Object { $_.Name -like '*GoonCitizen*' -or "$($_.Value)" -like '*GoonCitizen*' }
if ($entry) {
  $mode = if ("$($entry.Value)" -match '--hidden') { 'hidden' } else { 'visible' }
  Say ("Opens at login: yes ({0})" -f $mode)
} else { Say "Opens at login: no entry found in HKCU Run" }

# 3. Defender exclusions are not read (that needs admin); just report whether Defender is on
try { $mp = Get-MpComputerStatus -ErrorAction Stop; Say ("Defender real-time protection: {0}" -f $mp.RealTimeProtectionEnabled) } catch { Say "Defender status: not readable" }

# 4. Sample CPU and memory
function Snap {
  $procs = @(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.ProcessName -like 'GoonCitizen*' })
  $ptt = @(Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" -ErrorAction SilentlyContinue |
    Where-Object { $_.CommandLine -like '*voicePttPollWin32*' })
  foreach ($p in $ptt) { $procs += Get-Process -Id $p.ProcessId -ErrorAction SilentlyContinue }
  [pscustomobject]@{
    Time = Get-Date
    Cpu  = ($procs | Measure-Object -Property CPU -Sum).Sum
    MB   = (($procs | Measure-Object -Property WorkingSet64 -Sum).Sum / 1MB)
    N    = $procs.Count
    Ptt  = $ptt.Count
  }
}

Say ""
Say ("Sampling for {0} min every {1} s..." -f $Minutes, $IntervalSeconds)
$prev = Snap
if ($prev.N -eq 0) { Say "GoonCitizen is not running. Start it (or reboot with it set to open at login) and run this again."; $out | Set-Content gooncitizen-baseline.txt; return }
Say ("Processes: {0} (push-to-talk PowerShell helper running: {1})" -f $prev.N, ($(if ($prev.Ptt -gt 0) { 'yes' } else { 'no' })))
$cores = [Environment]::ProcessorCount
$samples = @()
$end = (Get-Date).AddMinutes($Minutes)
while ((Get-Date) -lt $end) {
  Start-Sleep -Seconds $IntervalSeconds
  $now = Snap
  $secs = ($now.Time - $prev.Time).TotalSeconds
  $pct = if ($secs -gt 0) { (($now.Cpu - $prev.Cpu) / $secs) / $cores * 100 } else { 0 }
  $samples += [pscustomobject]@{ Pct = $pct; MB = $now.MB }
  Say ("  {0:HH:mm:ss}  CPU {1,6:N1}%  memory {2,7:N0} MB" -f $now.Time, $pct, $now.MB)
  $prev = $now
}
Say ""
Say ("Average CPU {0:N1}%  peak {1:N1}%  peak memory {2:N0} MB" -f ($samples | Measure-Object Pct -Average).Average, ($samples | Measure-Object Pct -Maximum).Maximum, ($samples | Measure-Object MB -Maximum).Maximum)
Say "Rust targets: idle CPU under 1%, under 150 MB while playing."
$out | Set-Content gooncitizen-baseline.txt
Write-Host "Saved to gooncitizen-baseline.txt"
