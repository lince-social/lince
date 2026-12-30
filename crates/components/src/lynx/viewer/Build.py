import argparse
import ast
import base64
import json
import os
import shutil
import struct
import subprocess
import tempfile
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


def gallery(args, target, pack):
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
    if args.external_silver:
        if args.single:
            raise ValueError("A single-file viewer embeds its winter model")
        info["geometry"] = Path(os.path.relpath(args.external_silver.resolve(), target.parent)).as_posix()
    expr = ast.parse(args.poses.read_text()).body[0]
    if not isinstance(expr, ast.Assign) or not isinstance(expr.value, ast.Call):
        raise TypeError("Expected the six Blender pose rows")
    poses = ast.literal_eval(expr.value.args[0])
    if len(poses) != 6:
        raise ValueError("Expected the six Blender pose rows")

    def daylight(short, view):
        copy = args.day / (short + ".png")
        if copy.is_file():
            return copy
        native = next(args.day.rglob("snow-" + view + ".png"), None)
        if native is None:
            raise FileNotFoundError("Missing snow-" + view + ".png")
        return native

    views = ["01_walk", "02_rest", "03_leap", "04_seated", "05_swat", "06_reach"]
    for i, (label, clip, key, frame, angle) in enumerate(NAMES):
        source = next(args.references.glob(f"*-{i + 1}.png"))
        snow = daylight(key, views[i])
        thumb = pack / (key + "-thumb.jpg")
        if not thumb.exists() or thumb.stat().st_mtime < snow.stat().st_mtime:
            subprocess.run(
                [
                    "ffmpeg",
                    "-nostdin",
                    "-loglevel",
                    "error",
                    "-y",
                    "-i",
                    str(snow),
                    "-vf",
                    "scale=320:240:force_original_aspect_ratio=decrease",
                    "-frames:v",
                    "1",
                    "-q:v",
                    "3",
                    "-threads",
                    "1",
                    str(thumb),
                ],
                check=True,
            )
        page = {
            "title": label,
            "clip": clip,
            "frame": frame,
            "camera": poses[i][:6],
            "tall": i in [3, 5],
            "source": include(source),
            "snow": include(snow),
            "thumb": include(thumb, "image/jpeg"),
            "head": include(daylight((key if i else "") + "face", f"face_{i + 1}")),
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
    return info


def behavior(src, facets):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        wasm = root / "player.wasm"
        command = [
            "rustc",
            "--edition=2024",
            "--crate-type=cdylib",
            "--target=wasm32-unknown-unknown",
            "-Copt-level=s",
            "-Cpanic=abort",
            "-Cstrip=symbols",
            "-o",
            str(wasm),
            str(src / "Player.rs"),
        ]
        if sysroot := os.environ.get("LYNX_WASM_SYSROOT"):
            command.extend(["--sysroot", sysroot])
        subprocess.run(command, check=True, env={**os.environ, "LYNX_MODEL": str(facets.resolve())})
        return base64.b64encode(wasm.read_bytes()).decode("ascii")


def build(args):
    src = Path(__file__).resolve().parent
    target = args.output.resolve()
    target.parent.mkdir(parents=True, exist_ok=True)
    pack = target.parent / (target.stem + "-view")
    facets = args.facets.read_bytes()
    if facets[:4] != b"LXF1":
        raise ValueError("Check the compact lynx playback file")
    info = {"photos": []} if args.compact else gallery(args, target, pack)
    info["player"] = behavior(src, args.facets)
    page = (src / "index.html").read_text()
    attrs = (
        "const library="
        + json.dumps(info, ensure_ascii=True, separators=(",", ":")).replace("<", "\\u003c")
        + ";"
    )
    bundle = {
        "facets.js": (src / "facets.js").read_text(),
        "scene.js": (src / "scene.js").read_text(),
        "life.js": (src / "life.js").read_text(),
        "studio.js": (src / "studio.js").read_text(),
        "library.js": attrs,
    }
    geometry = (
        ""
        if args.compact
        else 'window.geometry="' + base64.b64encode(args.binary.read_bytes()).decode("ascii") + '";'
    )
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
        if args.external_silver:
            silver = args.external_silver.resolve()
            silver.parent.mkdir(parents=True, exist_ok=True)
            if silver.suffix != ".js":
                raise ValueError("Choose a JavaScript file for Silver")
            if not silver.exists() or silver.read_text() != geometry:
                temporary = silver.with_suffix(".js.part")
                temporary.write_text(geometry)
                temporary.replace(silver)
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
    print(target, len(facets), "model bytes", len(info["photos"]), "comparisons")


def options():
    p = argparse.ArgumentParser()
    p.add_argument("output", type=Path)
    p.add_argument("--facets", type=Path, default=Path(__file__).resolve().parents[1] / "facets.bin")
    p.add_argument("--compact", action="store_true", help="Create a standalone low-poly player")
    for name in ["binary", "poses", "references", "day", "turns"]:
        p.add_argument("--" + name, type=Path)
    p.add_argument("--note", default="")
    p.add_argument("--external-silver", type=Path)
    p.add_argument("--single", action="store_true")
    args = p.parse_args()
    if args.compact:
        args.single = True
    elif not all((args.binary, args.poses, args.references, args.day)):
        p.error("The gallery requires --binary, --poses, --references and --day")
    return args


if __name__ == "__main__":
    build(options())
