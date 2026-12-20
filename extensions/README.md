# 4dm 扩展

## 聊天命令

在输入框中发送 `/roll 20` 掷骰，`/pick 苹果 梨` 随机选择，`/ready` 表示准备完毕，`/shrug 文字` 附加摊手表情。命令在发送者机器上转换成普通消息。未识别的命令原样发送给频道，例如机器人的 `/ping`。输入 `//roll` 可发送字面文本 `/roll`。

将 examples/team.json 复制到 `%APPDATA%\4dm\plugins\team.json` 并重新启动客户端。发送 `/team 3 桌游`，频道会收到「组队还差 3 人，一起玩 桌游 吗？」。

每个 UTF-8 JSON 文件声明一条命令。修改后重启 4dm 即可加载。

| 字段 | 含义 |
| --- | --- |
| command | 唯一命令名，不带斜杠。1 至 32 个小写英文字母、数字、短横线或下划线 |
| description | 最多 64 字的单行帮助说明 |
| min_args | 可选，0 至 9，默认 0。参数按空白字符分隔 |
| templates | 1 至 64 个候选模板，每次随机选一个，支持 `{args}` 全部参数及 `{1}` 到 `{9}` 单个参数 |
| disabled | 设为 true 禁用 |

最多启用 64 个插件，单文件上限 32 KiB。模板展开仅执行一次，结果不超 2048 字节。插件没有联网、执行脚本或访问其他数据的接口。命令发生冲突或格式不合法时，请检查配置文件并修正。

## 游戏浮窗

开启后，主显示器右上角显示当前语音房间、人数、麦克风与接收状态，以及按发言、共享优先排列的最多四人。通话中 Ctrl+Alt+M 关麦，Ctrl+Alt+D 切换接收声音。空闲时默认不显示消息，可在设置中允许预览当前会话的最近四条消息（包括私信）。浏览历史、搜索或筛选消息时，浮窗隐藏消息内容。Ctrl+Alt+O 隐藏或显示，Ctrl+Alt+P 顺时针切换四角。各组快捷键分别注册，被其他应用占用时仍可使用「设置与扩展」中的「显隐」和「移动」按钮。关闭浮窗后解除已注册的快捷键。

适用于 Windows 窗口化和无边框游戏，独占全屏可能遮挡浮窗。浮窗不接收鼠标点击，不注入其他进程。共享屏幕或直播前请隐藏敏感消息，不能保证所有录屏软件都会排除浮窗。

## 机器人

examples/fourdm_bot.py 包含可导入的 FourDmBot 客户端和示例机器人。需要 Python 3.10 或更高版本，仅用标准库。使用独立普通账号并按需授予社区权限。地址支持 `tls://chat.example.com:47830`，使用私有 CA 时设置 `FOURDM_CA_FILE`。普通地址使用明文 TCP，仅限可信网络或加密隧道。勿使用其他服务的密码。

首次注册机器人的独立账号，按提示输入密码和社区邀请码。进入 examples 目录执行

```powershell
python fourdm_bot.py --address 127.0.0.1:47830 --name 4dmBot --register --join
```

工具会列出可访问的文字频道编号。将下例中的 1 换成目标频道编号，后续启动省略注册参数。

```powershell
python fourdm_bot.py --address 127.0.0.1:47830 --name 4dmBot --channel 1
```

在该频道发送 `/ping` 或 `/bot`。机器人每秒读取新消息，忽略历史及自己的消息，按 Ctrl+C 注销并退出。可修改 reply 函数定义其他回复。无人值守时可通过环境变量 FOURDM_BOT_PASSWORD 提供密码，避免将密码写入源码或命令行参数。

### 接口

每个请求独立建立一次 TCP 连接。发送 ASCII 字节 ECH2 后紧跟操作字节 0x03，读取服务端返回的 ECH2，再发送 4 字节大端无符号长度和 UTF-8 JSON。响应使用同样的长度前缀。请求和响应各不超过 12 MiB。响应含 error 字段时 SDK 抛出 FourDmError。

| SDK 方法 | 服务操作 |
| --- | --- |
| login(name, password, register=False) | login 或 register，保存会话令牌和用户编号 |
| join(invite) | join_server，返回社区编号 |
| channels(server) | channels，列出频道 |
| messages(channel, after=0) | messages，返回最多 100 条，按编号升序 |
| watch(channel) | 迭代新消息，按编号去重 |
| send(channel, text) | send，返回新消息编号 |
| logout() | logout，撤销会话 |
| request(op, **fields) | 其他普通账号操作，自动带入令牌 |
