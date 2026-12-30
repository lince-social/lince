import argparse
import ast
import base64
import json
import shutil
import struct
import subprocess
from pathlib import Path

NAMES = [
    ("Approach", "approach", "walk", 109, "profile"),
    ("Rest", "rest", "rest", 250, "reverse_rest"),
    ("Leap", "leap", "leap", 185, "reverse_leap"),
    ("Seated", "sit", "sit", 384, "rear_sit"),
    ("Low swat", "swat", "swat", 156, "reverse_swat"),
    ("High swat", "reach", "reach", 429, "reverse_reach"),
]


def inline(mime, p):
    return "data:" + mime + ";base64," + base64.b64encode(p.read_bytes()).decode("ascii")


def build(args):
    src = Path(__file__).resolve().parent
    target = args.output.resolve()
    target.parent.mkdir(parents=True, exist_ok=True)
    pack = target.parent / (target.stem + "-view")
    pack.mkdir(parents=True, exist_ok=True)

    def include(path, mime="image/png"):
        if args.single:
            return inline(mime, path)
        dst = pack / path.name
        if dst.resolve() != path.resolve():
            shutil.copyfile(path, dst)
        return pack.name + "/" + dst.name

    with args.binary.open("rb") as f:
        if f.read(4) not in (b"LYX4", b"LYX5"):
            raise ValueError("Check the Lince playback cache")
        f.seek(4)
        joints, fps = struct.unpack("<HH", f.read(4))
        f.seek(0)
        new = f.read(4) == b"LYX5"
        f.seek(8 + (20 if new else 18))
        frames = struct.unpack("<H", f.read(2))[0] - 1
    info = {
        "frames": frames,
        "fps": fps,
        "bones": joints,
        "geometry": pack.name + "/model.js",
        "photos": [],
        "note": args.note,
    }
    facets = json.loads(args.facets.read_text())
    with args.binary.open("rb") as f:
        f.seek(98 if new else 96)
        names = [f.read(88).split(b"\0")[0].decode() for _ in range(joints)]
        if names != facets["bones"]:
            raise ValueError("Mismatched armature")
        motion = f.read(frames * joints * 48)
        if len(motion) != frames * joints * 48:
            raise ValueError("Truncated animation")
        facets["motion"] = base64.b64encode(motion).decode("ascii")
    info["facets"] = facets
    expr = ast.parse(args.poses.read_text()).body[0]
    if not isinstance(expr, ast.Assign) or not isinstance(expr.value, ast.Call):
        raise TypeError("Expected the six Blender pose rows")
    poses = ast.literal_eval(expr.value.args[0])
    if len(poses) != 6:
        raise ValueError("Expected the six Blender pose rows")

    def daylight(short, view):
        copy = args.day / (short + ".png")
        if copy.is_file():
            return include(copy)
        native = next(args.day.rglob("snow-" + view + ".png"), None)
        if native is None:
            raise FileNotFoundError("Missing snow-" + view + ".png")
        return include(native)

    views = ["01_walk", "02_rest", "03_leap", "04_seated", "05_swat", "06_reach"]
    for i, (label, clip, key, frame, angle) in enumerate(NAMES):
        source = next(args.references.glob(f"*-{i + 1}.png"))
        page = {
            "title": label,
            "clip": clip,
            "frame": frame,
            "camera": poses[i][:6],
            "tall": i in [3, 5],
            "source": include(source),
            "snow": daylight(key, views[i]),
            "head": daylight((key if i else "") + "face", f"face_{i + 1}"),
        }
        if args.turns:
            counterpart = next(args.turns.rglob("neutral-" + angle + ".png"), None)
            if counterpart:
                page["opposite"] = include(counterpart)
        info["photos"].append(page)
    film = pack / "eurasian.mp4"
    video = args.references / "eurasian_lynx_walking.mp4"
    if not film.exists() or film.stat().st_mtime < video.stat().st_mtime:
        subprocess.run(
            [
                "ffmpeg",
                "-nostdin",
                "-loglevel",
                "error",
                "-y",
                "-i",
                str(video),
                "-map",
                "0:v:0",
                "-c:v",
                "copy",
                "-map_metadata",
                "-1",
                "-an",
                "-movflags",
                "+faststart",
                str(film),
            ],
            check=True,
        )
    info["movie"] = include(film, "video/mp4")
    page = (src / "index.html").read_text()
    attrs = (
        "const library="
        + json.dumps(info, ensure_ascii=True, separators=(",", ":")).replace("<", "\\u003c")
        + ";"
    )
    bundle = {
        "facets.js": (src / "facets.js").read_text(),
        "scene.js": (src / "scene.js").read_text(),
        "studio.js": (src / "studio.js").read_text(),
        "library.js": attrs,
    }
    geometry = 'window.geometry="' + base64.b64encode(args.binary.read_bytes()).decode("ascii") + '";'
    if args.single:
        for name, script in bundle.items():
            if name == "library.js":
                script += geometry
            page = page.replace('<script src="' + name + '"></script>', "<script>" + script + "</script>")
        page = page.replace(
            '<link rel="stylesheet" href="studio.css">',
            "<style>" + (src / "studio.css").read_text() + "</style>",
        )
    else:
        bundle["model.js"] = geometry
        bundle["studio.css"] = (src / "studio.css").read_text()
        for name, body in bundle.items():
            dst = pack / name
            temp = dst.with_suffix(dst.suffix + ".part")
            temp.write_text(body)
            temp.replace(dst)
            page = page.replace('="' + name + '"', '="' + pack.name + "/" + name + '"')
    tmp = target.with_suffix(".html.part")
    tmp.write_text(page)
    tmp.replace(target)
    print(target, frames, "frames", joints, "bones", len(info["photos"]), "comparisons")


def options():
    p = argparse.ArgumentParser()
    p.add_argument("output", type=Path)
    for name in ["binary", "poses", "references", "day", "turns", "facets"]:
        p.add_argument("--" + name, type=Path, required=name != "turns")
    p.add_argument("--note", default="")
    p.add_argument("--single", action="store_true")
    return p.parse_args()


if __name__ == "__main__":
    build(options())
