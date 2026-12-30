"""Verify Twilight Slate single theme, bespoke logo, free-form FAB drag, Parsec compact popup menu, and zero-inline CSP."""
from pathlib import Path
import subprocess as sp
import sys
import tempfile

from Xlib import X, display
from browser import (
    close_session_menu,
    expect,
    host,
    open_session_inbox,
    open_session_menu,
    open_session_popover,
    pixel,
    process,
    server,
    sync_playwright,
    verify_assets,
    wait_for,
)

TWILIGHT_APP_BG = "rgb(44, 52, 72)"
TWILIGHT_CANVAS_BG = "rgb(30, 36, 51)"


def check_no_inline_styles(page):
    styled = page.evaluate("() => document.querySelectorAll('[style]').length")
    assert styled == 0, f"Found {styled} elements with inline style attributes"


def check_no_horizontal_overflow(page, label):
    overflow = page.evaluate(
        "() => document.documentElement.scrollWidth - document.documentElement.clientWidth"
    )
    assert overflow <= 0, f"Horizontal overflow ({overflow}px) on {label}"


def body_bg(page):
    return page.evaluate("() => getComputedStyle(document.body).backgroundColor")


def assert_twilight_theme_only(page, surface_label):
    assert page.locator("html").get_attribute("data-theme") is None, (
        f"Single Twilight Slate theme must not set data-theme on {surface_label}"
    )
    assert page.locator(".theme-toggle, #theme-auth, #theme-rail").count() == 0, (
        f"Theme toggle controls must not exist on {surface_label}"
    )
    assert body_bg(page) == TWILIGHT_APP_BG, (
        f"Expected Twilight Slate bg {TWILIGHT_APP_BG} on {surface_label}, got {body_bg(page)}"
    )
    check_no_inline_styles(page)


def assert_logo_image(page, selector, expected_px):
    loc = page.locator(selector)
    expect(loc).to_be_visible()
    info = loc.evaluate(
        "img => ({src: img.getAttribute('src'), draggable: img.getAttribute('draggable'), complete: img.complete, nw: img.naturalWidth, nh: img.naturalHeight})"
    )
    assert info == {
        "src": "/logo.png",
        "draggable": "false",
        "complete": True,
        "nw": 128,
        "nh": 128,
    }, f"Unexpected logo image state for {selector}: {info}"
    box = loc.bounding_box()
    assert round(box["width"]) == expected_px and round(box["height"]) == expected_px, (
        f"Expected {expected_px}x{expected_px} logo for {selector}, got {box}"
    )


def assert_inside_viewport(box, viewport, label, margin=8):
    assert box["x"] >= margin - 1, f"{label} clipped left edge: {box} in {viewport}"
    assert box["y"] >= margin - 1, f"{label} clipped top edge: {box} in {viewport}"
    assert box["x"] + box["width"] <= viewport["width"] - margin + 1, (
        f"{label} clipped right edge: {box} in {viewport}"
    )
    assert box["y"] + box["height"] <= viewport["height"] - margin + 1, (
        f"{label} clipped bottom edge: {box} in {viewport}"
    )


def drag_fab_to(page, target_x, target_y, steps=6):
    fab = page.locator("#session-fab")
    before = fab.bounding_box()
    cx = before["x"] + before["width"] / 2
    cy = before["y"] + before["height"] / 2
    dx = target_x - before["x"]
    dy = target_y - before["y"]
    page.mouse.move(cx, cy)
    page.mouse.down()
    page.mouse.move(cx + dx, cy + dy, steps=steps)
    page.mouse.up()
    return fab.bounding_box()


def register_account(page, url, username, password="test-passphrase-long"):
    page.goto(url, wait_until="networkidle")
    page.get_by_role("button", name="注册账号", exact=True).click()
    page.get_by_label("用户名", exact=True).fill(username)
    page.get_by_label("密码", exact=True).fill(password)
    page.get_by_role("button", name="创建账号", exact=True).click()
    expect(page.get_by_role("heading", name="我的设备")).to_be_visible()


def verify_session_fab_menu_perf_and_toast(page, work):
    viewport = page.viewport_size
    session = page.locator("#session")
    video_box = page.locator("#screen").bounding_box()
    assert video_box == {
        "x": 0,
        "y": 0,
        "width": viewport["width"],
        "height": viewport["height"],
    }, f"Video did not occupy 100% zero-chrome viewport: {video_box}"

    # Zero legacy chrome, zero dock controls, zero embedded inbox toggles!
    assert page.locator(".toolbar").count() == 0, "Legacy permanent toolbar must not exist"
    assert page.locator("#tools").count() == 0, "Legacy big file drawer must not exist"
    assert page.locator("#dock-cycle").count() == 0, "Legacy dock-cycle button must be removed"
    assert page.locator("#inbox-toggle").count() == 0, "Legacy embedded inbox toggle must be removed"
    assert session.get_attribute("data-dock") is None, "Legacy data-dock attribute must be removed"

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


