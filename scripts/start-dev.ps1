# Temporary local development server launcher for Linguist (Model + MCP Gateway)
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$env:LINGUIST_CATALOG_KEY = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
$env:LINGUIST_DEV_NO_AUTH = "1"

Write-Host "Starting Linguist temporary dev server on http://127.0.0.1:9527 (LINGUIST_DEV_NO_AUTH=1)..."
& "$Root\target\debug\linguist.exe" --config "$Root\config.toml" serve
