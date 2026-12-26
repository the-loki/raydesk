"""A delayed screen has the same content after undoing the measured scroll."""
from PIL import Image, ImageChops, ImageDraw
from quality import score

background = Image.new("RGB",(1920,1080),"black")
draw = ImageDraw.Draw(background)
for x in range(0,1920,32):
    draw.rectangle((x,0,x+10,1079),fill="white")

def image(tick,top):
    out=Image.new("RGB",(1920,1080+top))
    out.paste(ImageChops.offset(background,-tick*4,0),(0,top))
    tick &= 4095
    pattern=tick^(tick>>1)
    for i in range(12):
        out.putpixel((216+48*i,top+42),(255,255,255) if (pattern>>i)&1 else (0,0,0))
    return out

pairs=[(image(4094,58),image(4097,0)), (image(3,58),image(9,0))]
assert min(score(pairs,58,4))==1
assert max(score(pairs,58,2))<.9
print("Image comparison checks scroll timing, wrap and pixel alignment.")
