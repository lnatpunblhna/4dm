"""Run against an isolated CI Compose project, using the example bot SDK."""
import argparse
import http.client
import json
import time

from fourdm_bot import FourDmBot


def web_check(port, alice, bob, channel, thread):
    def post(path, data, token=None, origin=None, status=200):
        host = f"127.0.0.1:{port}"
        conn = http.client.HTTPConnection(host, timeout=5)
        headers = {"Origin": origin or f"http://{host}", "Content-Type": "application/json"}
        if token:
            headers["Authorization"] = "Bearer " + token
        conn.request("POST", path, json.dumps(data), headers)
        result = conn.getresponse()
        assert result.status == status, (result.status, status)
        raw = result.read()
        conn.close()
        if status == 200:
            return json.loads(raw)

    post("/api", {"op": "hello"}, origin="https://unrelated.invalid", status=403)
    post("/api", {"op": "servers", "token": alice.token}, status=401)
    for op in ("change_password", "logout_others"):
        post("/api", {"op": op, "token": alice.token}, status=401)
    post("/api", {"op": "rtc_join"}, alice.token, status=403)
    assert "error" in post("/api", {"op": "kick", "server": alice.request("servers")["items"][0]["id"], "user": alice.request("friends")["me"]["id"]}, bob.token)
    q = {"op": "messages", "channel": channel}
    assert post("/api", q, bob.token) == thread
    watch = {"channel": channel}
    revision = post("/watch", watch, bob.token)["version"]
    mid = alice.send(channel, "native to browser")
    changed = post("/watch", dict(watch, version=revision), bob.token)["version"]
    assert changed != revision
    assert post("/api", q, bob.token)["items"][-1]["id"] == mid
    post("/api", {"op": "delete_message", "id": mid}, alice.token)
    assert post("/watch", dict(watch, version=changed), bob.token)["version"] != changed
    assert alice.messages(channel) == thread["items"]
    voice = next(c["id"] for c in alice.channels(alice.request("servers")["items"][0]["id"])
                 if c["kind"] == "voice")
    seat = {"channel": voice, "session": "a" * 32, "mixed_voice": True, "voice_rules": True}
    native = alice.request("rtc_join", **seat)
    web = post("/api", dict(seat, op="web_join"), bob.token)
    desktop_peer, = web["peers"]
    assert desktop_peer["id"] == native["id"] and desktop_peer["web"] is False
    browser_peer, = alice.request("rtc_poll", **seat)["peers"]
    assert browser_peer["id"] == web["id"] and browser_peer["web"] is True
    room = next(c for c in alice.channels(alice.request("servers")["items"][0]["id"])
                if c["id"] == voice)
    assert sorted(room["participants"]) == sorted([native["id"], web["id"]])
    alice.request("rtc_signal", **seat, to=web["id"], generation=browser_peer["generation"],
                  data={"seq": 1})
    assert post("/api", dict(seat, op="web_poll"), bob.token)["signals"] == [
        {"from": native["id"], "data": {"seq": 1}}]
    assert post("/api", dict(seat, op="web_signal", to=native["id"],
                             generation=desktop_peer["generation"], data={"seq": 2}), bob.token)["ok"]
    assert alice.request("rtc_poll", **seat)["signals"] == [{"from": web["id"], "data": {"seq": 2}}]
    alice.request("rtc_leave", **seat)
    assert post("/api", dict(seat, op="web_poll"), bob.token)["peers"] == []
    assert post("/api", dict(seat, op="web_leave"), bob.token)["ok"]


def check(phase, port, web_port):
    alice = FourDmBot(f"127.0.0.1:{port}")
    bob = FourDmBot(f"127.0.0.1:{port}")
    for attempt in range(30):
        try:
            info = alice.request("hello")
            break
        except OSError:
            if attempt == 29:
                raise
            time.sleep(0.5)
    assert info["threads"] and info["inbox"]
    for bot, name in [(alice, "ci-alice"), (bob, "ci-bob")]:
        bot.login(name, "container-test-only", register=phase == "setup")
    if phase == "setup":
        group = alice.request("create_server", name="CI")
        bob.join(group["invite"])
        channel = alice.channels(group["id"])[0]["id"]
        root = alice.send(channel, "hello")
        bob.request("send", channel=channel, text="world", reply_to=root)
    replies = alice.request("inbox", filter="replies")["items"]
    assert len(replies) == 1 and replies[0]["text"] == "world"
    channel = replies[0]["target"]
    root = alice.messages(channel)[0]["id"]
    thread = bob.request("messages", channel=channel, thread=root)
    assert [item["text"] for item in thread["items"]] == ["hello", "world"]
    web_check(web_port, alice, bob, channel, thread)
    alice.logout()
    bob.logout()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=["setup", "verify"])
    parser.add_argument("--port", type=int, default=47830)
    parser.add_argument("--web-port", type=int, default=8787)
    args = parser.parse_args()
    check(args.phase, args.port, args.web_port)
