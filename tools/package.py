"""Packs Macabre Bench Tool. Standard library only.

  python tools/package.py kit                     rebuild the kit zip compiled into the exe
  python tools/package.py release <exe> <outdir>  build the download and print its SHA-256
  python tools/package.py internal <exe> <commit>
                                                  build a tester zip in artifacts/, not for publishing

<exe> is target/release/meridian-egui.exe. meridian-cli.exe and meridian-audit.exe must be beside it, and
meridian-runner.exe and runner_camera.dll in runner/target/release.

A release is Macabre-Bench-Tool-<version>-win-x64.zip, with the folder Macabre Bench Tool/.

Files keep a fixed order and timestamp, so the same input gives the same zip.
"""
import hashlib
import json
import pathlib
import re
import subprocess
import sys
import zipfile

REPO = pathlib.Path(__file__).resolve().parent.parent
ASSETS = REPO / "assets"
KIT = "activity-kit"
# The command line programs beside the app. cargo build --release builds them too.
TOOLS = ("meridian-cli.exe", "meridian-audit.exe")
# Freecam's flight program. Its source is in runner/, a workspace of its own. The build of meridian-egui builds it too,
# in two steps, so that the program knows the SHA-256 of its camera DLL.
RUNNER = REPO / "runner"
RUNNER_BUILD = RUNNER / "target" / "release"
RUNNER_PROGRAMS = ("meridian-runner.exe", "runner_camera.dll")
# The licenses of the program and of the fonts in it, and whose work it has.
NOTICES = [REPO / "LICENSE", REPO / "CREDITS.md",
           *(REPO / "crates" / "meridian-egui" / "fonts" / name for name in ("OFL-Inter.txt", "OFL-JetBrainsMono.txt"))]
RUNNER_NOTICES = ("LICENSE", "CREDITS.md", "SOURCES.md")


def git(*arguments):
    try:
        return subprocess.run(["git", *arguments], cwd=ASSETS / KIT, capture_output=True, check=True).stdout.decode("utf-8")
    except (OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"git is needed to know the files of the kit: {error}")


def kit_files():
    """The kit's files as git knows them: those it tracks and new ones that no .gitignore names. A kit that was run
    here has results, logs and prepared launchers in its folder, and all of that went into the zips."""
    root = ASSETS / KIT
    for name in sorted(set(git("ls-files", "-z", "--cached", "--others", "--exclude-standard").split("\0")) - {""}):
        path = root / name
        if path.is_file() and path.name != ".gitignore":
            yield path, name


def kit_is_committed():
    """Ends here when the kit differs from the commit: Setup writes the paths of this PC into config.ps1 and
    queue.txt, and a release must not carry them."""
    changed = git("status", "--porcelain", "--", ".").strip()
    if changed:
        sys.exit(f"assets/{KIT} has changes that are not committed:\n{changed}\nCommit or undo them first.")


def write_zip(target, entries):
    tmp = target.with_name(target.name + ".tmp")
    with zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED) as archive:
        for source, name in entries:
            info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, source if isinstance(source, bytes) else source.read_bytes())
    tmp.replace(target)
    print(target, len(entries), "files")


def build_kit():
    write_zip(ASSETS / f"{KIT}.zip", [(path, f"{KIT}/{rel}") for path, rel in kit_files()])


INTERNAL_NOTE = """INTERNAL TEST BUILD. NOT A RELEASE. Please do not share or publish it.

Macabre Bench Tool {version}, commit {commit} of https://github.com/ScikuVRC/Macabre-Bench-Tool
The app still shows v{version}.
Bench rules: {rules}. Don't rank its results together with results from other rules.

Macabre Bench Tool and Meridian: GPL-3.0-only, see LICENSE, CREDITS.md and runner/CREDITS.md.
"""


APP = "Macabre-Bench-Tool"
FOLDER = "Macabre Bench Tool"


def program_files(exe, top):
    """What every zip holds, in the folder `top`."""
    entries = [(exe, f"{top}/{APP}.exe")]
    entries += [(exe.with_name(tool), f"{top}/{tool}") for tool in TOOLS]
    entries += [(path, f"{top}/{path.name}") for path in NOTICES]
    entries += [(RUNNER_BUILD / name, f"{top}/runner/{name}") for name in RUNNER_PROGRAMS]
    entries += [(RUNNER / name, f"{top}/runner/{name}") for name in RUNNER_NOTICES]
    entries += [(path, f"{top}/runner/{path.relative_to(RUNNER).as_posix()}")
                for path in sorted((RUNNER / "routes").glob("*.json"))]
    # The runner takes PresentMon from its own folder. It is the same file as the kit's.
    entries += [(ASSETS / KIT / "tools" / name, f"{top}/runner/tools/{name}") for name in ("PresentMon.exe", "PresentMon-LICENSE.txt")]
    entries += [(path, f"{top}/{KIT}/{rel}") for path, rel in kit_files()]
    return entries


def build_release(exe, outdir, commit=None):
    kit_is_committed()
    if exe.name.lower() != "meridian-egui.exe":
        sys.exit("Windows packages require meridian-egui.exe. Build with cargo build --release --locked -p meridian-egui -p meridian --bins.")
    for program in (exe, *(exe.with_name(tool) for tool in TOOLS), *(RUNNER_BUILD / name for name in RUNNER_PROGRAMS)):
        if not program.is_file():
            sys.exit(f"{program} is missing. Build the app and runner/ with cargo build --release --locked.")
        if re.search(rb"[A-Za-z]:[\\/]Users[\\/]", program.read_bytes(), re.I):
            sys.exit(f"{program.name} contains a home folder path. Build it with "
                     'RUSTFLAGS="--remap-path-prefix <home>\\.cargo=cargo".')
    # The runner refuses every other camera DLL, but only if it was built after it (crates/meridian-egui/build.rs).
    runner, camera = ((RUNNER_BUILD / name).read_bytes() for name in RUNNER_PROGRAMS)
    if hashlib.sha256(camera).hexdigest().encode() not in runner:
        sys.exit("meridian-runner.exe does not know the SHA-256 of runner_camera.dll. "
                 "Build both with cargo build --release --locked -p meridian-egui -p meridian --bins.")
    version = json.loads((REPO / "src-tauri" / "tauri.conf.json").read_text("utf-8"))["version"]
    outdir.mkdir(parents=True, exist_ok=True)
    if commit:
        top = f"{FOLDER} INTERNAL TEST"
        rules = json.loads((ASSETS / KIT / "fair" / "switches.json").read_text("utf-8"))["rules"]
        note = INTERNAL_NOTE.format(version=version, commit=commit, rules=rules)
        zips = {f"{APP}-{version}-INTERNAL-TEST-{commit}-win-x64.zip": program_files(exe, top) + [
            (note.replace("\n", "\r\n").encode(), f"{top}/INTERNAL-TEST.txt")]}
    else:
        zips = {f"{APP}-{version}-win-x64.zip": program_files(exe, FOLDER)}
    for name, entries in zips.items():
        write_zip(outdir / name, entries)
        print("sha256", hashlib.sha256((outdir / name).read_bytes()).hexdigest())


def main():
    if sys.argv[1:] == ["kit"]:
        build_kit()
    elif len(sys.argv) == 4 and sys.argv[1] == "release":
        build_release(pathlib.Path(sys.argv[2]).resolve(), pathlib.Path(sys.argv[3]))
    elif len(sys.argv) == 4 and sys.argv[1] == "internal":
        build_release(pathlib.Path(sys.argv[2]).resolve(), REPO / "artifacts", sys.argv[3])
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
