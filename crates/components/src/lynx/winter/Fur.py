def nearfield(p, wavelength, channel):
    h = p / wavelength
    pt = np.floor(h).astype(np.int32)
    frac = h - pt
    frac = frac * frac * (3 - 2 * frac)
    values = np.random.default_rng(601 + channel).standard_normal((49, 49, 49)).astype(np.float32)
    x, y, z = pt.T
    a, b, c = frac.T

    def tri(i, j):
        return (1 - c) * values[(x + i) % 49, (y + j) % 49, z % 49] + c * values[
            (x + i) % 49, (y + j) % 49, (z + 1) % 49
        ]

    return (
        (1 - a) * ((1 - b) * tri(0, 0) + b * tri(0, 1)) + a * ((1 - b) * tri(1, 0) + b * tri(1, 1))
    ) * 1.48


def regions(p, part):
    x, y, z = p.T
    d = abs(x)
    side = np.sign(x)
    tail = part == 3
    belly = smooth(z, 490, 350) * smooth(195 - abs(y), -33, 57)
    sock = smooth(z, 159, 55)
    lower = smooth(z, 385, 205)
    legs = smooth(z, 471, 288) * smooth(d, 18, 82) + 0.31 * smooth(z, 305, 226)
    front = smooth(-y, 442, 551) * smooth(z, 432, 543)
    eye = bell(d, 44, 31) * bell(z - 0.245 * (d - 44), 654, 19) * front
    cheek = bell(y, -489, 72) * bell(z, 582, 73) * smooth(d, 47, 96)
    crown = smooth(z, 661, 762) * bell(y, -484, 128)
    neck = bell(y, -347, 111) * smooth(z, 363, 495)
    crest = bell(y + 240 - 0.41 * (z - 528), 0, 102) * bell(z, 542, 162)
    stifle = bell(y - 242 - 0.13 * (z - 466), 0, 132) * bell(z, 449, 150)
    return x, y, z, d, side, tail, belly, sock, lower, legs, front, eye, cheek, crown, neck, crest, stifle


def stream(p, n, part):
    x, y, z, d, side, tail, belly, sock, lower, legs, front, eye, cheek, crown, neck, crest, stifle = (
        regions(p, part)
    )
    nx, ny, nz = n.T
    rise = smooth(nz, 0.16, 0.92)
    setdown = 1.0 - 0.77 * rise
    u = 0.783 + 0.326 * rise - 0.37 * stifle
    v = -(1.123 + 0.224 * belly) * setdown
    u -= stifle * (0.325 + 0.209 * smooth(y, 310, 214))
    u -= 0.326 * bell(y, -10, 123) * bell(z, 442, 102)
    u -= 0.262 * bell(y, -30.0, 176.0) * bell(z, 573.0, 112.0)
    u += 0.213 * crest
    u += 0.395 * bell(y, 335, 75) * bell(z, 521, 104)
    u *= 1.0 - 0.69 * neck
    v -= neck * 0.282
    scapula = bell(y, -296, 69) * bell(z, 463, 114) * smooth(d, 76, 121)
    v -= scapula * 0.496
    u *= 1.0 - scapula * 0.562
    limb = pack(-0.217 * side * np.sin((y + 171) / 61.0), 0.19 * np.cos((z - 271) / 65.0) - 0.039, -1.0)
    axis = pack(0.28 * side * rise, u, v)
    axis = mix(axis, limb, smooth(z, 426, 267))
    u, f, palm, digits, pad, weight = mittens(p)
    pads = smooth(f, 31, 80)
    split = np.sin(0.242 * u + 0.143 * np.sin(f / 13.0))
    paw = pack(
        side * (0.572 * u / 44.0 - 0.286 * split * pads),
        -1.497 + 2.36 * smooth(f, 10, -21),
        -1.039 + 0.389 * smooth(z, 18, 57),
    )
    axis = mix(axis, paw, smooth(z, 122, 67))
    axis = mix(axis, [0.0, 0.99, -1.04], tail)
    jaw = smooth(z, 609, 567) * smooth(d, 49, 21) * smooth(-y, 488, 568)
    muzzle = smooth(z, 624, 585) * smooth(d, 86, 42)
    top = smooth(z, 636, 714)
    brow = bell(z - 0.26 * (d - 42), 671, 18) * bell(d, 48, 24)
    bridge = bell(d, 0, 18) * bell(z, 630, 50)
    rake = side * (1.0 - bell(d, 0, 16.2)) * (0.998 + 0.821 * brow) * (0.52 + 0.48 * smooth(z, 715, 662))
    head = pack(
        rake,
        0.35 + 1.03 * top,
        0.23 + 1.53 * top + 0.82 * bridge - 0.81 * smooth(d, 34, 68) - 0.348 * muzzle,
    )
    head = mix(head, pack(0.167 * side, 0.486, -1.14), jaw)
    head = mix(
        head,
        pack(0.489 * side, 0.389, -1.647),
        np.clip(cheek * 0.94 + 0.5 * smooth(d, 72, 104) * smooth(z, 675, 617), 0.0, 1.0),
    )
    head = mix(
        head,
        pack(0.883 * side, 0.811, 0.548 + 0.366 * top),
        0.931 * bell(d, 52.0, 31.0) * bell(z, 678.0, 16.0) * front,
    )
    head = mix(
        head, pack(0.924 * side, 0.785, -0.166), 0.754 * bell(d, 63.0, 28.0) * bell(z, 633.0, 17.0) * front
    )
    head = mix(
        head, pack(0.826 * side, 0.919, -0.492), 0.792 * bell(d, 42.0, 36.0) * bell(z, 590.0, 22.0) * front
    )
    axis = mix(axis, head, np.maximum(np.maximum(front, 0.91 * crown), cheek))
    beard = smooth(-y, 467.0, 544.0) * smooth(z, 591.0, 539.0)
    axis = mix(axis, pack(0.329 * side, 0.263, -1.647), beard)
    taper = smooth(-y, 343.0, 461.0) * bell(z, 597.0, 87.0) * smooth(d, 53.0, 104.0)
    axis = mix(axis, pack(0.543 * side, 0.493 + 0.292 * bell(z, 602.0, 28.0), -1.449), 0.944 * taper)
    outside = smooth(d, 61.0, 104.0) * bell(z, 627.0, 22.0) * smooth(-y, 474.0, 531.0)
    axis = mix(axis, pack(0.778 * side, 0.897, -0.804), 0.923 * outside)
    axis = mix(
        axis,
        pack(0.193 * side, 0.711, 1.364),
        smooth(z, 683.0, 732.0) * smooth(-y, 447.0, 493.0) * smooth(d, 65.0, 46.0),
    )
    axis = mix(
        axis,
        pack(
            0.211 * side - 0.497 * side * bell(y, 260.0, 53.0), 0.052 + 0.29 * bell(z, 338.0, 83.0), -1.289
        ),
        smooth(y, 74.0, 173.0) * smooth(z, 576.0, 374.0) * smooth(z, 189.0, 376.0) * smooth(d, 66.0, 121.0),
    )
    lower_ruff = (
        smooth(-y, 386.0, 502.0) * smooth(-y, 579.0, 503.0) * smooth(z, 618.0, 568.0) * smooth(d, 31.0, 83.0)
    )
    axis = mix(axis, pack(0.22 * side, 0.311, -1.82), 0.813 * lower_ruff)
    beeline = bell(d, 45.0, 37.0) * bell(z, 581.0, 18.0) * front
    axis = mix(axis, pack(1.11 * side, 0.614, 0.016), beeline * 0.782)
    chin = smooth(-y, 518.0, 584.0) * bell(z, 542.0, 15.0) * smooth(d, 43.0, 18.0)
    axis = mix(axis, pack(0.153 * side, 0.084, -1.74), 0.831 * chin)
    turbulence = (
        0.152 * nearfield(p, 23.0, 61) + 0.139 * nearfield(p, 41.0, 62) + 0.063 * nearfield(p, 10.0, 63)
    )
    axis += np.cross(n, axis) * turbulence[:, None]

    def flatten(axis):
        q = axis - np.sum(axis * n, axis=1)[:, None] * n
        return unit(q + np.cross(n, [0.17, 0.31, 0.09]) * 0.013)

    return flatten(axis)


