# /// script
# requires-python = ">=3.10"
# dependencies = ["pillow"]
# ///
# SPDX-License-Identifier: GPL-3.0-or-later
"""產生輸入法用的圖示（16–48 px 六種尺寸）。

- fangcang.ico：藍底圓角方塊上的白色「方」字（輸入法清單用）。
- mode_zh_light.ico／mode_zh_dark.ico：透明底「中」，給淺色／深色工作列。
- mode_en_light.ico／mode_en_dark.ico：透明底「英」。

用法：uv run tip/res/make_icon.py [字型檔]
預設字型為 Windows 內建的微軟正黑體粗體（msjhbd.ttc）。
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

SIZES = [16, 20, 24, 32, 40, 48]
BLUE = (0, 103, 192, 255)  # Windows 強調藍
WHITE = (255, 255, 255, 255)
DARK = (26, 26, 26, 255)
font_path = sys.argv[1] if len(sys.argv) > 1 else r"C:\Windows\Fonts\msjhbd.ttc"


def render(size: int, glyph: str, fg, bg=None, glyph_ratio=0.78) -> Image.Image:
    scale = 8  # 先放大畫再縮小，邊緣較平滑
    s = size * scale
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    if bg:
        d.rounded_rectangle([0, 0, s - 1, s - 1], radius=s // 5, fill=bg)
    font = ImageFont.truetype(font_path, int(s * glyph_ratio))
    box = d.textbbox((0, 0), glyph, font=font)
    w, h = box[2] - box[0], box[3] - box[1]
    d.text(((s - w) / 2 - box[0], (s - h) / 2 - box[1]), glyph, font=font, fill=fg)
    return img.resize((size, size), Image.LANCZOS)


def save(name: str, **kw) -> None:
    out = Path(__file__).with_name(name)
    images = [render(n, **kw) for n in SIZES]
    images[-1].save(out, format="ICO", sizes=[(n, n) for n in SIZES], append_images=images[:-1])
    print(f"wrote {out.name}")


save("fangcang.ico", glyph="方", fg=WHITE, bg=BLUE)
save("mode_zh_light.ico", glyph="中", fg=DARK, glyph_ratio=0.9)
save("mode_zh_dark.ico", glyph="中", fg=WHITE, glyph_ratio=0.9)
save("mode_en_light.ico", glyph="英", fg=DARK, glyph_ratio=0.9)
save("mode_en_dark.ico", glyph="英", fg=WHITE, glyph_ratio=0.9)
