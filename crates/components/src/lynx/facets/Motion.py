import numpy as np
from math import pi

lead = 56
intervals = np.array([30.0, 28.4, 27.7, 29.1, 28.5, 31.3, 28.6, 29.1, 27.4, 29.9])
lengths = np.array([862.0, 879.0, 889.0, 871.0, 861.0, 843.0, 857.0, 868.0, 887.0, 860.0])
cycle = int(round(intervals.sum()))
finish = lead + cycle + 60
stride_count = len(intervals)
origin_times = np.r_[0.0, np.cumsum(intervals[:-1])]
distances = np.r_[0.0, np.cumsum(lengths[:-1])]
sequence = np.arange(-5, stride_count + 6)
beat = sequence % stride_count
times = lead + origin_times[beat] + (sequence // stride_count) * cycle
offsets = {
    "Rf": np.zeros(10),
    "Lf": np.array([0.491, 0.511, 0.488, 0.482, 0.498, 0.512, 0.484, 0.501, 0.495, 0.508]),
    "Rh": np.array([0.747, 0.772, 0.748, 0.771, 0.763, 0.74, 0.774, 0.762, 0.78, 0.748]),
    "Lh": np.array([0.259, 0.248, 0.271, 0.237, 0.252, 0.275, 0.262, 0.249, 0.252, 0.263]),
}
print_times = {k: times + offsets[k][beat] * intervals[beat] for k in feet}


def cadence(t):
    return shape_line(t, times, sequence)


def advance(t):
    t = np.clip(t, 0.0, finish)

    def brake(q):
        edge = 19.0
        a = clamp(1.0 - q / edge)
        return edge * (a**3 - 0.5 * a**4)

    j = t + brake(t) - brake(finish - t)
    return shape_line(j, times, distances[beat] + (sequence // stride_count) * lengths.sum())


def track_variation(index, leg, signal):
    u = (index % stride_count) * 2.0 * pi / stride_count
    offset = feet.index(leg) * 1.783 + signal * 9.171
    return 0.62 * np.sin(u * (2 + signal % 3) + offset) + 0.38 * np.cos(
        u * (1 + signal % 4) - offset * 1.19
    )


def foot_events(k):
    proportion = (0.602 if k[1] == "f" else 0.593) + 0.018 * track_variation(sequence, k, 0)
    back = print_times[k]
    forward = back[1:]
    push = back[:-1] + np.diff(back) * proportion[:-1]
    if k[1] == "h":
        length = advance(push) - advance(back[:-1])
        excess = length - (507.0 - 10.0 * track_variation(sequence[:-1], k, 2))
        push -= 0.5 * (excess + np.sqrt(excess**2 + 49.0)) / 28.0
    return back, forward, push


def contact(j, k):
    back, forward, push = foot_events(k)
    i = np.searchsorted(back, j, side="right") - 1
    start = back[i]
    end = forward[i]
    release = push[i]
    duration = end - start
    phase = (j - start) / duration
    duty = (release - start) / duration
    low = np.maximum(0.0, release)
    high = np.minimum(finish, end)
    swing = clamp((j - low) / np.maximum(high - low, 0.01))
    return i, start, end, duty, phase, swing


def cycle_pulse(j, a, b, c):
    q = (j - lead - b + cycle * 0.5) % cycle - cycle * 0.5 + b
    return pulse(q, a, b, c)


def attention(j):
    def hold(a, b, c, d):
        q = (j - lead - a + cycle) % cycle + a
        return quint(q, a, b) * quint(q, d, c)

    glance = hold(7.0, 18.0, 32.0, 53.0)
    catch = hold(72.0, 88.0, 97.0, 117.0)
    down = hold(137.0, 156.0, 171.0, 203.0)
    survey = hold(202.0, 223.0, 233.0, 259.0)
    return glance, catch, down, survey


def main_line(j):
    q = cadence(j)
    t = q * (2.0 * pi)
    start = quint(j, 0.0, 21.0) * quint(j, finish, finish - 24.0)
    breath = np.sin(2.0 * pi * (j - lead) / cycle * 4.0 - 0.41)
    glance, catch, down, survey = attention(j)
    high = cycle_pulse(j, 145.0, 172.0, 197.0)
    take = np.cos(t - 1.98)
    low = np.cos(2.0 * t - 1.26)
    up = np.cos(2.0 * t - 3.86)
    gust = np.sin(2.0 * pi * (j - lead) / cycle * 3.0 - 1.64)
    sway = (12.4 + 1.2 * breath) * take
    lx = start * (-sway + 2.8 * glance - 2.3 * catch + 2.1 * gust)
    v = repeat(neutral, j)

    def look(t):
        a, b, c, d = attention(t)
        return -14.9 * a + 11.5 * b - 6.9 * c - 34.1 * d

    tilt = look(j)
    listen = cycle_pulse(j, 4.2, 8.4, 19.3)
    back = cycle_pulse(j, 158.0, 163.0, 172.0) + 0.62 * cycle_pulse(j, 173.0, 176.0, 181.0)
    track = cycle_pulse(j, 68.0, 75.0, 91.0) + 0.64 * cycle_pulse(j, 97.0, 101.0, 112.0)
    prickle = cycle_pulse(j, 243.0, 248.0, 263.0)
    twitch = cycle_pulse(j, 249.0, 253.0, 259.0)
    bob = up + 0.16 * gust * take
    tweak(
        v,
        height=534.7 - 10.43 * bob - 4.2 * low + 2.25 * breath - 5.66 * down + 3.38 * high,
        pelvis=-2.55 + 1.73 * low + 0.51 * breath + 0.36 * gust,
        spine=1.64 - 3.63 * bob - 1.6 * low + 0.71 * down + 0.19 * breath,
        chest=2.22 - 0.67 * bob + 1.71 * low + 0.6 * high - 0.72 * survey,
        lean=-3.43 * take + 0.62 * np.sin(t + 0.6) * breath + 0.45 * catch - 0.54 * down,
        look=2.99 * np.cos(t - 0.41) + 0.47 * gust + 0.114 * look(j - 5.0),
        neck=27.42
        - 1.93 * low
        + 1.36 * bob
        + 1.18 * np.sin(t - 0.8)
        + 6.61 * down
        - 4.37 * survey
        - 1.82 * glance,
        pan=-1.41 + 0.5 * look(j - 3.1) + 0.93 * np.cos(t - 0.57) + 1.18 * breath,
        nod=11.95
        + 0.72 * np.sin(2.0 * t - 0.52)
        + 0.72 * low
        + 1.14 * breath
        + 11.74 * down
        - 7.97 * survey
        - 2.32 * glance
        + 2.17 * back,
        turn=-3.4 + tilt + 0.94 * np.sin(t - 0.6) + 1.44 * gust,
        bank=1.09 * take + 1.36 * glance - 1.86 * catch - 2.7 * down + 0.61 * gust - 3.65 * survey,
        earL=20.6 + 2.84 * breath + 1.48 * np.sin(t - 1.35) - 12.24 * track + 8.83 * back + 12.03 * prickle,
        earR=19.81
        - 3.47 * gust
        - 1.57 * np.sin(t + 0.32)
        + 10.7 * listen
        - 14.67 * back
        - 7.32 * twitch
        + 9.38 * cycle_pulse(j, 196.0, 203.0, 214.0),
        fanL=4.12 + 1.23 * gust + 4.31 * track + 9.33 * prickle,
        fanR=3.08 - 2.02 * breath - 4.21 * listen + 7.45 * back - 4.73 * twitch,
        cupL=-6.4 + 0.67 * tilt - 21.3 * track + 17.9 * prickle + 3.77 * breath,
        cupR=7.4 - 0.58 * tilt - 22.45 * listen + 27.4 * back + 14.56 * twitch - 2.37 * gust,
    )
    for i in range(3):
        u = j - 1.73 * i
        freq = 2 * pi * cadence(u)
        wave = (
            cycle_pulse(u, 20.0, 36.0, 65.0)
            - 1.28 * cycle_pulse(u, 89.0, 99.0, 117.0)
            + 1.4 * cycle_pulse(u, 187.0, 196.0, 214.0)
            - 0.66 * cycle_pulse(u, 201.0, 208.0, 220.0)
        )
        drift = cycle_pulse(u, 112.0, 144.0, 182.0) + 0.75 * cycle_pulse(u, -34.0, -3.0, 24.0)
        curl = (
            0.94 * cycle_pulse(u, 8.0, 18.0, 39.0)
            + cycle_pulse(u, 182.0, 192.0, 209.0)
            + 0.64 * cycle_pulse(u, 213.0, 220.0, 248.0)
        )
        slow = 1.31 * cycle_pulse(u, 66.0, 81.0, 124.0) - 0.86 * cycle_pulse(u, 185.0, 199.0, 238.0)
        flick = (
            cycle_pulse(u, 40.0, 45.0, 53.0)
            - cycle_pulse(u, 47.0, 54.0, 61.0)
            + cycle_pulse(u, 224.0, 229.0, 243.0)
        )
        v[:, 19 + i] = (
            (29.6, 41.05, 58.13)[i]
            + (2.86 + 1.24 * i) * np.cos(2.0 * freq - 0.69)
            + (1.8 + 2.3 * i) * wave
            + (2.6 + 4.6 * i) * flick
            - (15.4 + 4.9 * i) * drift
            + (2.47 + 6.68 * i) * curl
            + 4.52 * slow
        )
        v[:, 22 + i] = (
            (6.13 + 3.46 * i) * np.sin(freq + 0.97 - 0.19 * i)
            + (3.53 + 3.89 * i) * wave
            + 4.01 * gust
            - 4.17 * drift
            + (7.82 + 3.95 * i) * slow
        )
    return combine(neutral, v, start), lx, start


def trace(k, j, body, lateral, start):
    fore = k[1] == "f"
    sign = 1.0 if k[0] == "L" else -1.0
    i, _, _, duty, phase, swing = contact(j, k)

    def var(n):
        return track_variation(sequence[i], k, n)

    pad = pad_goals(neutral)[k]
    background = advance(j)

    def plant(slot):
        t = print_times[k][slot]
        entry = t <= 0.0
        last = foot_events(k)[2][slot] >= finish - 2.0
        entry_age = quint(t, -6.0, 21.0)
        exit_age = quint(t, finish + 4.0, finish - 19.0)
        reach = (-541.0 if fore else 142.0) + 11.8 * track_variation(sequence[slot], k, 2)
        reach += (1.0 - entry_age) * (pad[1] - reach) * 0.44 + (1.0 - exit_age) * (pad[1] - reach) * 0.33
        width = (54.0 if fore else 62.0) + 8.77 * track_variation(sequence[slot], k, 4)
        lane = sign * width + 3.26 * track_variation(sequence[slot], k, 5)
        yaw = sign * ((2.24 if fore else 3.11) + 2.92 * track_variation(sequence[slot], k, 3))
        rest = shifted(neutral, k + ("pivot" if fore else "turn")) + shifted(neutral, k + "twist")
        return (
            np.where(entry | last, pad[0], lane),
            np.where(
                entry, pad[1] - advance(0.0), np.where(last, pad[1] - advance(finish), reach - advance(t))
            ),
            np.where(entry | last, rest, yaw),
        )

    x, y, az = plant(i)
    xx, yy, bz = plant(i + 1)
    step_length = np.hypot(xx - x, yy - y)
    moving = clamp(step_length / 715.0) ** 0.54
    step = 0.59 * quint(swing) + 0.41 * ease(swing)
    step += 0.027 * var(6) * np.sin(pi * swing) ** 2
    step += (1.0 - step) * 0.58 * ease(swing, 0.265, 0.89)
    gate = quint(j, 0.0, 4.0) * quint(j, finish, finish - 4.0)
    pace = moving * gate
    unroll = np.where(phase < duty, (phase - duty) / (1.0 - duty), swing)
    high = cycle_pulse(j, 151.0, 170.0, 192.0) * (1.0 if k == "Lf" else 0.39)
    pull = swing + 0.034 * var(5) * np.sin(pi * swing) ** 2
    fold = pulse(pull, 0.0, 0.409, 0.921)
    air = np.sin(pi * pull) ** 1.84
    trail = pulse(pull, 0.29, 0.696, 0.997)
    settle = quint(phase, 0.01, 0.256) * quint(phase, 0.73, 0.337)
    reach = np.cos(2.0 * pi * (phase - 0.052))
    arc = np.sin(2.0 * pi * phase)
    unloading = pulse(phase, duty - 0.135, duty, 0.864)
    if fore:
        shoe = (
            pace
            * shape_line(
                unroll,
                [-0.464, -0.205, 0.0, 0.208, 0.404, 0.576, 0.776, 0.919, 1.0],
                [0.0, 6.0, 25.0, 48.0, 63.0, 56.0, 33.0, 8.0, 0.0],
            )
            * (1.0 + 0.058 * var(4))
        )
        toe = -0.40 * shoe + pace * (29.0 * fold + 10.0 * trail)
        lift = (
            pace
            * (76.0 * air + 23.0 * fold + 17.0 * trail + 35.0 * pulse(pull, 0.0, 0.191, 0.511))
            * (1.0 + 0.124 * var(7) + 0.204 * high)
        )
        side = sign * pace * (19.6 * air + 7.42 * fold + 6.4 * var(8) * trail)
        control = dict(
            blade=-2.72 - 15.04 * reach + 1.87 * arc,
            glide=-33.6 * reach - 4.97 * arc + 4.17 * unloading - 10.21 * fold,
            shrug=-16.1 + 24.02 * settle - 19.32 * fold - 11.67 * trail,
            lift=3.71 * settle - 4.2 * arc - 2.6 * fold,
            upper=2.78 - 20.15 * reach + 4.11 * fold - 10.23 * trail,
            lower=-3.3 - 19.2 * reach - 24.62 * air - 5.37 * trail,
            carpal=-3.1 - 19.83 * reach + 30.0 * fold - 7.43 * trail,
            out=1.85 + 1.21 * fold,
            ankle=0.6 + 4.5 * fold,
            pivot=sign * (2.06 * reach + 1.49 * unloading),
            roll=-sign * 6.83 * fold,
        )
    else:
        shoe = (
            pace
            * shape_line(
                unroll,
                [-0.536, -0.272, 0.0, 0.18, 0.32, 0.47, 0.63, 0.836, 1.0],
                [0.0, 11.0, 45.0, 67.0, 74.0, 62.0, 35.0, 9.0, 0.0],
            )
            * (1.0 + 0.051 * var(4))
        )
        toe = -0.43 * shoe + pace * (18.14 * fold + 4.8 * trail)
        lift = pace * (47.6 * air + 22.7 * fold + 15.5 * trail) * (1.0 + 0.121 * var(7) + 0.15 * high)
        side = sign * pace * (13.3 * air + 4.64 * trail + 4.62 * var(8) * fold)
        control = dict(
            quad=-1.88 - 20.34 * reach - 16.91 * air - 7.6 * trail,
            drum=5.1 - 15.75 * reach + 12.1 * fold,
            heel=-5.19 - 36.4 * reach - 6.95 * trail + 11.31 * unloading,
            turn=sign * (2.17 + 6.94 * fold),
            ankle=3.97 * fold,
            out=4.26 + 3.44 * fold,
            roll=-sign * 5.83 * air,
        )
    for name, val in control.items():
        idx = keys.index(k + name)
        body[:, idx] = shifted(neutral, k + name) + (val - shifted(neutral, k + name)) * start
    toe_roll(body, k, shoe, toe)
    yaw = az + (bz - az) * step - sign * pace * (5.68 * fold + 1.4 * trail)
    body[:, keys.index(k + "twist")] = yaw - shifted(body, k + ("pivot" if fore else "turn"))
    base, heel = (41.0, 16.0) if fore else (45.0, 17.0)
    first = shoe * rads
    second = first + toe * rads
    corner = (
        base * np.cos(first)
        - heel * np.sin(first)
        + (79.0 - base) * np.cos(second)
        - (45.0 - heel) * np.sin(second)
        - 79.0
    )
    turn = corner * quint(swing, 0.68, 0.067)
    gx = x + (xx - x) * step + side - lateral - turn * np.sin(yaw * rads)
    gy = y + (yy - y) * step + background + turn * np.cos(yaw * rads)
    gz = ankle_z(shoe, toe, fore) + lift
    return vec(gx, gy, gz), settle * start * (1.35 + 0.11 * var(1))


def smooth_chains(q, wanted, iterations=5):
    q = q.copy()
    for k, target in wanted.items():
        selector, _, basis, project = axes_for(q, k, position(q))
        p = q[:, selector]
        stiffness = np.array(
            [6.8, 6.72, 7.4, 3.8, 3.1, 3.2, 3.6, 8.82, 8.12]
            if k[1] == "f"
            else [8.3, 6.33, 9.15, 3.8, 3.6, 3.5]
        )
        loose = 0.31 * ease(target[:, 2], 45.0, 100.0) * ease(contact(np.arange(len(q)), k)[5], 0.0, 0.14)
        if k[1] == "h":
            loose *= 0.91
        for i in range(iterations):
            avg = (p[:-2] + 2.0 * p[1:-1] + p[2:]) * 0.25
            p[1:-1] += (avg - p[1:-1]) * 0.89
            final = combine(target, project(p)[0], loose)
            for _ in range(4):
                actual, J = project(p)
                W = J * stiffness[None, :, None]
                delta = np.linalg.solve(
                    W.transpose(0, 2, 1) @ W + np.eye(3) * 0.0001, (final - actual)[..., None]
                )
                p += stiffness * (W @ delta)[..., 0]
        q[:, selector] = p
    return q


def float_step(q, j):
    q = q.copy()
    for k in feet:
        free = contact(j, k)[-1]
        selector = [a for a, key in enumerate(keys) if key.startswith(k)]
        flight = (free > 0.0) & (free < 1.0)
        cuts = np.flatnonzero(np.diff(np.r_[0, flight.astype(int), 0]))
        for a, b in cuts.reshape(-1, 2):
            a, b = max(a, 2), min(b, len(q) - 2)
            if a >= b:
                continue
            m = b - a
            section = q[a - 2 : b + 2, selector].copy()
            turns = np.diff(np.eye(m + 4), n=2, axis=0)
            curvature = turns.T @ turns
            penalty = 4.37
            offset = np.linalg.solve(
                np.eye(m) + penalty * curvature[2:-2, 2:-2], -penalty * curvature[2:-2] @ section
            )
            damping = 1.0 - 0.13 * ease(free[a:b], 0.56, 0.91)
            q[a:b, selector] += offset * damping[:, None]
    return q


def trail_walk(j, inspect=False):
    v, lateral, mix = main_line(j)
    desired = {}
    crest = []
    for leg in feet:
        desired[leg], load = trace(leg, j, v, lateral, mix)
        if leg[1] == "f":
            crest.append(load)
    t = 2.0 * pi * cadence(j)
    yaw = mix * (-3.86 * np.sin(t - 0.41) - 0.8 * np.cos(t * 2.0 + 0.35))
    tilt = mix * (2.62 * np.sin(t + 0.97) + 0.68 * np.sin(2.0 * t - 0.61))
    v = flat(np.column_stack([v, *crest, yaw, tilt]), lateral)
    q = stride_ik(v, desired)
    q = float_step(smooth_chains(q, desired), j)
    q[(j == 0.0) | (j == finish), : len(keys)] = neutral
    if inspect:
        return q, desired, advance(j) - advance(0.0)
    return q


def approach(j):
    warp = (
        1.67 * pulse(j, 1.0, 14.0, 34.0)
        - 1.31 * pulse(j, 37.0, 48.0, 58.0)
        + 0.94 * pulse(j, 53.0, 61.0, 71.0)
    )
    body_time = j + warp
    times = [body_time]
    for leg, early, late in zip(feet, [0.47, -0.64, 0.81, -0.29], [-0.79, 0.66, -0.55, 0.83]):
        times.append(body_time + early * pulse(j, 1.0, 16.0, 34.0) + late * pulse(j, 37.0, 53.0, 71.0))
    paths, goals, travelled = travel(np.concatenate(times), True)
    body = paths[: len(j), : len(keys)].copy()
    lateral = paths[: len(j), -2]
    samples = {}
    crests = []
    shifts = np.split(travelled, len(times))
    for index, leg in enumerate(feet, 1):
        pose = np.split(paths, len(times))[index]
        selection = [a for a, key in enumerate(keys) if key.startswith(leg)]
        body[:, selection] = pose[:, selection]
        target = np.split(goals[leg], len(times))[index].copy()
        target[:, 0] += pose[:, -2] - lateral
        target[:, 1] += shifts[0] - shifts[index]
        samples[leg] = target
        if leg[1] == "f":
            phase = (times[index] - 36.0) / 24.0 + (0.58 if leg == "Lf" else 0.08)
            pressure = pulse(phase % 1.0, 0.0, 0.297, 0.686)
            crests.append(0.84 * pressure * quint(j, 0.0, 10.0) * quint(j, 72.0, 60.0))
    body = placefeet(body, samples, rounds=29)
    body[j == 36] = anchor[0]
    body[(j == 0) | (j == 72)] = neutral
    listen = pulse(j, 6.0, 13.0, 31.0)
    smell = pulse(j, 38.0, 51.0, 68.0)
    bend(
        body,
        turn=-8.36 * listen + 6.85 * smell,
        pan=-2.94 * listen + 2.2 * smell,
        earR=-7.41 * pulse(j, 3.0, 8.0, 14.0),
        cupL=15.71 * pulse(j, 45.0, 50.0, 56.0),
        neck=3.66 * smell,
        nod=7.46 * smell,
        tail2=5.31 * listen,
        bend3=11.4 * pulse(j, 18.0, 24.0, 32.0),
    )
    return flat(np.column_stack([body, *crests]), lateral)


def resting_pose():
    p = anchor[1].copy()
    tweak(
        p,
        height=165.5,
        pelvis=-4.12,
        spine=-2.41,
        chest=-3.15,
        lean=1.4,
        look=-2.4,
        neck=-13.45,
        pan=4.6,
        nod=1.25,
        turn=13.3,
        bank=0.72,
        earL=20.0,
        earR=25.0,
        cupL=5.0,
        cupR=14.0,
        fanL=1.7,
        fanR=4.5,
        tail1=2.0,
        tail2=6.0,
        tail3=24.0,
        bend1=28.0,
        bend2=64.0,
        bend3=86.0,
    )
    for s, sign in [("L", 1), ("R", -1)]:
        fore = [
            -11.3 - sign * 3,
            -16.0 + sign * 6,
            21.0,
            15.0,
            12.0 + sign * 6.0,
            -71.0,
            -73.0,
            0.0,
            0.0,
            -sign * 6.0,
            18.0,
            7.0,
            -3.0,
            sign * 8.0,
        ]
        rear = [-56.4, 27.0, -84.0, 0.0, 0.0, sign * 10.5, 21.0, -24.0, -13.0, -15.0 * sign]
        for leg, tags, x in [("f", fkeys, fore), ("h", hkeys, rear)]:
            tweak(p, **{s + leg + key: v for key, v in zip(tags, x)})
        tweak(p, **{s + "froll": 0.0, s + "hroll": 0.0})
    points = [(102.0, -575.0, 45.0), (-105.0, -534.0, 45.0), (161.0, 145.0, 45.0), (-156.0, 158.0, 45.0)]
    return placefeet(p, {k: np.array([pt]) for k, pt in zip(feet, points)}, rounds=31)[0]


bed = resting_pose()


def lower_chest(j, up):
    t = 36.0 - j if up else j
    hips = quint(t, 2.0, 31.0)
    chest = quint(t, 4.0, 34.0)
    sink = 0.46 * hips + 0.54 * chest
    brace = pulse(t, 0.0, 15.0, 31.0)
    reach = pulse(t, 1.0, 10.0, 20.0)
    release = pulse(t, 13.0, 20.0, 30.0)
    roll = pulse(t, 18.0, 27.0, 36.0)
    v = combine(neutral, bed, sink)
    bend(
        v,
        pelvis=-4.0 * brace,
        spine=2.67 * brace - 2.11 * roll - 3.5 * pulse(t, 11.0, 17.0, 24.0),
        chest=4.8 * brace - 2.7 * roll,
        neck=9.2 * brace + 3.4 * roll,
        nod=(5.1 if up else 11.2) * reach + 4.2 * release,
        pan=2.2 * release,
        turn=-5.3 * reach + 3.17 * roll,
        earL=-8.7 * reach,
        earR=6.0 * release,
        lean=-2.2 * reach + 2.7 * release,
        bank=2.07 * release,
        tail1=-13.2 * brace,
        tail3=12.0 * roll,
        Lfout=12.0 * brace,
        Rfout=20.0 * brace,
        Lflift=7.0 * brace,
        Rflift=13.0 * brace,
        Lfupper=-14.0 * reach,
        Rfupper=-18.0 * release,
        Lhquad=-8.31 * brace,
        Rhquad=-9.3 * brace,
        Lhdrum=14.4 * brace,
        Rhdrum=14.9 * brace,
        Lhout=13.1 * brace,
        Rhout=12.1 * brace,
    )
    moves = [
        (0.0, 13.2, 19.0, 12.0, 14.0),
        (13.2, 24.3, 14.0, 8.0, 13.0),
        (15.0, 25.0, 16.0, 9.0, 13.0),
        (4.0, 14.0, 21.0, 13.0, 13.0),
    ]
    if up:
        moves = [
            (1.0, 13.9, 22.0, 15.0, 10.0),
            (13.9, 24.7, 15.0, 9.0, 16.0),
            (15.0, 24.0, 19.0, 9.0, 15.0),
            (2.0, 12.0, 23.0, 16.0, 11.0),
        ]
    goals = {k: step(v, k, neutral, bed, t, *a) for k, a in zip(feet, moves)}
    for leg in ("Lf", "Rf"):
        replant = reach if leg == "Lf" else release
        bend(
            v,
            **{
                leg + "carpal": 8.0 * replant - 26.0 * brace
                if leg == "Lf"
                else -13.0 * replant - 6.0 * roll
            },
        )
    x = -13.0 * reach + 12.5 * release
    y = -9.0 * brace + 8.0 * roll
    return checkfeet(v, goals, x, y)


def curled(j):
    v = repeat(bed, j)
    breath = np.sin(pi * j / 72.0) ** 2
    shift = pulse(j, 9.0, 36.0, 67.0)
    bend(
        v,
        height=1.3 * breath,
        spine=0.27 * breath,
        chest=-0.38 * breath,
        neck=5.55 * shift,
        nod=3.8 * shift,
        turn=-18.0 * pulse(j, 16.0, 48.0, 71.0),
        pan=-6.3 * pulse(j, 21.0, 51.0, 71.0),
        bank=2.0 * shift,
        earR=-8.34 * pulse(j, 31.0, 35.0, 43.0),
        cupR=14.63 * shift,
        earL=4.11 * pulse(j, 16.0, 21.0, 29.0),
        tail2=1.97 * shift,
        bend3=5.32 * pulse(j, 23.0, 38.0, 55.0),
    )
    return flat(placefeet(v, pad_goals(bed)))


def seated_pose():
    p = 0.5 * (anchor[3] + mirrored(anchor[3]))
    tweak(
        p,
        height=191.0,
        lean=-2.0,
        look=1.8,
        turn=2.6,
        nod=-1.12,
        neck=-54.0,
        bank=-1.3,
        pan=2.1,
        earL=17.0,
        earR=21.0,
        cupL=8.0,
        cupR=13.0,
        fanL=0.6,
        fanR=2.4,
        bend1=63.0,
        bend2=90.0,
        bend3=112.0,
        Lfshrug=-23.0,
        Rfshrug=-22.0,
        Lfout=2.0,
        Rfout=3.0,
        Lhroll=0.0,
        Rhroll=0.0,
    )
    pts = [(95.0, -128.0, 45.0), (-96.0, -145.0, 45.0), (137.0, 139.0, 45.0), (-143.0, 149.0, 45.0)]
    return placefeet(p, {k: np.array([pt]) for k, pt in zip(feet, pts)}, rounds=34)[0]


perch = seated_pose()


def sit_down(j):
    t = np.minimum(j, 62.0 - j)
    dip = pulse(t, 1.0, 14.0, 25.0)
    tip = pulse(t, 8.0, 19.0, 27.0)
    lean = pulse(t, 0.0, 10.0, 19.0)
    roll = pulse(t, 14.0, 21.0, 26.0)
    sit = quint(t, 2.0, 27.0)
    v = combine(neutral, perch, sit)
    bend(
        v,
        pelvis=-3.2 * dip,
        spine=4.26 * dip,
        chest=6.24 * dip,
        neck=7.25 * dip,
        nod=5.24 * lean,
        lean=1.31 * lean - 1.43 * roll,
        pan=2.3 * tip,
        turn=5.67 * lean,
        earR=-9.82 * tip,
        Lfupper=6.01 * roll,
        Rfupper=-3.64 * lean,
        Lfcarpal=15.0 * roll,
        Rfcarpal=13.0 * lean,
        Lflift=4.0 * dip,
        Rflift=4.2 * dip,
        Lfout=5.0 * dip,
        Rfout=6.0 * dip,
        Lhquad=-7.23 * dip,
        Rhquad=-6.42 * dip,
        Lhdrum=14.2 * dip,
        Rhdrum=14.3 * dip,
        Lhout=9.1 * dip,
        Rhout=6.92 * dip,
        tail1=5.3 * dip,
        tail2=9.8 * tip,
        bend3=8.1 * lean,
    )
    goals = {
        k: step(v, k, neutral, perch, t, *a)
        for k, a in zip(
            feet,
            [
                (15.0, 25.0, 15.0, 8.0, 13.0),
                (4.0, 15.0, 18.0, 10.0, 10.0),
                (11.0, 21.0, 13.0, 6.0, 12.0),
                (0.0, 11.0, 19.0, 10.0, 12.0),
            ],
        )
    }
    x = 13.0 * lean - 15.0 * roll
    y = -12.0 * dip
    scan = pulse(j, 21.0, 31.0, 42.0)
    lift = pulse(j, 27.0, 34.0, 41.0)
    bend(
        v,
        turn=-14.6 * scan,
        pan=-3.8 * scan,
        bank=1.4 * scan,
        nod=-2.6 * scan,
        neck=1.2 * lift,
        earR=-5.7 * lift,
        cupL=-9.0 * pulse(j, 22.0, 27.0, 32.0),
        tail2=1.5 * lift,
        bend3=-6.5 * scan,
    )
    return checkfeet(v, goals, x, y)


def landing(v, j, leap):
    if leap:
        compress = pulse(j, 20.0, 25.5, 32.0)
        guide = ease(j, 20.0, 23.0) * ease(j, 32.0, 28.0)
        plant = ease(j, 19.0, 23.0)
        step_start = 26.0
        step_end = 32.0
    else:
        arm = slice(keys.index("Rfblade"), keys.index("Rhquad"))
        taps = np.array([1.0, 4.0, 6.0, 4.0, 1.0]) / 16.0
        swing = v[14:32, arm].copy()
        soften = np.stack([np.convolve(x, taps, "valid") for x in swing.T], axis=-1)
        v[16:30, arm] = soften
        compress = pulse(j, 26.0, 32.5, 44.0)
        guide = ease(j, 26.0, 30.0) * ease(j, 44.0, 37.0)
        plant = ease(j, 25.0, 30.2)
        step_start = 35.0
        step_end = 43.0
    advance = plant * quint(j, step_end, step_start)
    lift = arc(j, step_start, step_end)
    paws = pad_goals(v)
    goals = {leg: paws[leg] for leg in ("Lf", "Rf")}
    goals["Lf"] += vec(8.0 * advance + 5.0 * lift, -132.0 * advance, 30.0 * lift)
    bend(
        v,
        spine=-6.8 * compress,
        chest=-4.1 * compress,
        neck=4.1 * compress,
        Lfglide=24.0 * compress,
        Lfshrug=7.0 * compress,
        Lfout=20.0 * guide,
        Lflift=8.0 * guide,
        Rfout=14.0 * guide,
        Rflift=9.0 * guide,
        Lffoot=8.31 * lift,
        Lfupper=-56.0 * guide,
        Lflower=-26.0 * guide,
        Lfcarpal=-14.0 * guide + 8.0 * lift,
    )
    return placefeet(v, goals, rounds=24)


def paw_strike(j):
    q = rake(j)
    pads = pad_goals(q)
    reach = ease(j, 3.0, 7.5) * ease(j, 20.5, 14.0)
    windup = pulse(j, 4.15, 7.0, 10.0)
    recover = pulse(j, 12.4, 15.4, 20.8)
    pads["Rf"][:, 2] -= 28.0 * windup + 18.0 * recover
    pads["Rf"][:, 0] -= 44.0 * pulse(j, 10.0, 12.6, 17.0)
    pads["Lf"][:, 0] -= 42.0 * ease(j, 0.3, 6.0) * ease(j, 23.0, 17.0)
    for leg in ("Lf", "Rf"):
        for name in ("out", "in", "ankle"):
            shifted(q, leg + name)[:] *= 1.0 - 0.59 * reach
    align = 12.0 * pulse(j, 3.5, 9.0, 12.4)
    bend(q, Rfpivot=-align, Rftwist=align)
    foot = shifted(q, "Rffoot")
    foot -= 18.0 * windup + 16.0 * recover
    carpal = shifted(q, "Rfcarpal")
    carpal += reach * (0.55 * shifted(q, "Rflower") + 0.45 * foot - carpal)
    wanted = {leg: pads[leg] for leg in ("Lf", "Rf")}
    return placefeet(q, wanted, rounds=28)


def animate(label, total):
    j = np.arange(total + 1, dtype=float)
    if label == "snow_walk":
        return trail_walk(j)
    if label == "walk":
        return approach(j)
    if label == "swat":
        return paw_strike(j)
    if label == "seated":
        return sit_down(j)
    if label in ("lie_down", "get_up"):
        return lower_chest(j, label == "get_up")
    if label == "rest":
        return curled(j)
    q = np.array([motion(label, k, total) for k in range(total + 1)])
    if label in ("jump", "high_swat"):
        q = landing(q, j, label == "jump")
    if label == "idle":
        pause = pulse(j, 45.0, 57.0, 71.0)
        bend(
            q,
            neck=2.8 * pause,
            pan=-3.5 * pause,
            nod=4.1 * pulse(j, 47.0, 57.0, 69.0),
            turn=-6.6 * pause,
            earL=-5.1 * pulse(j, 55.0, 58.0, 65.0),
            bend2=-6.43 * pause,
            bend3=-12.27 * pulse(j, 48.0, 64.0, 71.0),
        )
        weight = pulse(j, 1.0, 21.0, 42.0)
        shift = pulse(j, 32.0, 47.0, 65.0)
        dx = 9.66 * weight - 10.4 * shift
        dy = -6.11 * weight + 3.84 * shift
        toes = pulse(j, 39.0, 44.5, 51.5)
        body = q[:, : len(keys)]
        bend(
            body,
            lean=1.6 * weight - 1.27 * shift,
            look=1.4 * weight - 1.1 * shift,
            Lfcarpal=9.34 * toes,
            Lffoot=9.5 * toes,
            Lftoe=-3.33 * toes,
        )
        fixed = {leg: point - vec(dx, dy, 0.0) for leg, point in pad_goals(neutral).items()}
        fixed["Lf"] += vec(4.27 * toes, -11.0 * pulse(j, 40.0, 45.0, 51.5), 19.85 * toes)
        q = flat(placefeet(body, fixed), dx, dy)
    if label == "jump":
        recoil = pulse(j, 21.0, 25.0, 31.0)
        bend(
            q,
            earR=9.47 * recoil,
            earL=-5.33 * pulse(j, 22.0, 26.0, 31.0),
            bank=2.45 * recoil,
            bend3=-9.14 * recoil,
        )
    return q


def pencil_angle(label, t, n):
    if label != "snow_walk":
        return ear_motion(label, t, n)
    strength = quint(t, 0.0, 20.0) * quint(t, n, n - 19.0)
    a, b, c, d = attention(t - 1.23)
    twitch = cycle_pulse(t, 159.0, 165.0, 175.0) - 0.55 * cycle_pulse(t, 167.0, 174.0, 182.0)
    flick = cycle_pulse(t, 69.0, 77.0, 91.0) - cycle_pulse(t, 246.0, 250.0, 263.0)
    phase = 2.0 * pi * cadence(t - 1.12)
    return np.array([-6.0, 1.0, -8.0, -1.0]) + strength * (
        np.array(
            [9.0 + 6.0 * a - 7.3 * twitch, 2.0 - 6.0 * c, 6.0 + 7.4 * flick - 4.0 * b, -5.23 + 4.6 * d]
        )
        + np.sin(np.array([1.0, 1.74, 3.49, 4.77]) + 2.0 * phase) * 2.55
    )


def eyelids(frame):
    value = 0.0
    for start, closed, opening, end, amount in [
        (46.0, 47.7, 48.6, 51.3, 0.97),
        (203.0, 205.0, 205.9, 209.0, 1.0),
        (266.0, 271.0, 274.0, 282.0, 1.0),
        (375.0, 377.0, 377.6, 380.0, 0.94),
    ]:
        value += amount * quint(frame, start, closed) * quint(frame, end, opening)
    t = (frame - 451 - lead) % cycle
    for onset, duration in [(37.0, 4.82), (155.6, 5.8), (246.4, 4.53)]:
        value += (
            ((frame > 451 + lead - 16) & (frame < 451 + lead + cycle + 12))
            * quint(t, onset, onset + 0.38 * duration)
            * quint(t, onset + duration, onset + 0.52 * duration)
        )
    return value
