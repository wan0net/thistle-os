"""Exercise the vendor checker against disposable local Git repositories."""

from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


class VendorCheckTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="thistle-tk-vendor-")
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        self.upstream = root / "upstream"
        self.os_repo = root / "os"
        for repo in (self.upstream, self.os_repo):
            repo.mkdir()
            self.git(repo, "init", "--object-format=sha1")
            self.git(repo, "config", "core.filemode", "true")

        (self.upstream / "toolkit.txt").write_text("toolkit\n")
        self.git(self.upstream, "add", "--", "toolkit.txt")
        self.git(
            self.upstream, "-c", "user.name=Vendor Test",
            "-c", "user.email=vendor-test@example.invalid", "commit", "-m", "Toolkit",
        )
        self.pin = self.git(self.upstream, "rev-parse", "HEAD").strip()

        self.vendor = self.os_repo / "crates/thistle-tk"
        self.vendor.mkdir(parents=True)
        self.vendor_file = self.vendor / "toolkit.txt"
        shutil.copyfile(self.upstream / "toolkit.txt", self.vendor_file)
        self.pin_file = self.vendor.parent / "thistle-tk.rev"
        self.pin_file.write_text(self.pin + "\n")
        self.git(self.os_repo, "add", "--", "crates")

        tools = self.os_repo / "tools"
        tools.mkdir()
        self.checker = tools / "check_thistle_tk_vendor.py"
        shutil.copyfile(Path(__file__).with_name(self.checker.name), self.checker)

    @staticmethod
    def git(repo, *args):
        return subprocess.run(
            ["git", "-C", repo, *args], check=True, capture_output=True, text=True,
        ).stdout

    def run_checker(self, *args):
        return subprocess.run(
            [sys.executable, self.checker, *args], capture_output=True, text=True,
        )

    def check_snapshot(self):
        return self.run_checker("--upstream", self.upstream)

    def test_matching_snapshot(self):
        result = self.check_snapshot()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"matches {self.pin}", result.stdout)

    def test_unstaged_pin_change(self):
        self.pin_file.write_text("0" * 40 + "\n")
        with self.subTest(command="--upstream"):
            result = self.check_snapshot()
            self.assertEqual(result.returncode, 0, result.stderr)
        with self.subTest(command="--print-pin"):
            result = self.run_checker("--print-pin")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout, self.pin + "\n")

    def test_malformed_staged_pin(self):
        self.pin_file.write_text("invalid\n")
        self.git(self.os_repo, "add", "--", self.pin_file)
        self.pin_file.write_text(self.pin + "\n")
        for args in (("--upstream", self.upstream), ("--print-pin",)):
            with self.subTest(command=args[0]):
                result = self.run_checker(*args)
                self.assertEqual(result.returncode, 1)
                self.assertIn("must contain one 40-hex commit ID", result.stderr)

    def test_staged_extra_file(self):
        extra = self.vendor / "extra.txt"
        extra.write_text("extra\n")
        self.git(self.os_repo, "add", "--", extra)
        result = self.check_snapshot()
        self.assertEqual(result.returncode, 1)
        self.assertIn("extra b'extra.txt'", result.stderr)

    def test_staged_missing_file(self):
        self.git(self.os_repo, "rm", "--cached", "--", self.vendor_file)
        result = self.check_snapshot()
        self.assertEqual(result.returncode, 1)
        self.assertIn("missing b'toolkit.txt'", result.stderr)

    def test_staged_mode_change(self):
        self.git(self.os_repo, "update-index", "--chmod=+x", "--", self.vendor_file)
        result = self.check_snapshot()
        self.assertEqual(result.returncode, 1)
        self.assertIn("changed b'toolkit.txt'", result.stderr)


if __name__ == "__main__":
    unittest.main()
