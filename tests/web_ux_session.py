"""Interface checks for a running control session."""
import re

from Xlib import X, display
from playwright.sync_api import expect

from browser_page import close_session_menu, open_session_inbox, open_session_menu, open_session_popover, pixel
from harness import remote_screen, wait_for
from page_checks import assert_inside_viewport, check_no_inline_styles, drag_fab_to


def check_resting_session(page):
    viewport = page.viewport_size
    session = page.locator("#session")
    video_box = page.locator("#screen").bounding_box()
    assert video_box == {"x": 0, "y": 0, **viewport}, f"The video does not fill the window: {video_box}"

    expect(session).to_have_attribute("data-menu", "closed")
    expect(session).to_have_attribute("data-popover", "none")
    expect(page.locator("#perf-bar")).to_be_hidden()
    logo = page.locator("#session-fab").bounding_box()
    assert logo == {"x": 12, "y": 12, "width": 30, "height": 30}, f"Unexpected place of the logo: {logo}"


def check_pointer(page):
    """The picture shows the remote pointer, so the local one hides there and only there."""
    def cursor(x, y):
        page.mouse.move(x, y)
        return page.evaluate("([x, y]) => getComputedStyle(document.elementFromPoint(x, y)).cursor", [x, y])

    viewport = page.viewport_size
    page.set_viewport_size({"width": 1280, "height": 480})
    assert cursor(640, 240) == "none"
    assert cursor(4, 240) != "none", "The pointer vanished beside the picture"
    assert cursor(640, 240) == "none"
    assert cursor(26, 26) != "none", "The pointer vanished on the logo"
    page.set_viewport_size(viewport)


def check_menu(page):
    session = page.locator("#session")
    logo = page.locator("#session-fab").bounding_box()
    # A click that moves a little is still a click.
    x, y = logo["x"] + 16, logo["y"] + 16
    page.mouse.move(x, y)
    page.mouse.down()
    page.mouse.move(x + 3, y)
    page.mouse.up()
    expect(session).to_have_attribute("data-menu", "open")
    expect(session).to_have_attribute("data-popover", "none")

    menu = page.locator("#session-menu")
    box = menu.bounding_box()
    assert (box["x"], box["y"], box["width"]) == (50, 12, 212), f"Expected the menu beside the logo, got {box}"
    rows = [row.split("\n")[0] for row in menu.locator(".menu-row:visible").all_inner_texts()]
    assert rows == ["全屏", "性能监控", "对方屏幕", "画面分辨率", "帧率", "码率", "显示方式", "发送文件…",
                    "收件箱", "剪贴板", "发送按键", "断开连接"], rows
    expect(menu.locator(".menu-foot")).to_contain_text("Studio-Node")
    expect(page.locator("#route")).to_contain_text("直连，延迟")

    # Only one second level is open at a time, beside the row that opened it.
    keys, files = page.locator("#popover-keys"), page.locator("#popover-files")
    page.locator("#menu-keys").click()
    expect(keys).to_be_visible()
    row, opened = page.locator("#menu-keys").bounding_box(), keys.bounding_box()
    assert opened["x"] == 270 and abs(opened["y"] - row["y"]) <= 2, f"{opened} is not beside {row}"
    page.locator("#menu-files").click()
    expect(files).to_be_visible()
    expect(keys).to_be_hidden()
    expect(page.locator("#inbox-empty")).to_be_visible()

    # Escape goes back one step at a time.
    page.keyboard.press("Escape")
    expect(files).to_be_hidden()
    expect(menu).to_be_visible()
    page.keyboard.press("Escape")
    expect(menu).to_be_hidden()
    check_no_inline_styles(page)


def check_clipboard_by_hand(page):
    """A browser that keeps its clipboard closed offers a field for the text instead."""
    page.evaluate("""() => {
        const denied = () => Promise.reject(new DOMException('denied', 'NotAllowedError'))
        for (const name of ['read', 'readText', 'write', 'writeText']) {
            Object.defineProperty(navigator.clipboard, name, {value: denied, configurable: true})
        }
    }""")
    text = page.locator("#clip-text")
    status = page.locator("#file-status")
    open_session_popover(page, "clipboard")
    page.get_by_role("button", name="发送到对方", exact=True).click()
    expect(page.locator("#popover-text")).to_contain_text("把文字粘贴到这里")
    expect(text).to_be_focused()
    text.fill("written by hand")
    page.get_by_role("button", name="发送文字", exact=True).click()
    expect(status).to_have_text("已更新远端剪贴板")
    expect(page.locator("#session-menu")).to_be_hidden()
    open_session_popover(page, "clipboard")
    page.get_by_role("button", name="从对方取回", exact=True).click()
    expect(page.locator("#popover-text")).to_contain_text("请按 Ctrl+C 复制")
    expect(text).to_have_value("written by hand")
    assert text.evaluate("el => el.selectionStart === 0 && el.selectionEnd === el.value.length")
    page.evaluate("""() => {
        for (const name of ['read', 'readText', 'write', 'writeText']) delete navigator.clipboard[name]
    }""")
    close_session_menu(page)


