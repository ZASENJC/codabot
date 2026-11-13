"""Coda Bot logo set from a transparent-background figure (white fill + black linework).

Light tile: white. Dark tile: near-black. The figure itself is never inverted.
usage: buildLogos.py <logo.png> <outDir>
deps:  uv run --no-project --with pillow --with numpy --with potracer python -I buildLogos.py <logo.png> <outDir>
"""
import io
import shutil
import struct
import subprocess
import sys
from pathlib import Path

import numpy as np
import potrace
from PIL import Image, ImageChops, ImageDraw, ImageFilter

src = Path(sys.argv[1])
out = Path(sys.argv[2])
if out.exists():
    shutil.rmtree(out)
out.mkdir(parents=True)

LIGHT = (255, 255, 255)
DARK = (24, 24, 27)  # --uiOnNodeSolid #18181B
SIDE = 1024
FIG_WIDTH = 0.92  # figure width as share of the tile; flush to the bottom edge

figure = Image.open(src).convert("RGBA")
alpha = np.asarray(figure.getchannel("A"))
ys, xs = np.where(alpha > 127)
x0, y0, x1, y1 = int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1
figure = figure.crop((x0, y0, x1, y1))
fw, fh = figure.size
k = SIDE * FIG_WIDTH / fw
placedW, placedH = round(fw * k), round(fh * k)
offX, offY = (SIDE - placedW) // 2, SIDE - placedH
assert offY >= 0, 'figure taller than tile'
placedFigure = figure.resize((placedW, placedH), Image.LANCZOS)


def tile(bg, size=SIDE) -> Image.Image:
    base = Image.new("RGBA", (SIDE, SIDE), bg + (255,))
    base.alpha_composite(placedFigure, (offX, offY))
    return base.resize((size, size), Image.LANCZOS) if size != SIDE else base


def roundedMask(size: int, ratio: float, scale=4) -> Image.Image:
    big = Image.new("L", (size * scale, size * scale), 0)
    ImageDraw.Draw(big).rounded_rectangle((0, 0, size * scale - 1, size * scale - 1), radius=int(size * scale * ratio), fill=255)
    return big.resize((size, size), Image.LANCZOS)


def rounded(img: Image.Image, ratio=0.2237) -> Image.Image:
    img = img.copy()
    img.putalpha(ImageChops.multiply(img.getchannel("A"), roundedMask(img.width, ratio)))
    return img


def macIcon(bg) -> Image.Image:
    body = rounded(tile(bg).resize((824, 824), Image.LANCZOS))
    canvas = Image.new("RGBA", (SIDE, SIDE), (0, 0, 0, 0))
    shadow = Image.new("RGBA", (SIDE, SIDE), (0, 0, 0, 0))
    mask = Image.new("L", (SIDE, SIDE), 0)
    mask.paste(body.getchannel("A"), (100, 112))
    shadow.putalpha(mask.filter(ImageFilter.GaussianBlur(14)).point(lambda v: int(v * 0.28)))
    canvas.alpha_composite(shadow)
    canvas.alpha_composite(body, (100, 100))
    return canvas


def sized(img: Image.Image, n: int) -> Image.Image:
    return img.resize((n, n), Image.LANCZOS)


def save(img: Image.Image, rel: str):
    p = out / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    img.save(p, optimize=True)


lightSq, darkSq = tile(LIGHT), tile(DARK)
lightMac, darkMac = macIcon(LIGHT), macIcon(DARK)
save(lightSq, "icon/iconWhiteSquare.png")
save(darkSq, "icon/iconBlackSquare.png")
save(lightMac, "icon/iconLight.png")
save(darkMac, "icon/iconDark.png")
save(lightSq, "icon/logoSquare1024.png")
(out / "mark").mkdir(exist_ok=True)
shutil.copy(src, out / "mark/logoMark.png")  # transparent original, used as-is on light and dark

# ---------- vector ----------
def trace(mask: np.ndarray) -> str:
    bm = potrace.Bitmap(~mask)
    parts = []
    for curve in bm.trace(turdsize=4, alphamax=1.0, opticurve=True, opttolerance=0.2):
        sp = curve.start_point
        parts.append(f"M{sp.x:.1f} {sp.y:.1f}")
        for seg in curve.segments:
            if seg.is_corner:
                parts.append(f"L{seg.c.x:.1f} {seg.c.y:.1f}L{seg.end_point.x:.1f} {seg.end_point.y:.1f}")
            else:
                parts.append(f"C{seg.c1.x:.1f} {seg.c1.y:.1f} {seg.c2.x:.1f} {seg.c2.y:.1f} {seg.end_point.x:.1f} {seg.end_point.y:.1f}")
        parts.append("Z")
    return "".join(parts)


