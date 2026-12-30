"""Verify Obsidian Studio dark-first UX, 2-zone shell, 6-dock FAB, compact menu, perf bar, and strict zero-inline CSP."""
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
    pixel,
    process,
    server,
    sync_playwright,
    verify_assets,
    wait_for,
)

OBSIDIAN_DARK_BG = "rgb(13, 16, 24)"
CLOUD_SLATE_LIGHT_BG = "rgb(242, 244, 248)"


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


def assert_theme_toggle(page, surface_label):
    html = page.locator("html")
    expect(html).to_have_attribute("data-theme", "dark")
    assert body_bg(page) == OBSIDIAN_DARK_BG, (
        f"Expected Obsidian Dark default bg on {surface_label}, got {body_bg(page)}"
    )

    toggle = page.get_by_role("button", name="切换主题", exact=True)
    expect(toggle).to_be_visible()
    toggle.click()
    expect(html).to_have_attribute("data-theme", "light")
    assert body_bg(page) == CLOUD_SLATE_LIGHT_BG, (
        f"Expected Cloud Slate light bg on {surface_label}, got {body_bg(page)}"
    )
    check_no_inline_styles(page)

    toggle.click()
    expect(html).to_have_attribute("data-theme", "dark")
    assert body_bg(page) == OBSIDIAN_DARK_BG
    check_no_inline_styles(page)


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

    # Zero permanent toolbar and zero big file drawer!
    assert page.locator(".toolbar").count() == 0, "Legacy permanent toolbar must not exist"
    assert page.locator("#tools").count() == 0, "Legacy big file drawer must not exist"

    # Session overlays stay Obsidian Dark Glass even when app theme is Light!
    expect(page.locator("html")).to_have_attribute("data-theme", "light")
    session_bg = page.evaluate("() => getComputedStyle(document.getElementById('session')).backgroundColor")
    assert session_bg == "rgb(6, 8, 13)", f"Session canvas must stay obsidian dark, got {session_bg}"

    # 34x34 translucent floating Raydesk emblem button, default top-left, perf bar OFF by default.
    expect(session).to_have_attribute("data-dock", "top-left")
    expect(session).to_have_attribute("data-menu", "closed")
    expect(session).to_have_attribute("data-perf", "hidden")
    expect(page.locator("#perf-bar")).to_be_hidden()

    fab = page.locator("#session-fab")
    expect(fab).to_be_visible()
    fab_box = fab.bounding_box()
    assert round(fab_box["width"]) == 34 and round(fab_box["height"]) == 34, (
        f"Expected 34x34 floating Raydesk emblem button, got {fab_box}"
    )

    # Drag FAB across all 6 magnetic dock anchors with zero inline styles.
    targets = [
        ("top-center", viewport["width"] // 2, 24, lambda b: abs((b["x"] + b["width"] / 2) - viewport["width"] / 2) < 40 and b["y"] < 60),
        ("top-right", viewport["width"] - 24, 24, lambda b: b["x"] + b["width"] > viewport["width"] - 40 and b["y"] < 60),
        ("bottom-right", viewport["width"] - 24, viewport["height"] - 24, lambda b: b["x"] + b["width"] > viewport["width"] - 40 and b["y"] + b["height"] > viewport["height"] - 40),
        ("bottom-center", viewport["width"] // 2, viewport["height"] - 24, lambda b: abs((b["x"] + b["width"] / 2) - viewport["width"] / 2) < 40 and b["y"] + b["height"] > viewport["height"] - 40),
        ("bottom-left", 24, viewport["height"] - 24, lambda b: b["x"] < 40 and b["y"] + b["height"] > viewport["height"] - 40),
        ("top-left", 24, 24, lambda b: b["x"] < 40 and b["y"] < 60),
    ]
    for expected_dock, tx, ty, check_box in targets:
        box_before = fab.bounding_box()
        page.mouse.move(box_before["x"] + box_before["width"] / 2, box_before["y"] + box_before["height"] / 2)
        page.mouse.down()
        page.mouse.move(tx, ty, steps=5)
        page.mouse.up()
        expect(session).to_have_attribute("data-dock", expected_dock)
        box_after = fab.bounding_box()
        assert check_box(box_after), f"FAB box {box_after} did not snap to {expected_dock}"
        check_no_inline_styles(page)

    # Toggle Parsec single-line top performance bar via Ctrl+Shift+M.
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

    # Click FAB -> 256px hug-content dark-glass popover menu.
    open_session_menu(page)
    menu = page.locator("#session-menu")
    menu_box = menu.bounding_box()
    assert 248 <= round(menu_box["width"]) <= 264, f"Expected 256px session popover menu, got {menu_box}"
    menu_bg = menu.evaluate("el => getComputedStyle(el).backgroundColor")
    assert "14, 18, 28" in menu_bg, f"Session menu must stay Obsidian Dark Glass in light theme, got {menu_bg}"
    expect(page.locator("#perf-switch")).to_have_attribute("aria-checked", "true")

    # Toggle perf switch inside menu OFF then ON.
    page.locator("#perf-switch").click()
    expect(perf_bar).to_be_hidden()
    page.locator("#perf-switch").click()
    expect(perf_bar).to_be_visible()

    # Special Keys inside popover menu deliver real X11 events.
    close_session_menu(page)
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

        open_session_menu(page)
        menu.locator("[data-combo='MetaLeft']").click()
        expect(menu).to_be_hidden()
        wait_for(lambda: 133 in collect_keys(), timeout=4)
        pressed_details.clear()

        open_session_menu(page)
        menu.locator("[data-combo='ControlLeft,AltLeft,Delete']").click()
        wait_for(lambda: [37, 64, 119] == collect_keys()[:3], timeout=4)
    finally:
        x11.ungrab_keyboard(X.CurrentTime)
        x11.sync()
        x11.close()

    # Manual clipboard toggle reveals compact 2-line textarea inside menu.
    open_session_menu(page)
    expect(page.locator("#clip-text")).to_be_hidden()
    page.locator("#toggle-manual-clip").click()
    expect(page.locator("#clip-text")).to_be_visible()
    page.locator("#toggle-manual-clip").click()
    expect(page.locator("#clip-text")).to_be_hidden()

    # Hug-content inline inbox expands compactly without squeezing video.
    before = page.locator("#screen").bounding_box()
    open_session_inbox(page)
    expect(page.locator("#inbox-empty")).to_be_visible()
    inbox_box = page.locator(".menu-inbox-panel").bounding_box()
    assert inbox_box["height"] <= 140, f"Inline inbox must hug content, got height={inbox_box['height']}px"
    assert page.locator("#screen").bounding_box() == before, "Inline inbox must never squeeze video"

    # Drag-and-drop halo on canvas + corner micro-toast upload with native <progress> and zero inline styles.
    close_session_menu(page)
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
    expect(page.locator("#transfer-toast")).to_be_visible()
    expect(page.locator("#file-status")).to_have_text("已发送 drag-note.txt")
    check_no_inline_styles(page)

    # Confirm inline inbox lists the uploaded file compactly.
    open_session_inbox(page)
    expect(page.get_by_role("button", name="下载 drag-note.txt", exact=True)).to_be_visible()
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
        # 1. Mobile Auth (360x740): Obsidian dark default, zero showcase mockup, zero overflow.
        mobile_ctx = browser.new_context(viewport={"width": 360, "height": 740})
        mobile_page = mobile_ctx.new_page()
        attach_guards(mobile_page)
        mobile_page.goto(url, wait_until="networkidle")
        assert mobile_page.locator(".auth-showcase").count() == 0, "Fake mini-dashboard showcase must not exist"
        assert_theme_toggle(mobile_page, "mobile auth")
        auth_box = mobile_page.locator(".auth-card").bounding_box()
        assert auth_box["width"] <= 344, f"Mobile auth card width {auth_box['width']}px exceeded 344px"
        check_no_horizontal_overflow(mobile_page, "mobile auth")
        check_no_inline_styles(mobile_page)

        allow_unauthorized = True
        mobile_page.get_by_label("用户名", exact=True).fill("nobody")
        mobile_page.get_by_label("密码", exact=True).fill("wrong-passphrase-123")
        mobile_page.get_by_role("button", name="登录", exact=True).click()
        expect(mobile_page.locator("#auth-error")).to_have_text("用户名或密码不正确")
        allow_unauthorized = False
        check_no_horizontal_overflow(mobile_page, "mobile auth error")
        mobile_ctx.close()

        # 2. Desktop Auth + 2-Zone Obsidian Studio Hub at 1280x800.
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
            f"Expected centered 364px auth glass card, got {desktop_auth_box}"
        )
        assert_theme_toggle(owner, "desktop auth")

        register_account(owner, url, "alice")
        assert_theme_toggle(owner, "desktop hub")
        check_no_inline_styles(owner)

        # Verify 2-zone shell geometry: 56px dark icon rail, ZERO right ERP inspector, ZERO bottom statusbar, ZERO <select>.
        assert owner.locator("#inspector").count() == 0, "ERP right inspector must be removed"
        assert owner.locator(".workbench-statusbar").count() == 0, "Bottom ERP statusbar must be removed"
        assert owner.locator("select#org").count() == 0, "Duplicate <select id='org'> must be removed"
        assert owner.locator("#org-list").count() == 0, "Duplicate sidebar #org-list must be removed"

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

        # Enroll 3 devices (1 live + 2 offline) to verify 3-column 16:10 hero machine cards at 1280x800!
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

        # Verify owner org member row has single role pill and ghost remove button.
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

            # Verify 3 columns at 1280x800, atmospheric SVG art, untruncated machine names, unified 离线 CTA.
            boxes = [cards.nth(i).bounding_box() for i in range(3)]
            distinct_cols = {round(b["x"]) for b in boxes}
            assert len(distinct_cols) == 3, f"Expected 3 hero card columns at 1280px, got {boxes}"
            expect(live_card.locator("svg.stage-art")).to_be_visible()
            for i in range(3):
                clipped = cards.nth(i).locator(".card-name").evaluate("el => el.scrollWidth > el.clientWidth")
                assert not clipped, f"Machine card #{i} name truncated unexpectedly"
            expect(offline_cards.first.get_by_role("button", name="离线", exact=True)).to_be_disabled()
            assert owner.locator(".enroll-tile").count() == 0, "Obsolete enroll tile must be removed"

            # Hover-only micro-actions stay calm (opacity 0) at rest and appear on card hover.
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

            # Direct 1-click connect on hero card visual stage!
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

            # Switch org via unified Org Switcher Popover to empty default org, then switch theme to Light
            # via Ctrl+K palette, and launch Studio-Node across orgs via Command Palette!
            owner.locator("#org-trigger").click()
            expect(owner.locator("#org-popover")).to_be_visible()
            owner.locator("#org-options button").first.click()
            expect(owner.locator("#empty")).to_be_visible()

            owner.keyboard.press("Control+k")
            palette = owner.locator("#palette")
            expect(palette).to_be_visible()
            owner.locator("#palette-input").fill("切换外观主题")
            owner.keyboard.press("Enter")
            expect(palette).to_be_hidden()
            expect(owner.locator("html")).to_have_attribute("data-theme", "light")

            owner.locator("#open-palette").click()
            expect(palette).to_be_visible()
            owner.locator("#palette-input").fill("Studio-Node")
            active_item = palette.locator(".palette-row[data-active='true']")
            expect(active_item).to_contain_text("Studio-Node")
            expect(active_item).to_contain_text("4K 渲染集群")
            owner.keyboard.press("Enter")
            expect(palette).to_be_hidden()
            pixel(owner, 2)

            # Verify Active Session FAB, 6-dock snapping, 256px menu, Perf Bar, Special Keys, Inbox, Drag-Drop Toast, Dark Glass lock!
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
        print("All Obsidian Studio UX, 6-dock FAB, compact menu, perf bar, and zero-inline CSP checks passed.")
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
