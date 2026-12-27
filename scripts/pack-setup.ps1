param(
    [string]$Version = "",
    [string]$Dist = ""
)

$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
if (-not $Version) {
    $cargo = Join-Path $root "Cargo.toml"
    $match = Select-String -Path $cargo -Pattern '^\s*version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $match) { throw "Cannot read version from Cargo.toml" }
    $Version = $match.Matches[0].Groups[1].Value
}
if (-not $Dist) {
    $Dist = Join-Path $root "dist"
}

$setup = Join-Path $root "target\release\setup.exe"
$app = Join-Path $root "target\release\exif-data-remover.exe"
if (-not (Test-Path -LiteralPath $setup)) { throw "Missing release build: $setup" }
if (-not (Test-Path -LiteralPath $app)) { throw "Missing release build: $app" }

New-Item -ItemType Directory -Force -Path $Dist | Out-Null
$out = Join-Path $Dist "EXIF-Data-Remover-Setup-$Version.exe"
Copy-Item -LiteralPath $setup -Destination $out -Force

$payload = [System.IO.File]::ReadAllBytes($app)
$stream = [System.IO.File]::Open($out, [System.IO.FileMode]::Append, [System.IO.FileAccess]::Write)
try {
    $stream.Write($payload, 0, $payload.Length)
    $lenBytes = [System.BitConverter]::GetBytes([int64]$payload.Length)
    $stream.Write($lenBytes, 0, 8)
    $magic = [System.Text.Encoding]::ASCII.GetBytes("EXIFSET1")
    $stream.Write($magic, 0, 8)
} finally {
    $stream.Close()
}

$size = (Get-Item -LiteralPath $out).Length
Write-Output "Packed $out ($size bytes)"
