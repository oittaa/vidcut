#!/usr/bin/env python3
"""Makes the curves of Dolby Vision profile 8.4. They turn the BT.2020 HLG
picture of an export into PQ, at a peak of 1000 cd/m² and a system gamma of
1.2 (BT.2100). Prints the tables for crates/vidcut-media/src/dovi.rs, and then
how far their colors are from BT.2100.

    python3 scripts/dolby-vision-hlg-fit.py [--samples N] [--seed N]

Luma has one quadratic for each piece between two pivots. It meets the
gray curve at the start, the middle and the end of the piece. Chroma has
polynomials of the third order in Y, Cb and Cr that leave gray as gray.
They are fitted for the least color difference (ΔE ITP, BT.2124) to
random BT.709 and BT.2020 colors. Needs only Python, for a few seconds.
"""

import argparse
import math
import random

PIVOTS = [64, 76, 100, 160, 240, 355, 512, 720, 940]
ONE = 1 << 23
GRAY = 512 / 1023
SOFT = 6.0
RIDGE = 30.0

KR, KB = 0.2627, 0.0593
KG = 1 - KR - KB
YCC_TO_RGB = [[9574 / 8192, 0, 13802 / 8192], [9574 / 8192, -1540 / 8192, -5348 / 8192], [9574 / 8192, 17610 / 8192, 0]]
OFFSET = [1 / 16, 1 / 2, 1 / 2]
BT709_TO_2020 = [[0.6274, 0.3293, 0.0433], [0.0691, 0.9195, 0.0114], [0.0164, 0.0880, 0.8956]]
RGB_TO_LMS = [[1688, 2146, 262], [683, 2951, 462], [99, 309, 3688]]


def dot(a, b):
    return sum(p * q for p, q in zip(a, b))


def times(m, v):
    return [dot(row, v) for row in m]


def pq(light):
    p = max(light, 0) ** (2610 / 16384)
    return ((3424 / 4096 + 2413 / 128 * p) / (1 + 2392 / 128 * p)) ** (2523 / 32)


def pq_light(code):
    p = max(code, 0) ** (32 / 2523)
    return (max(p - 3424 / 4096, 0) / (2413 / 128 - 2392 / 128 * p)) ** (16384 / 2610)


A = 0.17883277
B = 1 - 4 * A
C = 0.5 - A * math.log(4 * A)


def hlg(scene):
    return math.sqrt(3 * scene) if scene <= 1 / 12 else A * math.log(12 * scene - B) + C


def hlg_scene(code):
    return code * code / 3 if code <= 0.5 else (math.exp((code - C) / A) + B) / 12


def exact(rgb):
    scene = [hlg_scene(c) for c in rgb]
    y = KR * scene[0] + KG * scene[1] + KB * scene[2]
    gain = 0.1 * y**0.2 if y > 0 else 0
    return [pq(gain * c) for c in scene]


def in_file(rgb):
    y = KR * rgb[0] + KG * rgb[1] + KB * rgb[2]
    cb, cr = (rgb[2] - y) / (2 - 2 * KB), (rgb[0] - y) / (2 - 2 * KR)
    return (876 * y + 64) / 1023, (896 * cb + 512) / 1023, (896 * cr + 512) / 1023


def shown(y, u, v):
    return [min(max(c, 0), 1) for c in times(YCC_TO_RGB, [a - b for a, b in zip((y, u, v), OFFSET)])]


def itp(rgb):
    l, m, s = (pq(c) for c in times(RGB_TO_LMS, [pq_light(c) / 4096 for c in rgb]))
    return 360 * (l + m), 360 * (6610 * l - 13613 * m + 7003 * s) / 4096, 720 * (17933 * l - 17390 * m - 543 * s) / 4096


def luma_wanted(x):
    gray = exact([min(max((x * 1023 - 64) / 876, 0), 1)] * 3)[0]
    return gray / YCC_TO_RGB[0][0] + OFFSET[0]


def luma_curve(a, b):
    middle = (a + b) / 2
    ya, ym, yb = luma_wanted(a), luma_wanted(middle), luma_wanted(b)
    second = 2 * (ya - 2 * ym + yb) / (b - a) ** 2
    first = (yb - ya) / (b - a) - second * (a + b)
    return [ya - first * a - second * a * a, first, second]


def luma(x, curves):
    piece = sum(x * 1023 >= p for p in PIVOTS[1:-1])
    c = curves[piece]
    return c[0] + c[1] * x + c[2] * x * x


def products(y, u, v):
    return [u, v, y * u, y * v, u * v, y * u * v]


def terms(y, u, v):
    at_gray = products(y, GRAY, GRAY)
    return [a**k - g**k for k in (1, 2, 3) for a, g in zip(products(y, u, v), at_gray)]


def chroma_table(fitted):
    constant, rows = 0.5, []
    for k in (1, 2, 3):
        u, v, yu, yv, uv, yuv = fitted[6 * (k - 1) : 6 * k]
        constant -= (u + v) * GRAY**k + uv * GRAY ** (2 * k)
        rows.append([-((yu + yv) * GRAY**k + yuv * GRAY ** (2 * k)), u, v, yu, yv, uv, yuv])
    return constant, rows


def chroma(table, y, u, v):
    constant, rows = table
    each = [y, *products(y, u, v)]
    return constant + sum(c * a**k for k, row in enumerate(rows, 1) for c, a in zip(row, each))


