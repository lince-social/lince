import hashlib
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import zipfile
from pathlib import Path

from release_source import SOURCE, package_source


LINUX = "x86_64-unknown-linux-gnu"
WINDOWS = "x86_64-pc-windows-msvc"
NATIVE = (WINDOWS, "aarch64-apple-darwin", "x86_64-apple-darwin")
PACKAGING = Path("institute/packaging")


def version():
    with open("Cargo.toml", "rb") as source:
        return tomllib.load(source)["workspace"]["package"]["version"]


def archive_name(target):
    suffix = "zip" if target == WINDOWS else "tar.gz"
    return f"lince-{target}.{suffix}"


def executable_name(target):
    return "lince.exe" if target == WINDOWS else "lince"


def resources(target):
    files = {
        "LICENSE": Path("LICENSE"),
        "COPYING": Path("COPYING"),
        "README.md": PACKAGING / "desktop-release.md",
        "share/licenses/lince/AGPL-3.0-only.txt": PACKAGING / "licenses/AGPL-3.0-only.txt",
    }
    fonts = Path("institute/assets/fonts")
    cjk = "NotoSansMonoCJK/NotoSansMonoCJKjp-Regular.otf"
    files[f"share/lince/fonts/{cjk}"] = fonts / cjk
    for name in ("Lato/OFL.txt", "NotoSansMonoCJK/OFL.txt", "NotoSansMonoCJK/CREDITS.txt"):
        files[f"share/licenses/lince/fonts/{name}"] = fonts / name
    if target == LINUX:
        files["share/licenses/smithay/LICENSE.txt"] = Path("crates/vendor/smithay/LICENSE.txt")
        files["share/wayland-sessions/lince.desktop"] = PACKAGING / "linux/wayland-sessions/lince.desktop"
        files["etc/ufw/applications.d/lince"] = PACKAGING / "linux/ufw/lince"
        for service in ("lince.xml", "lince-test.xml"):
            files[f"lib/firewalld/services/{service}"] = PACKAGING / "linux/firewalld" / service
    return files


def checksum(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def write_checksum(path):
    Path(f"{path}.sha256").write_text(f"{checksum(path)}  {path.name}\n", encoding="ascii")


def verify_checksum(path):
    digest = checksum(path)
    if Path(f"{path}.sha256").read_text().split() != [digest, path.name]:
        raise ValueError(f"Invalid checksum for {path.name}")
    return digest


def verify_info(info, target, revision, source):
    expected = {
        "version": version(),
        "revision": revision,
        "target": target,
        "source": source,
        "profile": "release",
        "opt_level": "3",
        "optimized": True,
        "instrumented": False,
        "features": {"ui": True, "instinct": True, "park": target == LINUX, "facade": True},
    }
    for key, value in expected.items():
        if info.get(key) != value:
            raise ValueError(f"Invalid {target} release {key}, expected {value!r}, found {info.get(key)!r}")


def build_info(executable):
    with tempfile.TemporaryDirectory() as scratch:
        home = Path(scratch)
        env = dict(os.environ, HOME=scratch, XDG_CONFIG_HOME=str(home / "config"),
                   XDG_DATA_HOME=str(home / "data"), XDG_STATE_HOME=str(home / "state"),
                   XDG_CACHE_HOME=str(home / "cache"), XDG_RUNTIME_DIR=str(home / "runtime"))
        return json.loads(subprocess.check_output([executable, "--build-info"], env=env, timeout=30))


def package(target, revision, source):
    if target not in (LINUX, *NATIVE):
        raise ValueError(f"Unsupported target {target}")
    executable = Path("target", target, "release", executable_name(target)).resolve(strict=True)
    if target == LINUX:
        with executable.open("rb") as binary:
            if binary.read(4) != b"\x7fELF" or executable.with_name(".lince-wrapped").exists():
                raise ValueError("Expected an unwrapped Linux executable")
    info = build_info(executable)
    verify_info(info, target, revision, source)
    stamp = Path("target/release-build-info.json")
    stamp.write_text(json.dumps(info) + "\n", encoding="utf-8")
    output = Path("binary-artifacts")
    output.mkdir(exist_ok=True)
    archive = output / archive_name(target)
    with tempfile.TemporaryDirectory(dir=output) as scratch:
        root = Path(scratch) / "lince"
        (root / "bin").mkdir(parents=True)
        shutil.copy2(executable, root / "bin" / executable.name)
        for name, path in resources(target).items():
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, root / name)
        shutil.copyfile(stamp, root / "build-info.json")
        (root / "revision").write_text(revision + "\n", encoding="ascii")
        offer = (PACKAGING / "licenses/SOURCE.txt").read_text(encoding="utf-8")
        (root / "SOURCE.txt").write_text(f"{source}\n{revision}\n\n{offer}", encoding="utf-8")
        subprocess.run([sys.executable, "-B", PACKAGING / "notices.py", target,
                        root / "THIRD-PARTY.txt"], check=True)
        if target == WINDOWS:
            with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, compresslevel=3) as contents:
                for path in sorted(root.rglob("*")):
                    if path.is_file():
                        contents.write(path, path.relative_to(scratch))
        else:
            with tarfile.open(archive, "w:gz", compresslevel=1) as contents:
                contents.add(root, arcname="lince")
    verify_archive(archive, target, revision, source)
    write_checksum(archive)
    Path(f"{archive}.target").write_text(target + "\n", encoding="ascii")


