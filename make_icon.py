# Task Manager icon: white graph sheet on green cover. Original artwork.
from PIL import Image, ImageDraw, ImageFont, ImageFilter
import os
S = 1024
GREEN = (6, 162, 132, 255); BRIGHT = (7, 197, 160, 255)
INK = (45, 45, 45, 255); WHITE = (248, 248, 246, 255); LGREY = (220, 222, 220, 255)

def font(n):
    return ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", n)

def graph(img, box, width=30, grid=True, dot=True):
    x0, y0, x1, y1 = box; d = ImageDraw.Draw(img)
    if grid:
        for i in range(1, 4):
            y = y0 + (y1 - y0) * i / 4
            d.line([x0, y, x1, y], fill=(215, 218, 216, 255), width=7)
    rel = [(0, .72), (.18, .60), (.34, .78), (.50, .34), (.66, .52), (.82, .16), (1, .30)]
    pts = [(x0 + (x1 - x0) * a, y0 + (y1 - y0) * b) for a, b in rel]
    d.polygon(pts + [(x1, y1), (x0, y1)], fill=(195, 232, 222, 255))
    d.line(pts, fill=GREEN, width=width, joint="curve")
    for x, y in (pts[0], pts[-1]):
        d.ellipse([x - width/2, y - width/2, x + width/2, y + width/2], fill=GREEN)
    if dot:
        x, y = pts[-2]
        d.ellipse([x-30, y-30, x+30, y+30], fill=(255, 255, 255, 255), outline=GREEN, width=12)

def draw(size):
    small = size <= 32; tiny = size <= 16
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    if not small:
        sh = Image.new("RGBA", (S, S), (0, 0, 0, 0)); d = ImageDraw.Draw(sh)
        d.rounded_rectangle([140, 98, 884, 962], 36, fill=(0, 0, 0, 90))
        img.alpha_composite(sh.filter(ImageFilter.GaussianBlur(18)))
    d = ImageDraw.Draw(img)
    # green cover peeking right/bottom, white sheet on top
    d.rounded_rectangle([185, 125, 925, 970], 36, fill=GREEN)
    d.rounded_rectangle([110, 60, 850, 905], 36, fill=WHITE)
    if tiny:
        graph(img, (185, 200, 775, 600), width=58, grid=False, dot=False)
        d = ImageDraw.Draw(img)
        d.rounded_rectangle([185, 700, 775, 790], 45, fill=LGREY)
        d.rounded_rectangle([185, 700, 570, 790], 45, fill=GREEN)
    elif small:
        # labels and the percentage pill are mush at this size: graph + two chunky bars
        graph(img, (175, 170, 785, 540), width=46, grid=False, dot=False)
        d = ImageDraw.Draw(img)
        for y, w, c in [(635, 400, GREEN), (770, 265, BRIGHT)]:
            d.rounded_rectangle([175, y, 785, y+68], 34, fill=LGREY)
            d.rounded_rectangle([175, y, 175+w, y+68], 34, fill=c)
    else:
        d.text((175, 115), "CPU", font=font(66), fill=INK)
        d.rounded_rectangle([650, 115, 785, 175], 30, fill=GREEN)
        d.text((717, 145), "72%", font=font(42), fill=(255, 255, 255, 255), anchor="mm")
        graph(img, (175, 240, 785, 530))
        d = ImageDraw.Draw(img)
        rows = [("MEM", 360, GREEN), ("DSK", 470, BRIGHT), ("NET", 210, (90, 200, 180, 255))]
        for i, (t, w, c) in enumerate(rows):
            y = 610 + i * 92
            d.text((175, y+18), t, font=font(38), fill=(130, 130, 130, 255), anchor="lm")
            d.rounded_rectangle([300, y, 785, y+38], 19, fill=LGREY)
            d.rounded_rectangle([300, y, 300 + w*0.85, y+38], 19, fill=c)
    # Artwork (sheet+cover) is 815x910 at (110,60); scale its longest
    # dimension to 87% of canvas. Crop a little wider for the shadow.
    art = img.crop((80, 30, 955, 1000))  # 875x970, artwork 910 tall inside
    scale = (S * 0.87) / 910
    art = art.resize((round(875*scale), round(970*scale)), Image.LANCZOS)
    out = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    # centre the artwork itself, not the shadow margin
    out.alpha_composite(art, (round((S - 815*scale)/2 - 30*scale),
                              round((S - 910*scale)/2 - 30*scale)))
    return out.resize((size, size), Image.LANCZOS)

if __name__ == "__main__":
    root = os.path.dirname(os.path.abspath(__file__))
    for sz in (16, 24, 32, 48, 64, 128, 256, 512):
        p = f"{root}/icons/hicolor/{sz}x{sz}/apps"; os.makedirs(p, exist_ok=True)
        draw(sz).save(f"{p}/taskmgr-gtk.png")
    print("icons done")
