"""Real browser, server and isolated Linux desktop. Run inside the test image."""
from contextlib import contextmanager
from pathlib import Path
import os
import socket
import subprocess as sp
import tempfile
import time
import secrets
import sys
from urllib.request import urlopen

from playwright.sync_api import expect, sync_playwright

BIN = Path(os.getenv("BIN", "target/debug"))
ART = Path("target/qa")
ART.mkdir(parents=True, exist_ok=True)


@contextmanager
def process(*args, env=None, **kwargs):
    p = sp.Popen(args, env={**os.environ, **(env or {})}, **kwargs)
    try:
        yield p
    finally:
        if p.poll() is None:
            p.terminate()
            try:
                p.wait(5)
            except sp.TimeoutExpired:
                p.kill()
                p.wait()


def wait_for(condition, timeout=10):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if value := condition():
            return value
        time.sleep(0.05)
    raise TimeoutError(f"condition timed out in {timeout}s")


@contextmanager
def server(work, env=None):
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        addr = s.getsockname()
    with process(BIN / "raydesk-server", env={
        "RAYDESK_LISTEN": f"{addr[0]}:{addr[1]}", "RAYDESK_DB": str(work / "db"),
        **(env or {})
    }) as service:
        def ready():
            assert service.poll() is None
            with socket.socket() as probe:
                return probe.connect_ex(addr) == 0
        wait_for(ready)
        yield f"http://{addr[0]}:{addr[1]}"


@contextmanager
def network(work):
    if "--relay" not in sys.argv:
        yield {}
        return
    ip=socket.gethostbyname(socket.gethostname())
    secret=secrets.token_hex(32)
    with (ART/"turn.log").open("w") as log, process("turnserver","-n","--no-cli",
        "--no-tls","--no-dtls","--no-multicast-peers","--use-auth-secret","--realm=raydesk.test",
        "--static-auth-secret="+secret,"-L",ip,"-E",ip,"--pidfile="+str(work/"turn.pid"),
        "--log-file=stdout","--relay-threads=2","--min-port=49200","--max-port=49249",
        stdout=log,stderr=sp.STDOUT) as turn:
        def ready():
            assert turn.poll() is None
            with socket.socket() as check:
                return check.connect_ex((ip,3478)) == 0
        wait_for(ready)
        yield {"RAYDESK_ICE":f"turn:{ip}:3478?transport=udp","RAYDESK_TURN_SECRET":secret,"RAYDESK_RELAY_ONLY":"1"}


def verify_assets(url, context=None):
    for asset in sorted(Path("web").iterdir()):
        if asset.name.startswith(".") or not asset.is_file():
            continue
        path = "/" if asset.name == "index.html" else "/" + asset.name
        with urlopen(url + path, context=context, timeout=3) as response:
            assert response.read() == asset.read_bytes(), f"Outdated web asset at {path}"


def enroll(page, url):
    page.goto(url, wait_until="networkidle")
    page.screenshot(path=ART / "login.png")
    page.get_by_role("button", name="注册账号").click(timeout=3000)
    page.get_by_label("用户名", exact=True).fill("alice")
    page.get_by_label("密码", exact=True).fill("test-passphrase-long")
    page.get_by_role("button", name="创建账号").click()
    expect(page.get_by_role("heading", name="我的设备")).to_be_visible()
    page.get_by_role("button", name="退出登录").click()
    page.get_by_label("用户名", exact=True).fill("alice")
    page.get_by_label("密码", exact=True).fill("test-passphrase-long")
    page.get_by_role("button", name="登录", exact=True).click()
    page.get_by_role("button", name="添加设备").first.click()
    expect(page.get_by_label("配对码",exact=True)).to_be_visible()
    code=page.get_by_label("配对码",exact=True).input_value()
    assert len(code)>=32
    page.keyboard.press("Escape")
    return code


def pair_host(work, url, code):
    config = work/"machine.json"
    app = [BIN / "raydesk-host","--config",config]
    sp.run([*app, "pair", "--server", url, "--name", "Studio Linux"], input=code+"\n", text=True, check=True)
    assert config.stat().st_mode & 0o077 == 0
    return app


