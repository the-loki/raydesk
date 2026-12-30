"""Interface checks for a running control session."""
from Xlib import X, display
from playwright.sync_api import expect

from browser_page import (
    close_session_menu,
    open_session_inbox,
    open_session_menu,
    open_session_popover,
    pixel,
)
from harness import wait_for
from page_checks import (
    TWILIGHT_CANVAS_BG,
    assert_inside_viewport,
    assert_logo_image,
    check_no_inline_styles,
    drag_fab_to,
)


def check_resting_session(page):
    viewport = page.viewport_size
    session = page.locator("#session")
    video_box = page.locator("#screen").bounding_box()
    assert video_box == {
        "x": 0,
        "y": 0,
        "width": viewport["width"],
        "height": viewport["height"],
    }, f"Video did not occupy 100% zero-chrome viewport: {video_box}"

    # Session canvas uses deep Twilight Slate (#1E2433), never pitch-black.
    session_bg = page.evaluate("() => getComputedStyle(document.getElementById('session')).backgroundColor")
    assert session_bg == TWILIGHT_CANVAS_BG, (
        f"Expected Twilight Slate canvas {TWILIGHT_CANVAS_BG}, got {session_bg}"
    )

    # 36x36 floating Raydesk logo emblem at default (12, 12), menu closed, popovers hidden, perf bar OFF.
    expect(session).to_have_attribute("data-menu", "closed")
    expect(session).to_have_attribute("data-popover", "none")
    expect(session).to_have_attribute("data-perf", "hidden")
    expect(page.locator("#perf-bar")).to_be_hidden()

    fab = page.locator("#session-fab")
    expect(fab).to_be_visible()
    fab_box = fab.bounding_box()
    assert round(fab_box["width"]) == 36 and round(fab_box["height"]) == 36, (
        f"Expected 36x36 floating logo button, got {fab_box}"
    )
    assert abs(fab_box["x"] - 12) <= 1 and abs(fab_box["y"] - 12) <= 1, (
        f"Expected initial FAB at (12, 12), got {fab_box}"
    )
    assert_logo_image(page, "#session-fab .fab-logo", 28)


def check_menu_and_popovers(page):
    session = page.locator("#session")
    fab_box = page.locator("#session-fab").bounding_box()
    # Micro-movement <= 4px (3px jitter) still counts as a click and opens ONLY the 188px compact popup menu!
    cx = fab_box["x"] + fab_box["width"] / 2
    cy = fab_box["y"] + fab_box["height"] / 2
    page.mouse.move(cx, cy)
    page.mouse.down()
    page.mouse.move(cx + 3, cy)
    page.mouse.up()
    expect(session).to_have_attribute("data-menu", "open")
    expect(session).to_have_attribute("data-popover", "none")

    menu = page.locator("#session-menu")
    expect(menu).to_be_visible()
    menu_box = menu.bounding_box()
    assert menu_box["width"] <= 200 and abs(menu_box["width"] - 188) <= 2, (
        f"Expected compact 188px Parsec popup menu, got {menu_box}"
    )
    assert menu_box["height"] <= 270, f"Compact popup menu height bloated: {menu_box}"
    expect(page.locator("#popover-keys")).to_be_hidden()
    expect(page.locator("#popover-clipboard")).to_be_hidden()
    expect(page.locator("#popover-files")).to_be_hidden()

    # Disconnect row must be subtle crimson text/icon (transparent resting fill, not a solid red brick).
    end_bg = page.locator("#end").evaluate("el => getComputedStyle(el).backgroundColor")
    assert end_bg == "rgba(0, 0, 0, 0)", f"Disconnect menu item should have transparent resting bg, got {end_bg}"

    # Mutually exclusive on-demand floating feature popovers + stepped Escape dismissal.
    page.locator("#menu-keys").click()
    expect(page.locator("#popover-keys")).to_be_visible()
    expect(page.locator("#popover-clipboard")).to_be_hidden()
    expect(page.locator("#popover-files")).to_be_hidden()
    assert page.locator("#popover-keys").bounding_box()["width"] <= 224

    page.locator("#menu-clipboard").click()
    expect(page.locator("#popover-clipboard")).to_be_visible()
    expect(page.locator("#popover-keys")).to_be_hidden()
    expect(page.locator("#popover-files")).to_be_hidden()
    expect(page.locator("#clip-text")).to_be_hidden()
    page.locator("#toggle-manual-clip").click()
    expect(page.locator("#clip-text")).to_be_visible()
    page.locator("#toggle-manual-clip").click()
    expect(page.locator("#clip-text")).to_be_hidden()

    before_video = page.locator("#screen").bounding_box()
    page.locator("#menu-files").click()
    expect(page.locator("#popover-files")).to_be_visible()
    expect(page.locator("#popover-clipboard")).to_be_hidden()
    expect(page.locator("#inbox-empty")).to_be_visible()
    files_box = page.locator("#popover-files").bounding_box()
    assert files_box["width"] <= 264 and files_box["height"] <= 240, f"Files popover oversized: {files_box}"
    assert page.locator("#screen").bounding_box() == before_video, "Files popover must never squeeze video"

    # Stepped Escape: 1st Esc closes active feature popover only; 2nd Esc closes compact menu.
    page.keyboard.press("Escape")
    expect(session).to_have_attribute("data-popover", "none")
    expect(page.locator("#popover-files")).to_be_hidden()
    expect(menu).to_be_visible()
    page.keyboard.press("Escape")
    expect(session).to_have_attribute("data-menu", "closed")
    expect(menu).to_be_hidden()
    check_no_inline_styles(page)


