"""Draws assets/maclarp.ico: a desktop with a menu bar and a dock. Needs only Python itself."""
import struct
import zlib
from pathlib import Path

SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
FINE = 4  # samples per pixel and direction


def inside(x, y, left, top, right, bottom, r):
    if not (left <= x <= right and top <= y <= bottom):
        return False
    dx = max(left + r - x, x - (right - r), 0)
    dy = max(top + r - y, y - (bottom - r), 0)
    return dx * dx + dy * dy <= r * r


def over(under, color, alpha):
    return tuple(u + (c - u) * alpha for u, c in zip(under, color))


def between(stops, t):
    """Color or strength at t, from (place, value) pairs."""
    t = min(max(t, stops[0][0]), stops[-1][0])
    for (a, v), (b, w) in zip(stops, stops[1:]):
        if t <= b:
            return over(v, w, (t - a) / (b - a))


SILVER = [(0, (180, 184, 192)), (0.5, (133, 138, 148)), (1, (76, 80, 89))]
RIM = [(0, (0.75,)), (0.35, (0.08,)), (0.7, (0.05,)), (1, (0.45,))]
WHITE = (255, 255, 255)
HALF = 0.458  # from the middle to an edge


def dock(n):
    """Left edges, top, size of the three apps, and the room around them. Small ones lie on whole pixels."""
    if n >= 40:
        return [0.232, 0.434, 0.636], 0.664, 0.132, 0.041
    fits = [
        (abs(s / n - 0.15) + abs((3 * s + 2 * g) / n - 0.58), s, g)
        for s in range(2, n // 4)
        for g in range(1, 4)
        if (n - 3 * s - 2 * g) % 2 == 0
    ]
    _, s, g = min(fits)
    left = (n - 3 * s - 2 * g) // 2
    around = max(1, round(n * 0.045))
    top = round(n * 0.86) - around - s
    return [(left + i * (s + g)) / n for i in range(3)], top / n, s / n, around / n


def sample(x, y, n, apps):
    """Color at a point of the unit square, or None outside the icon."""
    u, v = abs(x - 0.5) / HALF, abs(y - 0.5) / HALF
    edge = (u**5 + v**5) ** 0.2
    if edge > 1:
        return None
    t = (x + y - 1 + 2 * HALF) / (4 * HALF)
    c = between(SILVER, t)
    shine = max(0.0, 1 - ((x - 0.88) ** 2 + (y - 0.09) ** 2) ** 0.5 / 0.7)
    c = over(c, WHITE, 0.7 * shine)
    if y < (round(n * 0.2) / n if n < 40 else 0.175):
        c = over(c, WHITE, 0.24 if n >= 40 else 0.32)
    lefts, top, size, room = apps
    box = (lefts[0] - room, top - room, lefts[2] + size + room, top + size + room)
    r = min(0.075, room + size * 0.3)
    if inside(x, y, *box, r):
        down = (y - box[1]) / (box[3] - box[1])
        c = over(c, WHITE, 0.42 - 0.28 * down)
        line = 0.0045
        if n >= 40 and not inside(x, y, box[0] + line, box[1] + line, box[2] - line, box[3] - line, r - line):
            c = over(c, WHITE, 0.3)
    elif n >= 40:
        # A soft shadow under the dock.
        dx = max(box[0] + r - x, x - box[2] + r, 0)
        dy = max(box[1] + r + 0.015 - y, y - box[3] + r - 0.015, 0)
        far = max((dx * dx + dy * dy) ** 0.5 - r, 0)
        c = over(c, (0, 0, 0), 0.2 * max(0.0, 1 - far / 0.055) ** 2)
    if any(inside(x, y, l, top, l + size, top + size, size * (0.27 if n >= 40 else 0.2)) for l in lefts):
        return WHITE
    if n >= 24 and edge > 1 - 0.0075 / HALF:
        c = over(c, WHITE, between(RIM, t)[0])
    return c


def png(n):
    rows, apps = b"", dock(n)
    for py in range(n):
        rows += b"\0"
        for px in range(n):
            hits = [
                sample((px + (i + 0.5) / FINE) / n, (py + (j + 0.5) / FINE) / n, n, apps)
                for i in range(FINE)
                for j in range(FINE)
            ]
            seen = [h for h in hits if h]
            color = [round(sum(c[k] for c in seen) / len(seen)) for k in range(3)] if seen else [0, 0, 0]
            rows += bytes([*color, round(255 * len(seen) / len(hits))])

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    head = struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b"")


pictures = [png(n) for n in SIZES]
at = 6 + 16 * len(SIZES)
out = struct.pack("<HHH", 0, 1, len(SIZES))
for n, p in zip(SIZES, pictures):
    out += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(p), at)
    at += len(p)
assets = Path(__file__).resolve().parent.parent / "assets"
assets.mkdir(exist_ok=True)
(assets / "maclarp.ico").write_bytes(out + b"".join(pictures))
(assets / "maclarp.png").write_bytes(pictures[-1])