arr = np.asarray(figure)
solid = arr[..., 3] > 127
inkMask = solid & (arr[..., :3].sum(axis=2) < 380)
silhouette = trace(solid)
ink = trace(inkMask)
figureG = (f'<g transform="translate({offX} {offY}) scale({k:.5f})">'
           f'<path fill="#FFFFFF" fill-rule="evenodd" d="{silhouette}"/>'
           f'<path fill="#000000" fill-rule="evenodd" d="{ink}"/></g>')
head = f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {SIDE} {SIDE}" width="{SIDE}" height="{SIDE}">'
rx = int(SIDE * 0.2237)


def svgTile(bg: str, rounded_=True) -> str:
    clip = f'<clipPath id="t"><rect width="{SIDE}" height="{SIDE}" rx="{rx}"/></clipPath>' if rounded_ else ""
    g = f'<g clip-path="url(#t)">' if rounded_ else "<g>"
    return f'{head}<title>Coda Bot</title>{clip}{g}<rect width="{SIDE}" height="{SIDE}" fill="{bg}"/>{figureG}</g></svg>'


(out / "web").mkdir(exist_ok=True)
(out / "web/faviconLight.svg").write_text(svgTile("#FFFFFF"))
(out / "web/faviconDark.svg").write_text(svgTile("#18181B"))
(out / "web/favicon.svg").write_text(svgTile("#FFFFFF"))  # same artwork in every colour scheme
(out / "mark/logoMark.svg").write_text(
    f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {fw} {fh}" width="{fw}" height="{fh}"><title>Coda Bot</title>'
    f'<path fill="#FFFFFF" fill-rule="evenodd" d="{silhouette}"/><path fill="#000000" fill-rule="evenodd" d="{ink}"/></svg>'
)

# ---------- web / pwa ----------
webTile = rounded(lightSq)
for n in (16, 32, 48):
    save(sized(webTile, n), f"web/favicon{n}.png")
save(sized(lightSq, 180), "web/appleTouchIcon.png")
save(sized(webTile, 192), "web/icon192.png")
save(sized(webTile, 512), "web/icon512.png")
save(sized(rounded(darkSq), 512), "web/icon512Dark.png")
mk = Image.new("RGBA", (SIDE, SIDE), LIGHT + (255,))
inner = tile(LIGHT).resize((int(SIDE * 0.8),) * 2, Image.LANCZOS)
mk.alpha_composite(inner, ((SIDE - inner.width) // 2, (SIDE - inner.height) // 2))
save(sized(mk, 512), "web/icon512Maskable.png")
og = Image.new("RGBA", (1200, 630), LIGHT + (255,))
og.alpha_composite(sized(lightSq, 630), (285, 0))
save(og, "web/ogImage.png")


def writeIco(path: Path, sizes, source):
    blobs = []
    for n in sizes:
        buf = io.BytesIO()
        sized(source, n).save(buf, format="PNG", optimize=True)
        blobs.append((n, buf.getvalue()))
    header = struct.pack("<HHH", 0, 1, len(blobs))
    offset = 6 + 16 * len(blobs)
    entries, data = b"", b""
    for n, blob in blobs:
        entries += struct.pack("<BBBBHHII", 0 if n >= 256 else n, 0 if n >= 256 else n, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)
        data += blob
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(header + entries + data)


writeIco(out / "windows/icon.ico", (16, 24, 32, 48, 64, 128, 256), rounded(lightSq, 0.18))
writeIco(out / "web/favicon.ico", (16, 32, 48), webTile)

# ---------- macOS ----------
iconset = out / "macos/icon.iconset"
iconset.mkdir(parents=True)
for base in (16, 32, 128, 256, 512):
    sized(lightMac, base).save(iconset / f"icon_{base}x{base}.png", optimize=True)
    sized(lightMac, base * 2).save(iconset / f"icon_{base}x{base}@2x.png", optimize=True)
subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(out / "macos/icon.icns")], check=True)
sil = Image.new("RGBA", (SIDE, SIDE), (0, 0, 0, 0))
sil.paste(Image.new("RGBA", placedFigure.size, (0, 0, 0, 255)), (offX, offY), placedFigure.getchannel("A").point(lambda v: 255 if v > 127 else 0))
for n, s in ((22, ""), (44, "@2x")):
    save(sized(sil, n), f"macos/trayTemplate{s}.png")
# Status bar icon: the transparent figure itself, readable on light and dark bars.
trayFigure = Image.new("RGBA", (SIDE, SIDE), (0, 0, 0, 0))
trayFigure.alpha_composite(placedFigure, (offX, offY))
save(sized(trayFigure, 44), "macos/trayIcon@2x.png")
writeIco(out / "windows/trayIcon.ico", (16, 24, 32), trayFigure)

