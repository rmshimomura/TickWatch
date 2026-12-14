# Builds a release and copies tickwatch.exe over the installed one.
# Creates config.toml from config-example.toml only when the destination has none.
# Usage: .\update.ps1 [-Dest C:\Tools\TickWatch]
param([string]$Dest = "C:\Tools\TickWatch")

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "build failed" }
New-Item -ItemType Directory -Force $Dest | Out-Null
Copy-Item target\release\tickwatch.exe $Dest -Force  # fails if a scheduled run has the exe open: retry in a few seconds
if (-not (Test-Path "$Dest\config.toml")) {
    Copy-Item config-example.toml "$Dest\config.toml"
    Write-Host "Created $Dest\config.toml from config-example.toml: edit it before the first run."
}
& "$Dest\tickwatch.exe" --version
