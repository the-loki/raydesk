"""What a person does in the web controller: sign up, open a menu, exchange files and clipboards."""
import subprocess as sp

from playwright.sync_api import expect

from harness import ART, DEFAULT_PASSWORD, wait_for


def fill_account(page, user):
    form = page.locator("#auth")
    form.get_by_label("用户名", exact=True).fill(user)
    form.get_by_label("密码", exact=True).fill(DEFAULT_PASSWORD)
    return form


def sign_up(page, user, key=None):
    """Creates an account on a page of the server that is open already. A server with a key says so
    when somebody tries without it."""
    page.get_by_role("button", name="登录或注册", exact=True).click(timeout=3000)
    page.get_by_role("button", name="注册账号", exact=True).click()
    form = fill_account(page, user)
    create = form.get_by_role("button", name="创建账号", exact=True)
    if key:
        field = form.get_by_label("服务器密钥", exact=True)
        expect(field).to_be_visible()
        create.click()
        expect(page.get_by_text("服务器密钥不正确")).to_be_visible()
        expect(field).to_be_focused()
        page.keyboard.type(key)
        page.keyboard.press("Enter")
    else:
        create.click()
    expect(page.get_by_role("button", name="添加电脑", exact=True)).to_be_visible()


def sign_in_here(page, user="alice"):
    """Signs in on a page of the server that is open already."""
    page.get_by_role("button", name="登录", exact=True).click()
    fill_account(page, user).get_by_role("button", name="登录", exact=True).click()


def enroll(page, url):
    page.goto(url, wait_until="networkidle")
    page.screenshot(path=ART / "login.png")
    sign_up(page, "alice")
    page.get_by_role("button", name="alice", exact=True).click()
    page.get_by_role("button", name="退出登录", exact=True).click()
    sign_in_here(page)
    page.get_by_role("button", name="添加电脑", exact=True).click()
    dialog = page.get_by_role("dialog")
    expect(dialog.get_by_label("登记码", exact=True)).to_be_visible()
    code = dialog.get_by_label("登记码", exact=True).input_value()
    assert len(code)>=32
    page.keyboard.press("Escape")
    return code


def sign_in(browser, url, user="alice"):
    page = browser.new_page()
    page.goto(url)
    sign_in_here(page, user)
    return page


def enter_password(page, secret):
    """Answers the question for the password of another computer."""
    form = page.get_by_role("dialog")
    expect(form.get_by_label("对方的密码", exact=True)).to_be_focused()
    form.get_by_label("对方的密码", exact=True).fill(secret)
    form.get_by_role("button", name="连接", exact=True).click()


def leave_question(page):
    """A question that is still open lies over the page."""
    if page.locator("dialog[open]").count():
        page.keyboard.press("Escape")


def connect_button(page, name=None):
    """What a click on a machine in the list hits. Only those that are online have it."""
    return page.locator("article.machine", has_text=name).locator("button.connect").first


def connect(page, secret=None, name=None):
    """Connects to a machine in the list. Machines of other accounts ask for a password first."""
    leave_question(page)
    expect(connect_button(page, name)).to_be_visible(timeout=12000)
    connect_button(page, name).click()
    if secret is not None:
        enter_password(page, secret)


def disconnect(page):
    open_session_menu(page)
    page.get_by_role("button", name="断开连接", exact=True).click()
    expect(page.locator("#session")).to_be_hidden()
    expect(page.locator("#dial")).to_be_visible()


def dial(page, number, password):
    """Calls a machine by its number, which needs no account."""
    leave_question(page)
    page.get_by_label("对方的设备号", exact=True).fill(str(number))
    page.keyboard.press("Enter")
    enter_password(page, password)


def pixel(page, channel):
    page.wait_for_function("""channel=>{
        const v = document.querySelector("video")
        if (!v || !v.videoWidth) return false
        const ctx = document.createElement("canvas").getContext("2d")
        ctx.drawImage(v,v.videoWidth/4,v.videoHeight/4,1,1,0,0,1,1)
        const p = ctx.getImageData(0,0,1,1).data
        return p[channel] > 140 && p[(channel+1)%3] < 125 && p[(channel+2)%3] < 125
    }""", arg=channel, timeout=15000)