def check_logo_drag(page):
    viewport = page.viewport_size
    session = page.locator("#session")
    fab = page.locator("#session-fab")
    menu = page.locator("#session-menu")
    # Free-form arbitrary (x, y) dragging (> 4px threshold):
    # Open menu first, drag to arbitrary center-right (820, 460) -> closes menu and does NOT toggle open on release!
    open_session_menu(page)
    dragged_center_right = drag_fab_to(page, 820, 460)
    expect(session).to_have_attribute("data-menu", "closed")
    assert abs(dragged_center_right["x"] - 820) <= 3 and abs(dragged_center_right["y"] - 460) <= 3, (
        f"FAB did not move freely to arbitrary (820, 460): {dragged_center_right}"
    )
    check_no_inline_styles(page)

    # Drag to bottom-left (28, 730) and verify free positioning.
    dragged_bl = drag_fab_to(page, 28, 730)
    assert abs(dragged_bl["x"] - 28) <= 3 and abs(dragged_bl["y"] - 730) <= 3, (
        f"FAB did not move freely to bottom-left (28, 730): {dragged_bl}"
    )

    # Drag past bottom-right corner -> clamps at 8px edge margin, flips toast side, flips menu & files popover inside viewport!
    dragged_br = drag_fab_to(page, viewport["width"] + 80, viewport["height"] + 80)
    assert abs(dragged_br["x"] - (viewport["width"] - 36 - 8)) <= 2, f"Right edge clamp failed: {dragged_br}"
    assert abs(dragged_br["y"] - (viewport["height"] - 36 - 8)) <= 2, f"Bottom edge clamp failed: {dragged_br}"
    expect(session).to_have_attribute("data-toast-side", "left")

    open_session_inbox(page)
    assert_inside_viewport(menu.bounding_box(), viewport, "bottom-right flipped menu")
    assert_inside_viewport(page.locator("#popover-files").bounding_box(), viewport, "bottom-right flipped files popover")
    check_no_inline_styles(page)
    close_session_menu(page)

    # Viewport resize clamping: shrink from 1280x800 to 800x600 while parked at bottom-right -> FAB re-clamps inside 8px!
    page.set_viewport_size({"width": 800, "height": 600})
    wait_for(lambda: fab.bounding_box()["x"] <= 800 - 36 - 8 + 1, timeout=3)
    assert_inside_viewport(fab.bounding_box(), {"width": 800, "height": 600}, "resized FAB")
    check_no_inline_styles(page)
    page.set_viewport_size(viewport)

    # Drag past top-left negative coords -> clamps cleanly to (8, 8).
    dragged_tl = drag_fab_to(page, -60, -60)
    assert abs(dragged_tl["x"] - 8) <= 2 and abs(dragged_tl["y"] - 8) <= 2, f"Top-left clamp failed: {dragged_tl}"
    check_no_inline_styles(page)


