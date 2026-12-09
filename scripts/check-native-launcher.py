"""Exercise the shipped desktop entry point without opening a window."""

import os
from pathlib import Path
import subprocess
import sys


def main():
    executable = Path(sys.argv[1]).resolve(strict=True)
    env = os.environ.copy()
    for key in ("DISPLAY", "WAYLAND_DISPLAY"):
        env.pop(key, None)
    for option, status, stdout, stderr in [
        ("--help", 0, ("--diff", "--comparison-file", "--syntax-licenses"), ()),
        ("--version", 0, ("CodeComparison Native ",), ()),
        ("--output", 1, (), ("--output requires a value",)),
    ]:
        result = subprocess.run(
            [executable, option], env=env, capture_output=True, timeout=15
        )
        if (
            result.returncode != status
            or any(s.encode() not in result.stdout for s in stdout)
            or any(s.encode() not in result.stderr for s in stderr)
            or (not stdout and result.stdout)
        ):
            raise SystemExit(f"{option}: unexpected launcher result: {result!r}")
        print(f"{option} passed")


if __name__ == "__main__":
    main()