def check_input(page):
    """A click turns the test surface green, and a key turns it red."""
    page.locator("video").click()
    pixel(page, 1)
    page.keyboard.press("x")
    pixel(page, 0)


def open_session_menu(page):
    if page.locator("#session").get_attribute("data-menu") != "open":
        page.locator("#session-fab").click()
    expect(page.locator("#session-menu")).to_be_visible()


def close_session_menu(page):
    if page.locator("#session").get_attribute("data-menu") == "open":
        page.locator("#session-fab").click()
    expect(page.locator("#session-menu")).to_be_hidden()
    expect(page.locator("#session")).to_have_attribute("data-popover", "none")


def open_session_popover(page, name):
    """Opens a list beside the menu. Those about the picture share one element."""
    open_session_menu(page)
    if page.locator("#session").get_attribute("data-popover") != name:
        page.locator(f"#menu-{name}").click()
    shared = name in ("screen", "lines", "fps", "mbps", "fit")
    expect(page.locator("#popover-choices" if shared else f"#popover-{name}")).to_be_visible()


def open_session_inbox(page):
    open_session_popover(page, "files")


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
    open_session_inbox(page)
    payload=bytes(range(256))*8192+b"file-tail"
    page.get_by_label("发送文件…",exact=True).set_input_files(
        {"name":"测试包.dat","mimeType":"application/octet-stream","buffer":payload})
    target=work/"inbox"/"测试包.dat"
    page.locator("video").click()
    pixel(page,1)
    wait_for(lambda:target.exists(),20)
    assert target.read_bytes()==payload
    assert page.evaluate("window.flushes") > 0, "No flow control for a delayed link"
    open_session_inbox(page)
    entry=page.get_by_role("button",name="下载 测试包.dat")
    expect(entry).to_be_enabled()
    with page.expect_download(timeout=15000) as event:
        entry.click()
    assert event.value.suggested_filename=="测试包.dat"
    assert event.value.path().read_bytes()==payload
    close_session_menu(page)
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
    open_session_popover(page, "clipboard")
    send=page.get_by_role("button",name="发送到对方",exact=True)
    pull=page.get_by_role("button",name="从对方取回",exact=True)
    status=page.locator("#file-status")
    text="来自主控的文字 🌏\n第二行"
    page.evaluate("(t)=>navigator.clipboard.writeText(t)",text)
    send.click()
    expect(status).to_have_text("已更新远端剪贴板")
    assert read("UTF8_STRING").decode()==text
    # What was just sent can be fetched again.
    page.evaluate("navigator.clipboard.writeText('something else')")
    pull.click()
    wait_for(lambda:page.evaluate("navigator.clipboard.readText()")==text)
    remote="远端数据 — hello"
    put("UTF8_STRING",remote.encode())
    # It arrives by itself, and again if someone asks for it.
    wait_for(lambda:page.evaluate("navigator.clipboard.readText()")==remote)
    page.evaluate("navigator.clipboard.writeText('something else')")
    pull.click()
    wait_for(lambda:page.evaluate("navigator.clipboard.readText()")==remote)
    expect(status).to_have_text("已复制到本机")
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
    close_session_menu(page)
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
        # On GNOME, whoever reads the clipboard takes the keyboard for a moment.
        page.wait_for_timeout(300)
        wait_for(lambda: read("UTF8_STRING") == b"remote selection")
        page.keyboard.press("Control+v")
        wait_for(pasted.exists, 5)
        assert pasted.read_bytes() == b"remote selection", pasted.read_bytes()
        pasted.unlink()
        wait_for(lambda: page.evaluate("navigator.clipboard.readText()") == "remote selection")
        page.locator("video").blur()
        page.evaluate("navigator.clipboard.writeText('actual keyboard paste')")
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
    assert read("x-special/gnome-copied-files").decode()=="copy\n"+target.as_uri()
    page.wait_for_timeout(250)
    assert not pasted.exists(), "A delayed paste targeted a different input focus."
    print("Browser and system clipboard text, PNG and files passed.")
