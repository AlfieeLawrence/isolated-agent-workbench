$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $RepoRoot

if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot '.env'))) {
    throw 'Missing .env. Run scripts\setup.ps1 first.'
}

New-Item -ItemType Directory -Force -Path (Join-Path $RepoRoot 'guest-box\workspace') | Out-Null
cargo build --locked --release --bin workbench-viewer
& (Join-Path $RepoRoot 'target\release\workbench-viewer.exe')
