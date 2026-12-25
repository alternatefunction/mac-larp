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


def sample(x, y, small):
    """Color at a point of the unit square, or None outside the icon."""
    if not inside(x, y, 0.04, 0.04, 0.96, 0.96, 0.22):
        return None
    t = (x * 0.45 + y * 0.75) / 1.2
    c = over((92, 170, 255), (104, 60, 214), min(max(t, 0), 1))
    glow = max(0.0, 1 - ((x - 0.8) ** 2 + (y - 0.2) ** 2) ** 0.5 / 0.65)
    c = over(c, (255, 150, 205), 0.6 * glow)
    if y < (0.24 if small else 0.2):
        c = over(c, (255, 255, 255), 0.38)
    if inside(x, y, 0.15, 0.6, 0.85, 0.84, 0.09):
        c = over(c, (255, 255, 255), 0.42)
    for i in range(3):
        left = 0.205 + i * 0.205
        if inside(x, y, left, 0.645, left + 0.18 - (0.03 if small else 0), 0.795, 0.045):
            c = (255, 255, 255)
    return c


def png(n):
    rows = b""
    for py in range(n):
        rows += b"\0"
        for px in range(n):
            hits = [
                sample((px + (i + 0.5) / FINE) / n, (py + (j + 0.5) / FINE) / n, n < 40)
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
