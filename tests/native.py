"""Two independent X servers for a real GPUI controller and host."""
from browser import ART, BIN, check_drag, check_wheel, host, network, process, server, wait_for
from contextlib import contextmanager, nullcontext
from pathlib import Path
import http.cookiejar
import json
import os
import signal
import subprocess as sp
import sys
import tempfile
import time
import urllib.request
from PIL import ImageGrab

def register(url):
    jar = http.cookiejar.CookieJar()
    api = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar))
    def post(path, data):
        r = urllib.request.Request(url + "/api/" + path, json.dumps(data).encode(),
                                   {"Content-Type": "application/json"})
        with api.open(r) as response:
            return json.loads(response.read() or "{}")
    post("register", {"name": "alice", "password": "test-passphrase-long"})
    return post("orgs/1/pairings", {})["code"]

def screenshot(name):
    img = ImageGrab.grab(xdisplay=os.environ["DISPLAY"])
    img.save(ART / f"native-{name}.png")
    return img

def xdo(*args):
    return sp.check_output(["xdotool", *map(str,args)], text=True,stderr=sp.DEVNULL).strip()

def pixel(index):
    rgb=ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).getpixel((352,320))
    return rgb[index]>150 and rgb[(index+1)%3]<115 and rgb[(index+2)%3]<115

def clipboard(wid,work,endpoint):
    controller=os.environ["DISPLAY"]
    def put(display,fmt,data):
        sp.run(["xclip","-display",display,"-selection","clipboard","-in","-target",fmt],
               input=data,stdout=sp.DEVNULL,stderr=sp.DEVNULL,check=True)
    def has(display,fmt,content):
        return content in sp.run(["xclip","-display",display,"-selection","clipboard","-out","-target",fmt],
                stdout=sp.PIPE,stderr=sp.DEVNULL,timeout=2).stdout
    text="桌面端发往被控端".encode()
    put(controller,"UTF8_STRING",text)
    xdo("mousemove","--window",wid,489,13,"click",1)
    wait_for(lambda:has(":91","UTF8_STRING",text))
    pasted = work / "pasted"
    local = "Ctrl+V 等待远端确认".encode()
    put(controller,"UTF8_STRING",local)
    xdo("key","ctrl+v")
    wait_for(pasted.exists, 4)
    assert pasted.read_bytes() == local, pasted.read_bytes()
    pasted.unlink()
    for shortcut in ("ctrl+c","ctrl+x"):
        xdo("key",shortcut)
        wait_for(lambda:has(":91","UTF8_STRING",b"remote selection"))
        xdo("key","ctrl+v")
        wait_for(pasted.exists,4)
        assert pasted.read_bytes()==b"remote selection", pasted.read_bytes()
        pasted.unlink()
        assert has(controller,"UTF8_STRING",local)
        xdo("windowfocus","1")
        time.sleep(.1)
        xdo("windowfocus","--sync",wid,"key","ctrl+v")
        wait_for(pasted.exists,4)
        assert pasted.read_bytes()==local
        pasted.unlink()
    item = work / "切换焦点.dat"
    item.write_bytes(b"ignore-delayed-paste" * 60000)
    put(controller,"text/uri-list",(item.as_uri()+"\r\n").encode())
    # The release build can send the file before xdotool changes focus.
    # Delay the receiving process so the acknowledgement always comes last.
    endpoint.send_signal(signal.SIGSTOP)
    try:
        xdo("key","ctrl+v","windowfocus","1")
        time.sleep(.1)
        xdo("windowfocus","--sync",wid)
        assert not (work/"inbox"/item.name).exists()
    finally:
        endpoint.send_signal(signal.SIGCONT)
    wait_for(lambda:(work/"inbox"/item.name).exists(),10)
    wait_for(lambda:has(":91","text/uri-list",b"inbox/"))
    time.sleep(.2)
    assert not pasted.exists()
    (work/"inbox"/item.name).unlink()
    print("GPUI Ctrl+V updated the remote app and canceled a delayed paste after focus changed.")
    from PIL import Image
    from io import BytesIO
    png=BytesIO()
    Image.new("RGB",(43,27),(220,55,118)).save(png,"PNG")
    put(":91","image/png",png.getvalue())
    xdo("mousemove","--window",wid,565,13,"click",1)
    wait_for(lambda:has(controller,"image/png",b"PNG"))
    image=sp.check_output(["xclip","-selection","clipboard","-out","-target","image/png"])
    assert Image.open(BytesIO(image)).getpixel((15,8))[:3]==(220,55,118)
    paths=[work/"localA.txt",work/"localB.txt"]
    for n,f in enumerate(paths):
        f.write_bytes(bytes(range(256))*(700+n))
    put(controller,"text/uri-list",("\r\n".join(f.as_uri() for f in paths)+"\r\n").encode())
    xdo("mousemove","--window",wid,489,13,"click",1)
    wait_for(lambda:has(":91","text/uri-list",b"/inbox/localB.txt"))
    for f in paths:
        assert (work/"inbox"/f.name).read_bytes()==f.read_bytes()
    print("Native text, PNG and batch clipboard between isolated desktops passed.")
    xdo("mousemove","--window",wid,630,13,"click",1)
    time.sleep(0.5)
    screenshot("files")
    xdo("mousemove","--window",wid,734,126,"click",1)
    downloaded=wait_for(lambda:next((work/"Raydesk").glob("*.txt"),None))
    assert downloaded.read_bytes()==(work/"inbox"/downloaded.name).read_bytes()
    xdo("mousemove","--window",wid,630,13,"click",1)

