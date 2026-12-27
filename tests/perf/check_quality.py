"""A delayed screen has the same content after undoing the measured scroll."""
from PIL import Image, ImageChops, ImageDraw
from fractions import Fraction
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
        ImageDraw.Draw(out).rectangle((210+48*i,top+36,222+48*i,top+48),
                                      fill="white" if (pattern>>i)&1 else "black")
    return out

pairs=[(image(4094,58),image(4097,0)), (image(3,58),image(9,0))]
assert min(score(pairs,58,4))==1
assert max(score(pairs,58,2))<.9
small=[(a.resize((960,569),Image.Resampling.BOX),b) for a,b in pairs]
assert min(score(small,29,4,divisor=2))==1
print("Image comparison checks scroll timing, wrap and pixel alignment.")
# A large desktop must include the content beyond the first 1920x1080 pixels.
large=Image.new("RGB",(2560,1440),"white")
large.paste(image(0,0))
bad=large.copy()
ImageDraw.Draw(bad).rectangle((2050,320,2500,1350),fill="black")
assert score([(large,large)],0,4)==[1.0]
assert score([(bad,large)],0,4)[0]<.9, "Missing lower-right detail in large desktop score"
print("Full-resolution image comparison includes the lower-right region.")
source=large.copy()
for x in range(0,2560,31):
    ImageDraw.Draw(source).line((x,0,x,1439),fill=(19,22,31),width=4)
stamp=3531
screen=ImageChops.offset(source,-stamp*8,0)
screen.paste(image(stamp,0).crop((0,0,1920,140)))
assert score([(screen,source)],0,8,from_origin=True)==[1.]
print("A virtual desktop without an outer window can use its original wallpaper.")

def panels(t,top):
    picture=image(t,top)
    for i,y in enumerate(range(160,1080,96)):
        strip=background.crop((0,y,1920,min(y+96,1080)))
        direction=-1 if i%2==0 else 1
        picture.paste(ImageChops.offset(strip,direction*t*4*(i%6+1),0),(0,y+top))
    return picture

delayed=[(panels(4095,27),panels(4098,0))]
assert score(delayed,27,4,panels=True)==[1.0]
assert score(delayed,27,4)[0]<.8
print("Independent motion in opposite directions survives the frame counter wrap.")
source=image(0,0)
for y in range(160,1080,4):
    ImageDraw.Draw(source).line((0,y,1919,y),fill="white",width=2)
screen=Image.new("RGB",(1040,712))
screen.paste(source.resize((1040,585),Image.Resampling.BOX),(0,93))
assert score([(screen,source)],93,4,divisor=Fraction(24,13))==[1.]
print("Fractional resizing preserved row alignment at the default window size.")
