<#
.SYNOPSIS
  Install the Winfall installer, check the installed copy works, uninstall it,
  and check nothing is left. For a test PC or CI, not a PC where Winfall is
  in use: it refuses to run if Winfall is already installed for this user.

.DESCRIPTION
  The upstream v0.2.0 MSI installed without its launchers (issue #1440), so
  this checks the installed files, not the build folder:
  - every file Winfall needs is in the install folder, with the assistant's
    folders intact, and the Start menu entry opens Winfall;
  - the bundled assistant starts by itself and answers on 127.0.0.1 only;
  - Winfall starts its assistant from the install folder, listening on
    127.0.0.1 only; a second launch leaves one Winfall; when Winfall is ended
    its assistant ends too;
  - the uninstaller removes the folder, the shortcuts, the uninstall entry
    and the "start with Windows" entry, and with -DeleteAppData also
    %APPDATA%\Winfall and the keys in Credential Manager (a stand-in key is
    saved first, so there is one to remove; the check refuses to run where a
    Winfall key is already saved).

  It never shares a screen, runs a task, or sends anything anywhere: the
  assistant runs Winfall's offline Demo model.

.EXAMPLE
  pwsh clients/windows-app/packaging/check-installer.ps1 -Setup out\Winfall_0.1.0_x64-setup.exe -DeleteAppData
#>
param(
  [Parameter(Mandatory)] [string] $Setup,
  # Also check the "delete the application data" uninstall choice.
  [switch] $DeleteAppData
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$UninstKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Winfall"
$RunKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$Shortcut = Join-Path ([Environment]::GetFolderPath("Programs")) "Winfall.lnk"
$Data = Join-Path $env:APPDATA "Winfall"
if (Test-Path -LiteralPath $UninstKey) { throw "Winfall is already installed for this user: run this on a test PC" }
if ($DeleteAppData -and (Test-Path -LiteralPath $Data)) { throw "$Data exists: run this on a test PC" }
function Saved-Keys { , @(cmdkey /list | Select-String -SimpleMatch "Winfall/") }
# The check removes every Winfall key: never run where someone saved one.
if ($DeleteAppData -and (Saved-Keys).Count -gt 0) { throw "a Winfall key is saved in Credential Manager: run this on a test PC" }
$Setup = (Resolve-Path -LiteralPath $Setup).Path
$Dir = Join-Path ([IO.Path]::GetTempPath()) ("winfall-check-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
$Failures = [Collections.Generic.List[string]]::new()
function Check([bool] $Ok, [string] $What) {
  if ($Ok) { Write-Host "ok    $What" } else { Write-Host "FAIL  $What"; $Failures.Add($What) }
}
function Wait-Until([scriptblock] $Test, [int] $Seconds) {
  $End = (Get-Date).AddSeconds($Seconds)
  while ((Get-Date) -lt $End) {
    if (& $Test) { return $true }
    Start-Sleep -Milliseconds 250
  }
  return [bool] (& $Test)
}
function Brain-Processes {
  , @(Get-CimInstance Win32_Process -Filter "Name = 'python.exe'" |
    Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($Dir, [StringComparison]::OrdinalIgnoreCase) })
}
function Listening([int] $ProcessId) {
  , @(Get-NetTCPConnection -State Listen -OwningProcess $ProcessId -ErrorAction SilentlyContinue)
}

Write-Host "install (current user, silent) to $Dir"
$p = Start-Process -FilePath $Setup -ArgumentList "/S", "/D=$Dir" -Wait -PassThru
Check ($p.ExitCode -eq 0) "the installer exits with 0"

$Exe = Join-Path $Dir "Winfall.exe"
$Python = Join-Path $Dir "brain\python\python.exe"
foreach ($f in @(
    "Winfall.exe", "uninstall.exe",
    "resources\keycheck.py", "resources\demo-script.txt",
    "brain\python\python.exe", "brain\python\python313.zip", "brain\python\python313._pth",
    "brain\python\Lib\site-packages\freefall\cli.py",
    "brain\python\Lib\site-packages\freefall\server\__init__.py")) {
  Check (Test-Path -LiteralPath (Join-Path $Dir $f)) "installed: $f"
}
Check (Test-Path -LiteralPath $UninstKey) "listed in Settings > Apps"
$LinkOk = $false
if (Test-Path -LiteralPath $Shortcut) {
  $Link = (New-Object -ComObject WScript.Shell).CreateShortcut($Shortcut)
  $LinkOk = [IO.Path]::GetFullPath($Link.TargetPath) -eq [IO.Path]::GetFullPath($Exe)
}
Check $LinkOk "the Start menu entry opens the installed Winfall"

Write-Host "the bundled assistant on its own"
& $Python -I -B -c "import freefall.cli, freefall.server; print('imports ok')"
Check ($LASTEXITCODE -eq 0) "the bundled assistant imports"
$Listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
$Listener.Start(); $Port = $Listener.LocalEndpoint.Port; $Listener.Stop()
$env:FREEFALL_FAKE_SCRIPT_FILE = Join-Path $Dir "resources\demo-script.txt"
try {
  $Serve = Start-Process -FilePath $Python -WindowStyle Hidden -PassThru -ArgumentList @(
    "-I", "-B", "-u", "-m", "freefall.cli", "serve", "--host", "127.0.0.1", "--port", "$Port",
    "--provider", "fake:winfall", "--decider", "local")
} finally {
  Remove-Item Env:FREEFALL_FAKE_SCRIPT_FILE
}
$Up = Wait-Until { (Listening $Serve.Id).Count -gt 0 } 90
Check $Up "the bundled assistant starts and listens"
if ($Up) {
  $Addresses = @(Listening $Serve.Id | ForEach-Object { $_.LocalAddress } | Select-Object -Unique)
  Check (($Addresses -join ",") -eq "127.0.0.1") "the bundled assistant listens on 127.0.0.1 only ($($Addresses -join ', '))"
}
Stop-Process -Id $Serve.Id -Force -ErrorAction SilentlyContinue

Write-Host "Winfall itself"
$First = Start-Process -FilePath $Exe -ArgumentList "--background" -PassThru
$BrainUp = Wait-Until { (Brain-Processes).Count -eq 1 -and (Listening (Brain-Processes)[0].ProcessId).Count -gt 0 } 90
Check $BrainUp "Winfall starts its assistant from the install folder"
if ($BrainUp) {
  $b = (Brain-Processes)[0]
  $Addresses = @(Listening $b.ProcessId | ForEach-Object { $_.LocalAddress } | Select-Object -Unique)
  Check (($Addresses -join ",") -eq "127.0.0.1") "Winfall's assistant listens on 127.0.0.1 only ($($Addresses -join ', '))"
  Check ($b.ParentProcessId -eq $First.Id) "the assistant belongs to Winfall"
  Check (-not ($b.CommandLine -match "sk-|key")) "no key on the assistant's command line"
}
Start-Process -FilePath $Exe -ArgumentList "--background" | Out-Null
Start-Sleep -Seconds 5
$Running = @(Get-Process -Name "Winfall" -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $Exe })
Check ($Running.Count -eq 1) "a second launch leaves one Winfall ($($Running.Count) running)"
Stop-Process -Id $First.Id -Force
Check (Wait-Until { (Brain-Processes).Count -eq 0 } 15) "when Winfall ends, its assistant ends too"
Get-Process -Name "Winfall" -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $Exe } | Stop-Process -Force

