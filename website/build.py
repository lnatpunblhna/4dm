"""Build a self-contained 4dm site from a verified Windows release."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import tomllib

ROOT = Path(__file__).resolve().parents[1]
SETUP = "4dm-Setup-x64-TLS-39.108.94.28.exe"


def build(packages: Path, output: Path, tag: str):
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
        raise ValueError("Expected a stable release tag")
    installer = packages / SETUP
    size = installer.stat().st_size
    if not 0 < size <= 256 * 1024 * 1024:
        raise ValueError("Invalid installer size")
    with installer.open("rb") as src:
        digest = hashlib.file_digest(src, "sha256").hexdigest()
    checksums = (packages / "SHA256SUMS.txt").read_text(encoding="ascii").splitlines()
    if f"{digest}  {SETUP}" not in checksums:
        raise ValueError("Fixed installer does not match SHA256SUMS.txt")

    asset = dict(name=SETUP, state="uploaded", size=size, digest=f"sha256:{digest}")
    manifest = dict(tag_name=tag, draft=False, prerelease=False, assets=[asset])
    relative = f"downloads/{tag}/{SETUP}"
    target = output / relative
    target.parent.mkdir(exist_ok=True, parents=True)
    shutil.copyfile(installer, target)
    (output / "updates").mkdir(exist_ok=True)
    (output / "updates/latest.json").write_text(json.dumps(manifest) + "\n", encoding="utf-8")
    for asset_name in ("4dm.svg", "dusk.png", "avatars.png"):
        shutil.copyfile(ROOT / "assets" / asset_name, output / asset_name)
    shutil.copyfile(ROOT / "website/style.css", output / "style.css")
    html = (ROOT / "website/index.html").read_text(encoding="utf-8")
    for key, value in {"tag": tag, "size": f"{size / 1_000_000:.1f} MB",
                       "download": relative, "digest": digest}.items():
        html = html.replace("{{" + key + "}}", value)
    (output / "index.html").write_text(html, encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("packages", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--tag", default="v" + tomllib.loads(
        (ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"])
    args = parser.parse_args()
    build(args.packages, args.output, args.tag)
