# FFmpeg 9.1 for Windows x64

Echo launches the unmodified standalone FFmpeg executable as a separate process.
Copyright © 2000–2026 the FFmpeg developers. This static Essentials build is
licensed under the GNU General Public License, version 3. See [LICENSE](LICENSE)
for the full terms, including the disclaimer of warranty.

## Binary

- [Gyan Doshi's Windows releases](https://www.gyan.dev/ffmpeg/builds/) and [9.1 archive](https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.7z)
- [Archive SHA-256 published by Gyan](https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-essentials_build.7z.sha256) `835b9a733445ba7a56a37a26cf7bde84e2f3ce7da2a8ec984276bb2abb1b922c`
- Extracted `bin/ffmpeg.exe` SHA-256 `ed8f66cb877087a96f5bbb40a2944f0e764f2ad8870d5cb647360d912e62bc07`
- The publisher's [README](README.txt) lists enabled libraries and components.
  [Configure flags](configure-flags.txt) are from `ffmpeg.exe -buildconf`.

## Source code

The packaging script downloads the [FFmpeg 9.1 upstream source](https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz).
The Windows package includes that archive and its
[detached signature](ffmpeg-9.1.tar.xz.asc) for offline use.
Extract with `tar.exe -xf ffmpeg-9.1.tar.xz` and see `INSTALL.md` inside.

- [Publisher's FFmpeg revision 74e4393595](https://github.com/FFmpeg/FFmpeg/commit/74e4393595)
- [Source mirror at ffmpeg.org](https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz) SHA-256 `1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433`
- [FFmpeg release signing key](https://ffmpeg.org/ffmpeg-devel.asc) fingerprint `FCF9 86EA 15E6 E293 A564 4F10 B432 2F04 D676 58D8`

## Redistribution

The upstream tarball covers FFmpeg itself. It excludes the external libraries
in this static build, including [x264](https://code.videolan.org/videolan/x264),
and the publisher's build scripts. Before redistributing the binary, obtain
those matching sources and scripts from the build publisher and make the
complete Corresponding Source available under section 6 of [GPLv3](LICENSE).
When distributing by download, provide equivalent access at no extra charge
and clear instructions alongside the download. See the publisher's
[contact page](https://www.gyan.dev/ffmpeg/builds/#contact) and
[FFmpeg licensing notes](https://ffmpeg.org/legal.html).
