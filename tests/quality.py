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


def score(pairs,top,step,divisor=1):
    remaining=iter(pairs)
    first=next(remaining)
    width,height=first[1].size
    w,h=width//divisor,(height-160)//divisor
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
                ticks=(tick(host,0)-tick(screen,top,divisor)+2048)%4096-2048
                region=host.crop((0,160,width,height)).convert("L")
                region=ImageChops.offset(region,ticks*step,0)
                if divisor!=1:
                    region=region.resize((w,h),Image.Resampling.BOX)
                source.write(region.tobytes())
                y=top+160//divisor
                visible.write(screen.crop((0,y,w,y+h)).convert("L").tobytes())
                count+=1
        data=subprocess.check_output(["ffmpeg","-loglevel","error",*inputs,"-lavfi",
            "ssim=stats_file=-","-f","null","-"],text=True)
        values=[float(v) for v in re.findall(r"All:([-0-9.]+)",data)]
        assert len(values)==count and count>0, data[:200]
        return values
