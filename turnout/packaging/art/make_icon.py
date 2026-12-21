import sys
from PIL import Image, ImageDraw, ImageFont
out = sys.argv[1]
S = 4096  # supersample of 1024
def scale(v): return int(v * S / 1024)
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
m, r = scale(100), scale(185)
d.rounded_rectangle([m, m, S - m, S - m], radius=r, fill=(0x1B, 0x1B, 0x1E, 255), outline=(0x2E, 0x2D, 0x31, 255), width=scale(6))
# A railway turnout on a 7x7 dot grid: the main line runs straight up, the branch leaves it to
# the upper right.
step, dot = scale(86), scale(26)
ox = S // 2 - 3 * step
oy = S // 2 - 3 * step
light, accent, faint = (0xEC, 0xE9, 0xE2, 255), (0xE5, 0x6E, 0x52, 255), (0x3A, 0x38, 0x33, 255)
main = {(2, y) for y in range(7)}
branch = {(3, 3), (4, 2), (4, 1), (4, 0)}
for gx in range(7):
    for gy in range(7):
        cx, cy = ox + gx * step, oy + gy * step
        if (gx, gy) in main:
            c, rr = light, dot
        elif (gx, gy) in branch:
            c, rr = accent, dot
        else:
            c, rr = faint, scale(12)
        d.ellipse([cx - rr, cy - rr, cx + rr, cy + rr], fill=c)
big = img.resize((1024, 1024), Image.LANCZOS)
big.save(f"{out}/1024.png")
for n in (16, 32, 48, 64, 128, 256, 512):
    big.resize((n, n), Image.LANCZOS).save(f"{out}/{n}x{n}.png")
big.save(f"{out}/icon.ico", sizes=[(16, 16), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
big.save(f"{out}/icon.icns")
