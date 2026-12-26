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


LINUX = "x86_64-unknown-linux-gnu"
WINDOWS = "x86_64-pc-windows-msvc"
NATIVE = (WINDOWS, "aarch64-apple-darwin", "x86_64-apple-darwin")


def version():
    with open("Cargo.toml", "rb") as source:
        return tomllib.load(source)["workspace"]["package"]["version"]


def archive_name(target):
    suffix = "zip" if target == WINDOWS else "tar.gz"
    return f"lince-{target}.{suffix}"


def executable_name(target):
    return "lince.exe" if target == WINDOWS else "lince"


def checksum(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_info(info, target, revision):
    linux = target == LINUX
    expected = {
        "version": version(),
        "revision": revision,
        "target": target,
        "profile": "release",
        "opt_level": "3",
        "optimized": True,
        "instrumented": False,
        "features": {"ui": True, "instinct": True, "park": linux, "facade": linux},
    }
    for key, value in expected.items():
        if info.get(key) != value:
            raise ValueError(f"Invalid {target} release {key}, expected {value!r}, found {info.get(key)!r}")


def package(target, revision):
    if target not in NATIVE:
        raise ValueError(f"Unsupported native desktop target {target}")
    executable = Path("target", target, "release", executable_name(target)).resolve(strict=True)
    with tempfile.TemporaryDirectory() as scratch:
        home = Path(scratch)
        env = dict(os.environ, HOME=scratch, XDG_CONFIG_HOME=str(home / "config"),
                   XDG_DATA_HOME=str(home / "data"), XDG_STATE_HOME=str(home / "state"),
                   XDG_CACHE_HOME=str(home / "cache"))
        info = json.loads(subprocess.check_output([executable, "--build-info"], env=env, timeout=30))
    verify_info(info, target, revision)
    output = Path("binary-artifacts")
    output.mkdir(exist_ok=True)
    archive = output / archive_name(target)
    with tempfile.TemporaryDirectory(dir=output) as scratch:
        root = Path(scratch) / "lince"
        (root / "bin").mkdir(parents=True)
        shutil.copy2(executable, root / "bin" / executable.name)
        shutil.copy2("LICENSE", root / "LICENSE")
        shutil.copy2("institute/packaging/desktop-release.md", root / "README.md")
        (root / "build-info.json").write_text(json.dumps(info) + "\n", encoding="utf-8")
        (root / "revision").write_text(revision + "\n", encoding="utf-8")
        fonts = Path("institute/assets/fonts")
        cjk = "NotoSansMonoCJK"
        font = "NotoSansMonoCJKjp-Regular.otf"
        destination = root / "share/lince/fonts" / cjk
        destination.mkdir(parents=True)
        shutil.copy2(fonts / cjk / font, destination / font)
        for family in ("Lato", cjk):
            license_dir = root / "share/licenses/lince/fonts" / family
            license_dir.mkdir(parents=True)
            shutil.copy2(fonts / family / "OFL.txt", license_dir / "OFL.txt")
        shutil.copy2(fonts / cjk / "CREDITS.txt", root / "share/licenses/lince/fonts" / cjk)
        if target == WINDOWS:
            with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, compresslevel=3) as contents:
                for path in sorted(root.rglob("*")):
                    if path.is_file():
                        contents.write(path, path.relative_to(scratch))
        else:
            with tarfile.open(archive, "w:gz", compresslevel=3) as contents:
                contents.add(root, arcname="lince")
    Path(f"{archive}.sha256").write_text(f"{checksum(archive)}  {archive.name}\n", encoding="ascii")
    Path(f"{archive}.target").write_text(target + "\n", encoding="ascii")


def verify_archive(path, target, revision):
    executable = f"lince/bin/{executable_name(target)}"
    if target == WINDOWS:
        with zipfile.ZipFile(path) as contents:
            if executable not in contents.namelist():
                raise ValueError(f"Missing {executable}")
            info = json.loads(contents.read("lince/build-info.json"))
            stamp = contents.read("lince/revision")
    else:
        with tarfile.open(path, "r:gz") as contents:
            binary = contents.getmember(executable)
            if not binary.isfile() or not binary.mode & 0o111:
                raise ValueError(f"Missing executable {executable}")
            info = json.load(contents.extractfile("lince/build-info.json"))
            stamp = contents.extractfile("lince/revision").read()
    if stamp.decode().strip() != revision:
        raise ValueError(f"Wrong revision in {path}")
    verify_info(info, target, revision)


def manifest(directory, repository, revision, tag, all_desktops):
    targets = (LINUX, *NATIVE) if all_desktops else (LINUX,)
    files = {archive_name(target) + suffix for target in targets for suffix in ("", ".target", ".sha256")}
    actual = {path.name for path in directory.iterdir()}
    if actual != files:
        raise ValueError(f"Missing or unexpected release assets {sorted(actual ^ files)}")
    assets = []
    for target in targets:
        name = archive_name(target)
        path = directory / name
        digest = checksum(path)
        if Path(f"{path}.sha256").read_text().split() != [digest, name]:
            raise ValueError(f"Invalid checksum for {name}")
        if Path(f"{path}.target").read_text().strip() != target:
            raise ValueError(f"Wrong target for {name}")
        verify_archive(path, target, revision)
        assets.append({
            "name": name,
            "url": f"https://github.com/{repository}/releases/download/{tag}/{name}",
            "sha256": digest,
            "target": target,
            "kind": "desktop",
        })
    rolling = tag.startswith("rolling-")
    return {
        "version": version() if rolling else tag.removeprefix("v"),
        "revision": revision,
        "channel": "rolling" if rolling else tag,
        "assets": assets,
    }


if __name__ == "__main__":
    revision = os.environ["GITHUB_SHA"]
    if sys.argv[1:] == ["package"]:
        package(os.environ["BUILD_TARGET"], revision)
    elif sys.argv[1:] == ["manifest"]:
        directory = Path("release-artifacts")
        tag = os.environ.get("ROLLING_TAG") or os.environ["GITHUB_REF_NAME"]
        data = manifest(directory, os.environ["GITHUB_REPOSITORY"], revision, tag,
                        os.environ["ALL_DESKTOPS"] == "true")
        (directory / "lince-update.json").write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
    else:
        raise SystemExit("Expected package or manifest")