def verify_archive(path, target, revision, source):
    executable = f"lince/bin/{executable_name(target)}"
    expected = {"lince/" + name for name in resources(target)}
    expected.update({executable, "lince/build-info.json", "lince/revision",
                     "lince/SOURCE.txt", "lince/THIRD-PARTY.txt"})

    def verify(files, read):
        if sorted(files) != sorted(expected):
            raise ValueError(f"Invalid contents of {path}, expected one executable and its resources")
        if read("lince/revision").decode().strip() != revision:
            raise ValueError(f"Wrong revision in {path}")
        if read("lince/SOURCE.txt").decode().splitlines()[:2] != [source, revision]:
            raise ValueError(f"Wrong source in {path}")
        if not read("lince/THIRD-PARTY.txt"):
            raise ValueError(f"Missing notices in {path}")
        verify_info(json.loads(read("lince/build-info.json")), target, revision, source)

    if target == WINDOWS:
        with zipfile.ZipFile(path) as contents:
            verify(contents.namelist(), contents.read)
    else:
        with tarfile.open(path, "r:gz") as contents:
            files = [member for member in contents if not member.isdir()]
            if any(not f.isfile() for f in files) or [f.name for f in files if f.mode & 0o111] != [executable]:
                raise ValueError(f"Expected only {executable} to be executable")
            verify([f.name for f in files], lambda name: contents.extractfile(name).read())


def manifest(directory, repository, revision, tag, all_desktops):
    targets = (LINUX, *NATIVE) if all_desktops else (LINUX,)
    files = {archive_name(target) + suffix for target in targets for suffix in ("", ".target", ".sha256")}
    files.update([SOURCE, SOURCE + ".sha256"])
    actual = {path.name for path in directory.iterdir()}
    if actual != files:
        raise ValueError(f"Missing or unexpected release assets {sorted(actual ^ files)}")
    base = f"https://github.com/{repository}/releases/download/{tag}"
    source = directory / SOURCE
    source_digest = verify_checksum(source)
    with tarfile.open(source, "r:gz") as contents:
        if contents.extractfile("lince/revision").read().decode().strip() != revision:
            raise ValueError("Wrong source revision")
        for name in ("BUILD.md", "COPYING", "THIRD-PARTY.txt", "Cargo.lock", ".cargo/config.toml", "flake.lock"):
            if not contents.getmember("lince/" + name).isfile():
                raise ValueError(f"Missing {name} in source")
        if not contents.getmember("lince/vendor").isdir():
            raise ValueError("Missing Cargo dependencies")
    assets = []
    for target in targets:
        name = archive_name(target)
        path = directory / name
        digest = verify_checksum(path)
        if Path(f"{path}.target").read_text().strip() != target:
            raise ValueError(f"Wrong target for {name}")
        verify_archive(path, target, revision, f"{base}/{SOURCE}")
        assets.append({
            "name": name,
            "url": f"{base}/{name}",
            "sha256": digest,
            "target": target,
            "kind": "desktop",
        })
    rolling = tag.startswith("rolling-")
    return {
        "version": version() if rolling else tag.removeprefix("v"),
        "revision": revision,
        "channel": "rolling" if rolling else tag,
        "source": {"url": f"{base}/{SOURCE}", "sha256": source_digest},
        "assets": assets,
    }


if __name__ == "__main__":
    revision = os.environ["GITHUB_SHA"]
    if sys.argv[1:] == ["package"]:
        package(os.environ["BUILD_TARGET"], revision, os.environ["LINCE_SOURCE_URL"])
    elif sys.argv[1:] == ["source"]:
        write_checksum(package_source(revision))
    elif sys.argv[1:] == ["manifest"]:
        directory = Path("release-artifacts")
        tag = os.environ.get("ROLLING_TAG") or os.environ["GITHUB_REF_NAME"]
        data = manifest(directory, os.environ["GITHUB_REPOSITORY"], revision, tag,
                        os.environ["ALL_DESKTOPS"] == "true")
        (directory / "lince-update.json").write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
    else:
        raise SystemExit("Expected package, source or manifest")
