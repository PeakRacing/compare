"""Verify repository selection, Git revisions and conflict actions in a Windows frame."""
import argparse
import json
from pathlib import Path
import runpy
import subprocess
import sys
import traceback

from background_desktop import background_process

OLD, NEW = "旧 名.txt", "新 名.txt"
BASE, INDEX, WORK = [name + "\ncommon line retained for rename detection\n" for name in ("已提交", "已暂存", "工作副本")]


def inspect(hwnd, pid, report, scenario):
    conflict = scenario != "rename"
    save = runpy.run_path(str(Path(__file__).with_name("native-save.py")))
    window = save["SaveWindow"](hwnd, pid, report)
    wait = save["wait_for"]

    def element(name, role):
        items = window.elements(name, role)
        return items[0] if len(items) == 1 else None

    def key(vk, flags):
        window.post(hwnd, 0x0100, vk, flags)
        window.post(hwnd, 0x0101, vk, flags | 0xC0000000)

    try:
        listing = wait("repository list", lambda: element("Repository files", window.uia.UIA_ListControlTypeId))
        listing.SetFocus()
        key(0x24, 0x01470001)
        label = f"{NEW}, ! Conflict" if conflict else f"{NEW}  ←  {OLD}, ↪ Renamed, Staged"
        wait("focused repository row", lambda: element(label, window.uia.UIA_ListItemControlTypeId),
             lambda row: row and row.CurrentHasKeyboardFocus)
        checks = {"row": label}
        if conflict:
            wait("conflict resolution", lambda: window.button("Mark resolved"),
                 lambda node: node and node.CurrentIsEnabled)
            checks["actions"] = {"Mark resolved": "enabled"}
            for name in ("Discard working tree changes…", "Remove…", "Unstage"):
                assert window.button(name) is None, name
                checks["actions"][name] = "absent"
        key(0x0D, 0x001C0001)
        if conflict:
            if scenario == "both-renamed":
                expected_panes = {"Left": BASE, "Right": ""}
            else:
                working = (report.parent / "repo" / NEW).read_text(encoding="utf-8")
                expected_panes = {"Local": "" if scenario == "local-deleted" else INDEX,
                                  "Result": working, "Remote": "" if scenario == "remote-deleted" else WORK}
        else:
            expected_panes = {"Left": BASE, "Right": WORK}
        checks["panes"] = {}
        for side, expected in expected_panes.items():
            node = wait(side, lambda: element(side + " text editor", window.uia.UIA_EditControlTypeId))
            actual = save["editor_newlines"](node.GetCurrentPropertyValue(window.uia.UIA_ValueValuePropertyId))
            assert actual == expected, (side, actual)
            checks["panes"][side] = actual
    except Exception:
        report.write_text(traceback.format_exc(), encoding="utf-8")
        raise
    report.write_text(json.dumps(checks, indent=2, ensure_ascii=False), encoding="utf-8")


def run(executable, output, scenario):
    conflict = scenario != "rename"
    both_renamed = scenario == "both-renamed"
    qa = runpy.run_path(str(Path(__file__).with_name("native-background.py")))
    focus = runpy.run_path(str(Path(__file__).with_name("native-focus.py")))
    output.mkdir(parents=True, exist_ok=False)
    repo = output / "repo"
    repo.mkdir()
    profile, env = qa["create_profile"](output, False)
    env = {k: v for k, v in env.items() if not k.upper().startswith("GIT_")}
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="NUL", GIT_TERMINAL_PROMPT="0")

    def git(*args):
        return subprocess.check_output(["git", *args], cwd=repo, env=env, timeout=10)

    git("init", "--quiet", "--template=", "-b", "main")
    git("config", "user.name", "QA")
    git("config", "user.email", "qa@example.invalid")
    path = repo / (NEW if conflict else OLD)
    path.write_bytes(BASE.encode())
    git("add", "--", path.name)
    git("commit", "--quiet", "-m", "base")
    if conflict:
        git("branch", "incoming")
        if both_renamed:
            git("mv", "--", NEW, NEW + ".local")
        elif scenario == "local-deleted":
            git("rm", "--", NEW)
        else:
            path.write_bytes(INDEX.encode())
        git("commit", "-qam", "local")
        git("checkout", "-q", "incoming")
        if both_renamed:
            git("mv", "--", NEW, NEW + ".remote")
        elif scenario == "remote-deleted":
            git("rm", "--", NEW)
        else:
            path.write_bytes(WORK.encode())
        git("commit", "-qam", "incoming")
        git("checkout", "-q", "main")
        merged = subprocess.run(["git", "merge", "incoming"], cwd=repo, env=env, capture_output=True, timeout=10)
        assert merged.returncode == 1, merged
        if both_renamed:
            assert not path.exists()
            assert git("status", "--porcelain", "-z", "--", NEW) == b"DD " + NEW.encode() + b"\0"
        else:
            original = path.read_bytes()
        stages_before = git("ls-files", "--unmerged", "-z")
    else:
        git("mv", "--", OLD, NEW)
        (repo / NEW).write_bytes(INDEX.encode())
        git("add", "--", NEW)
        (repo / NEW).write_bytes(WORK.encode())
    with background_process([executable], cwd=profile, environment=env) as app:
        qa["read_marker"](profile, "home-ready", app)
        hwnd = focus["main_window"](app)
        with app.launch([executable, repo], cwd=output, environment=env) as sender:
            assert sender.wait(6000) == 0
        report = output / ("git-conflict.json" if conflict else "git-rename.json")
        with app.launch([sys.executable, "-B", __file__, "--inspect", hwnd, app.pid, report,
                         scenario],
                        cwd=profile, environment=env) as helper:
            if helper.wait(35000) != 0:
                raise RuntimeError(f"Repository verification failed: {report}")
        app.close_main_window(focus["TITLE"])
        assert app.wait(5000) == 0
    if conflict:
        assert git("ls-files", "--unmerged", "-z") == stages_before
        for stage, expected in enumerate((BASE,) if both_renamed else (BASE, INDEX, WORK), 1):
            if (stage, scenario) in ((2, "local-deleted"), (3, "remote-deleted")):
                assert f" {stage}\t".encode() not in stages_before
                continue
            assert git("show", f":{stage}:{NEW}") == expected.encode()
        if both_renamed:
            assert not path.exists()
            for suffix in (".local", ".remote"):
                assert (repo / (NEW + suffix)).read_bytes() == BASE.encode()
        else:
            assert path.read_bytes() == original
    else:
        assert git("show", f"HEAD:{OLD}") == BASE.encode()
        assert git("show", f":{NEW}") == INDEX.encode()
        assert (repo / NEW).read_bytes() == WORK.encode()
    print(report)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--inspect"]:
        inspect(int(sys.argv[2]), int(sys.argv[3]), Path(sys.argv[4]), sys.argv[5])
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("executable", type=Path)
        parser.add_argument("output", type=Path)
        parser.add_argument("--conflict", nargs="?", const="modified", default="rename",
                            choices=("modified", "both-renamed", "local-deleted", "remote-deleted"))
        args = parser.parse_args()
        run(args.executable.resolve(), args.output.resolve(), args.conflict)
