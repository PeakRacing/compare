"""Publish complete platform bundles only after tests of the tagged source."""
import hashlib
import json
import subprocess
import sys
import tempfile
from pathlib import Path

from website import ROOT, TAG, api, names

CHECKS = {
    "windows": ("windows-latest", "Native GPUI regressions (Windows x64)", "windows-2022", "Windows-X64"),
    "linux": ("ubuntu-latest", None, "ubuntu-24.04", "Linux-X64"),
    "macos": ("macos-latest", None, "macos-15", "macOS-ARM64"),
}


def passed(platform, tests, bundles):
    runner, native, build, _ = CHECKS[platform]
    native = native or f"Native GPUI build and single-instance tests ({runner})"
    return {f"Rust ({runner})", native} <= tests and f"bundle ({build})" in bundles


def checked_run(workflow, sha, tag):
    runs = api(f"actions/workflows/{workflow}.yml/runs?head_sha={sha}&event=push")["workflow_runs"]
    for run in runs:
        if run["head_branch"] not in (tag, "main") or run["head_sha"] != sha:
            continue
        jobs = api(f"actions/runs/{run['id']}/jobs")["jobs"]
        return run["id"], {j["name"] for j in jobs if j["conclusion"] == "success"}
    return None, set()


def prepare(path, tag, os):
    installer, portable, sums = names(tag, os)
    files = [path / installer, path / portable]
    lines = []
    for f in files:
        if not f.is_file() or not f.stat().st_size:
            raise ValueError(f"Missing payload: {f}")
        with f.open("rb") as stream:
            lines.append(f"{hashlib.file_digest(stream, 'sha256').hexdigest()}  {f.name}")
    if os == "windows":
        expected = (path / "SHA256SUMS.txt").read_text().splitlines()
        if sorted(lines) != sorted(expected):
            raise ValueError("Package checksum mismatch")
    checksum = path / sums
    checksum.write_text("\n".join(lines) + "\n", encoding="ascii")
    return files + [checksum]


def publish(tag):
    if not TAG.fullmatch(tag):
        raise ValueError("Expected vMAJOR.MINOR.PATCH")
    notes = json.loads((ROOT / "site/notes.json").read_text(encoding="utf8"))[tag]
    sha = api(f"commits/{tag}")["sha"]
    subprocess.run(["git", "merge-base", "--is-ancestor", sha, "origin/main"], check=True)
    _, tests = checked_run("ci", sha, tag)
    run, bundles = checked_run("bundle", sha, tag)
    release = next((r for r in api("releases?per_page=100") if r["tag_name"] == tag), None)
    existing = {a["name"] for a in release["assets"]} if release else set()
    if release and (release["draft"] or release["prerelease"]):
        raise ValueError("Refusing to modify a draft or prerelease")
    for os, (_, _, _, arch) in CHECKS.items():
        if set(names(tag, os)) <= existing:
            continue
        if not passed(os, tests, bundles):
            print(f"{tag} {os}: checks pending or failed")
            if os == "windows":
                return
            continue
        with tempfile.TemporaryDirectory() as tmp:
            subprocess.run(["gh", "run", "download", str(run), "-n", f"Compare-{arch}", "-D", tmp], check=True)
            files = prepare(Path(tmp), tag, os)
            if not release:
                body = notes["en"] + "\n\n" + notes["zh"]
                subprocess.run(["gh", "release", "create", tag, "--verify-tag", "--title",
                                f"Compare {tag}", "--notes", body, *files], check=True)
                release = True
            else:
                if existing.intersection(names(tag, os)):
                    raise ValueError(f"Incomplete existing release for {os}, inspect before retry")
                subprocess.run(["gh", "release", "upload", tag, *files], check=True)


if __name__ == "__main__":
    publish(sys.argv[1])
