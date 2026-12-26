import json
import subprocess
import sys
from pathlib import Path


def dependencies(target):
    tree = subprocess.check_output([
        "cargo", "tree", "--locked", "--target", target, "-p", "lince",
        "--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}",
    ], text=True)
    selected = {tuple(line.split()[:2]) for line in tree.splitlines()}
    command = ["cargo", "metadata", "--locked", "--format-version", "1"]
    if target != "all":
        command.extend(["--filter-platform", target])
    metadata = json.loads(subprocess.check_output(command))
    packages = {}
    for package in metadata["packages"]:
        key = (package["name"], "v" + package["version"])
        if key in selected:
            if key in packages:
                raise ValueError(f"Ambiguous source for {key}")
            packages[key] = package
    if selected != packages.keys():
        raise ValueError(f"Missing dependency metadata for {selected - packages.keys()}")
    return [packages[key] for key in sorted(packages)]


def legal_files(directory):
    prefixes = ("license", "licence", "copying", "copyright", "notice", "credits", "third_party")
    for path in sorted(directory.iterdir()):
        if path.is_symlink() or not path.name.lower().startswith(prefixes):
            continue
        if path.is_file() and path.suffix.lower() not in {".rs", ".py", ".toml"}:
            yield path
        elif path.is_dir():
            yield from (p for p in sorted(path.rglob("*")) if p.is_file() and not p.is_symlink())


def package_notices(package):
    root = Path(package["manifest_path"]).parent
    files = set(legal_files(root))
    if package["license_file"]:
        path = root / package["license_file"]
        if path.is_file():
            files.add(path)
    if (package["source"] or "").startswith("git+"):
        for parent in (root, *root.parents):
            if (parent / ".git").exists():
                files.update(legal_files(parent))
                break
    return sorted(files)


def generate(target, destination):
    project = Path.cwd().resolve()
    texts = {}

    def record(path):
        text = path.read_text(encoding="utf-8-sig", errors="replace").strip()
        if not text or "\0" in text:
            return ""
        index = texts.setdefault(text, len(texts) + 1)
        return f" [{index}]"

    with destination.open("w", encoding="utf-8", newline="\n") as output:
        print(f"Lince for {target}\n\nCargo dependencies and their supplied notices\n", file=output)
        for package in dependencies(target):
            origin = package["source"]
            if not origin:
                origin = Path(package["manifest_path"]).resolve().parent.relative_to(project).as_posix()
            license_id = package["license"] or package["license_file"]
            if not license_id:
                raise ValueError(f"Missing licence for {package['name']}")
            print(f"{package['name']} {package['version']}  {license_id}  {origin}", file=output)
            if package["authors"]:
                print("  " + ", ".join(package["authors"]), file=output)
            references = "".join(dict.fromkeys(record(path) for path in package_notices(package)))
            if references:
                print(" " + references, file=output)
        print("\nNative programs, assets and other notices\n", file=output)
        for root in (Path("institute/assets"), Path("crates/interface/freedoom/vendor"),
                     Path("crates/interface/licenses"), Path("crates/fiote-castle/licenses")):
            for path in sorted(root.rglob("*")):
                if path.is_file() and (root.name == "licenses" or
                        path.name.lower().startswith(("ofl", "license", "copying", "credits", "notice"))):
                    print(f"{path.as_posix()}{record(path)}", file=output)
        for text, number in texts.items():
            print(f"\n[{number}]\n{text}", file=output)


if __name__ == "__main__":
    generate(sys.argv[1], Path(sys.argv[2]))
