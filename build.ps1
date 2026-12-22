[CmdletBinding()]
param(
    [string] $ServerAddress = $env:FOURDM_SERVER_ADDR,
    [switch] $Release,
    [switch] $Installer,
    [switch] $WithoutFFmpeg,
    [switch] $WebOnly,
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
    if ($WebOnly) {
        if ($Installer) { throw "-Installer requires a desktop client build." }
        $buildArgs = @("build","-p","fourdm-server","--locked")
    }
    $profile = "debug"
    if ($Release) {
        $buildArgs += "--release"
        $profile = "release"
    }
    & $cargo @buildArgs
    if ($LASTEXITCODE -ne 0) { throw "Cargo build failed." }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
    New-Item -ItemType Directory -Path $OutputDirectory -Force | Out-Null
    $programs = @("4dmServer.exe")
    if (!$WebOnly) {
        Copy-Item -LiteralPath "$target/$profile/4dm.exe" -Destination "$OutputDirectory/4dm.exe" -Force
        $programs += "4dm.exe"
    }
    Copy-Item -LiteralPath "$target/$profile/4dm-server.exe" -Destination "$OutputDirectory/4dmServer.exe" -Force
    # Only ship the named files. An existing server may keep its database here.
    $assets = @(
        "Start-Web.cmd", "docs/images/web-chat.png", "docs/images/web-mobile.png", "docs/images/web-roles.png", "docs/images/web-login.png",
        "README.md", "docs/guide.md", "CONTRIBUTING.md",
        "LICENSE", "LICENSE-LUCIDE", "native-audio/LICENSE-AUDIO",
        "docs/images/inbox.png", "docs/images/thread.png", "docs/images/studio.png",
        "docs/images/native-call.png", "docs/images/audio.png", "docs/images/chat.png", "docs/images/direct-call.png", "docs/images/groups.png", "docs/images/quality.png",
        "server/docs/backend.md", "native-rtc/README.md", "native-screen/README.md",
        "native-audio/README.md", "extensions/README.md",
        "extensions/examples/team.json", "extensions/examples/fourdm_bot.py"
    )
    if ($WebOnly) {
        $assets = @("Start-Web.cmd","LICENSE","server/docs/backend.md","docs/images/web-login.png")
    }
    $destination = (Resolve-Path -LiteralPath $OutputDirectory).ProviderPath
    foreach ($file in $assets) {
        $path = Join-Path $destination $file
        [void][System.IO.Directory]::CreateDirectory([System.IO.Path]::GetDirectoryName($path))
        Copy-Item -LiteralPath $file -Destination $path -Force
    }
    # All desktop variants install the screen component on demand. Keep the
    # legacy -WithoutFFmpeg switch for callers expecting the -Lite filenames.
    $suffix = ""
    if ($WebOnly) {
        $suffix = "-Web"
    } elseif ($WithoutFFmpeg) {
        $suffix = "-Lite"
    }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = Join-Path $destination "4dm-Windows-x64$suffix.zip"
    $temp = "$archive.$PID.tmp"
    $zip = [System.IO.Compression.ZipFile]::Open($temp, 'Create')
    try {
        foreach ($file in ($programs + $assets)) {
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
        $defines = @("/DSOURCE=$destination", "/DVERSION=$version")
        if ($WithoutFFmpeg) { $defines += "/DLITE" }
        & $compiler /V2 /INPUTCHARSET UTF8 @defines "$PSScriptRoot/installer/windows.nsi"
        if ($LASTEXITCODE -ne 0) { throw "NSIS packaging failed." }
    }
    Write-Host "Built $archive"
} finally {
    $env:FOURDM_SERVER_ADDR = $previous
    Pop-Location
}