def check_logo_drag(page):
    viewport = page.viewport_size
    session = page.locator("#session")
    fab = page.locator("#session-fab")
    menu = page.locator("#session-menu")
    # A drag closes the menu, and the release does not open it again.
    open_session_menu(page)
    dragged_center_right = drag_fab_to(page, 820, 460)
    expect(session).to_have_attribute("data-menu", "closed")
    assert abs(dragged_center_right["x"] - 820) <= 3 and abs(dragged_center_right["y"] - 460) <= 3, (
        f"The logo did not follow to (820, 460): {dragged_center_right}"
    )
    check_no_inline_styles(page)

    # Past the corner it stops at the edge, and everything opens towards the inside.
    dragged_br = drag_fab_to(page, viewport["width"] + 80, viewport["height"] + 80)
    assert abs(dragged_br["x"] - (viewport["width"] - 30 - 8)) <= 2, f"Right edge clamp failed: {dragged_br}"
    assert abs(dragged_br["y"] - (viewport["height"] - 30 - 8)) <= 2, f"Bottom edge clamp failed: {dragged_br}"
    expect(session).to_have_attribute("data-toast-side", "left")

    open_session_inbox(page)
    assert_inside_viewport(menu.bounding_box(), viewport, "menu in the corner")
    assert_inside_viewport(page.locator("#popover-files").bounding_box(), viewport, "inbox in the corner")
    check_no_inline_styles(page)
    close_session_menu(page)

    # A smaller window takes the logo along.
    page.set_viewport_size({"width": 800, "height": 600})
    wait_for(lambda: fab.bounding_box()["x"] <= 800 - 30 - 8 + 1, timeout=3)
    assert_inside_viewport(fab.bounding_box(), {"width": 800, "height": 600}, "logo in a smaller window")
    check_no_inline_styles(page)
    page.set_viewport_size(viewport)

    dragged_tl = drag_fab_to(page, -60, -60)
    assert abs(dragged_tl["x"] - 8) <= 2 and abs(dragged_tl["y"] - 8) <= 2, f"Top-left clamp failed: {dragged_tl}"
    check_no_inline_styles(page)


def check_performance_bar(page):
    bar = page.locator("#perf-bar")
    page.locator("#screen").focus()
    page.keyboard.press("Control+Shift+M")
    expect(bar).to_be_visible()
    box = bar.bounding_box()
    assert (box["y"], box["height"]) == (8, 26), f"Unexpected bar {box}"
    look = bar.evaluate("el => { const {pointerEvents, backgroundColor, backdropFilter} = getComputedStyle(el); return [pointerEvents, backgroundColor, backdropFilter] }")
    assert look[:2] == ["none", "rgba(255, 255, 255, 0.45)"] and look[2].startswith("blur("), look
    expect(page.locator("#perf-codec")).to_have_text(re.compile(r"^(H\.264|VP8)$"), timeout=5000)
    expect(page.locator("#perf-encode")).to_have_text(re.compile(r"^(\d\.\d|\d\d+) ms$"))
    expect(page.locator("#perf-encoder")).to_have_text(re.compile(r"^\w[\w.-]+$"))
    expect(page.locator("#perf-decoder")).to_have_text(re.compile(r"^(浏览器|\w[\w.-]+)$"))
    expect(page.locator("#perf-total")).to_have_text(re.compile(r"^(\d\.\d|\d\d+) ms$"), timeout=5000)
    expect(page.locator("#perf-total small")).to_have_text("ms")
    # The parts of the delay fill the line under each other's colors, and the curves move on.
    grown = "() => [...document.querySelectorAll('#perf-track > *')].map(part => part.getBoundingClientRect().width)"
    page.wait_for_function(f"() => ({grown})().every(width => width >= 2)", timeout=5000)
    page.wait_for_function("() => [...document.querySelectorAll('.perf-curve .line')].every(line => line.getAttribute('d').split('L').length > 2)", timeout=6000)
    page.wait_for_function("() => document.getElementById('perf-bitrate').textContent !== '—'", timeout=5000)
    # Longer numbers have their room already, so the bar keeps still.
    widths = page.evaluate("""() => {
        const width = () => document.getElementById('perf-bar').getBoundingClientRect().width
        const show = values => {
            for (const [id, value] of Object.entries(values)) document.getElementById(id).firstChild.data = value
            return width()
        }
        return [
            show({'perf-fps': '5', 'perf-total': '8.5', 'perf-rtt': '0.4', 'perf-encode': '1.2', 'perf-decode': '0.7', 'perf-bitrate': '0.1'}),
            show({'perf-fps': '240', 'perf-total': '888', 'perf-rtt': '888', 'perf-encode': '888', 'perf-decode': '888', 'perf-bitrate': '188.8'}),
        ]
    }""")
    assert widths[0] == widths[1], f"The bar changes its width with its numbers: {widths}"
    encoder, encode, bitrate, rate_curve = (page.locator(f"#perf-{name}") for name in ("encoder", "encode", "bitrate", "bitrate-curve"))
    for width, shown, hidden in ((1280, encoder, None), (1100, encoder, None), (1099, rate_curve, encoder), (780, rate_curve, encoder), (779, encode, rate_curve), (690, encode, rate_curve), (689, bitrate, encode), (390, page.locator("#perf-fps"), bitrate)):
        page.set_viewport_size({"width": width, "height": 700})
        expect(shown).to_be_visible()
        if hidden:
            expect(hidden).to_be_hidden()
        box = bar.bounding_box()
        assert abs(box["x"] * 2 + box["width"] - width) < 2, f"The bar is not in the middle of {width}: {box}"
        assert box["x"] >= 46, f"The bar lies under the logo at {width}: {box}"
    page.set_viewport_size({"width": 1280, "height": 800})

    open_session_menu(page)
    switch = page.get_by_role("switch", name="性能监控", exact=True)
    expect(switch).to_be_checked()
    expect(switch.locator(".menu-check")).to_be_visible()
    switch.click()
    expect(bar).to_be_hidden()
    expect(switch.locator(".menu-check")).to_be_hidden()
    switch.click()
    expect(bar).to_be_visible()
    close_session_menu(page)


