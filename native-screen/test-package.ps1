# Exercise the same executable-relative lookup as 4dm. Never use a desktop input.
[CmdletBinding()]
param()
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$output = Join-Path $root ".build/ffmpeg-smoke"
$originalPath = $env:Path
$override = $env:FOURDM_FFMPEG
$oldOverride = $env:ECHO_FFMPEG
try {
    $cargo = (Get-Command cargo -ErrorAction SilentlyContinue).Source
    if (!$cargo) { $cargo = "$HOME/.cargo/bin/cargo.exe" }
    $build = & $cargo test --manifest-path "$PSScriptRoot/Cargo.toml" --locked --no-run --message-format=json
    if ($LASTEXITCODE -ne 0) { throw "Could not build the screen-sharing test binary." }
    $tests = $build | ForEach-Object { ConvertFrom-Json $_ } |
        Where-Object { $_.target.name -eq 'fourdm_screen' -and $_.profile.test -and $_.executable }
    if (@($tests).Count -ne 1) { throw "Expected one screen-sharing test binary." }

    $env:Path = "$env:SystemRoot/System32;$env:SystemRoot"
    $env:FOURDM_FFMPEG = $null
    $env:ECHO_FFMPEG = $null
    if (Get-Command ffmpeg.exe -ErrorAction SilentlyContinue) { throw "Unexpected FFmpeg on test PATH." }
    $files = @(& "$root/package-ffmpeg.ps1" -Destination $output)
    if ($files -notcontains 'ffmpeg/bin/ffmpeg.exe') { throw "FFmpeg missing from package list." }
    foreach ($file in $files) {
        if (!(Test-Path -LiteralPath (Join-Path $output $file) -PathType Leaf)) { throw "Missing $file" }
    }
    $testExe = Join-Path $output "screen-test.exe"
    Copy-Item -LiteralPath $tests.executable -Destination $testExe -Force
    & $testExe --include-ignored --nocapture
    if ($LASTEXITCODE -ne 0) { throw "Packaged FFmpeg tests failed." }
} finally {
    $env:Path = $originalPath
    $env:FOURDM_FFMPEG = $override
    $env:ECHO_FFMPEG = $oldOverride
}
