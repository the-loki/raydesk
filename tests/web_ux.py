"""Verify browser Porcelain Light default theme, Parsec micro-scale geometry, command palette, magnetic HUD, and strict CSP."""
from pathlib import Path
import sys
import tempfile

from Xlib import X, display
from browser import (
    expect,
    host,
    pair_host,
    pixel,
    process,
    server,
    sync_playwright,
    verify_assets,
    wait_for,
)

PORCELAIN_LIGHT_BG = "rgb(245, 246, 248)"
GRAPHITE_DARK_BG = "rgb(18, 19, 22)"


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
    expect(html).to_have_attribute("data-theme", "light")
    assert body_bg(page) == PORCELAIN_LIGHT_BG, (
        f"Expected Porcelain Light bg on {surface_label}, got {body_bg(page)}"
    )

    toggle = page.get_by_role("button", name="切换主题", exact=True)
    expect(toggle).to_be_visible()
    toggle.click()
    expect(html).to_have_attribute("data-theme", "dark")
    assert body_bg(page) == GRAPHITE_DARK_BG, (
        f"Expected Graphite Dark bg on {surface_label}, got {body_bg(page)}"
    )
    check_no_inline_styles(page)

    toggle.click()
    expect(html).to_have_attribute("data-theme", "light")
    assert body_bg(page) == PORCELAIN_LIGHT_BG
    check_no_inline_styles(page)


def register_account(page, url, username, password="test-passphrase-long"):
    page.goto(url, wait_until="networkidle")
    page.get_by_role("button", name="注册账号", exact=True).click()
    page.get_by_label("用户名", exact=True).fill(username)
    page.get_by_label("密码", exact=True).fill(password)
    page.get_by_role("button", name="创建账号", exact=True).click()
    expect(page.get_by_role("heading", name="我的设备")).to_be_visible()


