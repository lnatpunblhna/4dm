"""Measure loopback inbox and history RPCs with 100k channel posts and 100k DMs.

Run with PYTHONPATH=extensions/examples python server/tests/inbox_bench.py
target/release/4dm-server. Multiple server binaries may be compared.
"""
import argparse
from pathlib import Path
import socket
import sqlite3
import statistics
import subprocess
import tempfile
import time

from fourdm_bot import FourDmBot


def measure(bot, binary, name, op, expected_ids, more=None, **params):
    series = []
    for _ in range(10):
        start = time.perf_counter()
        result = bot.request(op, **params)
        series.append((time.perf_counter() - start) * 1000)
        assert [item["id"] for item in result["items"]] == list(expected_ids), name
        if more is not None:
            assert result["more"] == more, name
    print(binary.name, name, f"{statistics.median(series[1:]):.2f} ms", flush=True)


def profile(binary):
    with tempfile.TemporaryDirectory() as root, socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        addr = f"127.0.0.1:{probe.getsockname()[1]}"
        probe.close()
        path = Path(root) / "test.db"
        args = [binary, addr, "--db", path]
        child = subprocess.Popen(args, stdout=subprocess.DEVNULL,
                                 creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        try:
            bot = FourDmBot(addr)
            for _ in range(60):
                if child.poll() is not None:
                    raise RuntimeError("Server exited before startup")
                if path.exists():
                    try:
                        bot.request("hello")
                        break
                    except OSError:
                        pass
                time.sleep(0.1)
            else:
                raise RuntimeError("Server startup timed out")
            bot.login("one", "pwd-example", register=True)
            bot.request("register", name="two", password="pwd-example")
            bot.request("create_server", name="one")
            db = sqlite3.connect(path)
            try:
                db.executescript("""
                    BEGIN;
                    WITH RECURSIVE ids(id) AS (SELECT 1 UNION ALL SELECT id+1 FROM ids WHERE id<100000)
                    INSERT INTO messages(sender,channel,body) SELECT 2,1,'hello there' FROM ids;
                    INSERT INTO bookmarks(reader,message) SELECT 1,id FROM messages WHERE id%5000=0;
                    INSERT INTO message_pins(message) SELECT id FROM messages WHERE id%5000=0;
                    UPDATE messages SET filename='test.txt',payload=X'01' WHERE id%5000=0;
                    INSERT INTO channel_reads(reader,channel,last_id) VALUES(1,1,99990);
                    COMMIT;
                """)
            finally:
                db.close()
            for name in ("saved", "pinned", "files"):
                measure(bot, binary, name, "inbox", range(100000, 0, -5000), False, filter=name)
            measure(bot, binary, "unread", "inbox", range(100000, 99990, -1), False, filter="unread")
            measure(bot, binary, "all", "inbox", range(100000, 99970, -1), True)
            measure(bot, binary, "replies", "inbox", [], False, filter="replies")
            measure(bot, binary, "search", "inbox", range(100000, 99970, -1), True, query="Hello")
            db = sqlite3.connect(path)
            try:
                db.executescript("""
                    BEGIN;
                    UPDATE channel_reads SET last_id=0;
                    INSERT INTO friends(sender,recipient,accepted) VALUES(1,2,1);
                    INSERT INTO messages(sender,recipient,body)
                        SELECT 1+id%2,2-id%2,'direct' FROM messages ORDER BY id;
                    COMMIT;
                """)
            finally:
                db.close()
            measure(bot, binary, "backlog", "inbox", range(199999, 199939, -2), True, filter="unread")
            measure(bot, binary, "dm-latest", "messages", range(199901, 200001), user=2)
            measure(bot, binary, "dm-around", "messages", range(149990, 150011), user=2, around=150000)
        finally:
            child.terminate()
            child.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", nargs="+", type=Path)
    for exe in parser.parse_args().binaries:
        profile(exe.resolve(strict=True))
