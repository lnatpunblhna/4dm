# 4dm

[![最新版本](https://img.shields.io/github/v/release/lnatpunblhna/4dm?label=release)](https://github.com/lnatpunblhna/4dm/releases/latest)
[![构建与测试](https://github.com/lnatpunblhna/4dm/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/lnatpunblhna/4dm/actions/workflows/ci.yml)
[![MIT License](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

**4dm 是一款可自行部署的开源社区聊天应用。** 通过 Windows、macOS 桌面客户端或浏览器，你可以和朋友按频道聊天、组队语音和共享屏幕。

[官网与固定版下载](https://lnatpunblhna.github.io/4dm/) · [全部下载](#下载) · [快速开始](#快速开始) · [使用指南](docs/guide.md) · [部署文档](server/docs/backend.md#运行与部署) · [反馈问题](https://github.com/lnatpunblhna/4dm/issues)

<img src="docs/images/web-chat.png" width="720" alt="4dm 网页版，左侧为社区与频道，中间为带讨论串和附件的聊天记录，右侧为在线成员">

## 主要功能

- **社区聊天**　文字频道、好友私信、讨论串、文件分享、跨社区搜索和未读收件箱。
- **语音与共享**　多人语音、好友通话和屏幕共享。桌面端支持本地 AI 降噪、变音、按住说话和自定义快捷键，Windows 还提供游戏浮窗，网页端支持视频通话。
- **社区管理**　自定义邀请码或分享邀请链接，按身份组分配社区改名、管理频道、更换邀请码和发言等权限。
- **自行部署**　Rust 服务端内置网页版，使用 SQLite 保存数据，支持 Docker 部署和在线备份。

**Windows、macOS 和网页版可以加入同一语音频道，也能互拨好友语音。** 请同步更新服务端和桌面端，并刷新网页。所有通话都通过 4dm 服务端中继，无需开启直连或另装 TURN。跨端仅传输麦克风声音，详见[语音与共享](docs/guide.md#语音与共享)。

## 下载

| 下载 | 适用场景 |
| --- | --- |
| [Windows x64 通用安装包][setup] | 可自选安装目录和服务器地址 |
| macOS 预览版 · [Apple Silicon][mac-arm] / [Intel][mac-intel] | macOS 14 及以上，使用临时签名，未经 Apple 公证，系统可能阻止打开 |
| [Windows x64 固定地址安装包][fixed] | 仅连接 `tls://39.108.94.28:47830` |
| [Windows x64 便携包][portable] | 免安装，含客户端、服务端和网页版 |
| [Windows x64 网页服务端][web] | 在 Windows 上托管网页版，无需桌面客户端 |
| [Linux amd64 容器镜像][linux] | 使用 Docker 离线部署，详见[导入说明](server/docs/backend.md#容器部署) |

[更新日志与全部下载](https://github.com/lnatpunblhna/4dm/releases) · [SHA-256 校验值][checksums]

## 快速开始

### 加入已有社区

向朋友索取服务器地址和社区邀请码。用通用版连接该服务器，注册或登录后，点左侧的「+」→「加入社区」，粘贴邀请码。双击语音频道即可加入通话，首次加入默认关麦。之后会记住开关麦和接收声音的选择。关麦时按住 `F8` 说话，开麦时按住 `F9` 临时静音。在「设置 → 快捷键」中可绑定键盘或鼠标侧键、开启后台快捷键，也可分别调整按住说话的开麦和关麦延迟。

### 在 Windows 本机试用

解压[便携包][portable]，双击 `Start-Web.cmd` 并保持窗口运行。打开 [本机网页版](http://127.0.0.1:8787/)，注册账号并创建社区。也可以运行同目录下的 `4dm.exe`，连接 `127.0.0.1:47832`。

### 用 Docker Compose 部署

在安装了 Git 和 Docker Compose 的主机上运行以下命令。

```sh
git clone https://github.com/lnatpunblhna/4dm.git
cd 4dm
docker compose up -d --build
```

启动后在主机上打开 [本机网页版](http://127.0.0.1:8787/)，或用 Windows 客户端连接 `127.0.0.1:47830`。

> 两种启动方式默认都只允许本机访问。对外开放前，请为[网页版配置 HTTPS](server/docs/backend.md#网页入口)，为 [Windows 客户端配置 TLS](server/docs/backend.md#tls-与账号管理)，并检查注册权限。

## 文档与贡献

- [使用指南](docs/guide.md) · 账号、语音降噪、屏幕共享和常见问题
- [服务端文档](server/docs/backend.md#运行与部署) · 网络配置、[备份与恢复](server/docs/backend.md#备份与恢复)和协议接口
- [扩展指南](extensions/README.md) · 聊天命令、游戏浮窗和 Python 机器人
- [贡献指南](CONTRIBUTING.md) · 报告问题、构建、测试和提交代码

## 许可证

项目原创代码采用 [MIT 许可证](LICENSE)。第三方许可见 [Lucide 图标](LICENSE-LUCIDE)和[音频组件](native-audio/LICENSE-AUDIO)。屏幕共享按需下载的 FFmpeg 使用其自身的许可证。

[setup]: https://github.com/lnatpunblhna/4dm/releases/latest/download/4dm-Setup-x64.exe
[mac-arm]: https://github.com/lnatpunblhna/4dm/releases/latest/download/4dm-macOS-arm64.dmg
[mac-intel]: https://github.com/lnatpunblhna/4dm/releases/latest/download/4dm-macOS-x64.dmg
[fixed]: https://lnatpunblhna.github.io/4dm/#download
[portable]: https://github.com/lnatpunblhna/4dm/releases/latest/download/4dm-Windows-x64.zip
[web]: https://github.com/lnatpunblhna/4dm/releases/latest/download/4dm-Windows-x64-Web.zip
[linux]: https://github.com/lnatpunblhna/4dm/releases/latest/download/4dm-server-linux-amd64.tar.gz
[checksums]: https://github.com/lnatpunblhna/4dm/releases/latest/download/SHA256SUMS.txt
