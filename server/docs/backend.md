# 4dm 0.8.0 服务端与接口

## 社区身份组权限

`hello.role_groups` 为真时，`servers` 各项返回 `permissions`。未获查看权限时 `invite` 为 null。成员项包含可空的 `group` 和 `group_name`。所有者请求 `members` 还得到顶层 `groups` 数组，每项含 id、name 和 permissions。

权限按位组合，发言及编辑 1，上传 2，添加回应 4，加入语音 8，获取邀请码 16，置顶 32，删除他人消息 64，管理频道 128，轮换邀请码 256，移出无自定义组的普通成员 512。上传依赖发言，轮换依赖获取邀请码。普通成员默认 31，管理员及所有者为 1023。仅所有者可以改身份组或提升管理员。管理员可移除包括自定义组在内的普通成员。撤销语音权限时清除该社区相应会话。群组不影响好友通话和私信。

以下操作均需 owner 身份及 `server` 字段。使用 `save_group` 写入 `id`、`name` 和 `permissions`，创建时 id 为 0，返回保存后的 id。使用 `assign_group` 指定 `user` 与组 `id`，0 恢复默认。使用 `delete_group` 指定 `id`，原成员恢复普通成员权限。退出社区或被移出会清除组分配。隐藏邀请码无法撤销已知的旧码，如有需要请轮换。

一个 4dmServer 进程可以托管多个社区。账号、好友、社区、频道、消息和附件存入 SQLite。WebRTC 的在线成员与待取信令保存在内存里，重启服务后需要重新加入通话。

## 运行与部署

程序默认只监听本机 TCP `127.0.0.1:47830`。若未指定 `--db`，程序先查找当前工作目录中的 `4dm.sqlite3`，再查找旧版的 `echo.sqlite3`。两者都不存在时会创建 `4dm.sqlite3`。使用 Windows 便携包时，在解压目录打开 PowerShell 运行以下命令。

```powershell
.\4dmServer.exe
```

要在可信局域网内使用，可显式指定服务端电脑的网卡地址和数据库文件。请将示例 IP 替换成实际的局域网 IP。数据库父目录应存在且可写。

```powershell
.\4dmServer.exe 192.168.1.8:47830 --db .\4dm.sqlite3
```

同一网络的用户在客户端输入 `192.168.1.8:47830`。用 Ctrl+C 停止服务。服务端与客户端独立，服务器无需图形桌面。也可在项目根目录单独编译并在 Linux 上启动。

```sh
cargo build --release --locked -p fourdm-server
./target/release/4dm-server 127.0.0.1:47830 --db ./4dm.sqlite3
```

### TLS 与账号管理

服务端使用 `--tls-cert` 和 `--tls-key` 同时指定 PEM 证书链和未加密 PEM 私钥。证书链从服务端证书开始，后接中间证书。限制私钥的文件权限，证书续期后重启服务端。参数不完整或证书与密钥不匹配时启动失败。

```sh
./target/release/4dm-server 0.0.0.0:47830 --db ./4dm.sqlite3 --tls-cert ./fullchain.pem --tls-key ./privkey.pem --no-register
```

- 客户端填写 `tls://chat.example.com:47830`，使用证书覆盖的域名或 IP。客户端使用内置 WebPKI 根证书，可通过 `FOURDM_CA_FILE` 额外加载私有 CA 的 PEM 文件。验证失败时不会自动切换为明文。
- 普通地址使用明文 TCP，限本机、可信局域网或受控加密隧道。TLS 端口只允许 TLS 1.3，使用原生 TCP 协议，不能直接接到仅处理 HTTP 的反向代理。
- 默认允许账号注册。先在受控环境注册需要的账号，再用 `--no-register` 启动可禁止新增账号，已有账号仍可登录。社区邀请码只用于加入社区。服务端没有完善的防滥用和存储配额机制，请根据部署环境限制访问和请求频率。
- 密码使用 Argon2 存储，登录令牌仅保存摘要。TLS 保护传输链路，服务端仍可读取消息、头像和附件。
- 数据位置相对于**启动时的工作目录**。建议使用固定绝对路径。只启动一个服务端实例管理同一数据库，因为通话状态在本进程中。备份时先停服，保留数据库及同名 `-wal`、`-shm` 文件或使用 SQLite 在线备份接口。请限制文件访问并监控磁盘空间，当前没有自动附件清理。
- 普通模式使用 WebRTC IPv4 UDP 直连，允许旧版 ECH2 临时房间。TLS 模式通过同一端口转发 WebRTC 数据报，不支持旧版临时房间。转发采用 4dm 自有协议，未实现标准 TURN 或 SFU。