@contextmanager
def host(work, url, code, extra=(), log=None, env=None):
    app=pair_host(work,url,code)
    with process(*app, "run", "--unattended", "--inbox", work/"inbox", *extra, stderr=log, env=env) as host_process:
        yield host_process


def pixel(page, channel):
    page.wait_for_function("""channel=>{
        const v = document.querySelector("video")
        if (!v || !v.videoWidth) return false
        const ctx = document.createElement("canvas").getContext("2d")
        ctx.drawImage(v,v.videoWidth/4,v.videoHeight/4,1,1,0,0,1,1)
        const p = ctx.getImageData(0,0,1,1).data
        return p[channel] > 140 && p[(channel+1)%3] < 125 && p[(channel+2)%3] < 125
    }""", arg=channel, timeout=15000)


def exchange_files(page, work):
    # A quick file selection can arrive while the directory is still loading.
    # Delay the offer to exercise pacing even when both peers run on loopback.
    page.evaluate("""()=>{
        const send = RTCDataChannel.prototype.send
        window.flushes = 0
        RTCDataChannel.prototype.send=function(data) {
            if (this.label==='files' && typeof data==='string') {
                const type = JSON.parse(data).type
                if (type==='list' || type==='send') {
                    setTimeout(()=>send.call(this,data),type==='list' ? 500 : 25)
                    return
                }
                if (type==='sync') window.flushes++
                if (type==='end') RTCDataChannel.prototype.send=send
            }
            return send.call(this,data)
        }
    }""")
    page.get_by_role("button",name="文件",exact=True).click()
    payload=bytes(range(256))*8192+b"file-tail"
    page.get_by_label("发送文件",exact=True).set_input_files(
        {"name":"测试包.dat","mimeType":"application/octet-stream","buffer":payload})
    target=work/"inbox"/"测试包.dat"
    page.locator("video").click()
    pixel(page,1)
    wait_for(lambda:target.exists(),20)
    assert target.read_bytes()==payload
    assert page.evaluate("window.flushes") > 0, "No flow control for a delayed link"
    entry=page.get_by_role("button",name="下载 测试包.dat")
    expect(entry).to_be_enabled()
    with page.expect_download(timeout=15000) as event:
        entry.click()
    assert event.value.suggested_filename=="测试包.dat"
    assert event.value.path().read_bytes()==payload
    page.get_by_role("button",name="关闭工具面板").click()
    print("Bidirectional 2 MiB transfer with concurrent input passed.")


