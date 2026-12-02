"""Draw SwipeDesk's icon (a strip of three windows, the middle one focused) and write a
multi-size .ico. Standard library only: pixels are drawn with 4x supersampling for
smooth edges, encoded as PNG, and packed into an ICO container.

Usage: python -I make_icon.py OUTPUT.ico
"""
import struct
import sys
import zlib

BG = (28, 28, 32)
SIDE = (120, 120, 128)
FOCUS = (0, 120, 215)


def inside_round_rect(x, y, x0, y0, x1, y1, r):
    if x < x0 or x > x1 or y < y0 or y > y1:
        return False
    cx = min(max(x, x0 + r), x1 - r)
    cy = min(max(y, y0 + r), y1 - r)
    return (x - cx) ** 2 + (y - cy) ** 2 <= r * r


def shapes():
    """(colour, rect) in unit coordinates, drawn in order."""
    return [
        (BG, (0.0, 0.0, 1.0, 1.0, 0.22)),
        (SIDE, (0.08, 0.28, 0.26, 0.72, 0.05)),   # window to the left (partly off screen)
        (FOCUS, (0.32, 0.18, 0.68, 0.82, 0.06)),  # focused window
        (SIDE, (0.74, 0.28, 0.92, 0.72, 0.05)),   # window to the right
    ]


def render(size, ss=4):
    n = size * ss
    rows = []
    for py in range(size):
        row = bytearray()
        for px in range(size):
            acc = [0, 0, 0, 0]
            for sy in range(ss):
                for sx in range(ss):
                    x = (px * ss + sx + 0.5) / n
                    y = (py * ss + sy + 0.5) / n
                    colour, alpha = None, 0
                    for c, (x0, y0, x1, y1, r) in shapes():
                        if inside_round_rect(x, y, x0, y0, x1, y1, r):
                            colour, alpha = c, 255
                    if colour:
                        acc[0] += colour[0]; acc[1] += colour[1]; acc[2] += colour[2]
                        acc[3] += alpha
            k = ss * ss
            covered = acc[3] // 255
            if covered:
                row += bytes((acc[0] // covered, acc[1] // covered, acc[2] // covered, acc[3] // k))
            else:
                row += bytes((0, 0, 0, 0))
        rows.append(bytes(row))
    return rows


def png(size, rows):
    raw = b"".join(b"\x00" + r for r in rows)

    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def ico(images):
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries, blobs = b"", b""
    for size, data in images:
        dim = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
        blobs += data
    return header + entries + blobs


if __name__ == "__main__":
    out = sys.argv[1]
    images = [(s, png(s, render(s))) for s in (16, 20, 24, 32, 40, 48, 64, 256)]
    with open(out, "wb") as f:
        f.write(ico(images))
    with open(out.replace(".ico", "-preview.png"), "wb") as f:
        f.write(images[-1][1])
    print("wrote", out)
