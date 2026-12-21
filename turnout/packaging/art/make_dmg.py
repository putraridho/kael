import sys
from PIL import Image, ImageDraw, ImageFont
fonts, out = sys.argv[1], sys.argv[2]
def render(k):
    W, H = 660 * k, 400 * k
    img = Image.new("RGB", (W, H), (0xF8, 0xF7, 0xF4))
    d = ImageDraw.Draw(img)
    serif = ImageFont.truetype(f"{fonts}/InstrumentSerif-Regular.ttf", 34 * k)
    sans = ImageFont.truetype(f"{fonts}/DMSans-Regular.ttf", 14 * k)
    small = ImageFont.truetype(f"{fonts}/DMSans-Regular.ttf", 13 * k)
    def center(y, text, font, fill):
        w = d.textlength(text, font=font)
        d.text(((W - w) / 2, y), text, font=font, fill=fill)
    center(32 * k, "Drag Turnout to Applications", serif, (0x1B, 0x1B, 0x1E))
    center(76 * k, "Then open it from Launchpad or Spotlight.", sans, (0x5A, 0x56, 0x50))
    center(330 * k, "jev-code in a window.", small, (0x8A, 0x84, 0x7A))
    # The dot arrow from the app to the folder, as on Flashboard's disk image.
    cy, step, r = 190 * k, 13 * k, 3.5 * k
    xs = [286, 299, 312]
    for x in xs:
        d.ellipse([x * k - r, cy - r, x * k + r, cy + r], outline=(0x8A, 0x84, 0x7A), width=max(1, k))
    solid = [(325, 0), (338, 0), (351, 0), (364, 0), (377, 0), (351, -2), (364, -1), (364, 1), (351, 2)]
    for x, dy in solid:
        y = cy + dy * step
        d.ellipse([x * k - r, y - r, x * k + r, y + r], fill=(0x1B, 0x1B, 0x1E))
    return img
one, two = render(1), render(2)
one.save(f"{out}/dmg-background.png")
one.save(f"{out}/dmg-background.tiff", save_all=True, append_images=[two], dpi=(72, 72), compression="tiff_lzw")