def exchange_clipboard(page,work,wayland=False):
    from io import BytesIO
    from PIL import Image
    def mime(fmt):
        return "text/plain;charset=utf-8" if fmt=="UTF8_STRING" else fmt
    def read(fmt):
        if wayland:
            return sp.check_output(["wl-paste","-n","-t",mime(fmt)],timeout=5,stderr=sp.DEVNULL)
        return sp.check_output(["xclip","-selection","clipboard","-out","-t",fmt],timeout=5,stderr=sp.DEVNULL)
    def put(fmt,data):
        if wayland:
            return sp.run(["wl-copy","-t",mime(fmt)],input=data,check=True,stdout=sp.DEVNULL,stderr=sp.DEVNULL)
        sp.run(["xclip","-selection","clipboard","-in","-t",fmt],input=data,check=True,stdout=sp.DEVNULL,stderr=sp.DEVNULL)
    page.get_by_role("button",name="剪贴板",exact=True).click()
    send=page.get_by_role("button",name="发送到远端",exact=True)
    pull=page.get_by_role("button",name="取回到本机",exact=True)
    status=page.locator("#file-status")
    text="来自主控的文字 🌏\n第二行"
    page.evaluate("(t)=>navigator.clipboard.writeText(t)",text)
    send.click()
    expect(status).to_have_text("已更新远端剪贴板")
    assert read("UTF8_STRING").decode()==text
    remote="远端数据 — hello"
    put("UTF8_STRING",remote.encode())
    pull.click()
    expect(status).to_have_text("已复制到本机")
    assert page.evaluate("navigator.clipboard.readText()")==remote
    page.evaluate("""async ()=>{
        const c=document.createElement('canvas')
        c.width=50; c.height=30
        const g=c.getContext('2d')
        g.fillStyle='#6766e1';g.fillRect(0,0,50,30)
        const blob=await new Promise(r=>c.toBlob(r))
        await navigator.clipboard.write([new ClipboardItem({'image/png':blob})])
    }""")
    send.click()
    expect(status).to_have_text("已更新远端剪贴板")
    image=Image.open(BytesIO(read("image/png"))).convert("RGB")
    assert image.size==(50,30) and image.getpixel((3,3))==(103,102,225)
    png=BytesIO()
    Image.new("RGB",(23,45),(24,88,222)).save(png,"PNG")
    put("image/png",png.getvalue())
    pull.click()
    expect(status).to_have_text("已复制到本机")
    result=page.evaluate("""async ()=>{
        const blob=await (await navigator.clipboard.read())[0].getType('image/png')
        const bitmap=await createImageBitmap(blob)
        const ctx=document.createElement('canvas').getContext('2d')
        ctx.drawImage(bitmap,0,0)
        return [bitmap.width,bitmap.height,...ctx.getImageData(0,0,1,1).data]
    }""")
    assert result==[23,45,24,88,222,255],result
    source=work/"源 文件.txt"
    source.write_bytes(b"file from remote clipboard")
    put("text/uri-list",(source.as_uri()+"\r\n").encode())
    with page.expect_download() as event:
        pull.click()
    assert event.value.path().read_bytes()==source.read_bytes()
    page.get_by_role("button",name="关闭工具面板").click()
    page.locator("video").focus()
    page.evaluate("navigator.clipboard.writeText('actual keyboard paste')")
    page.keyboard.press("Control+v")
    pasted = work / "pasted"
    wait_for(pasted.exists, 5)
    assert pasted.read_bytes() == b"actual keyboard paste"
    pasted.unlink()
    assert read("UTF8_STRING") == b"actual keyboard paste"
    for shortcut in ("Control+c", "Control+x"):
        page.keyboard.press(shortcut)
        wait_for(lambda: read("UTF8_STRING") == b"remote selection")
        page.keyboard.press("Control+v")
        wait_for(pasted.exists, 5)
        assert pasted.read_bytes() == b"remote selection", pasted.read_bytes()
        pasted.unlink()
        assert page.evaluate("navigator.clipboard.readText()") == "actual keyboard paste"
        page.locator("video").blur()
        page.locator("video").focus()
        page.keyboard.press("Control+v")
        wait_for(pasted.exists, 5)
        assert pasted.read_bytes() == b"actual keyboard paste"
        pasted.unlink()
    page.evaluate("""()=>{
        const transfer=new DataTransfer()
        transfer.items.add(new File(['from the browser'],'来自浏览器.txt',{type:'text/plain'}))
        const video=document.querySelector('video')
        video.dispatchEvent(new ClipboardEvent('paste',{clipboardData:transfer,cancelable:true}))
        video.blur()
        video.focus()
    }""")
    target=work/"inbox"/"来自浏览器.txt"
    wait_for(target.exists)
    assert target.read_bytes()==b"from the browser"
    wait_for(lambda:target.as_uri() in read("text/uri-list").decode())
    page.wait_for_timeout(250)
    assert not pasted.exists(), "A delayed paste targeted a different input focus."
    print("Browser and system clipboard text, PNG and files passed.")


def delayed_input(page, work):
    # Lose the first copies, reorder and duplicate retries, then release the originals.
    page.locator("video").focus()
    page.evaluate("""() => {
        const send = RTCDataChannel.prototype.send
        const reliable = [], copies = [], pressedAt = []
        RTCDataChannel.prototype.send = function(data) {
            if (typeof data === 'string' && this.label === 'control' && JSON.parse(data).code === 'KeyT') {
                reliable.push(()=>send.call(this,data))
                return
            }
            if (typeof data === 'string' && this.label === 'pointer' && JSON.parse(data).input?.code === 'KeyT') {
                if (JSON.parse(data).input.down) pressedAt.push(performance.now())
                copies.push(()=>send.call(this,data))
                if (copies.length === 4) for (const i of [3,2,2,3]) copies[i]()
                return
            }
            return send.call(this,data)
        }
        window.releaseKeys = () => {
            RTCDataChannel.prototype.send = send
            reliable.forEach(f=>f())
            return [reliable.length,copies.length,pressedAt[1]-pressedAt[0]]
        }
    }""")
    page.keyboard.press("t")
    typed = work / "typed"
    wait_for(typed.exists, 2)
    page.wait_for_timeout(320)
    down_up, count, retry_ms = page.evaluate("window.releaseKeys()")
    assert (down_up,count) == (2,4), "Copies did not stop after acknowledgement"
    assert 0 < retry_ms < 80, f"Slow retry after a lost input copy: {retry_ms:.1f} ms"
    page.wait_for_timeout(250)
    assert typed.read_text() == "t"
    print(f"Lost key retried in {retry_ms:.1f} ms, delivered once in order and stopped after acknowledgement.")


