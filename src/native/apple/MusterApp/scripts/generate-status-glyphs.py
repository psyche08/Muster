#!/usr/bin/env python3
"""Write the menu bar status item's template PDFs (archived ADR 0437 §5).

Run: python3 scripts/generate-status-glyphs.py

The mark is MusterMark's geometry (Sources/MusterUI/MusterMark.swift, the
same as Design/AppIcon.svg): three tapering arms and a core, without the tile
and without colour, 14 pt tall and centred on an 18 pt canvas. Beside it go
the mode markers (top right) and the badges (bottom right), each with a
knock-out: the same shape grown by 1 pt, which StatusGlyphs clears before it
draws the shape so the shape separates from the mark.

The files are small uncompressed PDFs with fixed precision and no dates, so
a rerun writes the same bytes. A hand-hinted file may replace any of them
(device test T8); rerunning this script then overwrites it.
"""
from __future__ import annotations

import math
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "Sources/MusterUI/Resources/StatusGlyphs"
CANVAS = 18.0
MARK_HEIGHT = 14.0
# Four cubic Béziers approximate a circle with this handle length per radius.
KAPPA = 0.5522847498


def num(value: float) -> str:
    text = f"{value:.3f}".rstrip("0").rstrip(".")
    return "0" if text in ("-0", "") else text


def polygon(points: list[tuple[float, float]]) -> str:
    first, *rest = points
    ops = [f"{num(first[0])} {num(first[1])} m"]
    ops += [f"{num(x)} {num(y)} l" for x, y in rest]
    ops.append("h")
    return "\n".join(ops)


def circle(cx: float, cy: float, r: float) -> str:
    k = KAPPA * r
    return "\n".join([
        f"{num(cx + r)} {num(cy)} m",
        f"{num(cx + r)} {num(cy + k)} {num(cx + k)} {num(cy + r)} {num(cx)} {num(cy + r)} c",
        f"{num(cx - k)} {num(cy + r)} {num(cx - r)} {num(cy + k)} {num(cx - r)} {num(cy)} c",
        f"{num(cx - r)} {num(cy - k)} {num(cx - k)} {num(cy - r)} {num(cx)} {num(cy - r)} c",
        f"{num(cx + k)} {num(cy - r)} {num(cx + r)} {num(cy - k)} {num(cx + r)} {num(cy)} c",
        "h",
    ])


def fill(path: str) -> str:
    return f"{path}\nf"


def fill_and_grow(path: str, grow: float) -> str:
    """The shape filled, and stroked 2 × grow wide with round joins: the
    shape grown by `grow` on every side."""
    return f"{num(2 * grow)} w 1 J 1 j\n{path}\nB"


def stroke(path: str, width: float) -> str:
    return f"{num(width)} w 1 J 1 j\n{path}\nS"


# --- the mark ---------------------------------------------------------------

def arm(theta: float) -> list[list[tuple[float, float]] | tuple[float, float, float]]:
    """MusterMark.arm(theta:): a blade along a logarithmic spiral from radius
    350 to 148 over 160°, widening from 34 to 110, with round ends. Units of
    the 1024 square, y down."""
    n = 80
    spine = []
    for k in range(n + 1):
        t = k / n
        r = 350 * (148 / 350) ** t
        a = theta + math.radians(160) * t
        spine.append((r * math.cos(a), r * math.sin(a), 34 + 76 * t))
    left, right = [], []
    for k in range(n + 1):
        x, y, width = spine[k]
        bx, by, _ = spine[max(k - 1, 0)]
        ax, ay, _ = spine[min(k + 1, n)]
        dx, dy = ax - bx, ay - by
        length = max(math.hypot(dx, dy), 1)
        nx, ny = -dy / length * width / 2, dx / length * width / 2
        left.append((x + nx, y + ny))
        right.append((x - nx, y - ny))
    blade = left + right[::-1]
    ends = [(spine[0][0], spine[0][1], spine[0][2] / 2), (spine[n][0], spine[n][1], spine[n][2] / 2)]
    return [blade, *ends]