@contextmanager
def login(work,url,connect=True):
    env={"RAYDESK_SERVER":url,"HOME":str(work)}
    output = nullcontext()
    if os.getenv("EXPECT_XSHM") in ("image","pixmap"):
        env["RAYDESK_RENDER_LOG"]="1"
        output = (work/"viewer.log").open("w")
    with output as log, process(BIN / "raydesk", env=env, stderr=log) as app_process:
        def window():
            assert app_process.poll() is None
            try:
                return xdo("search","--onlyvisible","--name","^Raydesk$").splitlines()[0]
            except (sp.CalledProcessError,IndexError):
                return None
        wid=wait_for(window,20)
        print(xdo("getwindowgeometry",wid))
        xdo("windowfocus","--sync",wid)
        time.sleep(3)
        screenshot("login")
        xdo("type","alice")
        xdo("key","Tab")
        xdo("type","test-passphrase-long")
        xdo("key","Return")
        time.sleep(1)
        screenshot("devices")
        if connect:
            xdo("key","Return")
        yield wid

def resize_video(wid,work):
    from Xlib.display import Display
    from Xlib.error import BadDrawable
    display = Display()
    window = display.create_resource_object('window', int(wid))
    def direct(bounds=(0,26,800,600)):
        for child in window.query_tree().children:
            try:
                g = child.get_geometry()
            except BadDrawable:
                continue  # The old surface can disappear between these X11 replies.
            if (g.x, g.y, g.width, g.height) == bounds:
                return child
        return False
    xdo("windowsize","--sync",wid,800,626)
    if os.getenv("EXPECT_XSHM"):
        wait_for(direct, 5)
    xdo("mousemove","--window",wid,400,326,"click",1)
    wait_for(lambda:pixel(1))
    pos=sp.check_output(["xdotool","getmouselocation"],env={**os.environ,"DISPLAY":":91"}).decode()
    assert "x:400 y:300" in pos,pos
    (work/"buttons").write_text("")
    xdo("mousemove","--window",wid,200,326,"mousedown",1,
        "mousemove","--window",wid,400,326,"mouseup",1,
        "mousemove","--window",wid,600,326)
    check_drag(work,":91")
    (work/"buttons").write_text("")
    sp.run(["xdotool","mousemove","120","120"],env={**os.environ,"DISPLAY":":91"},check=True)
    xdo("click",5)
    check_wheel(work,600,":91")
    xdo("key","x")
    wait_for(lambda:pixel(0))
    if os.getenv("EXPECT_XSHM"):
        sp.run(["xclip","-selection","clipboard","-in"],input=b"keep-video-live",
               stdout=sp.DEVNULL,stderr=sp.DEVNULL,check=True)
        xdo("key","ctrl+v")
        pasted=work/"pasted"
        wait_for(lambda:pasted.exists() and pasted.read_bytes()==b"keep-video-live",5)
        pasted.unlink()
        time.sleep(.3)
        child=direct()
        assert child, "Clipboard status obscured the unscaled X11 video"
        child.clear_area(0,0,0,0)
        display.sync()
        assert pixel(0), "Expose lost the last shared image"
        backend=os.getenv("EXPECT_XSHM")
        if backend in ("image","pixmap"):
            assert f"X11 shared {backend} 800x600" in (work/"viewer.log").read_text(), backend
        if os.getenv("EXPECT_DIRECT_DECODE"):
            assert "X11 direct decode 800x600" in (work/"viewer.log").read_text(), "No direct decode to shared pixels"
        print("Clipboard completion and expose kept shared video active.")
    xdo("windowsize","--sync",wid,800,618)
    if os.getenv("EXPECT_XSHM"):
        wait_for(lambda:direct((6,26,789,592)),5)
    xdo("mousemove","--window",wid,400,322,"click",1)
    wait_for(lambda:pixel(1))
    pos=sp.check_output(["xdotool","getmouselocation"],env={**os.environ,"DISPLAY":":91"}).decode()
    assert "x:400 y:300" in pos,pos
    xdo("key","x")
    wait_for(lambda:pixel(0))
    if os.getenv("EXPECT_DIRECT_DECODE"):
        wait_for(lambda:"X11 direct decode 789x592" in (work/"viewer.log").read_text(),4)
    print("Downscaled video with odd pixel width preserved pointer alignment.")
    if os.getenv("EXPECT_XSHM"):
        xdo("windowsize","--sync",wid,1600,1226)
        wait_for(lambda:direct((0,26,1600,1200)),4)
        xdo("mousemove","--window",wid,800,626,"click",1)
        wait_for(lambda:pixel(1))
        pos=sp.check_output(["xdotool","getmouselocation"],env={**os.environ,"DISPLAY":":91"}).decode()
        assert "x:400 y:300" in pos,pos
        xdo("key","x")
        wait_for(lambda:pixel(0))
        print("A half-resolution image stayed on the shared surface with correct input.")
    xdo("windowsize","--sync",wid,1040,712)
    wait_for(lambda:not window.query_tree().children)
    xdo("mousemove","--window",wid,520,369,"click",1)
    wait_for(lambda:pixel(1))
    xdo("windowsize","--sync",wid,780,520)
    time.sleep(.25)
    display.close()
    print("Native 1:1 and scaled views kept pointer alignment and live updates.")


