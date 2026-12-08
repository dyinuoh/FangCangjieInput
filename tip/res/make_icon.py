# /// script
# requires-python = ">=3.10"
# dependencies = ["pillow"]
# ///
# SPDX-License-Identifier: GPL-3.0-or-later
"""產生 fangcang.ico：藍底圓角方塊上的白色「方」字，16–48 px 六種尺寸。

用法：uv run tip/res/make_icon.py [字型檔]
預設字型為 Windows 內建的微軟正黑體粗體（msjhbd.ttc）。
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

SIZES = [16, 20, 24, 32, 40, 48]
BG = (0, 103, 192, 255)  # Windows 強調藍
FG = (255, 255, 255, 255)
font_path = sys.argv[1] if len(sys.argv) > 1 else r"C:\Windows\Fonts\msjhbd.ttc"


def render(size: int) -> Image.Image:
    scale = 8  # 先放大畫再縮小，邊緣較平滑
    s = size * scale
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle([0, 0, s - 1, s - 1], radius=s // 5, fill=BG)
    font = ImageFont.truetype(font_path, int(s * 0.78))
    box = d.textbbox((0, 0), "方", font=font)
    w, h = box[2] - box[0], box[3] - box[1]
    d.text(((s - w) / 2 - box[0], (s - h) / 2 - box[1]), "方", font=font, fill=FG)
    return img.resize((size, size), Image.LANCZOS)


out = Path(__file__).with_name("fangcang.ico")
images = [render(n) for n in SIZES]
images[-1].save(out, format="ICO", sizes=[(n, n) for n in SIZES], append_images=images[:-1])
print(f"已寫入 {out}")
