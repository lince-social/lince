import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


SOURCE = "lince-source.tar.gz"


def package_source(revision):
    output = Path("source-artifacts").resolve()
    output.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch, "lince")
        root.mkdir()
        with subprocess.Popen(["git", "-C", Path(__file__).resolve().parents[2], "archive", "--format=tar", revision], stdout=subprocess.PIPE) as archive:
            subprocess.run(["tar", "-xf", "-", "-C", root], stdin=archive.stdout, check=True)
            if archive.wait():
                raise RuntimeError("Unable to export the release commit")
        (root / "revision").write_text(revision + "\n", encoding="ascii")
        shutil.copyfile(root / "institute/packaging/source-build.md", root / "BUILD.md")
        vendor = subprocess.run(["cargo", "vendor", "--locked", "--versioned-dirs", "vendor"],
                                cwd=root, capture_output=True, text=True)
        if vendor.returncode:
            raise RuntimeError(vendor.stderr[-4096:])
        subprocess.run([sys.executable, "-B", "institute/packaging/notices.py", "all",
                        root / "THIRD-PARTY.txt"], cwd=Path(__file__).resolve().parents[2], check=True)
        with (root / ".cargo/config.toml").open("a", encoding="utf-8") as config:
            config.write("\n" + vendor.stdout)
        env = dict(os.environ, CARGO_HOME=str(Path(scratch, "empty-cargo-home")), CARGO_NET_OFFLINE="true")
        subprocess.run(["cargo", "metadata", "--frozen", "--format-version", "1"],
                       env=env, cwd=root, stdout=subprocess.DEVNULL, check=True)
        compressor = "pigz -1 -n" if shutil.which("pigz") else "gzip -1 -n"
        destination = output / SOURCE
        subprocess.run(["tar", "--sort=name", "--mtime=@0", "--owner=0", "--group=0",
                        "--numeric-owner", "-I", compressor, "-cf", destination, "lince"],
                       cwd=scratch, check=True)
        return destination
