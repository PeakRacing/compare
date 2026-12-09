"""Run the Tauri WebDriver suite on a non-input Windows desktop."""

import argparse
import json
import os
from pathlib import Path
import shutil
import tempfile
from uuid import uuid4

from background_desktop import background_process


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("app", "tauri_driver", "edge_driver", "output"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--saved-comparison-only", action="store_true")
    args = parser.parse_args()
    app = args.app.resolve(strict=True)
    # The regular build ignores CCMP_TAURI_QA_DIR and shares the user's instance.
    if b"CCMP_TAURI_QA_DIR" not in app.read_bytes():
        parser.error("build the application with the windows-qa feature")
    node = shutil.which("node")
    if not node:
        parser.error("Node.js is required")
    script = Path(__file__).with_name("desktop-windows.mjs").resolve(strict=True)
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    command = [node, script, app, args.tauri_driver.resolve(strict=True),
               args.edge_driver.resolve(strict=True), output]
    if args.saved_comparison_only:
        command.append("--saved-comparison-only")
    with tempfile.TemporaryDirectory(dir=output) as directory:
        profile = Path(directory) / ("ccmp-qa-" + uuid4().hex)
        profile.mkdir()
        env = dict(os.environ, CCMP_TAURI_QA_DIR=str(profile), TMP=directory, TEMP=directory)
        with background_process(command, cwd=script.parents[2], environment=env) as process:
            status = process.wait(600_000)
    report = json.loads((output / "webdriver.json").read_text(encoding="utf-8"))
    print(f"{len(report['passed'])} passed, {len(report['failed'])} failed")
    for failure in report["failed"]:
        print(f"{failure['name']}: {failure['error']}")
    return status or int(bool(report["failed"]))


if __name__ == "__main__":
    raise SystemExit(main())
