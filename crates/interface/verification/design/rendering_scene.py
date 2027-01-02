import argparse
from pathlib import Path


def route(seconds, portal, cold=False, height=1200):
    cases = Path(__file__).resolve().parents[2] / "cases"
    fixture = "earth-portal-grid.case" if portal else "earth-grid.case"
    grid = (cases / fixture).read_text().split("edit on\n", 1)[1]
    grid, movement = grid.split("press D\n", 1)
    if not movement.startswith("sample ") or grid.count("stress grid ") != 1:
        raise ValueError("Check the Earth grid case format")
    grid = "edit on\n" + grid
    if height == 1080:
        clocks = 'stress grid "Time Castle" 20 15'
        if clocks not in grid:
            raise ValueError("Check the Earth grid layout")
        grid = grid.replace(clocks, 'stress grid "Time Castle" 25 12')
    if cold:
        grid = grid.replace('wait gone button "Dismiss"\n', "", 1)
    yield grid.rstrip()
    yield "sample 0.75"
    total = 2 * seconds
    for i in range(total + 1):
        key = "D" if i % 2 == 0 else "A"
        yield f"press {key}"
        yield "sample 0.25" if i in (0, total) else "sample 0.5"
        yield f"release {key}"
        if not i:
            yield 'snapshot "pan"'
        if i == seconds:
            yield 'snapshot "midway"'
    yield "settle 0.8"
    yield 'snapshot "after"'
    yield "sample 1.0"
    yield "tree"


def main():
    parser = argparse.ArgumentParser(description="Make a repeatable Earth driver case for measured builds")
    parser.add_argument("--seconds", type=int, default=60, choices=range(1, 121), metavar="1-120")
    parser.add_argument("--height", type=int, choices=(1080, 1200), default=1200,
                        help="Fit 300 live clocks at 1920×1080 or 1920×1200")
    parser.add_argument("--portal", action="store_true")
    parser.add_argument("--cold", action="store_true", help="Start while workspace creation notifications can still cover the scene")
    args = parser.parse_args()
    case = "door_load" if args.portal else "city_load"
    print(f"case {case}\ntags workspace scale stress\noutput 1920x{args.height}")
    print(f'timeout {200 + 3 * args.seconds}\npatience 40\ndata "{case}"\n')
    print(*route(args.seconds, args.portal, args.cold, args.height), sep="\n")


if __name__ == "__main__":
    main()