Write-Host "uninstall"
if ($DeleteAppData) {
  # A stand-in key (not a real one), saved as Winfall saves keys, so the
  # uninstaller has one to remove.
  cmdkey "/generic:Winfall/DEEPSEEK_API_KEY" "/user:Winfall" "/pass:sk-winfall-test-0000000000" | Out-Null
  Check ((Saved-Keys).Count -eq 1) "a stand-in key is saved before uninstalling"
}
$UninstallArgs = @("/S")
if ($DeleteAppData) { $UninstallArgs += "/DELETEAPPDATA" }
Start-Process -FilePath (Join-Path $Dir "uninstall.exe") -ArgumentList $UninstallArgs -Wait | Out-Null
# The uninstaller copies itself to a temporary folder and goes on from there.
Check (Wait-Until { -not (Test-Path -LiteralPath $Dir) } 120) "the install folder is gone"
if (Test-Path -LiteralPath $Dir) {
  Get-ChildItem -LiteralPath $Dir -Recurse -Force | Select-Object -First 20 | ForEach-Object { Write-Host "  left: $($_.FullName)" }
}
Check (-not (Test-Path -LiteralPath $Shortcut)) "the Start menu entry is gone"
Check (-not (Test-Path -LiteralPath (Join-Path ([Environment]::GetFolderPath("Desktop")) "Winfall.lnk"))) "no desktop shortcut is left"
Check (-not (Test-Path -LiteralPath $UninstKey)) "the uninstall entry is gone"
Check ($null -eq (Get-ItemProperty -LiteralPath $RunKey -Name "Winfall" -ErrorAction SilentlyContinue)) "no 'start with Windows' entry is left"
if ($DeleteAppData) {
  Check (-not (Test-Path -LiteralPath $Data)) "%APPDATA%\Winfall is gone"
  Check ((Saved-Keys).Count -eq 0) "no Winfall key is left in Credential Manager"
}
Check ((Brain-Processes).Count -eq 0) "no assistant process is left"

if ($Failures.Count -gt 0) { throw "$($Failures.Count) check(s) failed: $($Failures -join '; ')" }
Write-Host "the installed copy works and uninstalls cleanly"