def verify_all_ux_flows(pw, work, url):
    browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
    warnings_and_errors = []
    allow_unauthorized = False

    def attach_guards(page):
        page.on("pageerror", lambda err: warnings_and_errors.append(f"pageerror: {err}"))

        def on_console(msg):
            if msg.type not in ("warning", "error"):
                return
            if allow_unauthorized and "401 (Unauthorized)" in msg.text:
                return
            warnings_and_errors.append(f"console.{msg.type}: {msg.text}")

        page.on("console", on_console)
        page.set_default_timeout(6000)

    try:
        # 1. Mobile Auth (360x740): Twilight Slate single theme, bespoke logo, zero overflow.
        mobile_ctx = browser.new_context(viewport={"width": 360, "height": 740})
        mobile_page = mobile_ctx.new_page()
        attach_guards(mobile_page)
        mobile_page.goto(url, wait_until="networkidle")
        assert mobile_page.locator(".auth-showcase").count() == 0
        assert mobile_page.locator("link[rel='icon']").get_attribute("href") == "/logo.png"
        assert_twilight_theme_only(mobile_page, "mobile auth")
        assert_logo_image(mobile_page, "#entry .brand-logo-lg", 44)
        auth_box = mobile_page.locator(".auth-card").bounding_box()
        assert auth_box["width"] <= 344, f"Mobile auth card width {auth_box['width']}px exceeded 344px"
        check_no_horizontal_overflow(mobile_page, "mobile auth")

        allow_unauthorized = True
        mobile_page.get_by_label("用户名", exact=True).fill("nobody")
        mobile_page.get_by_label("密码", exact=True).fill("wrong-passphrase-123")
        mobile_page.get_by_role("button", name="登录", exact=True).click()
        expect(mobile_page.locator("#auth-error")).to_have_text("用户名或密码不正确")
        allow_unauthorized = False
        check_no_horizontal_overflow(mobile_page, "mobile auth error")
        mobile_ctx.close()

        # 2. Desktop Auth + 2-Zone Twilight Slate Hub at 1280x800.
        owner_ctx = browser.new_context(
            viewport={"width": 1280, "height": 800},
            permissions=["clipboard-read", "clipboard-write"],
        )
        owner = owner_ctx.new_page()
        attach_guards(owner)
        owner.goto(url, wait_until="networkidle")
        assert owner.locator(".auth-showcase").count() == 0
        desktop_auth_box = owner.locator(".auth-card").bounding_box()
        assert 340 <= desktop_auth_box["width"] <= 380, (
            f"Expected centered 364px auth card, got {desktop_auth_box}"
        )
        assert_twilight_theme_only(owner, "desktop auth")
        assert_logo_image(owner, "#entry .brand-logo-lg", 44)

        register_account(owner, url, "alice")
        assert_twilight_theme_only(owner, "desktop hub")
        assert_logo_image(owner, ".rail .brand-logo-sm", 32)

        assert owner.locator("#inspector").count() == 0
        assert owner.locator(".workbench-statusbar").count() == 0
        assert owner.locator("select#org").count() == 0
        assert owner.locator("#org-list").count() == 0

        rail_box = owner.locator("aside.rail").bounding_box()
        assert rail_box["x"] == 0 and 52 <= rail_box["width"] <= 60, (
            f"Expected 56px icon rail anchored at x=0, got {rail_box}"
        )
        deck_box = owner.locator(".deck").bounding_box()
        assert deck_box["width"] >= 1210, f"Fluid deck must use full remaining width, got {deck_box}"
        expect(owner.locator("#empty")).to_be_visible()

        # Create a second organization via Organization Management workspace.
        owner.get_by_role("button", name="组织管理", exact=True).click()
        org_container_box = owner.locator("#team").bounding_box()
        assert org_container_box["width"] <= 824, f"Org workspace should be clean <=820px, got {org_container_box}"
        expect(owner.locator(".metric-chip")).to_have_count(3)

        owner.get_by_role("button", name="创建组织", exact=True).click()
        dialog = owner.get_by_role("dialog")
        dialog.get_by_label("组织名称", exact=True).fill("4K 渲染集群")
        dialog.get_by_role("button", name="创建", exact=True).click()
        expect(dialog).to_have_count(0)
        expect(owner.locator("#org-current-name")).to_have_text("4K 渲染集群")

        # Invite code modal: unclipped 43-char monospace well + 1-click copy.
        owner.get_by_role("button", name="邀请成员", exact=True).click()
        invite_input = owner.get_by_label("邀请码", exact=True)
        invite_code = invite_input.input_value()
        assert len(invite_code) >= 32
        assert not invite_input.evaluate("el => el.scrollWidth > el.clientWidth"), "Invite code clipped horizontally"
        owner.locator("#copy-code").click()
        expect(owner.locator("#copy-code-label")).to_have_text("已复制至剪贴板")
        owner.keyboard.press("Escape")

        # Enroll 3 devices (1 live + 2 offline) to verify 3-column 16:10 hero machine cards at 1280x800.
        owner.get_by_role("button", name="我的设备", exact=True).click()
        owner.locator("#pair").click()
        pair_input = owner.get_by_label("配对码", exact=True)
        code_live = pair_input.input_value()
        assert len(code_live) >= 32
        assert not pair_input.evaluate("el => el.scrollWidth > el.clientWidth"), "Pairing code clipped horizontally"
        owner.keyboard.press("Escape")

        for idx, host_name in enumerate(("Render-Node-02", "Archive Linux 备份机")):
            owner.locator("#pair").click()
            code_off = owner.get_by_label("配对码", exact=True).input_value()
            owner.keyboard.press("Escape")
            off_dir = work / f"offline_host_{idx}"
            off_dir.mkdir()
            app_cmd = [Path("target/debug/raydesk-host"), "--config", off_dir / "machine.json"]
            sp.run([*app_cmd, "pair", "--server", url, "--name", host_name], input=code_off + "\n", text=True, check=True)

        # Mobile member flow (360x740): 0 horizontal overflow across auth, org join, and populated cards.
        member_ctx = browser.new_context(viewport={"width": 360, "height": 740})
        member = member_ctx.new_page()
        attach_guards(member)
        register_account(member, url, "bobby")
        check_no_horizontal_overflow(member, "mobile hub empty")
        member.get_by_role("button", name="组织管理", exact=True).click()
        member.get_by_role("button", name="加入组织", exact=True).click()
        m_dialog = member.get_by_role("dialog")
        m_dialog.get_by_label("邀请码", exact=True).fill(invite_code)
        m_dialog.get_by_role("button", name="加入", exact=True).click()
        expect(m_dialog).to_have_count(0)
        expect(member.locator("#people")).to_be_hidden()
        expect(member.locator("#membership")).to_contain_text("4K 渲染集群")
        check_no_horizontal_overflow(member, "mobile member org view")

        # Owner org member row has single role pill and ghost remove button.
        owner.get_by_role("button", name="组织管理", exact=True).click()
        expect(owner.get_by_role("button", name="移除 bobby", exact=True)).to_be_visible(timeout=7000)
        bobby_row = owner.locator(".member-row").filter(has_text="bobby")
        expect(bobby_row.locator(".role-pill")).to_have_count(1)
        owner.get_by_role("button", name="我的设备", exact=True).click()

        with process(sys.executable, "tests/surface.py"), host(work, url, code_live, name="Studio Linux 工作站"):
            cards = owner.locator("article.machine")
            expect(cards).to_have_count(3, timeout=8000)
            live_card = cards.filter(has_text="Studio Linux 工作站")
            offline_cards = cards.filter(has_text="离线")
            expect(live_card).to_have_count(1, timeout=8000)
            expect(offline_cards).to_have_count(2)

            boxes = [cards.nth(i).bounding_box() for i in range(3)]
            distinct_cols = {round(b["x"]) for b in boxes}
            assert len(distinct_cols) == 3, f"Expected 3 hero card columns at 1280px, got {boxes}"
            expect(live_card.locator("svg.stage-art")).to_be_visible()
            for i in range(3):
                clipped = cards.nth(i).locator(".card-name").evaluate("el => el.scrollWidth > el.clientWidth")
                assert not clipped, f"Machine card #{i} name truncated unexpectedly"
            expect(offline_cards.first.get_by_role("button", name="离线", exact=True)).to_be_disabled()
            assert owner.locator(".enroll-tile").count() == 0

            resting_opacity = float(
                live_card.locator(".micro-action").first.evaluate("el => getComputedStyle(el).opacity")
            )
            assert resting_opacity == 0.0, f"Expected resting micro-action opacity 0, got {resting_opacity}"
            live_card.hover()
            wait_for(
                lambda: float(
                    live_card.locator(".micro-action").first.evaluate("el => getComputedStyle(el).opacity")
                ) >= 0.8,
                timeout=2,
            )

            # Rename live device via quiet micro-icon action.
            live_card.get_by_role("button", name="重命名 Studio Linux 工作站", exact=True).click()
            r_dialog = owner.get_by_role("dialog")
            r_dialog.get_by_label("设备名称", exact=True).fill("Studio-Node")
            r_dialog.get_by_role("button", name="保存", exact=True).click()
            expect(r_dialog).to_have_count(0)
            expect(owner.get_by_role("heading", name="Studio-Node")).to_be_visible()

            # Direct 1-click connect on hero card visual stage.
            owner.locator("article.machine").filter(has_text="Studio-Node").locator(".card-stage").click()
            pixel(owner, 2)
            open_session_menu(owner)
            owner.get_by_role("button", name="断开", exact=True).click()
            expect(owner.get_by_role("heading", name="我的设备")).to_be_visible()

            # Filter chips & search input + Enter quick connect.
            owner.locator("[data-filter='offline']").click()
            expect(owner.locator("article.machine:visible")).to_have_count(2)
            owner.locator("[data-filter='offline']").evaluate("el => el.blur()")
            owner.keyboard.press("Enter")
            expect(owner.locator("#session")).to_be_hidden()

            owner.locator("[data-filter='all']").click()
            owner.locator("#device-filter").fill("Studio-Node")
            expect(owner.locator("article.machine:visible")).to_have_count(1)
            owner.locator("#device-filter").fill("")

            # Toggle Grid <-> List mode cleanly.
            owner.locator("#view-list").click()
            expect(owner.locator("#devices")).to_have_attribute("data-view", "list")
            owner.locator("#view-grid").click()
            expect(owner.locator("#devices")).to_have_attribute("data-view", "grid")

            member.get_by_role("button", name="我的设备", exact=True).click()
            expect(member.locator("article.machine")).to_have_count(3, timeout=8000)
            check_no_horizontal_overflow(member, "mobile populated cards")

            # Switch org via unified Org Switcher Popover to empty default org, verify NO theme command in Ctrl+K,
            # and launch Studio-Node across orgs via Command Palette.
            owner.locator("#org-trigger").click()
            expect(owner.locator("#org-popover")).to_be_visible()
            owner.locator("#org-options button").first.click()
            expect(owner.locator("#empty")).to_be_visible()

            owner.keyboard.press("Control+k")
            palette = owner.locator("#palette")
            expect(palette).to_be_visible()
            owner.locator("#palette-input").fill("切换外观主题")
            expect(palette.locator(".palette-empty")).to_be_visible()

            owner.locator("#palette-input").fill("Studio-Node")
            active_item = palette.locator(".palette-row[data-active='true']")
            expect(active_item).to_contain_text("Studio-Node")
            expect(active_item).to_contain_text("4K 渲染集群")
            owner.keyboard.press("Enter")
            expect(palette).to_be_hidden()
            pixel(owner, 2)

            verify_session_fab_menu_perf_and_toast(owner, work)

            owner.get_by_role("button", name="断开", exact=True).click()
            expect(owner.get_by_role("heading", name="我的设备")).to_be_visible()

            # Forget all devices clears DOM cleanly.
            for target_name in ("Archive Linux 备份机", "Render-Node-02", "Studio-Node"):
                card = owner.locator("article.machine").filter(has_text=target_name)
                card.hover()
                card.get_by_role("button", name=f"忘记 {target_name}", exact=True).click()
                f_dialog = owner.get_by_role("dialog")
                f_dialog.get_by_role("button", name="忘记设备", exact=True).click()
                expect(f_dialog).to_have_count(0)
                expect(owner.get_by_text(target_name, exact=True)).to_have_count(0)
            expect(owner.locator("#empty")).to_be_visible()

        assert not warnings_and_errors, f"Browser emitted warnings/errors: {warnings_and_errors}"
        print("All Twilight Slate UX, bespoke logo, free-drag FAB, compact Parsec menu, and zero-inline CSP checks passed.")
    finally:
        browser.close()


def main():
    with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
        work = Path(tmp)
        with server(work) as url:
            verify_assets(url)
            verify_all_ux_flows(pw, work, url)


if __name__ == "__main__":
    main()