def mark() -> str:
    pieces = []
    for i in range(3):
        pieces += arm(math.radians(-90 + 120 * i))
    pieces.append((0.0, 0.0, 76.0))
    # Bounds in mark units, y down.
    xs, ys = [], []
    for piece in pieces:
        if isinstance(piece, list):
            xs += [p[0] for p in piece]
            ys += [p[1] for p in piece]
        else:
            x, y, r = piece
            xs += [x - r, x + r]
            ys += [y - r, y + r]
    scale = MARK_HEIGHT / (max(ys) - min(ys))
    mid_x, mid_y = (min(xs) + max(xs)) / 2, (min(ys) + max(ys)) / 2

    def place(x: float, y: float) -> tuple[float, float]:
        # Centre the bounds on the canvas and turn y up for PDF.
        return CANVAS / 2 + (x - mid_x) * scale, CANVAS / 2 - (y - mid_y) * scale

    # Each piece is filled on its own, as MusterMark does: one path would let
    # opposite windings cancel where a blade and its end caps overlap.
    out = []
    for piece in pieces:
        if isinstance(piece, list):
            out.append(fill(polygon([place(x, y) for x, y in piece])))
        else:
            x, y, r = piece
            cx, cy = place(x, y)
            out.append(fill(circle(cx, cy, r * scale)))
    return "\n".join(out)


# --- mode markers (top right) and badges (bottom right) ---------------------

# SENDING: a 5 pt chevron pointing right.
CHEVRON = "13.8 17.4 m\n16.8 15.4 l\n13.8 13.4 l"
CHEVRON_WIDTH = 1.6
# RECEIVING: a 6 pt pointer arrow, its tip up and left.
POINTER = [(12.4, 17.6), (12.4, 12.4), (13.8, 13.7), (14.9, 11.9), (16.0, 12.5), (14.9, 14.3), (16.8, 14.3)]
# The badges sit in the 6 pt box x 12-18, y 0-6.
BADGE_X, BADGE_Y, BADGE_R = 15.0, 3.0, 3.0
RING_WIDTH = 1.5
TRIANGLE = [(15.0, 5.7), (18.0, 0.5), (12.0, 0.5)]
GROW = 1.0

GLYPHS = {
    "status-mark": mark(),
    "status-mode-sending": stroke(CHEVRON, CHEVRON_WIDTH),
    "status-mode-sending-knockout": stroke(CHEVRON, CHEVRON_WIDTH + 2 * GROW),
    "status-mode-receiving": fill(polygon(POINTER)),
    "status-mode-receiving-knockout": fill_and_grow(polygon(POINTER), GROW),
    "status-badge-working": stroke(circle(BADGE_X, BADGE_Y, BADGE_R - RING_WIDTH / 2), RING_WIDTH),
    "status-badge-working-knockout": fill(circle(BADGE_X, BADGE_Y, BADGE_R + GROW)),
    "status-badge-needs-you": fill(circle(BADGE_X, BADGE_Y, BADGE_R)),
    "status-badge-needs-you-knockout": fill(circle(BADGE_X, BADGE_Y, BADGE_R + GROW)),
    "status-badge-problem": fill(polygon(TRIANGLE)),
    "status-badge-problem-knockout": fill_and_grow(polygon(TRIANGLE), GROW),
}


def pdf(content: str) -> bytes:
    stream = content.encode("ascii") + b"\n"
    size = num(CANVAS)
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {size} {size}] /Resources << >> /Contents 4 0 R >>".encode(),
        b"<< /Length " + str(len(stream)).encode() + b" >>\nstream\n" + stream + b"endstream",
    ]
    out = bytearray(b"%PDF-1.4\n")
    offsets = []
    for number, body in enumerate(objects, start=1):
        offsets.append(len(out))
        out += f"{number} 0 obj\n".encode() + body + b"\nendobj\n"
    xref = len(out)
    out += f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n".encode()
    out += b"".join(f"{offset:010d} 00000 n \n".encode() for offset in offsets)
    out += f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    return bytes(out)


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    for name, content in GLYPHS.items():
        (OUT / f"{name}.pdf").write_bytes(pdf(content))
    print(f"wrote {len(GLYPHS)} glyphs to {OUT}")


if __name__ == "__main__":
    main()