def hold_pointer(page, types):
    # Later positions can arrive before an action and all its redundant copies.
    page.evaluate("""types => {
        const send = RTCDataChannel.prototype.send
        const held = []
        RTCDataChannel.prototype.send = function(data) {
            if (typeof data === 'string' && ['control','pointer'].includes(this.label)) {
                const event = JSON.parse(data)
                const type = (event.input || event).type
                if (types.includes(type)) {
                    held.push(()=>send.call(this,data))
                    return
                }
                if (type === 'move' && !held.length) return
            }
            return send.call(this,data)
        }
        window.heldPointer = () => held.length
        window.flushPointer = () => {
            RTCDataChannel.prototype.send = send
            for (const release of held) release()
            return held.length
        }
    }""",types)


def lost_final_move(page):
    box=page.locator("video").bounding_box()
    y=box["y"]+box["height"]/2
    center=box["x"]+box["width"]/2
    delta=min(box["width"],box["height"]*4/3)/4
    page.mouse.move(center-delta,y)
    check_final_pointer(None,200)
    page.evaluate("""() => {
        const send = RTCDataChannel.prototype.send
        const moves = []
        RTCDataChannel.prototype.send = function(data) {
            if (this.label === 'pointer' && typeof data === 'string') {
                const event = JSON.parse(data)
                const move = event.input || event
                if (move.type === 'move' && move.x > 40000) {
                    moves.push(data)
                    if (moves.length < 3) return
                }
            }
            return send.call(this,data)
        }
        window.restoreMotion = () => {
            RTCDataChannel.prototype.send = send
            return [moves.length, new Set(moves).size]
        }
    }""")
    page.mouse.move(center+delta,y)
    check_final_pointer(None)
    page.wait_for_timeout(850)
    assert page.evaluate("restoreMotion()")==[4,1]
    print("Final cursor position arrived after two lost datagrams, then retries stopped.")


def delayed_drag(page,work):
    hold_pointer(page,["button"])
    log=work/"buttons"
    log.write_text("")
    box=page.locator("video").bounding_box()
    y=box["y"]+box["height"]/2
    center=box["x"]+box["width"]/2
    delta=min(box["width"],box["height"]*4/3)/4
    page.mouse.move(center-delta,y)
    page.mouse.down()
    page.mouse.move(center,y)
    page.mouse.up()
    page.mouse.move(center+delta,y)
    page.wait_for_timeout(120)
    assert page.evaluate("window.flushPointer()")>=4
    check_drag(work)


def delayed_wheel(page,work):
    hold_pointer(page,["wheel","wheelAt"])
    (work/"buttons").write_text("")
    box=page.locator("video").bounding_box()
    y=box["y"]+box["height"]/2
    center=box["x"]+box["width"]/2
    delta=min(box["width"],box["height"]*4/3)/4
    page.mouse.move(center-delta,y)
    page.mouse.wheel(0,80)
    page.wait_for_function("heldPointer() > 0",timeout=2000)
    page.mouse.move(center+delta,y)
    page.wait_for_timeout(120)
    assert page.evaluate("window.flushPointer()")>=2
    check_wheel(work,200)
    log=work/"buttons"
    log.write_text("")
    page.locator("video").evaluate("""(video,[clientX,clientY]) => {
        const roll = (deltaMode,deltaY) => video.dispatchEvent(new WheelEvent("wheel", {
            clientX, clientY, deltaMode, deltaY, cancelable:true
        }))
        for(let i=0;i<10;i++) roll(WheelEvent.DOM_DELTA_PIXEL,8)
        roll(WheelEvent.DOM_DELTA_LINE,6)
    }""",[center+delta,y])
    wait_for(lambda:len(log.read_text().splitlines())>=3,2)
    page.wait_for_timeout(120)
    assert len(log.read_text().splitlines())==3,log.read_text()
    print("Fine pixel scrolling and multi-line wheel events produced three ticks.")