def orbital_gap(x, z):
    u = (abs(x) - 42.32) / 16.93
    lo, hi = corners(np.clip(u, -0.996, 0.996))
    gap = np.maximum(np.maximum(lo - z, z - hi), abs(u) * 16.93 - 16.93)
    return gap


def root_shape(p, n, part):
    x, y, z, d, side, tail, belly, sock, lower, legs, front, eye, cheek, crown, neck, crest, stifle = (
        regions(p, part)
    )
    seed1 = nearfield(p, 27, 9)
    seed2 = nearfield(p, 8, 15)
    seed3 = nearfield(p, 4.9, 14)
    curl = 0.68 * seed2 + 0.39 * seed3 + 0.48 * seed1
    cap = smooth(z, 645, 746) * smooth(-y, 347, 456)
    length = 36.87 + 1.84 * crest + 1.07 * stifle + 6.83 * neck + 8 * belly + 1.87 * seed1
    length -= 9.1 * bell(y, -333, 71.0) * bell(z, 509.0, 82.0) * smooth(d, 76.0, 122.0)
    length += (31.43 - length) * lower
    length += (21.83 - length) * sock
    length += (16.741 - length) * smooth(z, 83, 46)
    u, f, palm, digits, pad, weight = mittens(p)
    gap = bell(u + 0.741, 0.0, 5.3) + bell(abs(u) - 0.033 * (z - 38), 26.14, 5.19)
    length -= 1.64 * gap * smooth(f, 34, 61) * smooth(z, 85, 48)
    length += (6.18 - length) * smooth(z, 21.0, 7.0)
    length += (24 - length) * cap
    length += 6.69 * cheek
    length += 3.5 * belly + 5.8 * bell(z, 291, 72) + 4.2 * bell(z, 441.0, 111) * smooth(-y, 28.0, 116.0)
    base = 9.817 + 12.1 * smooth(d, 46, 91) + 7.8 * smooth(z, 670, 711)
    base -= 3.6 * bell(d, 26, 24) * bell(z, 585, 29)
    base -= 4.4 * bell(d, 46, 23) * bell(z - 0.235 * (d - 46), 655, 14)
    base -= 3.5 * bell(d, 0, 34.0) * bell(z, 620, 21.0)
    base *= 1.0 - 0.509 * smooth(z, 618, 602) * smooth(d, 63, 42) * smooth(z, 551, 570)
    base *= 1.0 - 0.53 * bell(d, 0, 24.0) * bell(z, 604, 11.0)
    length += (base - length) * front
    length += smooth(-y, 454, 523) * smooth(z, 570, 534) * 4.26
    length -= smooth(-y, 489, 569) * bell(z, 539.0, 14.0) * bell(d, 0.0, 48.0) * 5.59
    length += (
        smooth(-y, 481.0, 552.0)
        * bell(z, 542.0, 13.0)
        * (4.63 * bell(d, 0.0, 48.0) + 3.11 * bell(d, 31.0, 29.0))
    )
    length += 9.17 * bell(z, 551.0, 42.0) * bell(y, -483.0, 66.0) * smooth(d, 34.0, 79.0)
    length += 4.26 * bell(z, 444.0, 98.0) * bell(y, -396.0, 59.0) * smooth(d, 112.0, 47.0)
    length += 5.17 * bell(z, 714.0, 26.0) * smooth(-y, 426.0, 491.0)
    length -= front * bell(z, 565.0, 6.43) * bell(d, 26.0, 29.0) * 2.26
    length += front * (
        1.83 * bell(z, 575.0, 9.1) * bell(d, 31.0, 19.0) + 1.36 * bell(z, 609.0, 11.53) * bell(d, 22.0, 21.0)
    )
    length += front * bell(d, 31.0, 36.0) * bell(z, 677.0, 13.0) * 1.76
    length += smooth(-y, 425, 502) * bell(d, 73.0, 23.0) * bell(z, 571.0, 32.0) * 6.71
    length += 1.77 * bell(z, 672.0, 51.0) * bell(y, -407.0, 128.0)
    length += bell(z, 657.0, 26.0) * bell(d, 81.0, 22.0) * front * 4.17
    lip_line = (
        bell(z - 3.38 * bell(d, 0, 5.69) - 2.93 * (np.minimum(d, 56) / 47.8) ** 2.57, 564.82, 4.11)
        * front
        * bell(d, 16.0, 36.0)
    )
    length *= 1.0 - 0.538 * lip_line
    length += bell(y, -501.0, 61.0) * bell(z, 536.0, 37.0) * smooth(d, 31.0, 63.0) * 9.97
    length -= bell(y, -573.0, 39.0) * bell(z, 551.0, 18.0) * smooth(d, 12.0, 45.0) * 4.43
    length += smooth(-y, 517.0, 601.0) * bell(z, 553.0, 14.0) * bell(d, 9.0, 23.0) * 1.74
    length += bell(z, 661.0, 39.0) * bell(y, -462.0, 94.0) * 2.54
    length -= smooth(z, 98.0, 54.0) * smooth(z, 11.0, 34.0) * 1.67
    distance = orbital_gap(x, z)
    lash = smooth(distance, 19.0, 1.97) * front
    length += lash * (np.maximum(1.4, distance * 0.745) - length)
    length = np.maximum(1.0, np.where(tail, 41.0, length * (0.973 + 0.053 * curl)))
    width = 0.1617 * (1 - 0.183 * front + 0.071 * lower - 0.114 * cap - 0.157 * sock)
    width *= 1.0 - 0.389 * front * smooth(d, 69, 39) * smooth(z, 636, 590)
    height = (
        0.409
        + 0.041 * seed2
        + 0.026 * seed1
        + 0.073 * lower
        - 0.028 * sock
        + 0.081 * cheek
        - 0.088 * gap * smooth(f, 34, 61) * smooth(z, 81, 46)
    )
    height = height * (1 - front) + (0.328 + 0.066 * seed2) * front
    height *= 1.0 - 0.486 * lip_line
    height += 0.183 * bell(y, -495.0, 50.0) * bell(z, 555.0, 29.0) * smooth(d, 44.0, 86.0)
    height += 0.064 * bell(y, -574.0, 54.0) * bell(z, 543.0, 13.0) * bell(d, 3.0, 34.0)
    angle = (
        0.154 * seed2
        + 0.19 * seed3
        + 0.127 * seed1
        + 0.061 * front * seed2
        + 0.077 * crown * seed3
        + 0.119 * nearfield(p, 2.97, 94)
    )
    angle *= 1.0 - 0.394 * sock + 0.222 * front
    return length, width, np.clip(height, 0.175, 0.797), angle, seed1


