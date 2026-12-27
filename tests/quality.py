"""Compare the moving test desktop and controller pixels, outside the timing loop."""
import re
import subprocess
import tempfile
from itertools import chain
from pathlib import Path
from PIL import Image, ImageChops


def tick(image,top,divisor=1):
    gray=sum((image.getpixel(((216+i*48)//divisor,top+42//divisor))[1]>130)<<i for i in range(12))
    value=0
    while gray:
        value^=gray
        gray>>=1
    return value


def score(pairs,top,step,divisor=1,from_origin=False,panels=False):
    remaining=iter(pairs)
    first=next(remaining)
    width,height=first[1].size
    w,h=width//divisor,(height-160)//divisor
    full_height=height//divisor
    header=full_height-h
    with tempfile.TemporaryDirectory() as directory:
        inputs=[]
        src=Path(directory)/"host"
        dst=Path(directory)/"controller"
        for path in [src,dst]:
            inputs.extend(["-f","rawvideo","-pix_fmt","gray","-s",f"{w}x{h}","-i",str(path)])
        with src.open("wb") as source,dst.open("wb") as visible:
            count=0
            for screen,host in chain([first],remaining):
                assert host.size==(width,height)
                assert screen.width>=w and screen.height>=top+height//divisor
                # Correct the horizontal offset between the two captures, including clock wrap.
                current=tick(screen,top,divisor)
                ticks=-current if from_origin else (tick(host,0)-current+2048)%4096-2048
                region=host.crop((0,160,width,height)).convert("L")
                if panels:
                    for i,row in enumerate(range(0,region.height,96)):
                        band=region.crop((0,row,width,min(row+96,region.height)))
                        speed=(1 if i%2==0 else -1)*(i%6+1)*step
                        region.paste(ImageChops.offset(band,ticks*speed,0),(0,row))
                else:
                    region=ImageChops.offset(region,ticks*step,0)
                if divisor!=1:
                    # Retain the vertical sampling origin when the header
                    # covers a fractional number of rows in the window.
                    picture=host.convert("L")
                    picture.paste(region,(0,160))
                    region=picture.resize((w,full_height),Image.Resampling.BOX).crop((0,header,w,full_height))
                source.write(region.tobytes())
                y=top+header
                visible.write(screen.crop((0,y,w,y+h)).convert("L").tobytes())
                count+=1
        data=subprocess.check_output(["ffmpeg","-loglevel","error",*inputs,"-lavfi",
            "ssim=stats_file=-","-f","null","-"],text=True)
        values=[float(v) for v in re.findall(r"All:([-0-9.]+)",data)]
        assert len(values)==count and count>0, data[:200]
        return values