def check_performance_bar(page):
    session = page.locator("#session")
    # Toggle Parsec single-line top performance bar via Ctrl+Shift+M and menu inline switch.
    page.locator("#screen").focus()
    page.keyboard.press("Control+Shift+M")
    expect(session).to_have_attribute("data-perf", "visible")
    perf_bar = page.locator("#perf-bar")
    expect(perf_bar).to_be_visible()
    perf_box = perf_bar.bounding_box()
    assert perf_box["height"] <= 28, f"Perf bar height {perf_box['height']}px exceeded 28px"
    pointer_events = perf_bar.evaluate("el => getComputedStyle(el).pointerEvents")
    assert pointer_events == "none", f"Perf bar must be click-through, got pointer-events={pointer_events}"
    expect(page.locator("#perf-route")).to_contain_text("直连")
    expect(page.locator("#perf-res")).to_have_text("1280×800", timeout=5000)

    open_session_menu(page)
    expect(page.locator("#perf-switch")).to_have_attribute("aria-checked", "true")
    page.locator("#perf-switch").click()
    expect(perf_bar).to_be_hidden()
    page.locator("#perf-switch").click()
    expect(perf_bar).to_be_visible()
    close_session_menu(page)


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
    # Real X11 Special Keys delivered from on-demand Keys popover!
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
        page.locator("#popover-keys [data-combo='MetaLeft']").click()
        expect(menu).to_be_hidden()
        expect(page.locator("#popover-keys")).to_be_hidden()
        wait_for(lambda: 133 in collect_keys(), timeout=4)
        pressed_details.clear()

        open_session_popover(page, "keys")
        page.locator("#popover-keys [data-combo='ControlLeft,AltLeft,Delete']").click()
        wait_for(lambda: [37, 64, 119] == collect_keys()[:3], timeout=4)
    finally:
        x11.ungrab_keyboard(X.CurrentTime)
        x11.sync()
        x11.close()


def check_file_drop(page, work):
    session = page.locator("#session")
    # Direct drag-and-drop onto canvas uploads WITHOUT opening any menu or popover (corner micro-toast only).
    page.evaluate("""() => {
        const stage = document.getElementById('stage')
        const dt = new DataTransfer()
        dt.items.add(new File(['hello parsec'], 'drag-note.txt', {type: 'text/plain'}))
        stage.dispatchEvent(new DragEvent('dragenter', {bubbles: true, cancelable: true, dataTransfer: dt}))
    }""")
    expect(page.locator("#stage")).to_have_attribute("data-drop", "active")
    expect(page.locator("#drop-overlay")).to_be_visible()
    page.evaluate("""() => {
        const stage = document.getElementById('stage')
        const dt = new DataTransfer()
        dt.items.add(new File(['hello parsec'], 'drag-note.txt', {type: 'text/plain'}))
        stage.dispatchEvent(new DragEvent('drop', {bubbles: true, cancelable: true, dataTransfer: dt}))
    }""")
    assert page.locator("#stage").get_attribute("data-drop") is None
    wait_for(lambda: (work / "inbox" / "drag-note.txt").exists(), timeout=5)
    expect(session).to_have_attribute("data-menu", "closed")
    expect(session).to_have_attribute("data-popover", "none")
    expect(page.locator("#transfer-toast")).to_be_visible()
    expect(page.locator("#file-status")).to_have_text("已发送 drag-note.txt")
    check_no_inline_styles(page)

    # Opening Files & Inbox popover lists the uploaded file compactly and updates menu row counter.
    open_session_inbox(page)
    expect(page.get_by_role("button", name="下载 drag-note.txt", exact=True)).to_be_visible()
    expect(page.locator("#inbox-toggle-label")).to_have_text("文件与收件箱 (1)")
    check_no_inline_styles(page)


def verify_session(page, work):
    """Check the picture, floating logo, menu, shortcuts and file drop of a running control session."""
    check_resting_session(page)
    check_menu_and_popovers(page)
    check_logo_drag(page)
    check_performance_bar(page)
    check_shortcut_release(page)
    check_special_keys(page)
    check_file_drop(page, work)