def pigment(p, part):
    x, y, z, d, side, tail, belly, sock, lower, legs, front, eye, cheek, crown, neck, crest, stifle = (
        regions(p, part)
    )
    n1 = nearfield(p, 51, 87)
    n2 = nearfield(p, 15, 31)
    n3 = nearfield(p, 5, 154)
    dickey = smooth(d, 143.0, 43.0)
    breast = smooth(-y, 253.0, 379.0) * smooth(z, 589.0, 449.0) * dickey
    pale = breast
    upper = 0.14 + 0.86 * smooth(z, 365, 681)
    point = smooth(d, 76, 124)
    top = smooth(z, 365, 672)
    upper = np.maximum(upper, point * (0.51 + 0.31 * stifle + 0.29 * crest))
    upper += 0.081 * n1 + 0.037 * n2 + 0.031 * n3
    upper += 0.171 * neck + 0.053 * legs
    upper -= 0.395 * belly
    upper += 0.18 * smooth(z, 233, 331) * lower
    upper -= 0.68 * sock
    upper -= 0.757 * breast
    upper = np.clip(upper, 0.0, 1.0)
    tone = 0.839 - 0.281 * upper + 0.018 * n2 + 0.022 * n3 + 0.073 * belly
    tone += 0.021 * sock + 0.119 * pale
    tone += 0.018 * cheek + 0.076 * smooth(z, 568, 533) * smooth(-y, 451, 513)
    facial_t, f = facial(p)
    tone += f * (facial_t - tone)
    tone += 0.085 * smooth(z, 560, 531) * smooth(-y, 438, 507)
    tone -= 0.014 * crown
    tone += 0.21 * bell(z, 513, 63) * smooth(-y, 285, 463) * dickey
    tone += 0.11 * bell(d, 0, 46) * bell(z, 544, 10.8) * smooth(-y, 451, 540)
    u, step, palm, digits, pad, weight = mittens(p)
    gap = bell(u + 0.168, 0.0, 4.02) + bell(abs(u) - 0.032 * (z - 38), 25.68, 4.24)
    folds = gap * smooth(step, 28, 61) * smooth(z, 74, 42)
    tone -= folds * (0.077 + 0.013 * n2)
    tone -= smooth(z, 21, 8.0) * 0.097
    tone -= 0.056 * crest + 0.042 * stifle + 0.033 * neck + 0.004 * lower * legs
    tone += n3 * (0.023 + 0.017 * front) + 0.013 * n2
    tone += 0.058 * upper + 0.039 * smooth(d, 36, 121) * smooth(z, 231, 370) * smooth(z, 693, 582)
    tone -= 0.048 * sock + 0.02 * legs * lower + 0.025 * cheek + 0.036 * front * smooth(d, 43, 96)
    tone -= 0.087 * top**2 * (1 - front) + 0.032 * crown
    tone += 0.063 * smooth(z, 445, 290) * smooth(z, 55, 140) * smooth(-y, 96, 247)
    tone += 0.081 * belly - 0.019 * (1 - front)
    tone += 0.053 * bell(z, 423.0, 117.0) * smooth(-y, 302.0, 404.0) * dickey
    tone -= 0.033 * front * smooth(z, 689, 651)
    broad = smooth(z, 296.0, 476.0) * (1.0 - front)
    back = smooth(z, 509.0, 665.0) * (1.0 - front)
    tone -= broad * (0.085 + 0.018 * crest) + 0.031 * back
    tone -= 0.031 * legs * lower * (1.0 - sock)
    tone += 0.061 * sock
    tone -= 0.019 * front + 0.031 * crown
    tone += 0.039 * belly + 0.041 * breast
    backline = bell(z, 617.0, 92.0) * bell(y, -316.0, 154.0)
    hindfill = smooth(y, 56.0, 235.0) * smooth(z, 389.0, 183.0)
    fore = smooth(-y, 31.0, 222.0) * smooth(z, 371.0, 194.0)
    bib = bell(y, -386.0, 81.0) * bell(z, 477.0, 103.0) * smooth(d, 111.0, 41.0)
    tone += 0.036 * broad + 0.066 * backline + 0.119 * hindfill + 0.031 * fore
    tone -= 0.051 * bib + 0.021 * stifle + 0.026 * bell(y, 317.0, 101.0) * smooth(z, 426.0, 583.0)
    tone -= 0.018 * crest * bell(z, 379.0, 61.0) + 0.013 * belly
    tone += 0.031 * belly + 0.018 * legs * lower + 0.031 * neck
    charcoal = (
        0.069
        + 0.291 * upper
        + 0.022 * n2
        + 0.045 * crest
        + 0.023 * neck
        + 0.038 * stifle
        - 0.063 * sock
        - 0.083 * pale
        - 0.065 * belly
    )
    charcoal = np.clip(charcoal + f * (0.084 + 0.714 * (0.801 - facial_t) - charcoal), 0.006, 0.862)
    charcoal *= 1.0 - 0.938 * bell(z, 546.0, 14.0) * smooth(-y, 467, 571)
    charcoal = np.clip(0.018 + 0.061 * folds, 0.0, 0.28) * sock + charcoal * (1.0 - sock)
    charcoal += 0.016 * broad + 0.011 * crown - 0.047 * lower - 0.043 * hindfill - 0.048 * backline
    tone += 0.047 * crest + 0.021 * neck + 0.048 * stifle
    tone += 0.027 * bell(y, 126.0, 159.0) * bell(z, 413.0, 87.0) - 0.027 * hindfill
    tone -= 0.021 * sock + 0.054 * legs * lower * (1.0 - 0.42 * sock) + 0.036 * cheek
    tone += 0.057 * bell(y, 12.0, 177.0) * bell(z, 376.0, 66.0)
    tone += 0.062 * bell(z, 481.0, 116.0) * bell(y, -411.0, 73.0) * smooth(d, 117.0, 41.0)
    tone -= 0.031 * bell(d, 99.0, 28.0) * bell(y, -501.0, 59.0) * bell(z, 673.0, 51.0)
    charcoal += 0.012 * sock + 0.033 * legs * lower + 0.009 * cheek
    charcoal -= 0.031 * stifle + 0.029 * crest
    charcoal -= 0.064 * bell(z, 544.0, 17.0) * smooth(-y, 465.0, 554.0)
    sideburn = bell(z, 615.0, 69.0) * bell(y, -492.0, 71.0) * smooth(d, 52.0, 95.0)
    neckroot = bell(y, -367.0, 74.0) * bell(z, 642.0, 92.0)
    chestlow = bell(y, -349.0, 76.0) * bell(z, 404.0, 93.0) * smooth(d, 139.0, 45.0)
    sockets = bell(d, 26.0, 21.0) * bell(z, 567.0, 19.0) * smooth(-y, 561.0, 614.0)
    flanks = bell(y, -24.0, 301.0) * bell(z, 517.0, 101.0) * smooth(d, 67.0, 103.0)
    tone += 0.046 * sideburn - 0.022 * neckroot + 0.083 * chestlow + 0.042 * flanks + 0.041 * sockets
    tone += 0.039 * sock - 0.011 * folds + 0.023 * legs * lower
    tone += 0.034 * crest - 0.017 * bell(y, 316.0, 114.0) * bell(z, 648.0, 68.0) - 0.021 * stifle
    tone -= 0.017 * bell(z, 673.0, 57.0) * bell(y, 102.0, 198.0)
    charcoal -= 0.051 * sideburn + 0.023 * crest + 0.024 * flanks + 0.042 * chestlow
    charcoal -= 0.021 * lower + 0.022 * sock
    charcoal += 0.029 * neckroot + 0.024 * stifle
    tone -= 0.011 * front * bell(z, 624.0, 25.0)
    bibwhite = bell(z, 514.0, 86.0) * smooth(-y, 297.0, 478.0) * smooth(d, 107.0, 38.0)
    cream = smooth(z, 397.0, 349.0) * smooth(232.0 - abs(y), 33.0, 94.0)
    lift = smooth(tone, 0.66, 0.912)
    fade = (1.0 - 0.61 * f) * (1.0 - 0.61 * lift)
    tone -= 0.061 * fade + 0.026 * legs * lower + 0.05 * sock
    tone -= 0.052 * sideburn + 0.014 * neckroot + 0.014 * crest + 0.024 * stifle + 0.029 * crown
    tone -= 0.052 * front * bell(z, 687.0, 49.0) + 0.019 * front * bell(z, 630.0, 23.0)
    tone += 0.038 * cream + 0.013 * bibwhite + 0.011 * bell(y, -299.0, 74.0) * bell(z, 429.0, 64.0)
    charcoal += 0.031 * fade + 0.019 * stifle + 0.023 * crown + 0.014 * legs * lower - 0.035 * bibwhite
    charcoal -= 0.011 * sock + 0.027 * cream
    dew = bell(z, 512.0, 41.0) * bell(y, -463.0, 49.0) * smooth(d, 101.0, 34.0)
    shins = bell(z, 213.0, 89.0) * smooth(-y, 145.0, 272.0)
    stifles = bell(y, 239.0, 109.0) * smooth(z, 378.0, 558.0) * smooth(d, 43.0, 117.0)
    shoulder = bell(y, -313.0, 113.0) * bell(z, 488.0, 109.0) * smooth(d, 55.0, 123.0)
    tone += 0.026 * shoulder + 0.031 * stifles - 0.032 * dew - 0.031 * shins
    tone -= 0.018 * front * bell(z, 551.0, 37.0) + 0.046 * upper * bell(z, 295.0, 61.0) * smooth(
        y, 124.0, 268.0
    )
    tone += 0.019 * bell(z, 671.0, 26.0) * smooth(-y, 458.0, 509.0)
    charcoal -= 0.023 * shoulder + 0.034 * stifles - 0.012 * shins - 0.022 * dew
    mane = bell(y, -461.0, 69.0) * bell(z, 601.0, 75.0) * smooth(d, 49.0, 94.0)
    flank = smooth(z, 387.0, 616.0) * smooth(d, 31.0, 101.0) * smooth(-y, 442.0, 303.0)
    bibwash = bell(z, 383.0, 117.0) * bell(y, -303.0, 76.0) * smooth(d, 118.0, 48.0)
    tip = bell(z, 551.0, 23.0) * smooth(-y, 498.0, 562.0) * smooth(d, 51.0, 26.0)
    tone += 0.027 * sock - 0.013 * flank + 0.021 * bibwash - 0.033 * neckroot + 0.031 * mane + 0.029 * tip
    charcoal -= 0.009 * sock + 0.019 * mane + 0.024 * tip
    end = smooth(y - 0.198 * (z - 479) + 3.55 * n2, 461, 504)
    tone = np.where(tail, (1.0 - end) * 0.699 + end * (0.212 + 0.019 * n2), tone)
    K = tail * end
    charcoal = np.where(tail, 0.192 + 0.566 * end, charcoal)
    return np.clip(tone, 0.056, 0.945), charcoal, K