def colors(seed, count):
    r = random.Random(seed)
    for _ in range(count):
        level, hue, strength = r.random() ** 0.7, [r.random() for _ in range(3)], r.random() ** 0.5
        if r.random() < 0.3:
            hue = [float(c > 0.5) for c in hue]
        low, high = min(hue), max(hue)
        rgb = [level * (1 - strength * (high - c) / (high - low + 1e-9)) for c in hue]
        if r.random() < 0.65:
            rgb = [min(hlg(c), 1) for c in times(BT709_TO_2020, [hlg_scene(c) for c in rgb])]
        yield rgb


def solved(a, b):
    n = len(b)
    m = [row[:] + [x] for row, x in zip(a, b)]
    for i in range(n):
        top = max(range(i, n), key=lambda q: abs(m[q][i]))
        m[i], m[top] = m[top], m[i]
        for q in range(i + 1, n):
            f = m[q][i] / m[i][i]
            for j in range(i, n + 1):
                m[q][j] -= f * m[i][j]
    x = [0.0] * n
    for i in reversed(range(n)):
        x[i] = (m[i][n] - sum(m[i][j] * x[j] for j in range(i + 1, n))) / m[i][i]
    return x


def fitted_chroma(samples, curves):
    ready = [(luma(y, curves), terms(y, u, v), itp(exact(rgb))) for rgb in samples for y, u, v in [in_file(rgb)]]

    def seen(y, t, x):
        u, v = (0.5 + dot(half, t) for half in (x[:18], x[18:]))
        return (y, u, v), itp(shown(y, u, v))

    def cost(x):
        apart = sum(math.sqrt(1 + (math.dist(seen(y, t, x)[1], goal) / SOFT) ** 2) for y, t, goal in ready)
        return apart + RIDGE / 2 / SOFT**2 * sum(c * c for c in x)

    x, step = [0.0] * 36, 1e-3
    best = cost(x)
    while True:
        a, b = [[RIDGE * (i == j) for j in range(36)] for i in range(36)], [-RIDGE * c for c in x]
        for y, t, goal in ready:
            (_, u, v), now = seen(y, t, x)
            weight = 1 / math.sqrt(1 + (math.dist(now, goal) / SOFT) ** 2)
            du = [(p - q) * 1e4 for p, q in zip(itp(shown(y, u + 1e-4, v)), now)]
            dv = [(p - q) * 1e4 for p, q in zip(itp(shown(y, u, v + 1e-4)), now)]
            off = [p - q for p, q in zip(goal, now)]
            uu, uv, vv, uo, vo = (weight * dot(p, q) for p, q in ((du, du), (du, dv), (dv, dv), (du, off), (dv, off)))
            for i, ti in enumerate(t):
                b[i] += ti * uo
                b[18 + i] += ti * vo
                for j, tj in enumerate(t):
                    both = ti * tj
                    a[i][j] += both * uu
                    a[i][18 + j] += both * uv
                    a[18 + i][j] += both * uv
                    a[18 + i][18 + j] += both * vv
        while step < 1e6:
            move = solved([[c * (1 + step * (i == j)) for j, c in enumerate(row)] for i, row in enumerate(a)], b)
            tried = [p + q for p, q in zip(x, move)]
            now = cost(tried)
            if now < best:
                break
            step *= 5
        if now > best * (1 - 1e-8):
            return [chroma_table(x[:18]), chroma_table(x[18:])]
        x, best, step = tried, now, step / 5


def rounded(numbers):
    return [round(c * ONE) / ONE for c in numbers]


def rust(numbers):
    return ", ".join(f"{round(c * ONE):_}" for c in numbers)


def main():
    ask = argparse.ArgumentParser(description="The curves of Dolby Vision profile 8.4")
    ask.add_argument("--samples", type=int, default=3000)
    ask.add_argument("--seed", type=int, default=5)
    a = ask.parse_args()
    curves = [rounded(luma_curve(p / 1023, q / 1023)) for p, q in zip(PIVOTS, PIVOTS[1:])]
    tables = fitted_chroma(list(colors(a.seed, a.samples)), curves)
    tables = [(rounded([constant])[0], [rounded(row) for row in rows]) for constant, rows in tables]
    print("HLG_TO_PQ_PIVOTS", PIVOTS)
    print("HLG_TO_PQ_LUMA")
    for c in curves:
        print(f"    [{rust(c)}],")
    print("HLG_TO_PQ_CHROMA")
    for constant, rows in tables:
        print(f"    {rust([constant])},")
        for row in rows:
            print(f"        [{rust(row)}],")

    def player(rgb):
        y, u, v = in_file(rgb)
        return shown(luma(y, curves), chroma(tables[0], y, u, v), chroma(tables[1], y, u, v))

    grays = [[i / 876] * 3 for i in range(877)]
    ends = [player(g) for g in grays]
    print(f"gray: largest error {4095 * max(abs(p[1] - exact(g)[1]) for p, g in zip(ends, grays)):.2f} of 4095, ", end="")
    print(f"red, green and blue at most {4095 * max(max(p) - min(p) for p in ends):.3f} apart")
    apart = sorted(math.dist(itp(player(c)), itp(exact(c))) for c in colors(a.seed + 1, a.samples))
    print(f"colors not used in the fit: ΔE ITP median {apart[len(apart) // 2]:.2f}, ", end="")
    print(f"mean {sum(apart) / len(apart):.2f}, 95% {apart[len(apart) * 95 // 100]:.2f}, largest {apart[-1]:.1f}")


if __name__ == "__main__":
    main()
