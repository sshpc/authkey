"""生成 AuthKey 应用图标：圆角渐变底 + 白色盾牌与钥匙孔。"""
import math
from PIL import Image, ImageDraw, ImageFilter

S = 1024  # 先画大图再降采样，边缘更平滑


def rounded_mask(size, radius):
    m = Image.new("L", (size, size), 0)
    d = ImageDraw.Draw(m)
    d.rounded_rectangle([0, 0, size - 1, size - 1], radius=radius, fill=255)
    return m


def gradient(size, c1, c2):
    """对角线性渐变。"""
    img = Image.new("RGB", (size, size))
    px = img.load()
    r1, g1, b1 = c1
    r2, g2, b2 = c2
    for y in range(size):
        for x in range(size):
            t = (x / size * 0.45 + y / size * 0.55)
            t = min(1.0, max(0.0, t))
            px[x, y] = (
                int(r1 + (r2 - r1) * t),
                int(g1 + (g2 - g1) * t),
                int(b1 + (b2 - b1) * t),
            )
    return img


def shield_points(cx, cy, w, h):
    """盾牌轮廓：上宽下尖。"""
    top = cy - h / 2
    bot = cy + h / 2
    left = cx - w / 2
    right = cx + w / 2
    return [
        (left, top + h * 0.06),
        (cx, top),
        (right, top + h * 0.06),
        (right, top + h * 0.46),
        (cx, bot),
        (left, top + h * 0.46),
    ]


def main():
    # 1) 背景渐变（蓝 -> 靛紫）
    bg = gradient(S, (58, 122, 255), (108, 76, 240))

    # 2) 顶部高光，增加质感
    glow = Image.new("L", (S, S), 0)
    gd = ImageDraw.Draw(glow)
    gd.ellipse([-S * 0.25, -S * 0.62, S * 1.05, S * 0.42], fill=70)
    glow = glow.filter(ImageFilter.GaussianBlur(S * 0.10))
    bg = Image.composite(Image.new("RGB", (S, S), (255, 255, 255)), bg, glow.point(lambda v: int(v * 0.55)))

    # 3) 白色盾牌
    layer = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)
    cx, cy = S / 2, S / 2 + S * 0.02
    d.polygon(shield_points(cx, cy, S * 0.52, S * 0.62), fill=(255, 255, 255, 255))

    # 4) 盾牌内挖出渐变钥匙孔（用背景色画，形成镂空感）
    hole = Image.new("L", (S, S), 0)
    hd = ImageDraw.Draw(hole)
    kr = S * 0.072                      # 圆孔半径
    hd.ellipse([cx - kr, cy - S * 0.115 - kr, cx + kr, cy - S * 0.115 + kr], fill=255)
    # 钥匙孔下窄条
    hd.polygon(
        [
            (cx - kr * 0.42, cy - S * 0.115),
            (cx + kr * 0.42, cy - S * 0.115),
            (cx + kr * 0.80, cy + S * 0.125),
            (cx - kr * 0.80, cy + S * 0.125),
        ],
        fill=255,
    )
    # 用背景图填洞
    bg_rgba = bg.convert("RGBA")
    layer.paste(bg_rgba, (0, 0), hole)

    # 5) 圆角裁切 + 细微内描边
    mask = rounded_mask(S, int(S * 0.225))
    out = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    out.paste(bg_rgba, (0, 0), mask)
    out.alpha_composite(Image.composite(layer, Image.new("RGBA", (S, S), (0, 0, 0, 0)), mask))

    edge = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    ed = ImageDraw.Draw(edge)
    ed.rounded_rectangle(
        [1, 1, S - 2, S - 2],
        radius=int(S * 0.225),
        outline=(255, 255, 255, 46),
        width=max(2, S // 256),
    )
    out.alpha_composite(edge)

    # 6) 输出
    out.resize((256, 256), Image.LANCZOS).save("assets/icon.png")
    out.save(
        "assets/icon.ico",
        sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )
    print("wrote assets/icon.png and assets/icon.ico")


if __name__ == "__main__":
    main()
