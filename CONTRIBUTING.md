# 参与 4dm 开发

欢迎在 [Issues](https://github.com/lnatpunblhna/4dm/issues) 中报告问题或建议功能。遇到问题时，请写明版本、操作系统、客户端类型、复现步骤、预期和实际结果。分享截图或日志前，请遮盖密码、令牌、邀请码和私人消息。

## 本地运行

### 服务端与网页版

安装稳定版 Rust，在仓库根目录运行以下命令。网页已嵌入服务端，运行时无需 Node.js。

```sh
cargo run --locked -p fourdm-server -- 127.0.0.1:47830 --web 127.0.0.1:8787 --db ./dev.sqlite3
```

打开 [本机网页版](http://127.0.0.1:8787/)。使用独立的开发数据库，避免对真实社区数据运行测试。

### Windows 客户端

需要 Windows x64、Rust stable MSVC 工具链、Visual Studio C++ 构建工具和 Windows SDK。保留服务端窗口，在另一个 PowerShell 终端运行以下命令。

```powershell
cargo run --locked -p fourdm
```

客户端连接 `127.0.0.1:47830`。界面代码位于 `src/ui`，通话逻辑在 `src/call.rs`。组件文档见[音频处理](native-audio/README.md)、[屏幕共享](native-screen/README.md)、[WebRTC](native-rtc/README.md) 和[扩展](extensions/README.md)。

### macOS 客户端

在 macOS 14 或更新系统安装 Xcode（含 Swift 工具链）、稳定版 Rust 和 Python 3。用 `cargo run --locked -p fourdm` 调试，用以下命令打包。

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
bash build-macos.sh arm64
bash build-macos.sh x64
```

不传架构时默认构建本机版本。产物在 `dist-macos/`，文件名与更新器匹配。脚本会只读挂载生成的 DMG，核对应用架构、版本、隐私权限说明、签名和 Applications 快捷方式。脚本默认使用本地临时签名。可通过 `MACOS_SIGN_IDENTITY` 指定签名身份。公开分发前还需完成 Developer ID 签名及 Apple 公证。CI 的 macos 任务分别上传两种架构的 DMG 和校验文件。

## 测试

仅修改服务端时，可在 Linux 或 Windows 运行 `cargo test --locked -p fourdm-server`。完整工作区在 Windows 和 macOS 上检查。

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

音频、屏幕共享和 WebRTC 模块各自维护锁文件。修改这些模块时，单独运行对应的测试。

```powershell
cargo test --locked --manifest-path native-audio/Cargo.toml
cargo test --locked --manifest-path native-screen/Cargo.toml
cargo test --locked --manifest-path native-rtc/Cargo.toml
```

浏览器通话和容器重启测试见 [CI 工作流](https://github.com/lnatpunblhna/4dm/blob/main/.github/workflows/ci.yml)。音频自动化测试使用合成信号。涉及设备切换、蓝牙或回声消除时，请在提交说明中写明实测设备和仍需验证的场景。

## Windows 打包

在仓库根目录运行 PowerShell。生成安装包需要安装 NSIS 3，并将 `makensis.exe` 加入 PATH。

| 命令 | 输出 |
| --- | --- |
| `.\build.ps1 -Release` | 通用客户端、服务端和便携 ZIP，默认输出到 `dist` |
| `.\build.ps1 -Release -Installer` | 在上述文件之外生成 Windows 安装包 |
| `.\build.ps1 -Release -WebOnly -OutputDirectory dist-web` | 服务端和内置网页 |
| `.\release-windows.ps1` | 通用与固定 TLS 安装包、两个 ZIP 和校验文件，默认输出到新目录 `dist-release` |

`build.ps1 -ServerAddress "tls://chat.example.com:47830"` 预填可编辑的服务器地址，本机已保存的地址优先。要构建固定地址版，请参考 `release-windows.ps1` 中的 `FOURDM_FIXED_SETUP` 和 `-ServerAddress`。构建客户端无需下载 FFmpeg。

发布正式版本时使用 `v主版本.次版本.修订号` 标签。保留脚本生成的安装包文件名，并上传完整的 `SHA256SUMS.txt`。通用版和 macOS 版使用 GitHub Releases 更新。固定地址版只访问官网的 `updates/latest.json` 和 `downloads/v版本号/安装包名`，禁止重定向。所有版本均校验文件大小和 SHA-256。

官网源码在 `website/`。使用 Python 3.11 或更高版本运行 `python website/build.py dist-release dist-site`，用 `python -m http.server 8000 --bind 127.0.0.1 --directory dist-site` 预览。正式发布后，`website.yml` 从最新正式版获取固定安装包与校验文件，核验后一起部署到 Pages。也可在 Actions 手动重新部署。迁移到独立域名时需要同步调整 `src/update.rs` 中的官网地址，旧站保留更新入口供已有客户端升级。

## 提交更改

从 `main` 创建分支，尽量让每个 Pull Request 聚焦一个问题。说明改动原因、验证方式和结果。界面调整可附截图，涉及用户操作或配置变化时请同步更新相关文档。
