# Build both desktop installers and portable ZIPs. Screen tools are installed in-app.
[CmdletBinding()]
param([string] $OutputDirectory = "dist-release")
$ErrorActionPreference = "Stop"
$legacyAddress = $env:ECHO_SERVER_ADDR
$previousSetup = $env:FOURDM_FIXED_SETUP
Push-Location $PSScriptRoot
try {
    $env:ECHO_SERVER_ADDR = $null
    if (Test-Path -LiteralPath $OutputDirectory) {
        throw "Use a new output directory to keep release assets separate."
    }
    $out = (New-Item -ItemType Directory -Path $OutputDirectory).FullName
    $stage = Join-Path $out "build"
    # The fixed client must only install updates from its own release asset.
    $preset = "39.108.94.28"
    $env:FOURDM_FIXED_SETUP = "4dm-Setup-x64-TLS-$preset.exe"
    & .\build.ps1 -ServerAddress "tls://${preset}:47830" -Release -Installer -OutputDirectory $stage
    Move-Item -LiteralPath "$stage/4dm-Setup-x64.exe" -Destination "$out/$env:FOURDM_FIXED_SETUP"

    $env:FOURDM_FIXED_SETUP = $null
    & .\build.ps1 -ServerAddress "" -Release -Installer -OutputDirectory $stage
    & .\build.ps1 -ServerAddress "" -Release -WebOnly -OutputDirectory $stage
    # Installed versions discover updates by this exact filename.
    Move-Item -LiteralPath "$stage/4dm-Setup-x64.exe", "$stage/4dm-Windows-x64.zip", "$stage/4dm-Windows-x64-Web.zip" -Destination $out
    $assets = Get-ChildItem -LiteralPath $out -File | Sort-Object Name
    $assets | ForEach-Object {
        $hash = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $($_.Name)"
    } | Set-Content -LiteralPath "$out/SHA256SUMS.txt" -Encoding ascii
} finally {
    $env:FOURDM_FIXED_SETUP = $previousSetup
    $env:ECHO_SERVER_ADDR = $legacyAddress
    Pop-Location
}
