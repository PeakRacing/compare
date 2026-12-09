"""Check Windows Release executables before they open or forward a workspace."""

import argparse
import re
import subprocess
import sys
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executables", nargs="+", type=Path)
    args = parser.parse_args()
    if sys.platform != "win32":
        parser.error("requires a Windows UTF-16 process command line")

    for path in args.executables:
        executable = path.resolve(strict=True)
        help_text = None
        for option in ("--help", "-h", "--version"):
            process = subprocess.run([executable, option], capture_output=True, timeout=10)
            if process.returncode or process.stderr:
                parser.exit(1, f"{path.name} {option}: exit {process.returncode}, stderr {process.stderr!r}\n")
            if option == "--version":
                assert re.fullmatch(rb"CodeComparison(?: Native)? \d+\.\d+\.\d+[^\s]*", process.stdout.strip()), process.stdout
            else:
                assert all(flag in process.stdout for flag in
                           (b"Usage:", b"--diff", b"--auto-merge", b"--comparison-file", b"--auto-compare"))
                if help_text is not None:
                    assert process.stdout == help_text, "Inconsistent help aliases"
                help_text = process.stdout
            print(f"PASS {path.name} {option}")
        for argument in ("\ud800", "--label=x\udfff"):
            process = subprocess.run(
                [executable, argument], capture_output=True, timeout=10
            )
            if process.returncode != 1 or b"invalid Unicode" not in process.stderr:
                parser.exit(1, f"{path.name} {ascii(argument)}: "
                            f"exit {process.returncode}, stderr {process.stderr!r}\n")
            print(f"PASS {path.name} {ascii(argument)}")
        for arguments in (["-L"], ["--label"], ["left", "right", "-o"], ["--output="],
                          ["--comparison-file"], ["--comparison-file="]):
            process = subprocess.run([executable, *arguments], capture_output=True, timeout=10)
            flag = arguments[-1].rstrip("=")
            assert process.returncode == 1 and not process.stdout, (arguments, process)
            assert process.stderr.strip() == f"CodeComparison: {flag} requires a value".encode(), (arguments, process.stderr)
            print(f"PASS {path.name} {arguments}")


if __name__ == "__main__":
    main()