# ---------- Android (res names must be snake_case) ----------
# Everything under android/ is copied into the APK res/ as-is (apps/desktop/mobile/scripts/build.ts).
# Adaptive layers are 108dp; launcher masks show at most the centre 72dp. The figure sits in that viewport
# exactly like the square tile (92% wide, flush to the bottom), and its bottom row bleeds to the layer edge
# so masks, parallax and press animations never reveal the cut line under the shoulders.
LAYER_DP, VIEW_DP = 108, 72
DENSITIES = {"mdpi": 1, "hdpi": 1.5, "xhdpi": 2, "xxhdpi": 3, "xxxhdpi": 4}


def adaptiveLayer(art: Image.Image) -> Image.Image:
    unit = SIDE / LAYER_DP
    width = round(VIEW_DP * FIG_WIDTH * unit)
    height = round(art.height * width / art.width)
    placed = art.resize((width, height), Image.LANCZOS)
    left, bottom = (SIDE - width) // 2, round((LAYER_DP + VIEW_DP) / 2 * unit)
    layer = Image.new("RGBA", (SIDE, SIDE), (0, 0, 0, 0))
    layer.alpha_composite(placed, (left, bottom - height))
    layer.alpha_composite(placed.crop((0, height - 1, width, height)).resize((width, SIDE - bottom), Image.NEAREST), (left, bottom))
    return layer


def inkOnly(art: Image.Image) -> Image.Image:
    """Themed (monochrome) icons use alpha only: keep the black linework, drop the white fill."""
    rgba = np.asarray(art).astype(np.float32)
    darkness = 1 - rgba[..., :3].mean(axis=2) / 255
    alphaInk = np.clip(darkness * rgba[..., 3], 0, 255).astype(np.uint8)
    ink = Image.new("RGBA", art.size, (0, 0, 0, 255))
    ink.putalpha(Image.fromarray(alphaInk))
    return ink


def statusIcon(dp: int, scale: float) -> Image.Image:
    """Notification small icon, alpha only (Android tints it): the white fill with the linework cut out,
    which still reads as the face at 24dp; a plain silhouette is just a dome. 2dp padding."""
    side, live = round(dp * scale), round((dp - 4) * scale)
    rgba = np.asarray(figure).astype(np.float32)
    fillAlpha = np.clip(rgba[..., :3].mean(axis=2) / 255 * rgba[..., 3], 0, 255).astype(np.uint8)
    shape = Image.new("RGBA", figure.size, (255, 255, 255, 255))
    shape.putalpha(Image.fromarray(fillAlpha))
    k2 = live / max(fw, fh)
    shape = shape.resize((round(fw * k2), round(fh * k2)), Image.LANCZOS)
    icon = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    icon.alpha_composite(shape, ((side - shape.width) // 2, (side - shape.height) // 2))
    return icon


foreground, monochrome = adaptiveLayer(figure), adaptiveLayer(inkOnly(figure))
for name, scale in DENSITIES.items():
    n = round(48 * scale)
    save(sized(lightSq, n), f"android/mipmap-{name}/ic_launcher.png")
    circle = sized(lightSq, n)
    circle.putalpha(roundedMask(n, 0.5))
    save(circle, f"android/mipmap-{name}/ic_launcher_round.png")
    save(sized(foreground, round(LAYER_DP * scale)), f"android/mipmap-{name}/ic_launcher_foreground.png")
    save(sized(monochrome, round(LAYER_DP * scale)), f"android/mipmap-{name}/ic_launcher_monochrome.png")
    save(statusIcon(24, scale), f"android/drawable-{name}/ic_stat_coda.png")
adaptiveXml = ('<?xml version="1.0" encoding="utf-8"?>\n'
               '<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n'
               '  <background android:drawable="@color/ic_launcher_background" />\n'
               '  <foreground android:drawable="@mipmap/ic_launcher_foreground" />\n'
               '  <monochrome android:drawable="@mipmap/ic_launcher_monochrome" />\n'
               '</adaptive-icon>\n')
for icon in ("ic_launcher", "ic_launcher_round"):
    (out / "android/mipmap-anydpi-v26").mkdir(parents=True, exist_ok=True)
    (out / f"android/mipmap-anydpi-v26/{icon}.xml").write_text(adaptiveXml)
(out / "android/values").mkdir(parents=True, exist_ok=True)
(out / "android/values/ic_launcher_background.xml").write_text(
    '<?xml version="1.0" encoding="utf-8"?>\n<resources>\n  <color name="ic_launcher_background">#%02X%02X%02X</color>\n</resources>\n' % LIGHT)
# Google Play applies its own mask; the listing icon stays a full-bleed square.
save(sized(lightSq, 512), "android/playStoreIcon512.png")
print("ok", len(list(out.rglob("*"))))
