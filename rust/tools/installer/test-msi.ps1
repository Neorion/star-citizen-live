# Install, check and uninstall the GoonCitizen-rs MSI on a Windows runner.
#
# Run by the windows-msi job in .github/workflows/rust.yml, in the runner's
# own user profile (per-user install, silent). Not meant for a real PC: it
# installs and removes the app and writes a marker file into the data folder.
#
#   1. installs an older MSI (same UpgradeCode), then the real one over it
#      (major upgrade: one Apps entry, the older files gone);
#   2. checks the files landed, the Start menu shortcut, HKCU-only
#      registration, no open-at-login entry, and that every staged file is
#      installed;
#   3. runs the installed gc-app.exe --version and --self-check (bundled Node
#      found, @fabric packages present, sidecar starts and stops);
#   4. uninstalls and checks that everything installed is gone and the data
#      folder is still there.

param(
    [Parameter(Mandatory)][string]$Msi,
    [Parameter(Mandatory)][string]$OldMsi,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$StageDir,
    [Parameter(Mandatory)][string]$LogDir
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$Name = 'GoonCitizen-rs'
$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\$Name"
$DataDir = Join-Path $env:APPDATA $Name
$Shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) "$Name.lnk"
$InstallerKey = "HKCU:\Software\$Name\Installer"
$Exe = Join-Path $InstallDir 'gc-app.exe'
New-Item -ItemType Directory -Force -Path $LogDir | Out-Null

function Has([string]$Text, [string]$Part) {
    return $Text.IndexOf($Part, [StringComparison]::OrdinalIgnoreCase) -ge 0
}

function Check([bool]$Condition, [string]$What) {
    if (-not $Condition) { throw "check failed: $What" }
    Write-Host "ok   $What"
}

function Invoke-Msi([string]$Action, [string]$Package, [string]$Log) {
    $msiArgs = @($Action, "`"$Package`"", '/qn', '/norestart', '/l*v', "`"$Log`"")
    $p = Start-Process -FilePath 'msiexec.exe' -ArgumentList $msiArgs -Wait -PassThru
    if ($p.ExitCode -ne 0) {
        throw "msiexec $Action $Package exited with $($p.ExitCode); log: $Log"
    }
}

# Apps entries named $Name under one registry root.
function Get-ArpEntry([string]$Root) {
    $path = "$Root\Microsoft\Windows\CurrentVersion\Uninstall"
    if (-not (Test-Path $path)) { return @() }
    return @(Get-ChildItem $path -ErrorAction SilentlyContinue |
        ForEach-Object { Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue } |
        Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq $Name })
}

# Installed products of this UpgradeCode, from Windows Installer itself.
# A per-user MSI keeps its Apps entry in Windows Installer's own records,
# not under HKCU\...\Uninstall, so the registry is the wrong place to look.
$UpgradeCode = '{FB3D6B1D-B674-4789-9AD0-81273C73639D}'
function Get-UserProduct {
    $wi = New-Object -ComObject WindowsInstaller.Installer
    $out = @()
    foreach ($code in @($wi.RelatedProducts($UpgradeCode))) {
        if (-not $code) { continue }
        $out += [pscustomobject]@{
            ProductCode    = $code
            DisplayVersion = $wi.ProductInfo($code, 'VersionString')
        }
    }
    return $out
}

function Get-MachineArpEntry {
    return @(Get-ArpEntry 'HKLM:\Software') + @(Get-ArpEntry 'HKLM:\Software\WOW6432Node')
}

