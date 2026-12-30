"""Build Icon Composer documents and previews from the SVG masters in this folder.

Run with a Python that has Pillow:  ~/.venvs/tools/bin/python design/icon/render.py
Every appearance is rendered by Icon Composer's own command-line tool, so the shape,
glass, dark and tinted looks in the previews are the system's.
"""
import io
import json
import shutil
import subprocess
import xml.etree.ElementTree as ET
from pathlib import Path

from PIL import Image, ImageCms, ImageDraw, ImageFont

HERE = Path(__file__).resolve().parent
ICTOOL = "/Applications/Xcode.app/Contents/Applications/Icon Composer.app/Contents/Executables/ictool"
SVG = "http://www.w3.org/2000/svg"
ET.register_namespace("", SVG)
SIZES = (1024, 256, 64, 32, 16)
# Gray level of each layer, back to front, in the clear and tinted appearances.
CANDIDATES = {
    "haze-line": ("Haze Line", (0.40, 0.55, 0.75, 1.0)),
    "bright-day": ("Bright Day", (0.50, 1.0)),
    "long-exposure": ("Long Exposure", (0.25, 0.38, 0.52, 0.70, 1.0)),
    "daydream": ("Daydream", (1.0, 1.0)),
}


def srgb(color):
    return "srgb:" + ",".join(f"{int(color[i:i + 2], 16) / 255:.5f}" for i in (1, 3, 5)) + ",1.00000"


def read_master(path):
    root = ET.parse(path).getroot()
    stops = [s.get("stop-color") for s in root.iter(f"{{{SVG}}}stop")]
    layers = [g for g in root.findall(f"{{{SVG}}}g") if g.get("id") != "0-background"]
    return stops, layers


def layer_color(layer):
    return layer.get("stroke") or layer.get("fill")


def background(stops):
    return {
        "linear-gradient": [srgb(c) for c in stops],
        "orientation": {"start": {"x": 0.5, "y": 0}, "stop": {"x": 0.5, "y": 1}},
    }


def build_document(slug, grays):
    light_stops, light = read_master(HERE / f"{slug}.svg")
    dark_stops, dark = read_master(HERE / f"{slug}-dark.svg")
    document = HERE / "composer" / f"{slug}.icon"
    shutil.rmtree(document, ignore_errors=True)
    (document / "Assets").mkdir(parents=True)
    layers = []
    for layer, dark_layer, gray in zip(light, dark, grays, strict=True):
        name = layer.get("id")
        root = ET.Element(f"{{{SVG}}}svg", width="1024", height="1024", viewBox="0 0 1024 1024")
        root.append(layer)
        ET.ElementTree(root).write(document / "Assets" / f"{name}.svg")
        layers.append({
            "fill-specializations": [
                {"value": {"solid": srgb(layer_color(layer))}},
                {"appearance": "dark", "value": {"solid": srgb(layer_color(dark_layer))}},
                {"appearance": "tinted", "value": {"solid": f"extended-gray:{gray:.5f},1.00000"}},
            ],
            "glass": True,
            "image-name": f"{name}.svg",
            "name": name,
        })
    contents = {
        "fill-specializations": [
            {"value": background(light_stops)},
            {"appearance": "dark", "value": background(dark_stops)},
        ],
        # Icon Composer lists layers front to back; the masters are back to front.
        "groups": [{
            "layers": layers[::-1],
            "shadow": {"kind": "neutral", "opacity": 0.3},
            "translucency": {"enabled": False, "value": 0.5},
        }],
        "supported-platforms": {"squares": ["iOS", "macOS"]},
    }
    (document / "icon.json").write_text(json.dumps(contents, indent=2) + "\n")
    return document


def export(document, output, rendition, size, platform="macOS"):
    subprocess.run(
        [ICTOOL, document, "--export-image", "--output-file", output, "--platform", platform,
         "--rendition", rendition, "--width", str(size), "--height", str(size), "--scale", "1"],
        check=True, stdout=subprocess.DEVNULL)
    # The tool writes 16-bit wide-gamut files; convert so the colors match the masters everywhere.
    image = Image.open(output)
    profile = image.info.get("icc_profile")
    image = image.convert("RGBA")
    if profile:
        alpha = image.getchannel("A")
        image = ImageCms.profileToProfile(
            image.convert("RGB"), ImageCms.ImageCmsProfile(io.BytesIO(profile)), ImageCms.createProfile("sRGB"))
        image.putalpha(alpha)
    image.info.clear()
    image.save(output, optimize=True)


def font(size):
    return ImageFont.truetype("/System/Library/Fonts/Helvetica.ttc", size)


def contact_sheet(previews):
    column, margin, half = 500, 60, 950
    sheet = Image.new("RGB", (margin * 2 + column * 4, half * 2), "#F2F2F4")
    draw = ImageDraw.Draw(sheet)
    draw.rectangle((0, half, sheet.width, sheet.height), fill="#1B1B1E")
    for row, look in enumerate(("light", "dark")):
        ink = "#1B1B1E" if row == 0 else "#F2F2F4"
        for index, (slug, (name, _)) in enumerate(CANDIDATES.items()):
            x, y = margin + index * column, row * half + 40
            draw.text((x + 20, y), f"{index + 1}  {name}", font=font(34), fill=ink)

            def place(suffix, size, left, top):
                icon = Image.open(previews / f"{slug}-{suffix}.png").convert("RGBA")
                if icon.width != size:
                    icon = icon.resize((size, size), Image.Resampling.LANCZOS)
                sheet.paste(icon, (left, top), icon)

            place(f"{look}-1024", 440, x, y + 60)
            left = x + 20
            for size in (128, 64, 32, 16):
                suffix = f"{look}-{size}" if size in SIZES else f"{look}-256"
                place(suffix, size, left, y + 530 + (128 - size) // 2)
                left += size + 28
            # The opposite appearance, then the system's tinted and clear ones.
            other = "dark" if look == "light" else "light"
            for slot, suffix in enumerate((f"{other}-256", f"tinted-{look}", f"clear-{look}")):
                place(suffix, 130, x + 10 + slot * 146, y + 700)
                draw.text((x + 22 + slot * 146, y + 840), suffix.split("-")[0].capitalize() if slot else f"{other.capitalize()} icon",
                          font=font(20), fill=ink)
    sheet.save(HERE / "contact-sheet.png", optimize=True)


def main():
    previews = HERE / "previews"
    shutil.rmtree(previews, ignore_errors=True)
    previews.mkdir()
    for slug, (_, grays) in CANDIDATES.items():
        document = build_document(slug, grays)
        for size in SIZES:
            export(document, previews / f"{slug}-light-{size}.png", "Default", size)
            export(document, previews / f"{slug}-dark-{size}.png", "Dark", size)
        for look in ("Light", "Dark"):
            export(document, previews / f"{slug}-tinted-{look.lower()}.png", f"Tinted{look}", 256)
            export(document, previews / f"{slug}-clear-{look.lower()}.png", f"Clear{look}", 256)
    contact_sheet(previews)


main()