def verify_session_hud_and_tools(page):
    # Full-viewport zero-chrome video canvas.
    viewport = page.viewport_size
    video_box = page.locator("#screen").bounding_box()
    assert video_box == {
        "x": 0,
        "y": 0,
        "width": viewport["width"],
        "height": viewport["height"],
    }, f"Video did not occupy 100% zero-chrome viewport: {video_box}"

    toolbar = page.locator(".toolbar")
    expect(toolbar).to_have_attribute("data-dock", "top-center")
    hud_expanded_box = toolbar.bounding_box()
    assert hud_expanded_box["height"] <= 30, (
        f"Session HUD height {hud_expanded_box['height']}px exceeds 30px micro-jewel budget"
    )

    # Theme toggle inside active session HUD capsule.
    expect(page.locator("html")).to_have_attribute("data-theme", "light")
    page.get_by_role("button", name="切换主题", exact=True).click()
    expect(page.locator("html")).to_have_attribute("data-theme", "dark")
    page.get_by_role("button", name="切换主题", exact=True).click()
    expect(page.locator("html")).to_have_attribute("data-theme", "light")
    check_no_inline_styles(page)

    # 4-Quadrant magnetic drag-and-snap via .hud-grip with zero inline styles.
    targets = [
        ("top-left", 80, 28, lambda b: b["x"] < 60 and b["y"] < 60),
        (
            "top-right",
            viewport["width"] - 80,
            28,
            lambda b: b["x"] + b["width"] > viewport["width"] - 60 and b["y"] < 60,
        ),
        (
            "bottom-center",
            viewport["width"] // 2,
            viewport["height"] - 28,
            lambda b: b["y"] + b["height"] > viewport["height"] - 60,
        ),
        (
            "top-center",
            viewport["width"] // 2,
            28,
            lambda b: abs((b["x"] + b["width"] / 2) - viewport["width"] / 2) < 40 and b["y"] < 60,
        ),
    ]
    for expected_dock, tx, ty, check_box in targets:
        grip_box = page.locator("#hud-grip").bounding_box()
        page.mouse.move(
            grip_box["x"] + grip_box["width"] / 2,
            grip_box["y"] + grip_box["height"] / 2,
        )
        page.mouse.down()
        page.mouse.move(tx, ty, steps=5)
        page.mouse.up()
        expect(toolbar).to_have_attribute("data-dock", expected_dock)
        box = toolbar.bounding_box()
        assert check_box(box), f"HUD bounding box {box} did not snap to {expected_dock}"
        assert box["height"] <= 30, f"HUD height {box['height']}px exceeded 30px"
        check_no_inline_styles(page)

    # Windowed auto-compact after idle and hover expand.
    page.mouse.move(viewport["width"] // 2, viewport["height"] // 2)
    expect(toolbar).to_have_attribute("data-hud-state", "compact", timeout=6000)
    hud_box = toolbar.bounding_box()
    assert hud_box["height"] <= 28, f"Compact HUD height {hud_box['height']}px exceeded 28px"
    page.mouse.move(hud_box["x"] + hud_box["width"] / 2, hud_box["y"] + hud_box["height"] / 2)
    expect(toolbar).to_have_attribute("data-hud-state", "expanded", timeout=2000)

    # Live telemetry popover card (petite <= 244px width).
    page.locator("#telemetry-btn").click()
    diag = page.locator("#diagnostics-popover")
    expect(diag).to_be_visible()
    diag_box = diag.bounding_box()
    assert diag_box["width"] <= 244, f"Telemetry popover width {diag_box['width']}px exceeded 244px"
    expect(page.locator("#diag-route-badge")).to_contain_text("直连")
    expect(page.locator("#diag-res")).to_have_text("1280 × 800", timeout=5000)
    page.locator("#telemetry-btn").click()
    expect(diag).to_be_hidden()

    # Special Keys popover (petite <= 176px width): verify real X11 delivery of Super_L (133) and Ctrl+Alt+Del (37, 64, 119).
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

        page.get_by_role("button", name="按键", exact=True).click()
        keys_menu = page.locator("#keys-popover")
        expect(keys_menu).to_be_visible()
        keys_box = keys_menu.bounding_box()
        assert keys_box["width"] <= 176, f"Special keys popover width {keys_box['width']}px exceeded 176px"
        keys_menu.locator("[data-combo='MetaLeft']").click()
        expect(keys_menu).to_be_hidden()

        wait_for(lambda: 133 in collect_keys(), timeout=4)
        pressed_details.clear()

        page.get_by_role("button", name="按键", exact=True).click()
        keys_menu.locator("[data-combo='ControlLeft,AltLeft,Delete']").click()
        wait_for(lambda: [37, 64, 119] == collect_keys()[:3], timeout=4)
    finally:
        x11.ungrab_keyboard(X.CurrentTime)
        x11.sync()
        x11.close()

    # Non-squeezing right floating drawer (petite <= 284px width, segmented tabs + full-canvas drag highlight).
    before = page.locator("#screen").bounding_box()
    page.get_by_role("button", name="文件", exact=True).click()
    drawer = page.locator("#tools")
    expect(drawer).to_be_visible()
    drawer_box = drawer.bounding_box()
    assert drawer_box["width"] <= 284, f"Floating drawer width {drawer_box['width']}px exceeded 284px"
    drawer_text = drawer.inner_text()
    for banned in ("最高 8 GiB", "将文件拖到远端画面中", "聚焦画面按"):
        assert banned not in drawer_text, f"Verbose prose {banned!r} remained in floating drawer"
    expect(page.locator("#tab-files")).to_have_attribute("aria-selected", "true")
    after = page.locator("#screen").bounding_box()
    assert after == before, f"Floating drawer squeezed video from {before} to {after}"

    page.locator("#tab-clip").click()
    expect(page.locator("#clip-tools")).to_be_visible()
    expect(page.locator("#file-tools")).to_be_hidden()
    page.locator("#tab-files").click()
    expect(page.locator("#file-tools")).to_be_visible()

    # Full-canvas dragenter / dragleave highlight via data-drop="active".
    page.evaluate("""() => {
        const stage = document.getElementById('stage')
        const dt = new DataTransfer()
        dt.items.add(new File(['hello'], 'drag.txt', {type: 'text/plain'}))
        stage.dispatchEvent(new DragEvent('dragenter', {bubbles: true, cancelable: true, dataTransfer: dt}))
    }""")
    expect(page.locator("#stage")).to_have_attribute("data-drop", "active")
    page.evaluate("""() => {
        const stage = document.getElementById('stage')
        stage.dispatchEvent(new DragEvent('dragleave', {bubbles: true, cancelable: true}))
    }""")
    assert page.locator("#stage").get_attribute("data-drop") is None

    page.get_by_role("button", name="关闭工具面板", exact=True).click()
    expect(drawer).to_be_hidden()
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
        mobile_ctx = browser.new_context(viewport={"width": 360, "height": 740})
        mobile_page = mobile_ctx.new_page()
        attach_guards(mobile_page)
        mobile_page.goto(url, wait_until="networkidle")
        assert_theme_toggle(mobile_page, "mobile auth")
        auth_text = mobile_page.locator("body").inner_text()
        for banned in ("DTLS-SRTP", "支持跨组织账号", "输入账号密码", "连接并操作"):
            assert banned not in auth_text, f"Verbose prose {banned!r} remained on Auth card"
        auth_box = mobile_page.locator(".auth-card").bounding_box()
        assert auth_box["width"] <= 332, f"Auth card width {auth_box['width']}px exceeded 332px"
        submit_box = mobile_page.locator("#submit").bounding_box()
        assert submit_box["height"] <= 32, f"Auth submit height {submit_box['height']}px exceeded 32px"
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

        owner_ctx = browser.new_context(
            viewport={"width": 1280, "height": 800},
            permissions=["clipboard-read", "clipboard-write"],
        )
        owner = owner_ctx.new_page()
        attach_guards(owner)
        register_account(owner, url, "alice")
        assert_theme_toggle(owner, "desktop hub")
        hub_text = owner.locator("body").inner_text()
        for banned in ("撤权", "已登记的被控机离线后", "单会话保护"):
            assert banned not in hub_text, f"Verbose prose {banned!r} remained on Control Hub"
        check_no_inline_styles(owner)

        # Parsec petite geometry checks on desktop hub.
        rail_box = owner.locator("aside.rail").bounding_box()
        assert rail_box["width"] <= 60, f"Icon rail width {rail_box['width']}px exceeded 60px"
        col_box = owner.locator(".hub-column").bounding_box()
        assert col_box["width"] <= 720, f"Workspace column width {col_box['width']}px exceeded 720px"
        assert owner.locator(".kpi-card").count() == 0, "Oversized KPI boxes must be deleted"
        org_box = owner.locator("#org").bounding_box()
        assert org_box["height"] <= 26, f"Org switcher pill height {org_box['height']}px exceeded 26px"
        pair_box = owner.locator("#pair").bounding_box()
        assert pair_box["height"] <= 28, f"Pair button height {pair_box['height']}px exceeded 28px"

        # Create a second organization and invite bobby as a regular member.
        owner.get_by_role("button", name="组织管理", exact=True).click()
        owner.get_by_role("button", name="创建组织", exact=True).click()
        dialog = owner.get_by_role("dialog")
        dialog_box = dialog.bounding_box()
        assert dialog_box["width"] <= 372, f"Modal width {dialog_box['width']}px exceeded 372px"
        dialog.get_by_label("组织名称", exact=True).fill("渲染集群")
        dialog.get_by_role("button", name="创建", exact=True).click()
        expect(dialog).to_have_count(0)
        expect(owner.get_by_role("heading", name="渲染集群")).to_be_visible()

        owner.get_by_role("button", name="邀请成员", exact=True).click()
        invite_code = owner.get_by_label("邀请码", exact=True).input_value()
        assert len(invite_code) >= 32
        assert owner.locator("#cli-hint").count() == 0, "Verbose CLI tutorial box must be removed"
        owner.keyboard.press("Escape")

        # Enroll two devices in 渲染集群 and confirm zero-prose pairing modal.
        owner.get_by_role("button", name="我的设备", exact=True).click()
        owner.locator("#pair").click()
        code_live = owner.get_by_label("配对码", exact=True).input_value()
        assert len(code_live) >= 32
        code_clipped = owner.locator("#pair-code").evaluate("el => el.scrollWidth > el.clientWidth")
        assert not code_clipped, "Pairing code input clipped horizontally inside petite modal"
        owner.keyboard.press("Escape")

        owner.locator("#pair").click()
        code_offline = owner.get_by_label("配对码", exact=True).input_value()
        owner.keyboard.press("Escape")

        offline_dir = work / "offline_host"
        offline_dir.mkdir()
        pair_host(offline_dir, url, code_offline)

        member_ctx = browser.new_context(viewport={"width": 360, "height": 740})
        member = member_ctx.new_page()
        attach_guards(member)
        register_account(member, url, "bobby")
        mobile_rail_box = member.locator("aside.rail").bounding_box()
        assert mobile_rail_box["height"] <= 46, (
            f"Mobile top bar height {mobile_rail_box['height']}px exceeded 46px"
        )
        check_no_horizontal_overflow(member, "mobile hub empty")
        member.get_by_role("button", name="组织管理", exact=True).click()
        member.get_by_role("button", name="加入组织", exact=True).click()
        m_dialog = member.get_by_role("dialog")
        m_dialog.get_by_label("邀请码", exact=True).fill(invite_code)
        m_dialog.get_by_role("button", name="加入", exact=True).click()
        expect(m_dialog).to_have_count(0)

        expect(member.locator("#people")).to_be_hidden()
        expect(member.locator("#membership")).to_contain_text("渲染集群")
        check_no_horizontal_overflow(member, "mobile member org view")

        with process(sys.executable, "tests/surface.py"), host(work, url, code_live):
            cards = owner.locator("article.machine")
            expect(cards).to_have_count(2, timeout=8000)
            live_card = cards.filter(has_text="在线 · 空闲")
            offline_card = cards.filter(has_text="离线")
            expect(live_card).to_have_count(1, timeout=8000)
            expect(offline_card).to_have_count(1)

            row_box = live_card.bounding_box()
            assert row_box["height"] <= 48, (
                f"Machine row height {row_box['height']}px exceeded 48px Parsec row budget"
            )

            expect(live_card.locator(".device-id")).to_contain_text("#")
            expect(live_card.get_by_role("button", name="连接", exact=True)).to_be_enabled()
            expect(offline_card.get_by_role("button", name="连接", exact=True)).to_be_disabled()

            # Rename the live device to "Studio-Node" for distinct cross-org fuzzy search.
            live_card.get_by_role("button", name="重命名 Studio Linux", exact=True).click()
            r_dialog = owner.get_by_role("dialog")
            r_dialog.get_by_label("设备名称", exact=True).fill("Studio-Node")
            r_dialog.get_by_role("button", name="保存", exact=True).click()
            expect(r_dialog).to_have_count(0)
            expect(owner.get_by_role("heading", name="Studio-Node")).to_be_visible()

            member.get_by_role("button", name="我的设备", exact=True).click()
            expect(member.locator("article.machine")).to_have_count(2, timeout=8000)
            check_no_horizontal_overflow(member, "mobile populated device list")

            # Second controller occupies Studio-Node -> owner sees live "控制会话占用中".
            member_desktop = browser.new_context(viewport={"width": 1024, "height": 720})
            peer = member_desktop.new_page()
            attach_guards(peer)
            peer.goto(url, wait_until="networkidle")
            peer.get_by_label("用户名", exact=True).fill("bobby")
            peer.get_by_label("密码", exact=True).fill("test-passphrase-long")
            peer.get_by_role("button", name="登录", exact=True).click()
            peer.locator("#org").select_option(label="渲染集群")
            peer_connect = (
                peer.locator("article.machine")
                .filter(has_text="在线 · 空闲")
                .get_by_role("button", name="连接", exact=True)
            )
            expect(peer_connect).to_be_enabled(timeout=8000)
            peer_connect.click()
            pixel(peer, 2)

            busy_card = owner.locator("article.machine").filter(has_text="控制会话占用中")
            expect(busy_card).to_have_count(1, timeout=6000)
            expect(busy_card.get_by_role("button", name="连接", exact=True)).to_be_disabled()
            expect(owner.locator("#stat-busy")).to_have_text("1")
            expect(owner.locator("#stat-offline")).to_have_text("1")

            peer.get_by_role("button", name="断开", exact=True).click()
            member_desktop.close()
            expect(owner.locator("article.machine").filter(has_text="在线 · 空闲")).to_have_count(
                1, timeout=6000
            )

            # Switch owner back to default empty org via sleek #org pill, toggle theme via Ctrl+K palette,
            # then fuzzy-search "Studio-Node" across organizations and connect directly with Enter!
            owner.locator("#org").select_option(index=0)
            expect(owner.locator("#empty")).to_be_visible()

            owner.keyboard.press("Control+k")
            palette = owner.locator("#palette")
            expect(palette).to_be_visible()
            pal_box = palette.bounding_box()
            assert pal_box["width"] <= 432, f"Palette width {pal_box['width']}px exceeded 432px"
            owner.locator("#palette-input").fill("切换浅色 / 深色主题")
            owner.keyboard.press("Enter")
            expect(palette).to_be_hidden()
            expect(owner.locator("html")).to_have_attribute("data-theme", "dark")

            owner.keyboard.press("Control+k")
            expect(palette).to_be_visible()
            owner.locator("#palette-input").fill("切换浅色 / 深色主题")
            owner.keyboard.press("Enter")
            expect(owner.locator("html")).to_have_attribute("data-theme", "light")

            owner.locator("#open-palette").click()
            expect(palette).to_be_visible()
            owner.locator("#palette-input").fill("Studio-Node")
            active_item = palette.locator(".palette-item[data-active='true']")
            expect(active_item).to_contain_text("Studio-Node")
            expect(active_item).to_contain_text("渲染集群")
            owner.keyboard.press("Enter")
            expect(palette).to_be_hidden()
            pixel(owner, 2)

            # Exercise full active session HUD, magnetic 4-quadrant snap, telemetry, special keys, and drawer.
            verify_session_hud_and_tools(owner)

            owner.get_by_role("button", name="断开", exact=True).click()
            expect(owner.get_by_role("heading", name="我的设备")).to_be_visible()

        assert not warnings_and_errors, f"Browser emitted warnings/errors: {warnings_and_errors}"
        print("All Parsec micro-precision, Porcelain Light / Graphite Dark theme, HUD, and CSP checks passed.")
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
