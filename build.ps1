[CmdletBinding()]
param(
    [string] $ServerAddress = $env:FOURDM_SERVER_ADDR,
    [switch] $Release,
    [switch] $Installer,
    [string] $OutputDirectory = "dist"
)
$ErrorActionPreference = "Stop"
$previous = $env:FOURDM_SERVER_ADDR
Push-Location $PSScriptRoot
try {
    $env:FOURDM_SERVER_ADDR = ([string]$ServerAddress).Trim()
    $cargo = (Get-Command cargo -ErrorAction SilentlyContinue).Source
    if (!$cargo) { $cargo = "$HOME\.cargo\bin\cargo.exe" }
    $buildArgs = @("build","--workspace","--locked")
    $profile = "debug"
    if ($Release) {
        $buildArgs += "--release"
        $profile = "release"
    }
    & $cargo @buildArgs
    if ($LASTEXITCODE -ne 0) { throw "Cargo build failed." }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
    New-Item -ItemType Directory -Path $OutputDirectory -Force | Out-Null
    Copy-Item -LiteralPath "$target/$profile/4dm.exe" -Destination "$OutputDirectory/4dm.exe" -Force
    Copy-Item -LiteralPath "$target/$profile/4dm-server.exe" -Destination "$OutputDirectory/4dmServer.exe" -Force
    # Only ship the named files. An existing server may keep its database here.
    $assets = @(
        "README.md", "LICENSE", "LICENSE-LUCIDE", "native-audio/LICENSE-AUDIO",
        "docs/images/native-call.png", "docs/images/audio.png", "docs/images/chat.png", "docs/images/direct-call.png", "docs/images/groups.png", "docs/images/quality.png",
        "server/docs/backend.md", "native-rtc/README.md", "native-screen/README.md",
        "native-audio/README.md", "extensions/README.md",
        "extensions/examples/team.json", "extensions/examples/fourdm_bot.py"
    )
    $destination = (Resolve-Path -LiteralPath $OutputDirectory).ProviderPath
    foreach ($file in $assets) {
        $path = Join-Path $destination $file
        [void][System.IO.Directory]::CreateDirectory([System.IO.Path]::GetDirectoryName($path))
        Copy-Item -LiteralPath $file -Destination $path -Force
    }
    $ffmpegFiles = @(& "$PSScriptRoot/package-ffmpeg.ps1" -Destination $destination)
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = Join-Path $destination "4dm-Windows-x64.zip"
    $temp = "$archive.$PID.tmp"
    $zip = [System.IO.Compression.ZipFile]::Open($temp, 'Create')
    try {
        foreach ($file in (@("4dm.exe", "4dmServer.exe") + $assets + $ffmpegFiles)) {
            [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $zip, (Join-Path $destination $file), $file, 'Fastest')
        }
    } finally {
        $zip.Dispose()
    }
    Move-Item -LiteralPath $temp -Destination $archive -Force
    if ($Installer) {
        $compiler = (Get-Command makensis.exe -ErrorAction Stop).Source
        $version = ((Get-Content Cargo.toml | Select-String '^version = "([0-9.]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value)
        & $compiler /V2 /INPUTCHARSET UTF8 "/DSOURCE=$destination" "/DVERSION=$version" "$PSScriptRoot/installer/windows.nsi"
        if ($LASTEXITCODE -ne 0) { throw "NSIS packaging failed." }
    }
    Write-Host "Built 4dm and 4dmServer in $OutputDirectory"
} finally {
    $env:FOURDM_SERVER_ADDR = $previous
    Pop-Location
}
