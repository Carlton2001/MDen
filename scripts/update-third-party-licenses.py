"""Generate and verify MDen distribution notices from locked Cargo sources."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
REPORT = Path("licenses/dependencies/THIRD-PARTY-NOTICES.md")
INDEX = REPORT.with_name("inputs.json")
TEMPLATE = "scripts/third-party-notices.hbs"
NOTICE = re.compile(r"^(NOTICES?|COPYRIGHT|AUTHORS)([-_.].*)?$", re.I)


def hashes():
    paths = [Path(name) for name in ("Cargo.lock", "Cargo.toml", "about.toml", TEMPLATE,
                                     "scripts/update-third-party-licenses.py", REPORT)]
    paths.extend(Path("crates").glob("*/Cargo.toml"))
    return {path.as_posix(): hashlib.sha256(path.read_bytes().replace(b"\r\n", b"\n")).hexdigest()
            for path in sorted(paths, key=Path.as_posix)}


def generate(temporary, offline):
    command = ["cargo", "about", "generate", "--locked", "--fail", "--output-file", str(temporary)]
    if offline:
        command.append("--offline")
    subprocess.run([*command, TEMPLATE], check=True)
    if temporary.stat().st_size == 0:
        sys.exit("Empty third-party notices.")
    metadata = json.loads(subprocess.run(["cargo", "metadata", "--locked", "--offline", "--format-version", "1"],
                                         check=True, capture_output=True).stdout)
    supplement = ["\n# Additional upstream notices\n\nOriginal NOTICE, COPYRIGHT and AUTHORS files, "
                  "identified by package and source path.\n"]
    for package in sorted(metadata["packages"], key=lambda package: (package["name"], package["version"], package["source"] or "")):
        if not package["source"]:
            continue
        root = Path(package["manifest_path"]).parent
        for file in sorted(path for path in root.rglob("*") if NOTICE.match(path.name) and path.is_file()):
            contents = file.read_text(encoding="utf-8", errors="strict")
            # A fence longer than any run in the upstream text preserves it verbatim.
            fence = "~" * max(3, 1 + max((len(run) for run in re.findall("~+", contents)), default=0))
            supplement.append(f"\n## {package['name']} {package['version']} â€” {file.relative_to(root).as_posix()}\n\n"
                              f"Source: {package['source']}\n\n{fence}text\n{contents}\n{fence}\n")
    with temporary.open("a", encoding="utf-8") as notices:
        notices.writelines(supplement)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--offline", action="store_true")
    mode.add_argument("--check", action="store_true")
    args = parser.parse_args()
    os.chdir(ROOT)
    if not args.check:
        REPORT.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=REPORT.parent) as directory:
            temporary = Path(directory) / REPORT.name
            generate(temporary, args.offline)
            temporary.replace(REPORT)
            index = Path(directory) / INDEX.name
            index.write_text(json.dumps(hashes(), indent=2) + "\n", encoding="utf-8")
            index.replace(INDEX)
    if not INDEX.exists() or not REPORT.exists() or json.loads(INDEX.read_text()) != hashes():
        sys.exit("Missing or stale notices. Run scripts/update-third-party-licenses.py.")


if __name__ == "__main__":
    main()
