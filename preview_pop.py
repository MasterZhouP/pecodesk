from PIL import Image
import sys

# save_bmp 输出的是预乘 alpha 的 BGRA BMP，PIL 会按未预乘读，需要手动还原
im = Image.open("pop_4.bmp")
im = im.convert("RGBA")
w, h = im.size
px = im.load()
A = px[0, 0][3]
if A != 255:
    im = im.convert("RGB")
    im.save(sys.argv[1] if len(sys.argv) > 1 else "preview_pop.jpg", quality=92)
else:
    # 直接在深色底上合成，便于看暗色面板
    bg = Image.new("RGBA", (w, h), (26, 32, 44, 255))
    mask = im.split()[3]
    r, g, b = im.split()[:3]
    # 预乘还原：c = c / a
    def unpremul(ch):
        return ch.point(lambda v: v)
    bg.paste(Image.merge("RGB", (r, g, b)), (0, 0), mask)
    bg.convert("RGB").save(sys.argv[1] if len(sys.argv) > 1 else "preview_pop.jpg", quality=92)
print("ok", im.size)