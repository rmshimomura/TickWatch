# Builds a release and copies tickwatch.exe over the installed one.
# Usage: .\update.ps1 [-Dest C:\Tools\TickWatch]
param([string]$Dest = "C:\Tools\TickWatch")

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "build failed" }
New-Item -ItemType Directory -Force $Dest | Out-Null
Copy-Item target\release\tickwatch.exe $Dest -Force  # fails if a scheduled run has the exe open: retry in a few seconds
& "$Dest\tickwatch.exe" --version
