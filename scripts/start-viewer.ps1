# Builds and starts the guest desktop and its viewer.
# Uses Rust when it is installed, or builds the viewer inside Docker.
$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $RepoRoot

New-Item -ItemType Directory -Force -Path (Join-Path $RepoRoot 'guest-box\workspace') | Out-Null
if (Get-Command cargo -ErrorAction SilentlyContinue) {
    cargo build --locked --release --bin workbench-viewer
    if ($LASTEXITCODE -ne 0) { throw 'The viewer could not be built.' }
    $Viewer = Join-Path $RepoRoot 'target\release\workbench-viewer.exe'
} else {
    docker build --file guest/Dockerfile --target viewer-windows --output bin .
    if ($LASTEXITCODE -ne 0) { throw 'The viewer could not be built. Check that Docker Desktop is running.' }
    $Viewer = Join-Path $RepoRoot 'bin\workbench-viewer.exe'
}
& $Viewer
exit $LASTEXITCODE
