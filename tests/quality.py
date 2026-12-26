"""Compare the moving test desktop and controller pixels, outside the timing loop."""
import re
import subprocess
import tempfile
from pathlib import Path
from PIL import ImageChops


def tick(image,top):
    gray=sum((image.getpixel((216+i*48,top+42))[1]>130)<<i for i in range(12))
    value=0
    while gray:
        value^=gray
        gray>>=1
    return value


def score(pairs,top,step):
    with tempfile.TemporaryDirectory() as directory:
        inputs=[]
        src=Path(directory)/"host"
        dst=Path(directory)/"controller"
        for path in [src,dst]:
            inputs.extend(["-f","rawvideo","-pix_fmt","gray","-s","1920x920","-i",str(path)])
        with src.open("wb") as source,dst.open("wb") as visible:
            count=0
            for screen,host in pairs:
                # Correct the horizontal offset between the two captures, including clock wrap.
                ticks=(tick(host,0)-tick(screen,top)+2048)%4096-2048
                region=host.crop((0,160,1920,1080)).convert("L")
                source.write(ImageChops.offset(region,ticks*step,0).tobytes())
                visible.write(screen.crop((0,top+160,1920,top+1080)).convert("L").tobytes())
                count+=1
        data=subprocess.check_output(["ffmpeg","-loglevel","error",*inputs,"-lavfi",
            "ssim=stats_file=-","-f","null","-"],text=True)
        values=[float(v) for v in re.findall(r"All:([-0-9.]+)",data)]
        assert len(values)==count and count>0, data[:200]
        return values