## TCP 请求格式## TCP 请求格式

每个请求新建一条 TCP 连接。TLS 模式先完成证书校验及 TLS 握手。发送 5 个字节 `45 43 48 32 03`，读取服务端返回的四个 ASCII 字节 `ECH2`。之后发送 4 字节无符号大端长度和对应字节数的 UTF-8 JSON。响应同样是 4 字节大端长度和一个 JSON 对象，随后服务端关闭本次连接。收发两端的 JSON 负载上限均为 12 MiB。应用应设置超时，循环读取完整帧，遇到提前断开或超长长度应中止处理。

以下本机明文示例仅依赖 Python 标准库，调用 `hello` 检查版本。

```python
import json
import socket
import struct

def packet(sock, n):
    result = bytearray()
    while len(result) < n:
        part = sock.recv(n - len(result))
        if not part:
            raise ConnectionError("响应提前结束")
        result.extend(part)
    return bytes(result)

def rpc(request):
    with socket.create_connection(("127.0.0.1", 47830), timeout=12) as s:
        s.sendall(b"ECH2\x03")
        if packet(s, 4) != b"ECH2":
            raise ValueError("协议不兼容")
        data = json.dumps(request, ensure_ascii=False).encode("utf-8")
        s.sendall(struct.pack(">I", len(data)) + data)
        size, = struct.unpack(">I", packet(s, 4))
        if not 1 <= size <= 12 * 1024 * 1024:
            raise ValueError("无效的响应长度")
        result = json.loads(packet(s, size))
        if "error" in result:
            raise RuntimeError(result["error"])
        return result

print(rpc({"op": "hello"}))
```

请求对象必须有 `op`，除 `hello`、`register` 和 `login` 外，还必须传对应用户的 `token`。所有 ID 为正整数。成功的列表响应统一为 `{"items":[...]}`，下表中用「列表」表示。标记为「成功」的响应为 `{"ok":true}`。业务错误为 `{"error":"原因"}`。切勿在日志、客户端脚本或示例源码中保存真实密码及令牌。

## 账号

| op | 其他请求字段 | 成功响应 |
|---|---|---|
| hello | 无 | registration 表示是否开放注册，profiles 和 direct_calls 表示个人资料与好友通话支持。另有 version、message_tools、message_collections、reactions。message_tools 表示支持未读计数、引用、编辑、搜索和定位。message_collections 表示支持筛选、收藏、置顶和表情回应，reactions 为可用表情数组 |
| register | name, password | id, name, token |
| login | name, password | id, name, token |
| logout | 无 | 成功，注销当前令牌并移除该登录下的语音连接记录 |
| set_avatar | pixels | 成功。传 96 × 96 RGBA 原始像素的标准 Base64 字符串，或传 null 删除 |
| avatars | ids | 至多 100 个用户 ID，返回可见头像列表，每项含 id、avatar 版本标识、pixels |

头像仅向本人、已确认好友和同社区成员返回。`friends` 的好友项及 `members` 的成员项含 `online` 及可选的 `avatar`。好友列表另返回顶层 `me` 对象。头像版本变化时请求新像素即可。登录和列表刷新会更新登录会话的活跃时间，20 秒未更新后过期，多端同时登录时任一端活跃即为在线。

用户名去除首尾空白后为 1–24 字符，ASCII 字母大小写不区分。密码为 8–128 字符，不可全为空白。令牌自签发起 30 天有效，登录会签发新令牌，已有令牌保留各自有效期。机器人应注册独立账号，使用相同权限规则。

## 社区和权限

`server` 字段表示社区 ID。名称最多 48 个字符。创建社区后自动创建一个文字频道和一个语音频道。

