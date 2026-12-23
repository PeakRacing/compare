"""Build a standalone Pages directory from complete, verified Release assets."""
import argparse
import json
import re
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REPO = "PeakRacing/compare"
BASE = f"https://github.com/{REPO}/releases"
TAG = re.compile(r"v(\d+)\.(\d+)\.(\d+)")
PLATFORMS = {
    "windows": ("Compare-{}-x64-setup.exe", "Compare.exe"),
    "linux": ("Compare-{}-linux-amd64.deb", "Compare-{}-linux-amd64.tar.gz"),
    "macos": ("Compare-{}-macos-arm64.pkg", "Compare-{}-macos-arm64.zip"),
}


def names(tag, os):
    return [n.format(tag[1:]) for n in PLATFORMS[os]] + [f"SHA256SUMS-{os}.txt"]


def api(path):
    return json.loads(subprocess.check_output(["gh", "api", f"repos/{REPO}/{path}"]))


def catalog(releases, notes):
    result = []
    for r in releases:
        tag = r["tag_name"]
        if (r["draft"] or r["prerelease"] or not TAG.fullmatch(tag)
                or tag not in notes or not all(notes[tag].get(k) for k in ("zh", "en"))):
            continue
        assets = {a["name"]: a for a in r["assets"] if a["state"] == "uploaded" and a["size"] > 0
                  and a["browser_download_url"] == f"{BASE}/download/{tag}/{a['name']}"}
        files = {}
        for os in PLATFORMS:
            required = names(tag, os)
            if not all(n in assets for n in required):
                continue
            files[os] = {kind: dict(url=assets[n]["browser_download_url"], size=assets[n]["size"],
                                    ext=".tar.gz" if n.endswith(".tar.gz") else Path(n).suffix)
                         for kind, n in zip(("installer", "portable", "hashes"), required)}
        if files:
            result.append(dict(tag=tag, date=r["published_at"][:10], url=f"{BASE}/tag/{tag}",
                               notes=notes[tag], files=files))
    return sorted(result, key=lambda x: tuple(map(int, x["tag"][1:].split("."))), reverse=True)


def build(output, releases):
    site = ROOT / "site"
    data = catalog(releases, json.loads((site / "notes.json").read_text(encoding="utf8")))
    output.mkdir(parents=True, exist_ok=True)
    for filename in ("index.html", "style.css", "app.js"):
        shutil.copyfile(site / filename, output / filename)
    shutil.copyfile(ROOT / "assets/icon-source.png", output / "icon.png")
    (output / "versions.js").write_text("window.compareReleases = " + json.dumps(data) + ";\n")
    return data


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    releases = []
    if not args.offline:
        page = 1
        while True:
            batch = api(f"releases?per_page=100&page={page}")
            releases.extend(batch)
            if len(batch) < 100:
                break
            page += 1
    data = build(ROOT / ".tmp/pages", releases)
    if not args.offline and not any("windows" in v["files"] for v in data):
        raise SystemExit("Windows release not available. Keeping the current site.")
