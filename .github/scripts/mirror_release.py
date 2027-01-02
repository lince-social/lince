import hashlib
import json
import os
import re
import subprocess
import tempfile
import time
from pathlib import Path

LINUX = "lince-x86_64-unknown-linux-gnu.tar.gz"
FLAKE = "lince-flake.tar.gz"
FILES = (LINUX, LINUX + ".sha256", LINUX + ".target", FLAKE, FLAKE + ".sha256")
MIRROR = "main-binary"


def gh(*args):
    return subprocess.check_output(["gh", *args], text=True)


def api(path, *args):
    return gh("api", f"repos/{os.environ['GH_REPO']}/releases/{path}", *args)


def assets(release):
    return {asset["name"]: asset for asset in release["assets"]}


def current():
    return json.loads(api(f"tags/{MIRROR}"))


def matches(asset, digest):
    return asset is not None and asset["state"] == "uploaded" and asset["digest"] == digest


def verify(files, expected, suffix=""):
    for name, digest in expected.items():
        if not matches(files.get(name + suffix), digest):
            raise RuntimeError(f"Missing or incorrect release asset {name}{suffix}")


def rename(asset, name):
    api(f"assets/{asset['id']}", "--method", "PATCH", "-f", f"name={name}")


def remove(asset):
    api(f"assets/{asset['id']}", "--method", "DELETE")


def promote(staged, changed):
    try:
        for name in changed:
            if name in staged:
                if name + ".previous" in staged:
                    remove(staged[name + ".previous"])
                rename(staged[name], name + ".previous")
            rename(staged[name + ".next"], name)
        verify(assets(current()), changed)
    except (subprocess.CalledProcessError, RuntimeError):
        live = assets(current())
        for name in reversed(changed):
            old = live.get(name + ".previous")
            if old and name in staged and old["id"] == staged[name]["id"]:
                if name in live:
                    rename(live[name], name + ".next")
                rename(old, name)
        raise


def download(tag, directory, needed, expected):
    patterns = [arg for name in needed for arg in ("--pattern", name)]
    gh("release", "download", tag, "--dir", directory, *patterns)
    for name in needed:
        with (directory / name).open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        if f"sha256:{digest}" != expected[name]:
            raise ValueError(f"Wrong download digest for {name}")


def stage(directory, live, needed, changed):
    if needed:
        for name in needed:
            if name + ".next" in live:
                remove(live[name + ".next"])
            (directory / name).rename(directory / (name + ".next"))
        gh("release", "upload", MIRROR, *(directory / (name + ".next") for name in needed))
    staged = assets(current())
    verify(staged, changed, ".next")
    return staged


def release_notes(tag):
    repo = os.environ["GH_REPO"]
    source = f"https://github.com/{repo}/releases/download/{tag}/lince-source.tar.gz"
    notice = Path("institute/packaging/licenses/RELEASE-NOTE.md").read_text()
    return ("Native binaries and a prebuilt Nix flake from the latest successful main build.\n\n"
            f"{notice}\n[Download the corresponding source]({source})\n")


def mirror(tag, revision, create, directory):
    source = json.loads(api("latest"))
    if source["tag_name"] != tag:
        print(f"::notice::Skipping {tag}. Latest release is {source['tag_name']}.")
        return
    if not re.fullmatch(r"rolling-\d+-\d+", tag) or source["target_commitish"] != revision:
        raise ValueError(f"Unexpected release for {revision}")
    files = assets(source)
    expected = {name: files.get(name, {}).get("digest") for name in FILES}
    if not all(re.fullmatch(r"sha256:[0-9a-f]{64}", digest or "") for digest in expected.values()):
        raise ValueError("Missing SHA-256 digest on rolling release")
    verify(files, expected)
    release = None if create else current()
    live = {} if create else assets(release)
    changed = {name: digest for name, digest in expected.items() if not matches(live.get(name), digest)}
    needed = [name for name in changed if not matches(live.get(name + ".next"), changed[name])]
    if needed:
        download(tag, directory, needed, expected)
    if changed and not create:
        staged = stage(directory, live, needed, changed)
    if changed and json.loads(api("latest"))["tag_name"] != tag:
        print(f"::notice::A new release superseded {tag} during staging.")
        return
    notes = release_notes(tag)
    if create:
        gh("release", "create", MIRROR, "--prerelease", "--target", revision, "--title",
           "Lince main binaries", "--notes", notes, *(directory / name for name in FILES))
    else:
        if changed:
            promote(staged, changed)
        if (release["body"] or "").strip() != notes.strip():
            gh("release", "edit", MIRROR, "--notes", notes)
    published = assets(current())
    verify(published, expected)
    for name in FILES:
        for suffix in (".previous", ".next"):
            if name + suffix in published:
                remove(published[name + suffix])
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
        print(f"Verified {MIRROR} for {revision} from {tag}", file=summary)


def main():
    create = os.environ["ACTION"] == "create"
    for attempt in range(3):
        try:
            with tempfile.TemporaryDirectory() as scratch:
                mirror(os.environ["ROLLING_TAG"], os.environ["GITHUB_SHA"], create, Path(scratch))
            break
        except (subprocess.CalledProcessError, RuntimeError) as error:
            if attempt == 2:
                raise
            print(f"::warning::Mirror attempt {attempt + 1} failed, retrying. {error}")
            time.sleep(5 * 2**attempt)
            if create:
                try:
                    current()
                    create = False
                except subprocess.CalledProcessError:
                    pass


if __name__ == "__main__":
    main()
