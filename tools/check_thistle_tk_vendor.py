"""Compare the staged toolkit snapshot with the pinned upstream Git tree."""

import argparse
import os
from pathlib import Path
import re
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[1]
VENDOR = b"crates/thistle-tk/"


def git(repo, *args):
    return subprocess.check_output(
        ["git", "-C", repo, *args],
        env={**os.environ, "GIT_NO_LAZY_FETCH": "1"},
    )


def upstream_files(repo, pin):
    files = {}
    for entry in git(repo, "ls-tree", "-rz", "--full-tree", pin).split(b"\0")[:-1]:
        metadata, path = entry.split(b"\t", 1)
        if path != b".github" and not path.startswith(b".github/"):
            mode, _, oid = metadata.split()
            files[path] = (mode, oid)
    return files


def vendor_files():
    files = {}
    for entry in git(ROOT, "ls-files", "--stage", "-z", "--", VENDOR.decode()).split(b"\0")[:-1]:
        metadata, path = entry.split(b"\t", 1)
        mode, oid, stage = metadata.split()
        if stage != b"0":
            raise ValueError(f"Unmerged vendor path {path!r}")
        files[path[len(VENDOR):]] = (mode, oid)
    return files


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    command = parser.add_mutually_exclusive_group(required=True)
    command.add_argument("--print-pin", action="store_true")
    command.add_argument("--upstream", type=Path, metavar="CHECKOUT")
    args = parser.parse_args()

    try:
        raw_pin = git(ROOT, "show", ":crates/thistle-tk.rev")
        if not re.fullmatch(rb"[0-9a-fA-F]{40}\n?", raw_pin):
            raise ValueError("crates/thistle-tk.rev must contain one 40-hex commit ID")
        pin = raw_pin.strip().decode("ascii").lower()
        if args.print_pin:
            print(pin)
            return 0

        head = git(args.upstream, "rev-parse", "--verify", "HEAD^{commit}").strip()
        if head != pin.encode("ascii"):
            raise ValueError(f"Upstream checkout must be at pinned commit {pin}")

        expected = upstream_files(args.upstream, pin)
        actual = vendor_files()
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        print(f"Toolkit vendor check failed: {exc}", file=sys.stderr)
        return 1

    if actual != expected:
        print(f"Toolkit vendor drift against {pin}:", file=sys.stderr)
        for path in sorted(expected.keys() | actual.keys()):
            if path not in actual:
                print(f"  missing {path!r}", file=sys.stderr)
            elif path not in expected:
                print(f"  extra {path!r}", file=sys.stderr)
            elif actual[path] != expected[path]:
                print(f"  changed {path!r}", file=sys.stderr)
        return 1

    print(f"Toolkit vendor snapshot matches {pin} ({len(actual)} tracked files)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