# Run the installed exe with a flag; stdout and the exit code.
function Invoke-App([string]$Flag, [int]$TimeoutSeconds) {
    $tag = $Flag.TrimStart('-')
    $out = Join-Path $LogDir "gc-app-$tag.out.txt"
    $err = Join-Path $LogDir "gc-app-$tag.err.txt"
    $p = Start-Process -FilePath $Exe -ArgumentList $Flag -NoNewWindow -PassThru `
        -RedirectStandardOutput $out -RedirectStandardError $err
    $null = $p.Handle  # keeps the handle so ExitCode is readable after exit
    if (-not $p.WaitForExit($TimeoutSeconds * 1000)) {
        $p.Kill($true)
        throw "gc-app $Flag did not exit within $TimeoutSeconds s"
    }
    $p.WaitForExit()
    $text = (Get-Content -Raw -LiteralPath $out)
    if ($null -eq $text) { $text = '' }
    Write-Host "---- gc-app $Flag (exit $($p.ExitCode))"
    Write-Host $text
    $errText = Get-Content -Raw -LiteralPath $err
    if ($errText) { Write-Host "---- stderr"; Write-Host $errText }
    return [pscustomobject]@{ Code = $p.ExitCode; Text = $text }
}

function Get-RelativeFile([string]$Root) {
    $rootFull = (Resolve-Path -LiteralPath $Root).Path.TrimEnd('\') + '\'
    return @(Get-ChildItem -LiteralPath $Root -Recurse -File -Force |
        ForEach-Object { $_.FullName.Substring($rootFull.Length) } | Sort-Object)
}

Write-Host "== before install"
Check (-not (Test-Path -LiteralPath $InstallDir)) "nothing at $InstallDir yet"
Check (@(Get-UserProduct).Count -eq 0) 'no Apps entry yet'
foreach ($v in 'GC_SIDECAR_NODE', 'GC_SIDECAR_APP_DIR', 'GC_MAP_ASSETS_DIR', 'GC_ASSETS_DIR') {
    Check (-not [Environment]::GetEnvironmentVariable($v)) "$v is not set (lookup must find the bundle by itself)"
}
New-Item -ItemType Directory -Force -Path $DataDir | Out-Null
$marker = Join-Path $DataDir 'keep-me.txt'
Set-Content -LiteralPath $marker -Value 'user data must survive uninstall'

Write-Host "== package properties"
$installer = New-Object -ComObject WindowsInstaller.Installer
$summary = $installer.GetType().InvokeMember('SummaryInformation', 'GetProperty', $null, $installer, @($Msi, 0))
$wordCount = [int]$summary.GetType().InvokeMember('Property', 'GetProperty', $null, $summary, @(15))
[void][Runtime.InteropServices.Marshal]::ReleaseComObject($summary)
[void][Runtime.InteropServices.Marshal]::ReleaseComObject($installer)
[GC]::Collect(); [GC]::WaitForPendingFinalizers()
Check (($wordCount -band 8) -ne 0) "the MSI needs no elevation (summary word count $wordCount)"

Write-Host "== install the older version"
Invoke-Msi '/i' $OldMsi (Join-Path $LogDir 'install-old.log')
Check (Test-Path -LiteralPath (Join-Path $InstallDir 'app\old-only.txt')) 'older version installed'
$arp = @(Get-UserProduct)
Check ($arp.Count -eq 1 -and $arp[0].DisplayVersion -eq '0.0.1') 'one per-user Apps entry, version 0.0.1'

Write-Host "== install $Version over it"
Invoke-Msi '/i' $Msi (Join-Path $LogDir 'install.log')
Check (-not (Test-Path -LiteralPath (Join-Path $InstallDir 'app\old-only.txt'))) 'older version removed by the upgrade'
$arp = @(Get-UserProduct)
Check ($arp.Count -eq 1) "exactly one Apps entry after the upgrade (found $($arp.Count))"
Check ($arp[0].DisplayVersion -eq $Version) "Apps entry shows version $Version"
# Windows Installer's own record of the install is the proof that this is
# a per-user install: AssignmentType 0 = per-user, 1 = per-machine.
$wi = New-Object -ComObject WindowsInstaller.Installer
$assign = @(foreach ($code in @($wi.RelatedProducts($UpgradeCode))) {
    if ($code) { $wi.ProductInfo($code, 'AssignmentType') }
})
Check ($assign.Count -eq 1 -and "$($assign[0])" -eq '0') "installed per user, not per machine (AssignmentType: $($assign -join ','))"
# Informational: Windows may mirror the Apps entry under HKLM for a per-user
# MSI; print what is there rather than fail on it.
foreach ($e in @(Get-MachineArpEntry)) {
    Write-Host "info HKLM Apps entry: $($e.PSChildName) InstallLocation=$($e.PSObject.Properties['InstallLocation'] | ForEach-Object Value)"
}

foreach ($rel in 'gc-app.exe', 'STARCITIZEN-SDK-LICENSE.txt', 'STARCITIZEN-SDK-NOTICE.txt', 'node\node.exe', 'node\LICENSE', 'app\scripts\node.js',
    'app\package.json', 'app\assets\index.html', 'app\assets\map\manifest.json',
    'app\node_modules\@fabric\core\package.json', 'app\node_modules\@fabric\http\package.json',
    'app\node_modules\@fabric\hub\package.json', 'app\node_modules\@fabric\discord\package.json') {
    Check (Test-Path -LiteralPath (Join-Path $InstallDir $rel) -PathType Leaf) "installed $rel"
}
# The SDK notices come from rust/third_party, not the stage (gc-app.wxs).
$staged = @(Get-RelativeFile $StageDir) + @('STARCITIZEN-SDK-LICENSE.txt', 'STARCITIZEN-SDK-NOTICE.txt')
$installed = @(Get-RelativeFile $InstallDir)
$stagedSet = [Collections.Generic.HashSet[string]]::new([string[]]$staged, [StringComparer]::OrdinalIgnoreCase)
$installedSet = [Collections.Generic.HashSet[string]]::new([string[]]$installed, [StringComparer]::OrdinalIgnoreCase)
$missing = @($staged | Where-Object { -not $installedSet.Contains($_) })
$extra = @($installed | Where-Object { -not $stagedSet.Contains($_) })
$missing | Select-Object -First 20 | ForEach-Object { Write-Host "missing: $_" }
$extra | Select-Object -First 20 | ForEach-Object { Write-Host "extra: $_" }
Check ($missing.Count -eq 0 -and $extra.Count -eq 0) "installed files match the staged bundle ($($staged.Count) files)"

Check (Test-Path -LiteralPath $Shortcut) "Start menu shortcut $Shortcut"
$shell = New-Object -ComObject WScript.Shell
$target = $shell.CreateShortcut($Shortcut).TargetPath
Check ($target -eq $Exe) "shortcut opens $Exe (is: $target)"
Check (Test-Path $InstallerKey) "registered under $InstallerKey"

$run = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -ErrorAction SilentlyContinue
$runHits = @()
if ($run) {
    $runHits = @($run.PSObject.Properties | Where-Object { "$($_.Name) $($_.Value)" -match 'GoonCitizen|gc-app' })
}
Check ($runHits.Count -eq 0) 'no open-at-login entry (HKCU Run)'
$startup = [Environment]::GetFolderPath('Startup')
Check (@(Get-ChildItem -LiteralPath $startup -Filter '*GoonCitizen*' -ErrorAction SilentlyContinue).Count -eq 0) 'no Startup folder shortcut'

Write-Host "== run the installed app"
$r = Invoke-App '--version' 30
Check ($r.Code -eq 0 -and $r.Text.Trim() -eq "gc-app $Version") "gc-app --version prints 'gc-app $Version'"
$r = Invoke-App '--self-check' 180
Check ($r.Code -eq 0) 'gc-app --self-check exits 0'
Check (Has $r.Text "node: $InstallDir\node\node.exe") 'self-check uses the bundled Node'
Check (Has $r.Text "app: $InstallDir\app") 'self-check finds the bundled app folder'
Check (Has $r.Text 'sidecar: started, healthy') 'sidecar started and answered healthy'
Check (Has $r.Text 'self-check passed') 'self-check passed'
Start-Sleep -Seconds 2
$left = @(Get-Process -Name node -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and $_.Path.StartsWith($InstallDir, [StringComparison]::OrdinalIgnoreCase) })
Check ($left.Count -eq 0) 'no bundled node.exe left running'

Write-Host "== uninstall"
Invoke-Msi '/x' $Msi (Join-Path $LogDir 'uninstall.log')
Check (-not (Test-Path -LiteralPath $InstallDir)) "$InstallDir removed"
Check (-not (Test-Path -LiteralPath $Shortcut)) 'Start menu shortcut removed'
Check (@(Get-UserProduct).Count -eq 0) 'Apps entry removed'
Check (-not (Test-Path $InstallerKey)) "$InstallerKey removed"
Check (Test-Path -LiteralPath $marker) "data folder kept ($DataDir)"
Remove-Item -LiteralPath $marker
Write-Host "MSI install test passed"
