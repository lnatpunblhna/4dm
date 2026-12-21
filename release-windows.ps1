# Build the public Windows assets without bundling third-party codecs.
[CmdletBinding()]
param([string] $OutputDirectory = "dist-release")
$ErrorActionPreference = "Stop"
$legacyAddress = $env:ECHO_SERVER_ADDR
Push-Location $PSScriptRoot
try {
    $env:ECHO_SERVER_ADDR = $null
    if (Test-Path -LiteralPath $OutputDirectory) {
        throw "Use a new output directory to keep release assets separate."
    }
    $out = (New-Item -ItemType Directory -Path $OutputDirectory).FullName
    $stage = Join-Path $out "build"
    & .\build.ps1 -ServerAddress "" -Release -WithoutFFmpeg -Installer -OutputDirectory $stage
    & .\build.ps1 -ServerAddress "" -Release -WebOnly -OutputDirectory $stage
    # Installed versions discover updates by this exact filename.
    Copy-Item -LiteralPath "$stage/4dm-Setup-x64-Lite.exe" -Destination "$out/4dm-Setup-x64.exe"
    Copy-Item -LiteralPath "$stage/4dm-Windows-x64-Lite.zip", "$stage/4dm-Windows-x64-Web.zip" -Destination $out
    $assets = Get-ChildItem -LiteralPath $out -File | Sort-Object Name
    $assets | ForEach-Object {
        $hash = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $($_.Name)"
    } | Set-Content -LiteralPath "$out/SHA256SUMS.txt" -Encoding ascii
} finally {
    $env:ECHO_SERVER_ADDR = $legacyAddress
    Pop-Location
}