def app(work,url,endpoint):
    with login(work,url) as wid:
        try:
            wait_for(lambda:pixel(2),15)
        except Exception:
            screenshot("error")
            raise
        screenshot("control")
        xdo("mousemove","540","420","click",1)
        wait_for(lambda:pixel(1))
        xdo("key","x")
        wait_for(lambda:pixel(0))
        resize_video(wid,work)
        clipboard(wid,work,endpoint)
        xdo("windowsize","--sync",wid,904,664)
        time.sleep(.4)
        xdo("mousemove","--window",wid,452,345,"click",1)
        wait_for(lambda:pixel(1))
        pos=sp.check_output(["xdotool","getmouselocation"],env={**os.environ,"DISPLAY":":91"}).decode()
        assert "x:400 y:300" in pos,pos
        from Xlib.display import Display
        d=Display(":91")
        def dragging():
            return d.screen().root.query_pointer().mask & 256
        xdo("mousedown",1)
        wait_for(dragging)
        xdo("mousemove","--window",wid,12,18,"mouseup",1)
        wait_for(lambda:not dragging(),2)
        d.close()
        xdo("keydown","a")
        def pressed():
            from Xlib.display import Display
            d=Display(":91")
            keymap=d.query_keymap()
            d.close()
            return keymap[4]&64
        wait_for(pressed)
        xdo("windowfocus","1")
        wait_for(lambda:not pressed())
        xdo("keyup","a")
        xdo("windowfocus","--sync",wid)
        xdo("key","ctrl+alt+Escape")
        wait_for(lambda:not pixel(1))
        print("GPUI login, saved device, remote video, click, key and disconnect passed.")

def fullscreen(work,url):
    def top():
        return ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).getpixel((340, 20))
    with process("openbox","--sm-disable"), login(work,url) as wid:
        wait_for(lambda:pixel(2), 15)
        xdo("mousemove","--window",wid,685,13,"click",1)
        try:
            wait_for(lambda:"1152x800" in xdo("getwindowgeometry",wid), 4)
            wait_for(lambda:top()[0]<100 and top()[2]>170, 5)
            xdo("mousemove",576,400,"click",1)
            wait_for(lambda:pixel(1))
            pos=sp.check_output(["xdotool","getmouselocation"],env={**os.environ,"DISPLAY":":91"}).decode()
            assert "x:576 y:400" in pos,pos
            xdo("mousemove",576,1)
            wait_for(lambda:(top()[0]>200 and top()[2]>200) or (top()[0]<45 and top()[1]<80), 5)
            screenshot("overlay")
            xdo("mousemove",819,20,"click",1)
            wait_for(lambda:"780x520" in xdo("getwindowgeometry",wid), 4)
            xdo("key","ctrl+alt+Escape")
        except Exception:
            screenshot("fullscreen-error")
            raise
    print("Full screen GPUI video filled the monitor with a recoverable overlay toolbar.")


def main():
    with tempfile.TemporaryDirectory() as tmp:
        work=Path(tmp)
        with network(work) as ice,server(work,ice) as url:
            code=register(url)
            os.environ["XDG_RUNTIME_DIR"]=tmp
            full = "--fullscreen" in sys.argv
            size = "1152x800x24" if full else "800x600x24"
            with process("Xvfb",":91","-screen","0",size,"-nolisten","tcp"):
                wait_for(lambda:Path("/tmp/.X11-unix/X91").exists())
                with process(sys.executable,"tests/surface.py",env={"DISPLAY":":91","TEST_PASTED":str(work/"pasted")}):
                    viewer_display=os.environ["DISPLAY"]
                    os.environ["DISPLAY"]=":91"
                    with host(work,url,code) as endpoint:
                        os.environ["DISPLAY"]=viewer_display
                        if full:
                            fullscreen(work,url)
                        else:
                            app(work,url,endpoint)

if __name__=="__main__":
    main()
