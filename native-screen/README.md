# 4dm 桌面屏幕共享

调用 `Capture::start` 或 `Capture::fallback` 会开始采集整个主显示器。仅在用户同意共享后调用，停止共享时释放 `Capture`。画面可能包含通知和其他窗口。模块仅提供视频，语音由通话层传输。

macOS 14 及以上通过 ScreenCaptureKit 采集主显示器，使用 JPEG 兼容模式，最高 1280 × 720、10 fps。系统录屏权限由用户授权。Mac 客户端不启动外部编码器，也不采集系统声音。

## Windows 传输模式

- H.264 使用按需下载的 FFmpeg 进程，支持 `Capture::with_bitrate(height, fps, tier)`，tier 为 0、1、2（省流、标准、高清）。每位观看者的目标码率单位为 Mbps。720p30 为 1.5/3/4.5，720p60 和 1080p30 为 2.5/4.5/6.5 与 2.5/4.5/7，1080p60 为 4/7/12，2160p30 为 8/14/20。`Capture::start` 选择标准档。按 NVIDIA NVENC、Intel QSV、AMD AMF、CPU libx264 的顺序尝试编码。解码先尝试硬件加速，失败后使用 CPU。实际帧率受设备和网络影响。
- JPEG 兼容模式通过 Rust 调用 Win32 GDI，画面最大为 1280 × 720，最高约 10 fps。无需额外程序。若有接收方的 `h264_available()` 返回 `false`，通话层应调用 `Capture::fallback()`。编码器都不可用时也会切换到该模式。

每次 `Capture::poll()` 最多返回一个 2 MiB 以内的 H.264 Annex B 访问单元或一张完整 JPEG 图片。通话层应保留包边界，按序传入 `Decoder::push`。H.264 每秒请求关键帧，接收方中途加入时需等待下一组解码参数。默认预览为 720p，可用 `Decoder::with_height` 指定 720、1080 或 2160。

## 按需安装 FFmpeg

在客户端的「设置与扩展 → 屏幕共享」下载 FFmpeg 9.1。首次发起共享会进入同一页面，安装后需要再次确认共享范围。观看兼容模式的画面无需安装组件。

客户端通过 HTTPS 从 [Gyan Windows x64 Essentials](https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.7z) 或 Gyan 的备用地址下载，核对压缩包大小和 SHA-256 后，调用 Windows 自带的 `tar.exe` 仅提取 `ffmpeg.exe`。校验程序后安装至 `%LOCALAPPDATA%\4dm\components\ffmpeg-9.1`。安装时和下次启动时，客户端只使用校验通过的程序。

桌面客户端通过 `set_binary_resolver` 指定组件。只有独立使用该模块且未设置解析器时，才会检查 `FOURDM_FFMPEG`、程序目录和 PATH。`package-ffmpeg.ps1` 用于单独的编解码测试，客户端构建无需下载 FFmpeg。构建来源与许可见 [SOURCES.md](vendor/SOURCES.md)。

## 验证

在仓库根目录执行以下命令。第二条会把测试程序和测试用 FFmpeg 放入 `.build/ffmpeg-smoke`，清除进程内的覆盖路径并限制 PATH，再用 lavfi 合成画面测试硬件和 CPU 编解码。两组测试均不读取桌面。

```powershell
cargo test --manifest-path native-screen/Cargo.toml --locked
./native-screen/test-package.ps1
```