def check_wheel(work,x,screen=None):
    log=work/"buttons"
    wait_for(lambda:log.read_text(),2)
    clicks=log.read_text().splitlines()
    assert len(clicks)==1,clicks
    kind,px,py=clicks[0].split()
    assert kind=="ButtonPress" and abs(int(px)-x)<3 and abs(int(py)-300)<3,clicks
    check_final_pointer(screen)
    print("Wheel reached the target despite a missing move.")


def letterbox(page,work):
    box=page.locator("video").bounding_box()
    assert box["width"] > box["height"]*4/3+40
    x=box["x"]+box["width"]/2
    y=box["y"]+box["height"]/2
    bar=box["x"]+10
    log=work/"buttons"
    log.write_text("")
    page.mouse.click(bar,y)
    page.mouse.wheel(0,80)
    page.mouse.move(x,y)
    page.mouse.down()
    page.mouse.move(bar,y)
    page.mouse.up()
    page.wait_for_timeout(200)
    events=log.read_text().splitlines()
    assert len(events)==2,events
    assert events[0].startswith("ButtonPress 400 ") and events[1].startswith("ButtonRelease 0 "),events
    print("Clicks and scrolling in the margin did nothing, a drag ending outside released at the edge.")
    log.write_text("")
    page.mouse.move(x,y)
    page.mouse.down(button="left")
    page.mouse.down(button="right")
    page.mouse.up(button="left")
    page.mouse.up(button="right")
    page.wait_for_timeout(180)
    edges=[e.split()[0] for e in log.read_text().splitlines()]
    assert edges==["ButtonPress","ButtonPress","ButtonRelease","ButtonRelease"],edges
    print("Both buttons released after a chorded click.")


def check_drag(work,screen=None):
    log=work/"buttons"
    wait_for(lambda:len(log.read_text().splitlines())>=2,2)
    clicks=log.read_text().splitlines()
    assert len(clicks)==2,clicks
    for line, event, x in zip(clicks,["ButtonPress","ButtonRelease"],[200,400]):
        kind,px,py=line.split()
        assert kind==event and abs(int(px)-x)<3 and abs(int(py)-300)<3,clicks
    check_final_pointer(screen)
    print("An overtaking pointer preserved the drag endpoints and final position.")


def check_final_pointer(screen,x=600):
    from Xlib import display
    connection=display.Display(screen)
    try:
        root=connection.screen().root
        wait_for(lambda:abs(root.query_pointer().root_x-x)<3,2)
    finally:
        connection.close()