| op | 其他请求字段 | 成功响应及权限 |
|---|---|---|
| servers | 无 | 本人已加入的社区列表，每项包含 id, name, role, invite, unread |
| create_server | name | id, invite，创建者为 owner |
| join_server | invite | id，重复加入保持原身份 |
| leave_server | server | 成功，owner 不可退出 |
| rotate_invite | server | invite，旧码失效，需轮换邀请码权限 |
| channels | server | 频道列表，每项包含 id, name, kind, unread，正在通话的语音频道还会返回 participants 用户 ID 数组，需社区成员 |
| create_channel | server, name, kind | id，kind 为 text 或 voice，需管理频道权限 |
| delete_channel | server, channel | 成功，删除频道及所属消息、附件和信令，需管理频道权限 |
| members | server | 成员列表，每项包含 id, name, role，需社区成员 |
| set_role | server, user, role | 成功，限 owner 将其他成员设为 admin 或 member |
| kick | server, user | 成功，owner 可移除非 owner，admin 可移除 member |

移除成员会终止其在该社区的信令访问。移除本身不封禁账号，持有有效邀请码的用户可以再次加入。如需阻止重复加入，应在移除后更换邀请码并限制新码传播。

## 好友和消息

| op | 其他请求字段 | 成功响应 |
|---|---|---|
| friends | 无 | 列表，每项包含 id, name, status, unread，状态为 incoming、outgoing 或 friend |
| add_friend | name | 成功，发送申请 |
| accept_friend | user | 成功，接受对方申请 |
| remove_friend | user | 成功，取消申请、拒绝申请或解除好友关系 |
| send | channel 或 user，text，可传 reply_to，附件可传 filename 和 data | 消息 id |
| messages | channel 或 user，可传 after、before、query、filter，或单独传 around | 消息列表 |
| set_reaction | channel 或 user，id，emoji，active | 成功，添加或撤回本人的表情回应 |
| set_bookmark | channel 或 user，id，active | 成功，收藏或取消收藏，仅当前账号可见 |
| set_pin | channel，id，active | 成功，置顶或取消置顶，需置顶权限 |
| edit_message | channel 或 user，id，text | 消息 id，仅作者可修改正文，附件保持不变 |
| mark_read | channel 或 user，id | 成功，将该对话的已读位置向前推进至指定消息 |
| download | file | filename, data |
| delete_message | id | 成功，删除消息和附件 |

- `channel` 与 `user` 二选一。社区成员可在两种频道发消息。私信的 `user` 是另一方的账号 ID，双方须为已确认好友。解除关系后无法读写历史私信或下载私信附件，恢复好友关系后可再次读取。
- `text` 的 UTF-8 长度最多 8192 字节。纯文件消息可省略文字。附件名最多 128 字符，不可含目录或路径分隔符。附件内容用标准带填充的 Base64，原始数据最多 8 MiB。调用下载后，客户端应让用户选择本地保存位置。
- 每条消息含 `id, sender, name, text, time, file, filename`。时间是 Unix 秒，文件 ID 是附带文件的消息 ID。无附件时最后两项均为空值。使用 `after=0` 取最新 100 条，`before=最早消息ID` 向前翻页，`after=已读最大ID` 获取后续最多 100 条。边界不含端点，列表按 ID 升序。
- `query` 最长 128 字符，按字面子串搜索正文、发送者和文件名，忽略 ASCII 字母大小写。可配合翻页。使用 `around=消息ID` 定位时，返回该消息及其前后各至多 10 条消息。目标已删除或不属于此对话时返回空列表。
- `filter` 可取 `files`、`saved` 或 `pinned`，分别返回当前对话内附带文件的消息、自己的收藏或频道置顶。私信不支持置顶。筛选可与搜索和翻页组合，与 `around` 互斥。列表不包含附件内容。
- 0.7.2 消息增加布尔值 `pinned`、`saved` 和数组 `reactions`。每项回应形如 `{"emoji":"👍","count":3,"mine":true}`，表示有三人回应，其中包括自己。每位用户对同一消息的每种表情只能计一次。
- 三个设置操作都要求 `id` 属于指定对话，`active` 必须为布尔值，重复提交相同状态不会反转结果。收藏、置顶和回应随消息删除而清除。服务器会重新检查社区成员资格或好友关系，收藏不提供额外访问权限。
- `reply_to` 必须是同一对话内存在的消息 ID。回复的 `reply` 字段含 `id, name, text`，其中 `text` 为原文或文件名的前 160 个字符。原文删除后变为 `{"deleted":true}`。编辑正文会更新引用预览，并在原消息上增加 Unix 秒时间戳 `edited_at`。
- `unread` 只统计已读位置之后由其他人发送的消息。社区计数为各频道之和。初次升级、加入社区和接受好友申请会将相应历史标为已读。`messages` 只读，客户端应在用户看到最新消息时调用 `mark_read`，传入实际显示的最后一条消息 ID。其他设备提交较早的位置不会造成回退。
- 普通用户可删除本人发送的消息，有管理消息权限的成员可删除所属社区频道的其他消息。管理员无法查看或删除他人的私信。