def soft_tissue(mesh, points, part):
    x, y, z = points.T
    d = abs(x)
    s = np.sign(x)
    body = part == 0

    def lobe(y0, zy, z0, zz):
        return bell(y, y0, zy) * bell(z, z0, zz) * body

    def vent(y0, zy, z0, zz):
        return lobe(y0, zy, z0, zz) * smooth(d, 124.0, 19.0)

    def fin(y0, zy, z0, zz):
        return lobe(y0, zy, z0, zz) * smooth(d, 45.0, 131.0)

    def layer(name, dx, dy, dz):
        delta = pack(dx, dy, dz)
        delta[np.abs(delta) < 0.19] = 0.0
        attr(mesh, name, "FLOAT_VECTOR", np.round(delta, 1) * 0.001)

    loin = vent(220.0, 131.0, 652.0, 75.0)
    saddle = vent(102.0, 116.0, 639.0, 101.0)
    rump = vent(342.0, 97.0, 629.0, 96.0)
    shoulder = vent(-186.0, 89.0, 647.0, 98.0)
    mane = vent(-325.0, 113.0, 665.0, 89.0)
    ribs = vent(-153.0, 115.0, 351.0, 98.0)
    flank = vent(49.0, 122.0, 369.0, 78.0)
    bib = vent(-351.0, 90.0, 398.0, 104.0)
    neck = vent(-445.0, 75.0, 487.0, 57.0)
    chest = fin(-291.0, 93.0, 492.0, 131.0)
    blade = fin(-187.0, 115.0, 549.0, 116.0)
    elbow = fin(-241.0, 111.0, 337.0, 105.0)
    hip = fin(226.0, 117.0, 470.0, 149.0)
    thigh = fin(209.0, 99.0, 386.0, 126.0)
    hock = lobe(310.0, 72.0, 201.0, 73.0)
    calf = lobe(268.0, 87.0, 257.0, 99.0)
    wrist = lobe(-276.0, 66.0, 190.0, 81.0)
    backarm = body * smooth(z, 84.0, 151.0) * smooth(z, 277.0, 189.0) * smooth(y, 124.0, 221.0)
    ruff = fin(-441.0, 80.0, 566.0, 79.0)
    far = x < 0
    settle = smooth(z, 92.0, 227.0) * smooth(y, -505.0, -361.0) * body
    attr(mesh, "Fascia", "FLOAT", settle * (0.52 + 0.28 * smooth(d, 37.0, 99.0)))
    lower_bib = vent(-267.0, 87.0, 330.0, 80.0)
    mid_bib = vent(-376.0, 62.0, 372.0, 62.0)
    high_bib = vent(-459.0, 56.0, 488.0, 57.0)
    upper_arm = fin(-273.0, 76.0, 482.0, 74.0)
    lower_pec = fin(-164.0, 61.0, 398.0, 104.0)
    mid_hind = lobe(179.0, 85.0, 389.0, 138.0) * smooth(d, 11.0, 94.0)
    croupline = lobe(303.0, 89.0, 629.0, 97.0)
    trunk = vent(-29.0, 144.0, 342.0, 91.0)
    glide = vent(-237.0, 118.0, 671.0, 71.0)
    cuff = (
        body
        * smooth(d, 19.0, 55.0)
        * smooth(-y, 109.0, 201.0)
        * smooth(z, 79.0, 125.0)
        * smooth(z, 418.0, 257.0)
    )
    forelimb = body * bell(y, -287.0, 79.0) * bell(z, 167.0, 91.0) * smooth(d, 31.0, 73.0)
    knuckle = lobe(-212.0, 74.0, 333.0, 116.0) * smooth(d, 42.0, 117.0)
    flankfold = fin(-128.0, 72.0, 422.0, 109.0)
    stern = vent(-333.0, 91.0, 371.0, 91.0)
    tailridge = vent(348.0, 63.0, 561.0, 53.0)
    collar = vent(-400.0, 78.0, 451.0, 81.0)
    ham = fin(304.0, 128.0, 511.0, 112.0)
    wintercoat = pack(
        5.13 * cuff + 3.81 * forelimb + 4.17 * knuckle,
        4.33 * elbow + 6.33 * lower_pec + 4.33 * flankfold,
        3.56 * calf + 3.18 * hip + 4.23 * hock,
    )
    attr(mesh, "Joint volume", "FLOAT_VECTOR", wintercoat * 0.001)
    layer(
        "Stride",
        s * (-5.6 * upper_arm - 1.43 * chest + 1.48 * thigh),
        2.0 * chest,
        2.13 * loin
        + 0.43 * saddle
        + 7.7 * shoulder
        + 6.22 * glide
        + 4.85 * mane
        + 12.13 * lower_bib
        + 5.6 * trunk
        + 3.41 * stern,
    )
    sternum = vent(-268.0, 63.0, 332.0, 59.0)
    cushion = body * lobe(-42.0, 158.0, 339.0, 69.0) * bell(d, 78.0, 44.0)
    belly = vent(98.0, 88.0, 368.0, 66.0)
    ulna = lobe(-245.0, 72.0, 241.0, 84.0) * smooth(d, 69.0, 115.0)
    middle = smooth(d, 28.0, 89.0) * lobe(-302.0, 79.0, 354.0, 77.0)
    boot = lobe(-300.0, 83.0, 96.0, 47.0) * far
    point = fin(-204.0, 61.0, 331.0, 36.0)
    jawline = vent(-517.0, 73.0, 534.0, 59.0)
    deep = vent(-99.0, 127.0, 316.0, 93.0)
    tuft = fin(-468.0, 64.0, 579.0, 52.0)
    layer(
        "Resting",
        s
        * (
            5.67 * ruff
            + 7.12 * blade
            + 8.1 * chest
            + 6.8 * upper_arm
            + 1.61 * elbow
            + 2.41 * knuckle
            + 5.68 * flankfold
            + 2.54 * wrist
            + 3.39 * ulna
            + 4.64 * middle
            + 4.78 * cushion
            - 5.63 * hip
            + 4.7 * backarm
        ),
        -9.31 * ribs
        - 7.03 * bib
        - 3.4 * neck
        + 3.11 * chest
        - 11.67 * elbow
        - 14.91 * forelimb
        + 1.71 * hip
        - 4.33 * hock
        - 5.34 * knuckle,
        3.7 * saddle
        + 3.93 * loin
        - 6.07 * rump
        - 20.23 * bib
        - 10.2 * chest
        + 4.18 * elbow
        - 5.43 * ribs
        + 12.2 * wrist
        - 4.3 * hip
        + 1.33 * thigh
        + 11.1 * backarm
        + 7.3 * ulna
        + 2.3 * sternum
        - 9.89 * cushion
        - 7.82 * belly
        - 3.54 * ulna
        - 4.39 * middle,
    )
    layer(
        "Seated",
        s
        * (
            5.6 * hip
            - 4.28 * thigh
            + 3.55 * hock
            + 8.12 * neck
            + 4.14 * chest
            + 4.7 * tuft
            + 1.83 * blade
            + 7.49 * trunk
            - 3.76 * elbow
        ),
        -10.43 * neck
        - 4.23 * mid_bib
        - 6.22 * high_bib
        - 2.81 * ribs
        - 8.36 * jawline
        + 5.71 * mane
        - 6.6 * deep
        + 4.93 * chest
        - 5.21 * blade
        - 4.7 * hip
        - 6.41 * hock
        + 9.4 * vent(-307.0, 46.0, 331.0, 47.0)
        + 9.6 * mid_hind
        - 23.84 * trunk
        - 9.6 * deep
        + 6.23 * thigh,
        9.8 * mane
        - 5.6 * neck
        + 8.7 * hip
        + 4.16 * hock
        + 6.1 * backarm
        + 5.7 * thigh
        + 5.42 * chest
        + 2.6 * elbow
        - 11.41 * lower_bib
        - 13.6 * lower_pec
        - 43.61 * trunk
        - 26.31 * deep
        - 8.9 * belly
        + 3.1 * jawline
        + 5.78 * high_bib,
    )
    layer(
        "Flight",
        s * (2.7 * blade + 3.42 * hip + 6.73 * thigh + 2.8 * elbow),
        -2.62 * chest + 2.33 * rump - 3.72 * neck + 4.59 * bib - 2.73 * elbow,
        9.23 * saddle
        + 3.79 * loin
        - 10.12 * croupline
        + 8.1 * vent(393.0, 61.0, 531.0, 97.0)
        + 2.0 * blade
        - 6.02 * mane
        + 13.38 * ribs
        - 7.08 * flank
        + 9.4 * neck
        - 1.2 * chest
        - 8.19 * thigh
        - 3.4 * hip
        + 6.13 * ham
        + 15.74 * elbow
        + 4.99 * wrist
        - 1.76 * jawline
        + 3.28 * shoulder
        - 4.6 * upper_arm,
    )
    shoulder_turn = vent(-292.0, 81.0, 678.0, 102.0)
    ruff_top = vent(-369.0, 84.0, 647.0, 111.0)
    collarbone = vent(-324.0, 83.0, 401.0, 58.0)
    shoulderblade = fin(-263.0, 92.0, 473.0, 74.0)
    cervical = vent(-412.0, 118.0, 545.0, 74.0)
    flankline = fin(-117.0, 101.0, 402.0, 119.0)
    layer(
        "Swat",
        s
        * (
            4.67 * elbow
            + 7.13 * chest
            + 5.42 * blade
            + 14.15 * flankfold
            + 4.78 * flankline
            + 5.3 * shoulderblade
            + 3.51 * hip
            + 4.2 * calf
            + 4.31 * middle
            - 3.71 * point
        ),
        -14.3 * blade
        - 19.11 * elbow
        - 17.12 * chest
        + 5.53 * bib
        + 14.1 * stern
        + 15.48 * forelimb
        + 13.0 * rump
        + 14.0 * hip
        - 12.74 * shoulderblade
        - 5.4 * flankline
        - 6.21 * ulna
        + (6.32 + 2.0 * far) * calf
        - 11.63 * far * hock
        - 7.6 * far * backarm
        + 6.2 * neck
        + 4.3 * ulna
        + 4.87 * point
        - 3.98 * middle,
        -19.17 * shoulder
        + 9.34 * shoulder_turn
        + 5.1 * ruff_top
        + 2.83 * saddle
        + 11.87 * vent(-122.0, 63.0, 639.0, 92.0)
        + 7.59 * rump
        - 14.9 * flank
        + 8.32 * ribs
        + 12.41 * bib
        + 15.93 * stern
        + 6.41 * collar
        + 6.0 * neck
        - 6.43 * chest
        + 10.43 * collarbone
        - 7.28 * shoulderblade
        - 8.12 * elbow
        - 6.02 * ulna
        + 6.91 * cervical
        - 5.3 * calf
        - 18.1 * thigh
        - 9.14 * mid_hind
        - 11.06 * belly
        + 3.42 * blade
        - 6.32 * elbow
        - 4.21 * flankfold
        - 7.76 * boot
        - 6.22 * far * wrist
        - 4.53 * far * ulna
        - 5.81 * point
        + 3.17 * sternum,
    )
    layer(
        "Rise",
        s
        * (
            5.77 * elbow
            + 9.64 * flankfold
            + 8.73 * chest
            + 6.17 * shoulderblade
            - 4.92 * hip
            + 7.54 * middle
        ),
        -10.77 * chest
        - 6.16 * elbow
        - 10.58 * knuckle
        + 10.6 * stern
        + 10.66 * ribs
        - 11.63 * shoulderblade
        - 7.0 * flank
        + 14.6 * thigh
        - 2.65 * hip
        + 12.7 * neck
        + 10.7 * bib,
        -3.91 * blade
        + 3.81 * chest
        + 4.7 * rump
        - 4.53 * elbow
        + 7.9 * knuckle
        + 5.73 * forelimb
        + 10.1 * hip
        - 7.6 * shoulderblade
        - 6.7 * flankline
        + 3.1 * hock
        - 8.02 * ribs
        - 7.82 * ruff
        + 5.4 * mid_hind,
    )


