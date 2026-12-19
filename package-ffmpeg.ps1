# Fetch missing archives once. Only emit the names to add to the release ZIP.
[CmdletBinding()]
param(
    [Parameter(Mandatory, Position = 0)]
    [ValidateNotNullOrEmpty()]
    [string] $Destination
)
$ErrorActionPreference = "Stop"
$vendor = Join-Path $PSScriptRoot "native-screen/vendor"
$archive = Join-Path $vendor "ffmpeg-9.1-essentials_build.7z"
$tar = Join-Path $env:SystemRoot "System32/tar.exe"

function Assert-FfmpegHash([string] $File, [string] $Sha256) {
    if ((Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash -ne $Sha256) {
        throw "FFmpeg SHA-256 mismatch: $File"
    }
}

function Get-VerifiedFfmpegFile([string] $File, [string] $Sha256, [string[]] $Urls) {
    if (Test-Path -LiteralPath $File -PathType Leaf) {
        Assert-FfmpegHash $File $Sha256
        return
    }
    $temporary = "$File.$([guid]::NewGuid().ToString('N')).part"
    try {
        foreach ($url in $Urls) {
            Write-Host "Downloading $url"
            & "$env:SystemRoot/System32/curl.exe" --fail --silent --show-error --location --proto '=https' --proto-redir '=https' --retry 2 --connect-timeout 15 --max-time 600 --output $temporary $url
            if ($LASTEXITCODE -ne 0) { continue }
            Assert-FfmpegHash $temporary $Sha256
            [System.IO.File]::Move($temporary, $File)
            return
        }
        throw "Download failed. See native-screen/README.md for offline setup."
    } finally {
        [System.IO.File]::Delete($temporary)
    }
}

Get-VerifiedFfmpegFile $archive "835b9a733445ba7a56a37a26cf7bde84e2f3ce7da2a8ec984276bb2abb1b922c" @(
    "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.7z",
    "https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-essentials_build.7z"
)
$files = [ordered]@{
    "LICENSE" = "8ceb4b9ee5adedde47b31e975c1d90c73ad27b6b165a1dcd80c7c545eb65b903"
    "README.txt" = "693a04eb542211fceb84169b073578311c0fed751d716ff90806e0818c71e780"
    "ffmpeg-9.1.tar.xz" = "1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433"
    "ffmpeg-9.1.tar.xz.asc" = "8c0bf6017492434e11766c6cc841b30e4a6b31e896eaf813de0acd05757fd50e"
}
foreach ($file in $files.Keys) {
    if ($file -eq "ffmpeg-9.1.tar.xz") {
        Get-VerifiedFfmpegFile (Join-Path $vendor $file) $files[$file] @("https://ffmpeg.org/releases/$file")
    } else {
        Assert-FfmpegHash (Join-Path $vendor $file) $files[$file]
    }
}

# Restrict extraction to one known member. Do not package ffplay, ffprobe,
# unrelated local DLLs, or files left behind by a previous build.
$exe = "ffmpeg/bin/ffmpeg.exe"
$exeHash = "ed8f66cb877087a96f5bbb40a2944f0e764f2ad8870d5cb647360d912e62bc07"
$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
$binary = Join-Path $output $exe
[void][System.IO.Directory]::CreateDirectory([System.IO.Path]::GetDirectoryName($binary))
if (!(Test-Path -LiteralPath $binary -PathType Leaf) -or (Get-FileHash -LiteralPath $binary).Hash -ne $exeHash) {
    $stage = Join-Path ([System.IO.Path]::GetTempPath()) ("echo-ffmpeg-" + [guid]::NewGuid().ToString("N"))
    $member = "ffmpeg-9.1-essentials_build/bin/ffmpeg.exe"
    $extracted = Join-Path $stage "ffmpeg.exe"
    [void][System.IO.Directory]::CreateDirectory($stage)
    try {
        & $tar -xf $archive -C $stage --strip-components 2 $member
        if ($LASTEXITCODE -ne 0) { throw "Failed to unpack FFmpeg with Windows tar.exe (libarchive)." }
        Assert-FfmpegHash $extracted $exeHash
        Copy-Item -LiteralPath $extracted -Destination $binary -Force
    } finally {
        [System.IO.File]::Delete($extracted)
        [System.IO.Directory]::Delete($stage, $false)
    }
}
Assert-FfmpegHash $binary $exeHash
$paths = @($exe)
foreach ($name in (@($files.Keys) + @("configure-flags.txt", "SOURCES.md"))) {
    $path = "ffmpeg/$name"
    Copy-Item -LiteralPath (Join-Path $vendor $name) -Destination (Join-Path $output $path) -Force
    $paths += $path
}
$paths
