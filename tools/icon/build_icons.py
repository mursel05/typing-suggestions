import argparse
import io
import struct
from pathlib import Path

import cairosvg
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

SLATE = "#1E293B"
CARET = "#38BDF8"
GHOST_OPACITY = "0.35"
ICO_SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
LETTER_MIN_SIZE = 24


def load_font(path: Path) -> TTFont:
    font = TTFont(path)
    if "fvar" in font:
        font = instantiateVariableFont(font, {"wght": 800, "opsz": 32})
    return font


def glyph_path(font: TTFont, text: str, x: float, baseline: float, size: float) -> tuple[str, float]:
    glyph_set = font.getGlyphSet()
    cmap = font.getBestCmap()
    scale = size / font["head"].unitsPerEm
    pen = SVGPathPen(glyph_set)
    cursor = x
    for char in text:
        name = cmap[ord(char)]
        glyph = glyph_set[name]
        glyph.draw(TransformPen(pen, (scale, 0, 0, -scale, cursor, baseline)))
        cursor += glyph.width * scale
    return pen.getCommands(), cursor - x


def letter_mark(font: TTFont) -> str:
    size = 28.0
    gap = 2.5
    caret_width = 3.5
    _, typed_width = glyph_path(font, "ts", 0, 0, size)
    _, ghost_width = glyph_path(font, "g", 0, 0, size)
    total = typed_width + gap + caret_width + gap + ghost_width
    start = (64 - total) / 2
    baseline = 41.5
    typed, _ = glyph_path(font, "ts", start, baseline, size)
    caret_x = start + typed_width + gap
    ghost, _ = glyph_path(font, "g", caret_x + caret_width + gap, baseline, size)
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">'
        f'<rect width="64" height="64" rx="14" fill="{SLATE}"/>'
        f'<path d="{typed}" fill="#FFFFFF"/>'
        f'<rect x="{caret_x:.2f}" y="17" width="{caret_width}" height="31" rx="1.75" fill="{CARET}"/>'
        f'<path d="{ghost}" fill="#FFFFFF" fill-opacity="{GHOST_OPACITY}"/>'
        "</svg>\n"
    )


def shape_mark() -> str:
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">'
        f'<rect width="16" height="16" rx="3.5" fill="{SLATE}"/>'
        '<rect x="2" y="6" width="5" height="4" rx="1" fill="#FFFFFF"/>'
        f'<rect x="8" y="3" width="1" height="10" fill="{CARET}"/>'
        f'<rect x="10" y="6" width="4" height="4" rx="1" fill="#FFFFFF" fill-opacity="{GHOST_OPACITY}"/>'
        "</svg>\n"
    )


def render(svg: str, size: int) -> bytes:
    return cairosvg.svg2png(bytestring=svg.encode(), output_width=size, output_height=size)


def write_ico(frames: list[tuple[int, bytes]], path: Path) -> None:
    header = struct.pack("<HHH", 0, 1, len(frames))
    offset = len(header) + 16 * len(frames)
    entries = io.BytesIO()
    data = io.BytesIO()
    for size, png in frames:
        dim = 0 if size >= 256 else size
        entries.write(struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(png), offset))
        data.write(png)
        offset += len(png)
    path.write_bytes(header + entries.getvalue() + data.getvalue())


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--font", type=Path, required=True)
    parser.add_argument("--out", type=Path, default=Path(__file__).resolve().parents[2] / "assets" / "icon")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)

    letters = letter_mark(load_font(args.font))
    shapes = shape_mark()
    (args.out / "tsg.svg").write_text(letters)
    (args.out / "tsg-small.svg").write_text(shapes)

    frames = [(size, render(letters if size >= LETTER_MIN_SIZE else shapes, size)) for size in ICO_SIZES]
    write_ico(frames, args.out / "tsg.ico")
    (args.out / "tsg-256.png").write_bytes(render(letters, 256))


if __name__ == "__main__":
    main()