def groom_bind(body, count):
    m = body.data
    p = coords(m) * 1000
    n = coords(m, "normal")
    part = np.empty(len(p), np.float32)
    m.attributes["Part"].data.foreach_get("value", part)
    soft_tissue(m, p, part)
    t = stream(p, n, part)
    adjust = coat_adjust(p, part)
    t = unit(t + np.cross(n, t) * (0.875 * np.sign(p[:, 0]) * np.clip(adjust[:, 0], -0.49, 0.49))[:, None])
    tri = np.empty((len(m.loop_triangles), 3), np.int32)
    m.loop_triangles.foreach_get("vertices", tri.ravel())
    a0, b0, c0 = p[tri].transpose(1, 0, 2)
    area = np.linalg.norm(np.cross(b0 - a0, c0 - a0), axis=1).astype(np.float64)
    x, y, z = np.mean(p[tri], axis=1).T
    likelihood = (
        0.98
        + 2.91 * smooth(-y, 451, 544)
        + 1.917 * smooth(-y, 544, 579)
        + 0.31 * smooth(z, 289, 93)
        + 1.15 * smooth(z, 102, 52)
    )
    weight = mittens(pack(x, y, z))[-1]
    likelihood *= (
        (1.0 - 0.999 * weight)
        * (0.876 + 0.124 * smooth(z, 4, 15))
        * (0.43 + 0.57 * smooth(abs(x), 21, 63) * smooth(z, 501, 289) + 0.57 * smooth(z, 271, 410))
    )
    likelihood *= 1.0 - smooth(orbital_gap(x, z), 3.11, 0.692) * smooth(-y, 525, 560)
    area *= likelihood
    rng = np.random.default_rng(166871)
    ids = rng.choice(len(area), size=count, p=area / area.sum())
    a, b, c = tri[ids].T
    weights = rng.dirichlet([1.0, 1.0, 1.0], count).astype(np.float32)
    weights.sort(axis=1)
    weights = weights[:, ::-1].copy()
    order = np.argsort(rng.random((count, 3)), axis=1)
    a, b, c = np.take_along_axis(tri[ids], order, 1).T

    def sample(x):
        return weights[:, :1] * x[a] + weights[:, 1:2] * x[b] + weights[:, 2:] * x[c]

    q = sample(p)
    N = unit(sample(n))
    T = unit(sample(t))
    types = part[a]
    L, W, slope, bend, macro = root_shape(q, N, types)
    distance = orbital_gap(q[:, 0], q[:, 2])
    L = np.where((-q[:, 1] > 530) & (distance < 3.27), np.clip(0.68 * (distance - 0.436), 0.112, 2.46), L)
    W = np.where(L < 0.5, 0.012, W)
    base, coal, tip = pigment(q, types)
    turn, dye, fleck = sample(adjust).T
    dye = np.clip(dye, -0.223, 0.191)
    fleck = np.clip(fleck, -0.241, 0.458)
    base += dye * 0.497
    coal += 0.095 * fleck - 0.244 * dye
    W *= 1.0 + 0.187 * fleck
    x, y, z = q.T
    pale = (
        0.869 * smooth(z, 174.0, 43.0)
        + 0.87 * bell(z, 536.0, 31.0) * smooth(-y, 396.0, 507.0)
        + 0.897 * bell(z, 581, 28) * smooth(-y, 439.0, 571.0)
        + 0.51 * bell(z, 623.0, 41.0) * smooth(-y, 461.0, 547.0)
    )
    warm = np.clip(
        0.811 * pale
        + 0.673 * smooth(z, 529, 376) * smooth(-y, 202, 317)
        + 0.47 * bell(z, 527.0, 84.0) * smooth(-y, 346.0, 447.0)
        + 0.324 * bell(z, 600.0, 48.0) * smooth(-y, 419.0, 476.0),
        0.0,
        1.0,
    )
    abdomen = smooth(z, 467.0, 337.0) * smooth(205.0 - abs(y), -38.0, 86.0)
    warm = np.clip(
        warm + 0.65 * abdomen + 0.209 * bell(z, 242.0, 102.0) + 0.082 * bell(z, 553.0, 86.0), 0.0, 1.0
    )
    blaze = bell(z, 544.0, 10.1) * 0.728 * smooth(-y, 468.0, 561.0)
    lash = bell(abs(x), 42.0, 16.0) * bell(z - 0.278 * (abs(x) - 43), 642.7, 5.221) * smooth(-y, 510, 574)
    attrwarm = pack(warm, smooth(z, 93.0, 42.0), np.maximum(blaze, 0.694 * lash))
    base = np.clip(base, 0.043, 0.951)
    coal = np.maximum(coal, 0.009)
    flow = unit(T + np.cross(N, T) * bend[:, None])
    final = flow * np.sqrt(1 - slope[:, None] ** 2) + N * slope[:, None]
    v = coatgray(base, smooth(z, 395, 668) * 0.54)
    skin, _, _ = pigment(p, part)
    skin += np.clip(adjust[:, 1], -0.223, 0.191) * 0.582
    skincoat = coatgray(np.clip(skin * 0.919, 0.037, 0.95), smooth(p[:, 2], 396, 676) * 0.61)
    u, f, palm, digits, pad, weight = mittens(p)
    shade = 0.217 + 0.064 * smooth(pad, 0.0, 1.0) + 0.024 * nearfield(p, 2.73, 302)
    rubber = pack(shade * 1.127, shade * 0.837, shade * 0.832)
    color(m, mix(skincoat, rubber, weight))
    spread = smooth(p[:, 2], 101, 47) * smooth(f, -21.0, 52.0)
    spread *= smooth(p[:, 2], -4, 8) * 0.431 + 0.569
    pressure = pack(
        np.sign(p[:, 0]) * np.tanh(u / 22.0) * 4.78,
        -2.56 * smooth(f, 36, 78),
        -5.41 * smooth(p[:, 2], 1, 34),
    )
    attr(m, "Toe spread", "FLOAT_VECTOR", pressure * spread[:, None] * 0.001)
    loading = np.zeros(len(p), np.int32)
    for side in (-1, 1):
        for center in [-300.0, 314.0]:
            index = np.argmin(np.sum((p - [side * 84.0, center - 10, 0]) ** 2, axis=1))
            loading[(side * p[:, 0] >= 0) & (center * p[:, 1] >= 0)] = index
    m.attributes.new("Pad index", "INT", "POINT").data.foreach_set("value", loading)
    edge = np.concatenate([tri[:, [0, 1]], tri[:, [1, 2]], tri[:, [2, 0]]])
    edge = np.concatenate([edge, edge[:, ::-1]])
    x0, x1 = edge.T
    vec = p[x1] - p[x0]
    norm = np.linalg.norm(vec, axis=1)

    def step(u):
        score = (vec * u[x0]).sum(1) / np.maximum(norm, 1.0) + 0.047 * norm
        ix = np.lexsort((-score, x0))
        first = np.r_[True, np.diff(x0[ix]) != 0]
        return x1[ix[first]]

    along = step(t)
    across = step(np.cross(n, t))

    def reach(step):
        return step[step[step]]

    along = reach(along)
    across = reach(across)
    displacement = p[along] - p
    down = unit(displacement - np.sum(displacement * n, axis=1)[:, None] * n)
    dn = np.sum(t * down, axis=1)
    rt = np.sum(t * np.cross(n, down), axis=1)
    rest = np.linalg.norm(displacement, axis=1) * 0.001
    rest2 = np.linalg.norm(p[across] - p, axis=1) * 0.001
    for key, val in [("Spine index", along), ("Weft index", across)]:
        a1 = m.attributes.new(key, "INT", "POINT")
        a1.data.foreach_set("value", np.ascontiguousarray(val, dtype=np.int32))
    for key, val in [("Rest length", rest), ("Rest across", rest2), ("Heading", dn), ("Crossing", rt)]:
        attr(m, key, "FLOAT", val)
    support = D.objects["Guard hairs"]
    support.vertex_groups.clear()
    support.modifiers.clear()
    supports = D.meshes.new("Follicles")
    supports.vertices.add(len(q))
    setco(supports, q * 0.001)
    support.data = supports
    for key, val in zip(["A", "B", "C"], [a, b, c]):
        item = supports.attributes.new(key, "INT", "POINT")
        item.data.foreach_set("value", np.ascontiguousarray(val, dtype=np.int32))
    for key, val in [
        ("Root barycentric", weights),
        ("Shape", pack(L * 0.001, W * 0.001, slope)),
        ("Dye", pack(base, coal, tip)),
        ("Nap", pack(bend, macro, nearfield(q, 42.0, 916))),
        ("Direction", final),
        ("Dormant normal", N),
        ("Cream", attrwarm),
    ]:
        attr(supports, key, "FLOAT_VECTOR", val)
    support.hide_viewport = True
    support.hide_render = True
    supports.update()
    print(
        "Guides",
        count,
        "short edges",
        np.mean(rest < 0.002),
        np.mean(rest2 < 0.002),
        "extent",
        np.percentile(L, [1, 50, 95, 99]),
    )
    x, y, z = p.T
    d = abs(x)
    hip = (part == 0) * smooth(y, 26, 157) * smooth(d, 44, 117) * smooth(z, 130, 297) * smooth(z, 692, 462)
    wrist = (
        (part == 0)
        * smooth(-y, 70, 168)
        * smooth(-y, 473, 337)
        * smooth(d, 51, 121)
        * smooth(z, 236, 343)
        * smooth(z, 633, 482)
    )
    nape = (
        smooth(-y, 271, 404)
        * smooth(-y, 554, 418)
        * smooth(d, 25, 97)
        * smooth(z, 405, 564)
        * smooth(z, 683, 590)
    )
    attr(m, "Lay", "FLOAT_VECTOR", pack(hip * np.sign(x), wrist, nape))
    attr(m, "Forearm", "FLOAT", smooth(-y, 166.0, 252.0) * smooth(z, 76.0, 140.0) * smooth(z, 442.0, 309.0))
    return support


guide = groom_bind(cat, 143500)