def resize_desktop(page):
    from Xlib import display
    from Xlib.ext import randr
    remote = display.Display()
    root = remote.screen().root
    resources = root.xrandr_get_screen_resources()
    crtc = resources.crtcs[0]
    # Xvfb has only one output mode. Detach it while resizing the live root.
    result = remote.xrandr_set_crtc_config(crtc, resources.config_timestamp, 0, 0, 0, randr.Rotate_0, [])
    assert result.status == 0
    for w, h in [(640,360), (800,600)]:
        root.xrandr_set_screen_size(w, h, w//4, h//4)
        assert root.get_geometry().width == w
        page.wait_for_function("""([w,h])=>{
            const video = document.querySelector('video')
            return video.videoWidth === w && video.videoHeight === h
        }""", arg=[w,h], timeout=5000)
        page.locator("video").click()
        def centered():
            p = root.query_pointer()
            return abs(p.root_x-w/2) < 2 and abs(p.root_y-h/2) < 2
        wait_for(centered,2)
        pixel(page,1)
        page.keyboard.press("x")
        pixel(page,0)
    resources = root.xrandr_get_screen_resources()
    result = remote.xrandr_set_crtc_config(crtc, resources.config_timestamp, 0, 0,
                                           resources.modes[0].id, randr.Rotate_0, resources.outputs)
    assert result.status == 0
    remote.close()
    print("Live X11 resolution change preserved video, keyboard and pointer alignment.")


def operate(page,work):
    connect = page.get_by_role("button", name="连接", exact=True).first
    expect(connect).to_be_enabled(timeout=8000)
    page.screenshot(path=ART/"devices.png")
    connect.click()
    pixel(page,2)
    page.locator("video").click()
    pixel(page,1)
    page.keyboard.press("x")
    pixel(page,0)
    route="中继" if "--relay" in sys.argv else "直连"
    expect(page.locator("#route")).to_contain_text(route)
    print("Selected ICE path",page.locator("#route").inner_text())
    page.screenshot(path=ART/("relay.png" if "--relay" in sys.argv else "session.png"))
    print("Real video, click and key feedback passed.")
    page.get_by_role("button",name="全屏",exact=True).click()
    page.wait_for_function("() => document.fullscreenElement === document.getElementById('session')")
    page.mouse.move(700,400)
    page.wait_for_function("""() => {
        const r = document.querySelector('video').getBoundingClientRect()
        return r.top===0 && r.height===innerHeight && r.width===innerWidth &&
            document.querySelector('.toolbar').getBoundingClientRect().bottom<2
    }""",timeout=3000)
    page.mouse.move(690,1)
    page.get_by_role("button",name="退出全屏",exact=True).click(timeout=3000)
    page.wait_for_function("() => !document.fullscreenElement")
    print("Full screen browser video and overlay toolbar passed.")
    resize_desktop(page)
    delayed_input(page,work)
    lost_final_move(page)
    delayed_drag(page,work)
    letterbox(page,work)
    delayed_wheel(page,work)
    exchange_files(page,work)
    exchange_clipboard(page,work)
    # An OS clipboard permission decision may finish long after disconnect.
    page.get_by_role("button", name="剪贴板", exact=True).click()
    sp.run(["xclip","-selection","clipboard","-in","-target","UTF8_STRING"],
           input=b"pending remote clipboard", stdout=sp.DEVNULL, stderr=sp.DEVNULL, check=True)
    page.evaluate("""() => {
        navigator.clipboard.writeText = () => new Promise((_,reject) => {
            window.denyWrite = () => reject(new DOMException("denied","NotAllowedError"))
        })
    }""")
    page.get_by_role("button", name="取回到本机").click()
    page.wait_for_function("() => !!window.denyWrite")
    page.get_by_role("button",name="关闭工具面板").click()
    from Xlib import display
    remote=display.Display()
    page.locator("video").focus()
    page.keyboard.down("a")
    wait_for(lambda:remote.query_keymap()[4]&64)
    page.evaluate("document.getElementById('end').click()")
    wait_for(lambda:not remote.query_keymap()[4]&64)
    remote.close()
    page.keyboard.up("a")
    page.evaluate("window.denyWrite()")
    page.wait_for_timeout(180)
    assert not page.locator("#clip-text").input_value()
    assert not page.locator("#file-status").text_content()
    print("Late clipboard decisions cannot restore content after disconnect.")
    expect(page.get_by_role("heading",name="我的设备")).to_be_visible()


def main():
    with tempfile.TemporaryDirectory() as temp, sync_playwright() as pw:
        work=Path(temp)
        with network(work) as settings, server(work, settings) as url:
            verify_assets(url)
            browser=pw.chromium.launch(executable_path="/usr/bin/chromium",headless=True)
            context=browser.new_context(viewport={"width":1380,"height":870},permissions=["clipboard-read","clipboard-write"])
            page=context.new_page()
            errors=[]
            page.on("pageerror",lambda err:errors.append(str(err)))
            page.on("console",lambda msg:print("browser",msg.text) if msg.type in ("warning","error") else None)
            page.set_default_timeout(5000)
            try:
                code=enroll(page,url)
                assert code and not errors,errors
                print("Browser registration, login and pairing passed.")
                with process(sys.executable, "tests/surface.py", env={"TEST_PASTED": str(work/"pasted")}), host(work,url,code) as service:
                    assert service.poll() is None
                    try:
                        operate(page,work)
                    except Exception:
                        print("File status",page.locator("#file-status").text_content())
                        page.screenshot(path=ART/"failure.png")
                        raise
                    assert not errors,errors
            finally:
                page.screenshot(path=ART/"last.png")
                browser.close()


if __name__=="__main__":
    main()
