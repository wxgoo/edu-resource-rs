"""生成三个可执行程序的 Windows 图标（同一视觉体系，按角色区分徽章）。

用法: python tools/make_icons.py
输出: assets/edu-resource-rs.ico, assets/edu-launcher.ico, assets/seed_admin.ico
"""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "assets"
ASSETS.mkdir(exist_ok=True)
S = 1024  # 超采样画布，最终缩放至 256 及以下


def lerp(a, b, t):
    return tuple(int(x + (y - x) * t) for x, y in zip(a, b))


def rounded_gradient(size, top, bottom, radius):
    img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    grad = Image.new("RGBA", (size, size))
    d = ImageDraw.Draw(grad)
    for y in range(size):
        c = lerp(top, bottom, y / (size - 1))
        d.line([(0, y), (size, y)], fill=c + (255,))
    mask = Image.new("L", (size, size), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, size - 1, size - 1], radius=radius, fill=255)
    img.paste(grad, (0, 0), mask)
    return img


def draw_book(d, cx, cy, scale=1.0):
    """打开的书：左右两页对称，带书脊和页线。"""
    w, h = int(250 * scale), int(190 * scale)
    gap = int(18 * scale)
    # 书页阴影
    d.rounded_rectangle([cx - w - gap - 14, cy - h // 2 + 18, cx + w + gap + 14, cy + h // 2 + 26],
                        radius=int(26 * scale), fill=(8, 28, 52, 90))
    # 左页
    d.polygon([(cx - gap, cy - h // 2 + 18), (cx - w - gap, cy - h // 2),
               (cx - w - gap, cy + h // 2), (cx - gap, cy + h // 2 + 18)],
              fill=(242, 248, 255, 255))
    # 右页
    d.polygon([(cx + gap, cy - h // 2 + 18), (cx + w + gap, cy - h // 2),
               (cx + w + gap, cy + h // 2), (cx + gap, cy + h // 2 + 18)],
              fill=(255, 255, 255, 255))
    # 书脊
    d.line([(cx, cy - h // 2 + 10), (cx, cy + h // 2 + 18)], fill=(150, 186, 224, 255), width=int(10 * scale))
    # 页线
    line_c = (176, 202, 232, 255)
    lw = int(9 * scale)
    for i in range(4):
        y = cy - h // 2 + 48 + i * int(36 * scale)
        d.line([(cx - w - gap + int(32 * scale), y - 6), (cx - gap - int(34 * scale), y + 6)], fill=line_c, width=lw)
        d.line([(cx + gap + int(34 * scale), y + 6), (cx + w + gap - int(32 * scale), y - 6)], fill=line_c, width=lw)


def draw_badge_play(d, cx, cy, r, color):
    d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=(255, 255, 255, 255))
    d.ellipse([cx - r + 12, cy - r + 12, cx + r - 12, cy + r - 12], fill=color + (255,))
    d.polygon([(cx - int(r * 0.28), cy - int(r * 0.42)),
               (cx - int(r * 0.28), cy + int(r * 0.42)),
               (cx + int(r * 0.46), cy)], fill=(255, 255, 255, 255))


def draw_badge_shield(d, cx, cy, r, color):
    d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=(255, 255, 255, 255))
    rr = r - 14
    d.polygon([(cx, cy - rr), (cx + int(rr * 0.82), cy - int(rr * 0.55)),
               (cx + int(rr * 0.72), cy + int(rr * 0.45)), (cx, cy + rr),
               (cx - int(rr * 0.72), cy + int(rr * 0.45)), (cx - int(rr * 0.82), cy - int(rr * 0.55))],
              fill=color + (255,))
    # 钥匙孔
    d.ellipse([cx - 22, cy - 36, cx + 22, cy + 8], fill=(255, 255, 255, 255))
    d.polygon([(cx - 13, cy), (cx + 13, cy), (cx + 20, cy + 56), (cx - 20, cy + 56)], fill=(255, 255, 255, 255))


def draw_star(d, cx, cy, r, color):
    pts = []
    for i in range(10):
        a = -3.14159265 / 2 + i * 3.14159265 / 5
        rad = r if i % 2 == 0 else r * 0.45
        pts.append((cx + rad * __import__("math").cos(a), cy + rad * __import__("math").sin(a)))
    d.polygon(pts, fill=color + (255,))


def make_icon(name, accent, badge):
    img = rounded_gradient(S, (37, 98, 158), (18, 54, 96), 220)
    # 内层高光边框
    d = ImageDraw.Draw(img)
    d.rounded_rectangle([22, 22, S - 22, S - 22], radius=202, outline=(255, 255, 255, 70), width=10)
    # 顶部柔光
    glow = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    ImageDraw.Draw(glow).ellipse([160, -140, 860, 440], fill=(140, 200, 255, 55))
    glow = glow.filter(ImageFilter.GaussianBlur(70))
    img = Image.alpha_composite(img, glow)
    d = ImageDraw.Draw(img)
    # 书本主图形
    draw_book(d, S // 2, S // 2 - 26, 1.12)
    # 顶部星芒（主程序）/ 角色徽章
    if badge == "star":
        draw_star(d, S // 2, 196, 56, accent)
    elif badge == "play":
        draw_badge_play(d, 780, 750, 126, accent)
    elif badge == "shield":
        draw_badge_shield(d, 780, 750, 126, accent)
    # 底部装饰线
    d.rounded_rectangle([360, 834, 664, 856], radius=11, fill=accent + (230,))
    # 缩放并保存多尺寸 ICO
    sizes = [256, 128, 64, 48, 32, 16]
    out = ASSETS / (name + ".ico")
    img.resize((256, 256), Image.LANCZOS).save(out, format="ICO", sizes=[(s, s) for s in sizes])
    print("generated", out, out.stat().st_size, "bytes")
    # 同时导出 PNG 预览
    img.resize((256, 256), Image.LANCZOS).save(ASSETS / (name + ".png"), format="PNG")


if __name__ == "__main__":
    make_icon("edu-resource-rs", (242, 189, 68), "star")   # 主服务：金色星芒
    make_icon("edu-launcher", (46, 178, 118), "play")      # 启动器：绿色播放
    make_icon("seed_admin", (232, 138, 52), "shield")      # 管理员工具：橙色盾牌
