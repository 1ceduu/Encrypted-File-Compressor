$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'The release build failed.' }
    New-Item -ItemType Directory -Force -Path (Join-Path $PSScriptRoot 'dist') | Out-Null
    $destination = Join-Path $PSScriptRoot 'dist\Secure ZIP.exe'
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'target\release\secure-zip.exe') -Destination $destination
    Write-Output "Ready: $destination"
}
finally {
    Pop-Location
}
