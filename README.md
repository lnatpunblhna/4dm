# 4dm 社区 0.7.1

4dm 是使用 [GPUI Kit](https://github.com/longbridge/gpui-kit) 编写的 Windows x64 语音聊天客户端，配套独立 Rust 服务端。登录、社区、消息、语音和屏幕共享都在原生窗口内完成。无需安装浏览器、WebView 或 Node.js。

**当前适用于本机、可信局域网和受控加密隧道。** 账号和信令连接尚未启用 TLS，服务端默认只监听本机。请勿直接暴露到公网。

![六个客户端加入同一语音频道](docs/images/native-call.png)

## 快速构建

Windows x64 需要 Git、Rust stable MSVC、Visual Studio C++ 构建工具及 Windows SDK。打开 PowerShell，运行以下命令。首次构建需要联网获取 Rust 依赖和 FFmpeg。

```powershell
git clone https://github.com/lnatpunblhna/4dm.git
cd 4dm
.\build.ps1
cd dist
Start-Process .\4dmServer.exe
.\4dm.exe
```

启动后在客户端输入 `127.0.0.1:47830`。如需预填地址或生成优化版本，参见[构建选项](#构建选项)。只部署服务端可按[服务端说明](server/docs/backend.md)在 Linux 或 Windows 上独立编译。

## 在本机开始

1. 解压整个 Windows 包，启动 `4dmServer.exe` 并保持运行。它默认只监听 `127.0.0.1:47830`，在工作目录创建 `4dm.sqlite3`。
2. 打开 `4dm.exe`，填写或确认 `127.0.0.1:47830`，点击「连接服务器」。点击「注册账号」，使用 8 至 128 字符的独立密码。
3. 点击「创建社区」。系统自动添加文字和语音频道。要邀请朋友，点击社区名旁的邀请图标，复制邀请码。另一位用户连接同一服务器，注册自己的账号，在「加入社区」中粘贴邀请码。
4. 点选语音频道并加入。麦克风默认关闭，点击麦克风图标开始说话，首次使用跟随系统默认输入。耳机按钮控制远端声音。切换文字频道仍能通话，左下角可以返回通话或挂断。
5. 点击「共享屏幕」，选择画质，确认「开始共享主屏幕」。共享范围包括主屏上的其他窗口和通知。系统声音默认关闭，开启后包括默认播放设备上的通知和通话声。点击「停止共享」或离开通话即停止采集。

首次使用且没有保存地址时会显示地址确认页面。验证成功后，客户端保存地址至 `%APPDATA%\4dm\server.txt`。之后会自动验证已保存的地址，其优先级高于编译预填值。可在登录页选择「更换服务器」。地址格式为 IP 或域名加端口，无需 URL 前缀。

### 从旧版升级

客户端优先从 `%APPDATA%\4dm` 读取地址、音频配置和插件。对应文件或插件目录不存在时，会沿用 `%APPDATA%\EchoRoom` 下的旧配置。新设置写入 `4dm` 目录。

升级服务端前先停服并备份数据库。未指定 `--db` 时，服务端优先打开工作目录内的 `4dm.sqlite3`，仅有旧库 `echo.sqlite3` 时继续使用旧库。更换工作目录时，用 `--db` 指定原数据库路径。

建议先升级服务端，再升级客户端。0.7.1 服务端首次打开旧库时，会将历史消息标为已读。客户端连接 0.7.0 服务端时会隐藏需要新版接口的功能。

## 频道聊天与私信

![原生聊天窗口中的未读计数、引用回复和已编辑标记](docs/images/chat.png)

- 点击消息右侧的回复箭头引用原文，点击引用预览跳到原消息。点「…」可以复制文字、编辑自己的消息或删除有权删除的消息。引用预览会跟随原文更新。
- 按 `Ctrl+F` 搜索当前对话的正文、发送者或文件名。点击结果旁的定位图标，查看高亮消息及其前后各至多 10 条消息。按 `Esc` 依次关闭弹窗、取消待发引用或返回最新消息。
- 红色数字表示未读数。窗口在前台、聊天区可见且滚动到最新消息时，客户端会同步已读位置。查看历史、搜索或收起通话聊天栏时保留未读。
- 切换频道或私信后，铅笔图标提示有文字草稿。草稿只在本次登录期间保存在内存中，附件和待发引用不会随草稿保存。

## 语音与音频

在左下角点击耳机图标，或在「设置与扩展」中打开「语音与音频」。通话中也可点底部齿轮。修改会立即生效。

- 点击「输入设备」或「输出设备」选择麦克风、耳机或扬声器，也可跟随系统默认设备。插拔后可点「刷新设备」。指定耳机离线时暂停播放，恢复连接后自动重试。指定麦克风断开后保持静音，需要手动再次开麦。
- 拖动滑块将麦克风增益、播放总音量、远端共享声音调整到 0% 至 200%。100% 为原始音量，过度放大可能造成失真。降噪、回声消除和自动增益可分别开关。
- 选择通话成员卡片右上角的扬声器，可单独调整该成员的语音与共享声音。此项仅在本次通话内有效，调至 0% 即本地静音。
- 设备、音量、麦克风处理和共享画质保存在 `%APPDATA%\4dm\audio.json`。音频设置页提供「恢复默认」。麦克风和系统声音采集每次都需主动开启。
- 通话中，4dm 窗口在前台且没有打开弹窗时，按 `Ctrl+Shift+M` 切换麦克风，按 `Ctrl+Shift+D` 切换接收声音。

![输入输出设备、音量和麦克风处理设置](docs/images/audio.png)

## 局域网使用

**仅在可信网络或受控加密隧道内使用。** 当前账号、密码、聊天、文件和 WebRTC 信令通过明文 TCP 传送，注册开放。请勿复用重要密码或把服务端直接暴露到公网。服务端使用 Argon2 存储密码哈希。消息和文件在 SQLite 中可读，请妥善保管数据库。

要让其他设备连接，先退出默认服务端，再在解压目录打开 PowerShell，指定实际的局域网地址和数据库位置。

```powershell
.\4dmServer.exe 192.168.1.8:47830 --db .\4dm.sqlite3
```

朋友的客户端填写同一地址。允许受信网络的客户端连接服务器 TCP 端口，同时允许 4dm 客户端之间的 UDP 通信。通话使用 IPv4 直连的 WebRTC DataChannel，语音频道与临时房间均无固定人数上限。每对成员各建一条连接，实际人数取决于网速和设备性能。同时只允许一人共享屏幕，发送端上行带宽随观看人数增长。没有 STUN、TURN 或 SFU，跨 NAT 时可能能登录却无法通话。按 Ctrl+C 停服，重启后需要重新加入语音。部署、备份和接口详见[服务端说明](server/docs/backend.md)。

## 功能与范围

| 版本 | 在客户端中可用的功能 |
| --- | --- |
| 0.3 | 账号注册和登录、社区、邀请码、文字与语音频道、持久化消息和历史翻页 |
| 0.4 | [原生 WebRTC](native-rtc/README.md)、[48 kHz Opus 语音](native-audio/README.md)、说话指示、降噪、回声消除和自动增益 |
| 0.5 | [主屏幕共享](native-screen/README.md)、独立系统声音、放大查看、H.264 硬件编码和 JPEG 兼容模式 |
| 0.6 | 好友申请、私信、单个最大 8 MiB 的附件、所有者与管理员权限、成员管理和邀请码轮换 |
| 0.7 | [本地命令插件、机器人 SDK 与游戏浮窗](extensions/README.md) |
| 0.7.1 | 未读计数、引用回复、编辑、搜索定位、会话草稿和通话快捷键 |

**共享画质**　Windows 包内置 FFmpeg 9.1，完整解压即可使用 H.264，请保留与 `4dm.exe` 同级的 `ffmpeg` 目录。可用 `FOURDM_FFMPEG` 指定其他受信任的可执行文件绝对路径。需要兼容旧客户端或无法启动 H.264 时会回退到 Win32 GDI 与 JPEG，最高约 720p 10 FPS。编码依次尝试 NVIDIA NVENC、Intel QSV、AMD AMF、CPU x264。目标为 720p30、1080p60 或 4K30，实际效果取决于设备和带宽。普通预览按最高 720p 解码，放大后可查看更高分辨率。

**扩展**　在聊天框试试 `/help`、`/roll 20` 或 `/ready`。可将 [team.json](extensions/examples/team.json) 放进 `%APPDATA%\4dm\plugins` 并重启。运行[独立机器人示例](extensions/examples/fourdm_bot.py)需要 Python 3.10 以上。开启浮窗后，Ctrl+Alt+O 切换显隐，Ctrl+Alt+P 切换位置。适合窗口化和无边框游戏。浮窗显示当前会话的最近四条消息，可能包含私信，共享前请注意隐藏。

**旧版兼容**　运行 `4dm.exe --classic` 可进入 0.2 临时语音房间和本地演示。临时房间码与社区邀请码不通用。临时房间超过四人时请确保所有客户端和服务端均更新到本次构建。上表功能均指默认社区模式。

## 构建选项

Windows x64 需要 Rust stable MSVC、Visual Studio C++ 构建工具和 Windows SDK。在项目根目录使用 PowerShell 执行。重新打包前请退出目标目录中正在运行的程序，或另选输出目录。

```powershell
# 默认由用户首次输入地址，输出到 dist
.\build.ps1

# 编译时预填，可在首次连接前编辑
.\build.ps1 -ServerAddress "192.168.1.8:47830" -OutputDirectory dist-custom

# 优化构建
.\build.ps1 -Release
```

也可在编译前设置环境变量 `FOURDM_SERVER_ADDR`。脚本生成客户端、服务端和 `4dm-Windows-x64.zip`，收录程序、文档、示例、许可文件和内置 FFmpeg，不打包数据库或个人配置。首次打包会用 Windows 自带的 curl.exe 下载指定版本的压缩包，校验 SHA-256 后再用 tar.exe 解压，后续打包复用本地缓存。离线准备步骤见[屏幕共享说明](native-screen/README.md)。

只需要运行源码时可分别在两个终端使用 `cargo run --locked -p fourdm-server` 和 `cargo run --locked -p fourdm`。直接运行不会下载 FFmpeg。找不到可用的 H.264 编解码器时，客户端使用 JPEG 兼容模式。

## 测试

```powershell
cargo test --workspace --locked
cargo test --manifest-path native-audio/Cargo.toml --locked
cargo test --manifest-path native-rtc/Cargo.toml --locked -- --include-ignored --nocapture
./native-screen/test-package.ps1
```

主工作区的通话测试使用内存数据库、两个本机 WebRTC 端点和合成 JPEG，验证信令、接收解码和离开通话。独立媒体测试使用合成音频和画面。屏幕模块的附加 H.264 测试需要支持 lavfi、testsrc2 和 libx264 的 FFmpeg。独立运行 `cargo test -p fourdm-extensions --locked -- --include-ignored` 还会短暂打开浮窗并测试快捷键。

## 许可证

本项目原创代码采用 [MIT 许可证](LICENSE)。图标和音频组件的许可声明见 [LICENSE-LUCIDE](LICENSE-LUCIDE) 和 [LICENSE-AUDIO](native-audio/LICENSE-AUDIO)。

FFmpeg 以独立进程运行，使用其自身的许可。Git 仓库不包含 FFmpeg 可执行文件。打包生成的 Windows ZIP 会包含 GPLv3 版本的 FFmpeg，附带的上游源码不包含全部静态链接库及构建脚本。对外分发该 ZIP 前请核对 `ffmpeg/SOURCES.md` 并补齐对应源码。