def check_picture_settings(page):
    """Each choice takes effect at once, on the host or in this window, and its list stays open."""
    viewport = page.viewport_size
    choices = page.locator("#popover-choices")
    size = lambda: page.evaluate("() => { const v = document.getElementById('screen'); return [v.videoWidth, v.videoHeight] }")

    def choose(name, label, value=None):
        open_session_popover(page, name)
        choices.get_by_role("radio", name=label, exact=True).click()
        expect(choices.get_by_role("radio", name=label, exact=True)).to_be_checked()
        expect(page.locator(f"#menu-{name} small")).to_have_text(value or label)

    def points_to(x, y, wanted):
        page.mouse.move(x, y)
        wait_for(lambda: max(abs(a - b) for a, b in zip(remote_screen()[1], wanted)) <= 2, timeout=3)

    open_session_popover(page, "lines")
    expect(choices.get_by_role("radio")).to_have_text(["原始", "720p"])
    expect(choices).to_have_attribute("aria-label", "画面分辨率")
    choose("lines", "720p")
    wait_for(lambda: size() == [1152, 720], timeout=6)
    assert remote_screen()[0] == (1280, 800), "A smaller picture changed the screen"
    choose("lines", "原始")
    wait_for(lambda: size() == [1280, 800], timeout=6)
    choose("fps", "30 FPS")
    expect(page.locator("#perf-fps")).to_have_text(re.compile(r"^(\d|[12]\d|3[0-2]) FPS$|静止"), timeout=6000)
    choose("fps", "60 FPS")

    choose("screen", "1024×768")
    wait_for(lambda: remote_screen()[0] == (1024, 768) and size() == [1024, 768], timeout=8)
    choose("screen", "不更改（1280×800）", "1280×800")
    wait_for(lambda: remote_screen()[0] == (1280, 800) and size() == [1280, 800], timeout=8)
    # The session ends with this one, and the screen gets its own back.
    choose("screen", "1024×768")
    wait_for(lambda: size() == [1024, 768], timeout=8)

    page.set_viewport_size({"width": 1200, "height": 480})
    choose("fit", "拉伸")
    close_session_menu(page)
    points_to(900, 120, (768, 192))
    choose("fit", "原始大小")
    close_session_menu(page)
    page.set_viewport_size({"width": 800, "height": 600})
    points_to(600, 300, (768, 384))
    points_to(799, 599, (1023, 767))
    assert page.locator("#screen").bounding_box() == {"x": -224, "y": -168, "width": 1024, "height": 768}
    check_no_inline_styles(page)
    page.set_viewport_size(viewport)
    choose("fit", "适应窗口")
    expect(page.locator("#session")).to_have_attribute("data-fit", "contain")
    close_session_menu(page)


