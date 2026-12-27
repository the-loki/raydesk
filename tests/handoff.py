"""Use one enrolled Xfce desktop from Chromium and then a fresh GPUI profile."""
import os
from pathlib import Path
import time
import subprocess as sp

from PIL import ImageGrab

from browser import ART, expect, process, wait_for
from native import login, xdo

name = "工作站操作说明.txt"
notes = """Raydesk  /  Studio Linux

远程工作站 · 交接记录

01   连接
     使用组织账号登录，选择已配对的 Studio Linux。

02   文件
     右侧收件箱中的操作说明由浏览器发送。
     切换到桌面应用后，下载同一份文件。

03   窗口
     Ctrl + S           保存当前文档
     Ctrl + Shift + F12  断开远程连接

工作记录
  • Chromium  已发送操作说明并保存文档"""


def upload(page, work, note, editor, desktop):
    xdo("windowsize",editor,824,592,"windowmove",editor,158,102)
    page.wait_for_timeout(400)
    page.locator("video").click()
    page.keyboard.press("Control+a")
    page.evaluate("""text=>{
      const data = new DataTransfer()
      data.setData('text/plain',text)
      document.querySelector('video').dispatchEvent(new ClipboardEvent(
          'paste', {bubbles:true, cancelable:true, clipboardData:data}))
    }""", notes)
    page.wait_for_timeout(500)
    page.keyboard.press("Control+s")
    wait_for(lambda: note.read_text().rstrip("\n") == notes)
    page.get_by_role("button", name="文件", exact=True).click()
    page.get_by_label("发送文件", exact=True).set_input_files({
        "name":name, "mimeType":"text/plain", "buffer":notes.encode()})
    target = work/"inbox"/name
    expect(page.get_by_role("button", name="下载 "+name)).to_be_enabled()
    assert target.read_bytes() == notes.encode()
    page.set_viewport_size(dict(width=1640, height=960))
    page.mouse.move(140,30)
    page.wait_for_timeout(1000)
    page.screenshot(path=ART/f"{desktop}-handoff-browser.png")


def resume(url, work, note, desktop):
    profile = work/"controller"
    profile.mkdir()
    local = ":92"
    original = os.environ.copy()
    try:
        with process("Xvfb",local,"-screen","0","1572x958x24","-nolisten","tcp"):
            wait_for(lambda:Path("/tmp/.X11-unix/X92").exists())
            os.environ.update(DISPLAY=local, VK_ICD_FILENAMES="/dev/null", EXPECT_XSHM="pixmap",
                              XDG_CONFIG_HOME=str(profile/"config"), XDG_CACHE_HOME=str(profile/"cache"))
            with login(profile,url,connect=False) as wid:
                xdo("windowmove",wid,0,0,"windowsize","--sync",wid,1572,958)
                xdo("key","Return")
                wait_for(lambda:"X11 direct decode 1280x900" in (profile/"viewer.log").read_text(),15)
                xdo("mousemove","--window",wid,1394,27,"click",1)
                time.sleep(1)
                xdo("mousemove","--window",wid,1525,305,"click",1)
                received = profile/"Raydesk"/name
                wait_for(received.exists)
                assert received.read_bytes()==notes.encode()
                xdo("mousemove","--window",wid,550,422,"click",1)
                xdo("key","ctrl+End","Return")
                edit="  • GPUI      已下载文件并完成核对"
                sp.run(["xclip","-selection","clipboard","-in","-target","UTF8_STRING"],
                       input=edit.encode(), stdout=sp.DEVNULL, stderr=sp.DEVNULL, check=True)
                xdo("key","ctrl+v")
                time.sleep(.6)
                xdo("key","ctrl+s")
                wait_for(lambda:note.read_text().rstrip("\n")==notes+"\n"+edit)
                xdo("mousemove","--window",wid,1170,760)
                time.sleep(4.4)
                ImageGrab.grab(xdisplay=local).save(ART/f"{desktop}-handoff-native.png")
                xdo("key","ctrl+shift+F12")
                print("GPUI resumed the enrolled browser desktop, retrieved its upload and saved a new edit.")
    finally:
        os.environ.clear()
        os.environ.update(original)
