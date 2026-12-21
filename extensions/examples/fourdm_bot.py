"""4dm v1.0 bot client. Python 3.10+. Use tls://host:port outside trusted networks."""
from __future__ import annotations

import argparse
import getpass
import json
import os
import socket
import ssl
import struct
import time

MAX_BYTES = 12 * 1024 * 1024


class FourDmError(Exception):
    pass


def read_exact(stream: socket.socket, size: int) -> bytes:
    data = bytearray()
    while len(data) < size:
        chunk = stream.recv(size - len(data))
        if not chunk:
            raise FourDmError("服务器提前断开连接")
        data.extend(chunk)
    return bytes(data)


class FourDmBot:
    def __init__(self, address: str):
        self.tls = None
        if address.startswith("tls://"):
            self.tls = ssl.create_default_context(cafile=os.environ.get("FOURDM_CA_FILE"))
            self.tls.minimum_version = ssl.TLSVersion.TLSv1_3
            address = address.removeprefix("tls://")
        host, port = address.rsplit(":", 1)
        self.address = (host.strip("[]"), int(port))
        self.token = None
        self.user_id = None

    def request(self, op: str, **fields) -> dict:
        if self.token is not None:
            fields["token"] = self.token
        data = json.dumps({"op": op, **fields}, ensure_ascii=False).encode("utf-8")
        if not 0 < len(data) <= MAX_BYTES:
            raise FourDmError("请求超出 12 MiB 限制")
        raw = socket.create_connection(self.address, timeout=15)
        raw.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        with (self.tls.wrap_socket(raw, server_hostname=self.address[0]) if self.tls else raw) as stream:
            stream.sendall(b"ECH2\x03")
            if read_exact(stream, 4) != b"ECH2":
                raise FourDmError("无法识别 4dm 协议")
            stream.sendall(struct.pack(">I", len(data)) + data)
            size, = struct.unpack(">I", read_exact(stream, 4))
            if not 0 < size <= MAX_BYTES:
                raise FourDmError("响应大小无效")
            result = json.loads(read_exact(stream, size))
        if not isinstance(result, dict):
            raise FourDmError("无法识别服务器响应")
        if "error" in result:
            raise FourDmError(result["error"])
        return result

    def login(self, name: str, password: str, *, register=False) -> None:
        result = self.request("register" if register else "login", name=name, password=password)
        self.user_id, self.token = result["id"], result["token"]

    def logout(self) -> None:
        if self.token is not None:
            try:
                self.request("logout")
            finally:
                self.user_id = self.token = None

    def join(self, invite: str) -> int:
        return self.request("join_server", invite=invite)["id"]

    def channels(self, server: int) -> list[dict]:
        return self.request("channels", server=server)["items"]

    def messages(self, channel: int, after: int = 0) -> list[dict]:
        return self.request("messages", channel=channel, after=after)["items"]

    def send(self, channel: int, text: str) -> int:
        return self.request("send", channel=channel, text=text)["id"]

    def watch(self, channel: int):
        """Yield new messages only. Never replay history or reply to ourselves."""
        cursor = max((m["id"] for m in self.messages(channel)), default=0)
        while True:
            time.sleep(1)
            for item in self.messages(channel, cursor):
                if item["id"] > cursor:
                    cursor = item["id"]
                    if item["sender"] != self.user_id:
                        yield item


def reply(text: str) -> str | None:
    if text.strip() == "/ping":
        return "Pong！机器人在线。"
    if text.strip() == "/bot":
        return "发送 /ping 检查机器人连接。"
    return None


def main():
    parser = argparse.ArgumentParser(description="4dm 示例机器人")
    parser.add_argument("--address", default="127.0.0.1:47830")
    parser.add_argument("--name", default="4dmBot")
    parser.add_argument("--register", action="store_true", help="首次注册独立机器人账号")
    parser.add_argument("--join", action="store_true", help="交互输入社区邀请码")
    parser.add_argument("--channel", type=int, help="监听的文字频道编号，省略时列出频道")
    args = parser.parse_args()
    bot = FourDmBot(args.address)
    bot.login(args.name, os.getenv("FOURDM_BOT_PASSWORD") or os.getenv("ECHO_BOT_PASSWORD") or getpass.getpass("机器人密码: "),
              register=args.register)
    try:
        if args.join:
            bot.join(getpass.getpass("社区邀请码: "))
        channels = {}
        for server in bot.request("servers")["items"]:
            for channel in bot.channels(server["id"]):
                if channel["kind"] == "text":
                    channels[channel["id"]] = f'{server["name"]} / {channel["name"]}'
        if args.channel is None:
            for cid, name in channels.items():
                print(cid, name)
            print("再次运行并传入 --channel 编号 来监听一个频道。")
            return
        if args.channel not in channels:
            raise FourDmError("请用 --join 加入社区，再选择有效的文字频道。")
        print(f"监听 {channels[args.channel]}，按 Ctrl+C 退出。")
        for item in bot.watch(args.channel):
            response = reply(item["text"])
            if response:
                bot.send(args.channel, response)
    finally:
        bot.logout()


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
    except (OSError, ValueError, FourDmError) as error:
        raise SystemExit(str(error))