def check_invitation_meanwhile(page):
    """The link of an invitation does not open a second session beside the running one."""
    page.evaluate("() => { location.hash = '#384272776.29468559' }")
    page.wait_for_function("() => !location.hash")
    expect(page.locator("#call")).to_be_hidden()
    expect(page.locator("#session")).to_be_visible()


def check_shortcut_release(page):
    perf_bar = page.locator("#perf-bar")
    # A shortcut pressed while the menu has focus must not swallow the release of that key later on.
    x11 = display.Display()
    try:
        m_held = lambda: x11.query_keymap()[58 // 8] & (1 << 58 % 8)
        open_session_menu(page)
        page.locator("#perf-switch").focus()
        page.keyboard.press("Control+Shift+M")
        expect(perf_bar).to_be_hidden()
        page.keyboard.press("Control+Shift+M")
        expect(perf_bar).to_be_visible()
        page.locator("#screen").click()
        page.keyboard.down("m")
        wait_for(m_held, timeout=4)
        page.keyboard.up("m")
        wait_for(lambda: not m_held(), timeout=4)
    finally:
        x11.close()


def check_special_keys(page):
    menu = page.locator("#session-menu")
    page.locator("#screen").click()
    pixel(page, 1)
    x11 = display.Display()
    try:
        root = x11.screen().root
        root.change_attributes(event_mask=X.KeyPressMask | X.KeyReleaseMask)
        assert (
            root.grab_keyboard(False, X.GrabModeAsync, X.GrabModeAsync, X.CurrentTime)
            == X.GrabSuccess
        )
        x11.sync()
        while x11.pending_events():
            x11.next_event()

        pressed_details = []

        def collect_keys():
            x11.sync()
            while x11.pending_events():
                ev = x11.next_event()
                if ev.type == X.KeyPress:
                    pressed_details.append(ev.detail)
            return pressed_details

        open_session_popover(page, "keys")
        page.get_by_role("button", name="Win / Super", exact=True).click()
        expect(menu).to_be_hidden()
        expect(page.locator("#popover-keys")).to_be_hidden()
        wait_for(lambda: 133 in collect_keys(), timeout=4)
        pressed_details.clear()

        open_session_popover(page, "keys")
        page.get_by_role("button", name="Ctrl+Alt+Del", exact=True).click()
        wait_for(lambda: [37, 64, 119] == collect_keys()[:3], timeout=4)
    finally:
        x11.ungrab_keyboard(X.CurrentTime)
        x11.sync()
        x11.close()


def check_file_drop(page, work):
    session = page.locator("#session")
    # Files dropped on the picture are sent without opening the menu.
    page.evaluate("""() => {
        const stage = document.getElementById('stage')
        const dt = new DataTransfer()
        dt.items.add(new File(['hello'], 'drag-note.txt', {type: 'text/plain'}))
        stage.dispatchEvent(new DragEvent('dragenter', {bubbles: true, cancelable: true, dataTransfer: dt}))
    }""")
    expect(page.locator("#stage")).to_have_attribute("data-drop", "active")
    expect(page.locator(".drop-hint")).to_be_visible()
    page.evaluate("""() => {
        const stage = document.getElementById('stage')
        const dt = new DataTransfer()
        dt.items.add(new File(['hello'], 'drag-note.txt', {type: 'text/plain'}))
        stage.dispatchEvent(new DragEvent('drop', {bubbles: true, cancelable: true, dataTransfer: dt}))
    }""")
    assert page.locator("#stage").get_attribute("data-drop") is None
    wait_for(lambda: (work / "inbox" / "drag-note.txt").exists(), timeout=5)
    expect(session).to_have_attribute("data-menu", "closed")
    expect(session).to_have_attribute("data-popover", "none")
    expect(page.locator("#transfer-toast")).to_be_visible()
    expect(page.locator("#file-status")).to_have_text("已发送 drag-note.txt")
    check_no_inline_styles(page)

    open_session_inbox(page)
    expect(page.get_by_role("button", name="下载 drag-note.txt", exact=True)).to_be_visible()
    expect(page.locator("#inbox-count")).to_have_text("1")
    close_session_menu(page)


def verify_session(page, work):
    """Check the picture, floating logo, menu, shortcuts and file drop of a running control session."""
    check_resting_session(page)
    check_pointer(page)
    check_menu(page)
    check_logo_drag(page)
    check_performance_bar(page)
    check_invitation_meanwhile(page)
    check_shortcut_release(page)
    check_special_keys(page)
    check_file_drop(page, work)
    check_clipboard_by_hand(page)
    check_picture_settings(page)
    open_session_menu(page)
