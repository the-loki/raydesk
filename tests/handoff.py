"""Use one enrolled Xfce desktop from Chromium and then a fresh GPUI profile."""
import os
import subprocess as sp
import time

from playwright.sync_api import expect

from browser import open_session_inbox
from gpui_driver import launch_gpui, window_size_for_canvas, xdo
from harness import ART, wait_for, x11_display

HANDOFF_CANVAS_SIZE = (1280, 900)
REMOTE_DESKTOP_SIZE = (1280, 900)

name = "工作站操作说明.txt"
notes = """Raydesk  /  Studio Linux

远程工作站 · 交接记录

01   连接
     使用组织账号登录，选择已配对的 Studio Linux。

02   文件
     会话菜单收件箱中的操作说明由浏览器发送。
     切换到桌面应用后，下载同一份文件。

03   窗口
     Ctrl + S           保存当前文档
     Ctrl + Shift + M   切换性能指标条
     Ctrl + Shift + F12 断开远程连接

工作记录
  • Chromium  已发送操作说明并保存文档"""


def upload(page, work, note, editor, desktop):
    page.set_viewport_size(dict(width=HANDOFF_CANVAS_SIZE[0], height=HANDOFF_CANVAS_SIZE[1]))
    xdo("windowsize", editor, 660, 646, "windowmove", editor, 588, 84)
    page.wait_for_timeout(400)
    page.locator("video").click(position={"x": 918, "y": 407})
    page.keyboard.press("Control+a")
    page.evaluate(
        """text=>{
      const data = new DataTransfer()
      data.setData('text/plain',text)
      document.querySelector('video').dispatchEvent(new ClipboardEvent(
          'paste', {bubbles:true, cancelable:true, clipboardData:data}))
    }""",
        notes,
    )
    page.wait_for_timeout(500)
    page.keyboard.press("Control+s")
    wait_for(lambda: note.read_text().rstrip("\n") == notes)
    page.keyboard.press("Control+Shift+M")
    expect(page.locator("#perf-bar")).to_be_visible()
    expect(page.locator("#perf-res")).to_have_text("1280×900", timeout=5000)
    page.wait_for_function(
        "() => document.getElementById('perf-bitrate').textContent !== '—'",
        timeout=5000,
    )
    fab = page.locator("#session-fab")
    before = fab.bounding_box()
    cx, cy = before["x"] + before["width"] / 2, before["y"] + before["height"] / 2
    page.mouse.move(cx, cy)
    page.mouse.down()
    page.mouse.move(cx + (116 - before["x"]), cy + (44 - before["y"]), steps=6)
    page.mouse.up()
    open_session_inbox(page)
    page.get_by_label("发送文件", exact=True).set_input_files(
        {"name": name, "mimeType": "text/plain", "buffer": notes.encode()}
    )
    target = work / "inbox" / name
    expect(page.get_by_role("button", name="下载 " + name)).to_be_enabled()
    assert target.read_bytes() == notes.encode()
    page.keyboard.press("Escape")
    page.evaluate("() => document.activeElement?.blur?.()")
    expect(page.locator("#session")).to_have_attribute("data-menu", "open")
    expect(page.locator("#session")).to_have_attribute("data-popover", "none")
    expect(page.locator("#session")).to_have_attribute("data-toast", "visible")
    expect(page.locator("#file-status")).to_have_text("已发送 " + name)
    page.mouse.move(1268, 760)
    page.wait_for_timeout(350)
    page.screenshot(path=ART / f"{desktop}-handoff-browser.png")


def resume(url, work, note, desktop):
    profile = work / "controller"
    profile.mkdir()
    local = ":92"
    win_w, win_h = window_size_for_canvas(*HANDOFF_CANVAS_SIZE)
    original = os.environ.copy()
    try:
        with x11_display(local, f"{win_w}x{win_h}x24"):
            os.environ.update(
                DISPLAY=local,
                VK_ICD_FILENAMES="/dev/null",
                EXPECT_XSHM="pixmap",
                XDG_CONFIG_HOME=str(profile / "config"),
                XDG_CACHE_HOME=str(profile / "cache"),
            )
            with launch_gpui(profile, url, connect=False) as drv:
                drv.resize_for_canvas(*HANDOFF_CANVAS_SIZE, move_to=(0, 0))
                drv.connect_first_keyboard()
                wait_for(
                    lambda: "X11 direct decode 1280x900" in (profile / "viewer.log").read_text(),
                    15,
                )
                drv.open_session_inbox(pause=1.0)
                drv.download_inbox_row(0)
                received = profile / "Raydesk" / name
                wait_for(received.exists)
                assert received.read_bytes() == notes.encode()
                drv.close_session_menu(pause=0.25)
                drv.click_canvas(0.72, 0.45, source_size=REMOTE_DESKTOP_SIZE)
                drv.xdo("key", "ctrl+End", "Return")
                edit = "  • GPUI      已下载文件并完成核对"
                sp.run(
                    ["xclip", "-selection", "clipboard", "-in", "-target", "UTF8_STRING"],
                    input=edit.encode(),
                    stdout=sp.DEVNULL,
                    stderr=sp.DEVNULL,
                    check=True,
                )
                drv.xdo("key", "ctrl+v")
                time.sleep(0.6)
                drv.xdo("key", "ctrl+s")
                wait_for(lambda: note.read_text().rstrip("\n") == notes + "\n" + edit)
                drv.drag_session_fab(116, 44, pause=0.25)
                drv.toggle_perf_bar(pause=0.4)
                drv.open_session_inbox(pause=0.8)
                drv.move_point(*drv.canvas_point(0.99, 0.99, source_size=REMOTE_DESKTOP_SIZE))
                time.sleep(2.5)
                drv.capture(ART / f"{desktop}-handoff-native.png")
                drv.disconnect_shortcut(desktop="GNOME")
                print(
                    "GPUI resumed the enrolled browser desktop, retrieved its upload and saved a new edit."
                )
    finally:
        os.environ.clear()
        os.environ.update(original)
