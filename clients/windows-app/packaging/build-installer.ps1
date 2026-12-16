<#
.SYNOPSIS
  Build the Winfall installer for Windows x64: the app and its bundled assistant.

.DESCRIPTION
  1. The assistant (the Python "brain"), staged by the existing Freefall
     packaging script with -BrainOnly: python.org's embeddable Python at a
     pinned version and SHA-256, every executable file checked for its exact
     expected signer, and the brain's dependencies from the hash lock
     (scripts\brain-lock-windows.txt, --require-hashes, wheels only).
  2. The app's user interface (npm ci from package-lock.json, then a type
     check, the UI tests and the production build).
  3. The app (cargo, --locked, release) and the NSIS installer, with the
     staged assistant as resources (packaging\installer.conf.json).

  The installer installs for the current user only (no administrator
  prompt), adds a Start menu entry, offers a desktop shortcut on its last
  page, and has an uninstaller (Settings > Apps).

  It builds a file. It does not sign, upload or publish anything. The
  installer is not signed: Windows SmartScreen may warn before it runs
  (see the README). Nothing here turns that warning off.

.EXAMPLE
  pwsh clients/windows-app/packaging/build-installer.ps1 -HostPython python
#>
param(
  # A full Python 3.13 that runs pip, to stage the brain (CI: actions/setup-python).
  [string] $HostPython = "python",
  # The Rust toolchain the repository pins (.github/workflows/ci.yml).
  [string] $Toolchain = "1.98.1"
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Here = $PSScriptRoot
$App = (Resolve-Path -LiteralPath (Join-Path $Here "..")).Path
$Root = (Resolve-Path -LiteralPath (Join-Path $App "..\..")).Path
$Tauri = Join-Path $App "src-tauri"
$Out = Join-Path $Here "out"
New-Item -ItemType Directory -Force -Path $Out | Out-Null

Write-Host "1/3 the assistant (pinned Python, checked signatures, hash-locked dependencies)"
& pwsh -NoProfile -File (Join-Path $Root "clients\windows\packaging\build-msi.ps1") -BrainOnly -HostPython $HostPython
if ($LASTEXITCODE -ne 0) { throw "staging the assistant failed" }
$Staged = Join-Path $Root "clients\windows\packaging\out\stage\brain"
if (-not (Test-Path -LiteralPath (Join-Path $Staged "python\python.exe"))) { throw "the staged assistant has no python.exe" }
$Brain = Join-Path $Tauri "brain"
if (Test-Path -LiteralPath $Brain) { Remove-Item -LiteralPath $Brain -Recurse -Force }
Copy-Item -LiteralPath $Staged -Destination $Brain -Recurse
# The copy the installer ships must start the way Winfall starts it.
& (Join-Path $Brain "python\python.exe") -I -B -c "import freefall.cli, freefall.server; print('assistant ok')"
if ($LASTEXITCODE -ne 0) { throw "the staged assistant does not import" }

Write-Host "2/3 the user interface"
Push-Location -LiteralPath $App
try {
  npm ci --no-audit --no-fund
  if ($LASTEXITCODE -ne 0) { throw "npm ci failed" }
  npm run build
  if ($LASTEXITCODE -ne 0) { throw "the UI does not build" }
  npm test
  if ($LASTEXITCODE -ne 0) { throw "the UI tests failed" }
} finally {
  Pop-Location
}

Write-Host "3/3 the app and the installer"
# No build-machine paths in the binary, as in the MSI build.
$CargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME ".cargo" }
$PreviousRustFlags = $env:RUSTFLAGS
$PreviousToolchain = $env:RUSTUP_TOOLCHAIN
Push-Location -LiteralPath $App
try {
  $env:RUSTFLAGS = "--remap-path-prefix=$Root=winfall --remap-path-prefix=$CargoHome=cargo"
  $env:RUSTUP_TOOLCHAIN = $Toolchain
  # installer.conf.json adds the assistant and skips the UI build (done above).
  npx tauri build --bundles nsis --config (Join-Path $Here "installer.conf.json") -- --locked
  if ($LASTEXITCODE -ne 0) { throw "tauri build failed" }
} finally {
  $env:RUSTFLAGS = $PreviousRustFlags
  $env:RUSTUP_TOOLCHAIN = $PreviousToolchain
  Pop-Location
}

$Built = @(Get-ChildItem -LiteralPath (Join-Path $Tauri "target\release\bundle\nsis") -Filter "Winfall_*_x64-setup.exe")
if ($Built.Count -ne 1) { throw "expected one installer, found $($Built.Count)" }
$Setup = Join-Path $Out $Built[0].Name
Copy-Item -LiteralPath $Built[0].FullName -Destination $Setup -Force
$Hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $Setup).Hash
Set-Content -LiteralPath "$Setup.sha256" -Encoding ascii -Value "$Hash  $($Built[0].Name)"
Write-Host "built $Setup"
Write-Host "sha256 $Hash"
Write-Host "Not signed and not published. Check the installed copy with: pwsh $(Join-Path $Here 'check-installer.ps1') -Setup `"$Setup`""