## 语音与屏幕共享

频道通话要求 `channel` 为有权限访问的语音频道。好友通话在下表的 `rtc_` 请求中用 `user` 替换 `channel`，取值为对方的用户 ID，必须已互为好友。呼出后，对方的 `friends` 列表中该联系人携带 `incoming_call` 字符串。接听时将此值作为 `rtc_join` 的 `answer`，拒绝时传给 `rtc_decline`。邀请有效期为 45 秒，过期或撤销的来电不可接听。每次加入通话时，客户端生成一个新的 32 字节字符串作为 `session`，例如 UUID 去掉连字符后的 32 个十六进制字符。此后用同一登录令牌、频道和通话标识进行轮询与发送。

| op | 其他请求字段 | 成功响应 |
|---|---|---|
| voice_auth | channel | id, name, server, channel |
| rtc_join | channel, session | id, name, peers, signals |
| rtc_poll | channel, session | id, name, peers, signals |
| rtc_signal | channel, session, to, data | 正常入队时返回成功，负载过高时额外返回 retry，to 是同一通话中另一位用户的 ID |
| rtc_leave | channel, session | 成功 |
| rtc_decline | user, session, answer | 成功，关闭当前待接来电 |

TLS 模式使用 `rtc_join` 返回的 `relay_ticket` 建立两个独立 TLS 流。票据只对应当前成员的本次通话，禁止记录或分享。发送流先发 `ECH2` 加字节 4，接收流用字节 5。收到 `ECH2` 后发送 32 个 ASCII 字节的票据，收到字节 1 表示绑定完成。每个方向只允许绑定一次。随后每帧为大端 8 字节用户 ID、大端 2 字节数据长度和最多 4096 字节的数据报。发送时 ID 是目标，接收时 ID 是服务端确认的来源。空帧用于保活。客户端仍需定期轮询信令。

语音频道不设固定人数上限。每对成员都需要建立 WebRTC 连接，实际可用规模取决于客户端性能和上行带宽。`peers` 为除本人之外的成员数组，元素含 `id, name`。`signals` 为排队的信令数组，元素含 `from, data`，返回时清空。建议每 500 毫秒轮询一次。20 秒未刷新会话将在下一次信令请求时回收，离开、踢出或注销时清除对应成员的未取信令。

信令 `data` 必须是 JSON 对象，序列化后最多 65536 字节。每位接收者可缓存来自每个发送者的 8 条信令，接收队列的总预算为 6 MiB，每条计入 96 字节额外开销。每个发送者的消息按发送顺序交付。收到 `{"ok":true,"retry":true}` 表示该条信令未入队，客户端应在接收者下次轮询后重试，或等待 WebRTC 重新发起协商。

## 临时房间与连接负载

临时房间按需分配成员编号，离开时释放编号并优先复用最小空号。服务端对正在处理的握手和 RPC 合计保留 128 个并发名额，已入房的长连接不占此名额。每条临时房间连接使用独立的收发线程。系统线程、内存和网络吞吐量会影响实际容量。

握手结果的首字节为 0 至 3 时直接表示成员编号。编号从 4 开始使用前缀 255，随后附带 8 字节无符号大端编号。错误码 4 和 6 分别表示房间不存在和服务端繁忙。成功后紧跟 16 字节房间码。后续消息包含 1 字节类型、1 字节编号和 4 字节大端载荷长度。若编号字节为 255，则在长度与载荷之间附加 8 字节大端编号，载荷长度不含此字段。旧客户端只支持 0 至 3 号成员，请让所有参与者使用新版客户端。

## 验证

在仓库根目录运行 `cargo test --locked -p fourdm-server`。测试通过回环地址和临时数据库验证 API，覆盖六人语音频道的加入、互发信令、退出重连以及 17 人临时房间的名单同步和编号复用。测试不修改运行中的服务端数据，也不会调用麦克风或截取屏幕。
