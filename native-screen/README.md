# 4dm Windows 屏幕共享

调用 `Capture::start` 或 `Capture::fallback` 会开始采集整个主显示器。仅在用户同意共享后调用，停止共享时释放 `Capture`。画面可能包含通知和其他窗口。模块仅提供视频，语音由通话层传输。

## 两种传输模式

- H.264 使用随包的 FFmpeg 进程，支持 `Capture::with_bitrate(height, fps, tier)`，tier 为 0、1、2（省流、标准、高清）。每位观看者的目标码率单位为 Mbps。720p30 为 1.5/3/4.5，720p60 和 1080p30 为 2.5/4.5/6.5 与 2.5/4.5/7，1080p60 为 4/7/12，2160p30 为 8/14/20。`Capture::start` 选择标准档。按 NVIDIA NVENC、Intel QSV、AMD AMF、CPU libx264 的顺序尝试编码。解码先尝试硬件加速，失败后使用 CPU。实际帧率受设备和网络影响。
- JPEG 兼容模式通过 Rust 调用 Win32 GDI，画面最大为 1280 × 720，最高约 10 fps。无需额外程序。若有接收方的 `h264_available()` 返回 `false`，通话层应调用 `Capture::fallback()`。编码器都不可用时也会切换到该模式。

每次 `Capture::poll()` 最多返回一个 2 MiB 以内的 H.264 Annex B 访问单元或一张完整 JPEG 图片。通话层应保留包边界，按序传入 `Decoder::push`。H.264 每秒请求关键帧，接收方中途加入时需等待下一组解码参数。默认预览为 720p，可用 `Decoder::with_height` 指定 720、1080 或 2160。

## 内置 FFmpeg

完整解压 Windows x64 发布包后，保留 `4dm.exe` 旁的 `ffmpeg` 目录即可。客户端使用其中的 `ffmpeg/bin/ffmpeg.exe`，无需联网下载、单独安装或修改 PATH。

调试时可用 `FOURDM_FFMPEG` 指定受信任的 `ffmpeg.exe` 绝对路径。该变量会覆盖内置版本，设置错误会使 H.264 不可用。未指定时依次查找客户端目录中的 `ffmpeg/bin/ffmpeg.exe`、`ffmpeg.exe` 和 PATH 中的绝对路径。

## 构建与再分发

首次运行打包脚本时，Windows 自带的 `curl.exe` 会将两个压缩包下载到 `native-screen/vendor`。脚本校验 SHA-256 后用系统自带的 `tar.exe` 提取指定程序，后续运行会重新校验并复用本地文件。Git 仓库只跟踪许可、校验信息、签名和说明。从仓库根目录运行 `./package-ffmpeg.ps1 -Destination target/debug` 即可让本地调试版使用相同的程序。

离线打包时，请先缓存 Cargo 依赖，并将 [Gyan Windows x64 Essentials](https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.7z) 和 [FFmpeg 官方源码](https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz) 分别以 `ffmpeg-9.1-essentials_build.7z` 和 `ffmpeg-9.1.tar.xz` 保存到 `native-screen/vendor`。如果校验失败，脚本会停止，请核对下载来源和版本。

该独立 FFmpeg 程序采用 GPL v3。发布包 `ffmpeg` 目录包含 `LICENSE`、原版 `README.txt`、编译选项、上游源码及其签名。请参阅 `SOURCES.md` 中列出的来源和校验值。上游源码包只覆盖 FFmpeg 本身。对外再分发前还需向构建发布者取得该版本静态链接的第三方库源码和对应构建脚本，按 [GPL v3 第 6 节](https://gcc.gnu.org/onlinedocs/libstdc++/manual/appendix_gpl.html) 提供完整对应源码。

## 验证

在仓库根目录执行以下命令。第二条会把测试程序和内置 FFmpeg 放入 `.build/ffmpeg-smoke`，清除进程内的覆盖路径并限制 PATH，再用 lavfi 合成画面测试硬件和 CPU 编解码。两组测试均不读取桌面。

```powershell
cargo test --manifest-path native-screen/Cargo.toml --locked
./native-screen/test-package.ps1
```
