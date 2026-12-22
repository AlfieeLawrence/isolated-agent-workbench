$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $PSScriptRoot
$EnvPath = Join-Path $RepoRoot '.env'

if (Test-Path -LiteralPath $EnvPath) {
    throw '.env already exists. Remove it intentionally before creating a replacement token.'
}

$Bytes = New-Object byte[] 48
$Generator = [System.Security.Cryptography.RandomNumberGenerator]::Create()
$Generator.GetBytes($Bytes)
$Generator.Dispose()
$Token = [Convert]::ToBase64String($Bytes).TrimEnd('=').Replace('+', '-').Replace('/', '_')
[System.IO.File]::WriteAllText($EnvPath, "WORKBENCH_GUEST_TOKEN=$Token`n", [System.Text.UTF8Encoding]::new($false))
New-Item -ItemType Directory -Force -Path (Join-Path $RepoRoot 'guest-box\workspace') | Out-Null
Write-Output 'Created ignored .env with a random guest token. The token was not printed.'
Write-Output 'Guest box folder: guest-box\  Guest path: /home/guest/box'
