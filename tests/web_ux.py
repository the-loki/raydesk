"""Verify full-viewport three-zone desktop workbench, split studio auth, theme toggle, command palette, HUD, and strict CSP."""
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

    expect(page.locator("html")).to_have_attribute("data-theme", "light")
    page.get_by_role("button", name="切换主题", exact=True).click()
    expect(page.locator("html")).to_have_attribute("data-theme", "dark")
    page.get_by_role("button", name="切换主题", exact=True).click()
    expect(page.locator("html")).to_have_attribute("data-theme", "light")
    check_no_inline_styles(page)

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

    page.mouse.move(viewport["width"] // 2, viewport["height"] // 2)
    expect(toolbar).to_have_attribute("data-hud-state", "compact", timeout=6000)
    hud_box = toolbar.bounding_box()
    assert hud_box["height"] <= 28, f"Compact HUD height {hud_box['height']}px exceeded 28px"
    page.mouse.move(hud_box["x"] + hud_box["width"] / 2, hud_box["y"] + hud_box["height"] / 2)
    expect(toolbar).to_have_attribute("data-hud-state", "expanded", timeout=2000)

    page.locator("#telemetry-btn").click()
    diag = page.locator("#diagnostics-popover")
    expect(diag).to_be_visible()
    diag_box = diag.bounding_box()
    assert diag_box["width"] <= 244, f"Telemetry popover width {diag_box['width']}px exceeded 244px"
    expect(page.locator("#diag-route-badge")).to_contain_text("直连")
    expect(page.locator("#diag-res")).to_have_text("1280 × 800", timeout=5000)
    page.locator("#telemetry-btn").click()
    expect(diag).to_be_hidden()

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
        # 1. Mobile Auth: single-column collapse (<760px), zero horizontal overflow.
        mobile_ctx = browser.new_context(viewport={"width": 360, "height": 740})
        mobile_page = mobile_ctx.new_page()
        attach_guards(mobile_page)
        mobile_page.goto(url, wait_until="networkidle")
        assert_theme_toggle(mobile_page, "mobile auth")
        auth_text = mobile_page.locator("body").inner_text()
        for banned in ("DTLS-SRTP", "支持跨组织账号", "输入账号密码", "连接并操作"):
            assert banned not in auth_text, f"Verbose prose {banned!r} remained on Auth card"
        expect(mobile_page.locator(".auth-showcase")).to_be_hidden()
        auth_box = mobile_page.locator(".auth-card").bounding_box()
        assert auth_box["width"] <= 340, f"Mobile auth card width {auth_box['width']}px exceeded 340px"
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

        # 2. Desktop Split Studio Auth + Full-Viewport 3-Zone Desktop Workbench at 1440x900.
        owner_ctx = browser.new_context(
            viewport={"width": 1440, "height": 900},
            permissions=["clipboard-read", "clipboard-write"],
        )
        owner = owner_ctx.new_page()
        attach_guards(owner)
        owner.goto(url, wait_until="networkidle")
        expect(owner.locator(".auth-showcase")).to_be_visible()
        desktop_auth_box = owner.locator(".auth-card").bounding_box()
        assert 700 <= desktop_auth_box["width"] <= 780, (
            f"Expected Split Studio Auth window width 700..780px at 1440x900, got {desktop_auth_box}"
        )
        assert 400 <= desktop_auth_box["height"] <= 480, (
            f"Expected Split Studio Auth window height 400..480px, got {desktop_auth_box}"
        )
        desktop_auth_text = owner.locator("body").inner_text()
        for banned in ("DTLS-SRTP", "支持跨组织账号", "输入账号密码", "连接并操作"):
            assert banned not in desktop_auth_text, f"Verbose prose {banned!r} on desktop Auth"
        assert_theme_toggle(owner, "desktop split auth")

        register_account(owner, url, "alice")
        assert_theme_toggle(owner, "desktop 3-zone workbench")
        hub_text = owner.locator("body").inner_text()
        for banned in ("撤权", "已登记的被控机离线后", "单会话保护"):
            assert banned not in hub_text, f"Verbose prose {banned!r} remained on Workbench"
        check_no_inline_styles(owner)

        # Verify edge-to-edge 3-zone spatial utilization at 1440x900 (ZERO side gaps!).
        desk_box = owner.locator("main#desk").bounding_box()
        assert desk_box["x"] == 0 and round(desk_box["x"] + desk_box["width"]) == 1440, (
            f"main#desk must span 0..1440px edge-to-edge, got {desk_box}"
        )
        assert round(desk_box["height"]) == 900, f"main#desk must fill 900px height, got {desk_box}"

        rail_box = owner.locator("aside.rail").bounding_box()
        assert rail_box["x"] == 0 and 180 <= rail_box["width"] <= 210, (
            f"Left workspace sidebar must be 180..210px anchored at x=0, got {rail_box}"
        )

        workbench_box = owner.locator(".workbench").bounding_box()
        assert workbench_box["width"] >= 940, (
            f"Center workbench must NOT have a 680px cap (expected >=940px at 1440px, got {workbench_box})"
        )

        inspector_box = owner.locator("aside#inspector").bounding_box()
        assert 250 <= inspector_box["width"] <= 285, (
            f"Right inspector width must be 250..285px, got {inspector_box}"
        )
        assert round(inspector_box["x"] + inspector_box["width"]) == 1440, (
            f"Right inspector must hug right viewport edge 1440px, got {inspector_box}"
        )

        # Petite micro-precision control heights preserved.
        org_box = owner.locator("#org").bounding_box()
        assert org_box["height"] <= 30, f"Org selector height {org_box['height']}px exceeded 30px"
        pair_box = owner.locator("#pair").bounding_box()
        assert pair_box["height"] <= 28, f"Pair button height {pair_box['height']}px exceeded 28px"
        toolbar_box = owner.locator(".workbench-toolbar").bounding_box()
        assert toolbar_box["height"] <= 44, f"Toolbar height {toolbar_box['height']}px exceeded 44px"
        statusbar_box = owner.locator(".workbench-statusbar").bounding_box()
        assert statusbar_box["height"] <= 30, f"Status strip height {statusbar_box['height']}px exceeded 30px"

        # Empty-state inspector shows compact 3-step setup checklist.
        expect(owner.locator("#inspector-empty")).to_be_visible()

        # Create a second organization and invite bobby as a regular member.
        owner.get_by_role("button", name="组织管理", exact=True).click()
        expect(owner.locator("#inspector-org")).to_be_visible()
        owner.get_by_role("button", name="创建组织", exact=True).click()
        dialog = owner.get_by_role("dialog")
        dialog_box = dialog.bounding_box()
        assert dialog_box["width"] <= 372, f"Modal width {dialog_box['width']}px exceeded 372px"
        dialog.get_by_label("组织名称", exact=True).fill("渲染集群")
        dialog.get_by_role("button", name="创建", exact=True).click()
        expect(dialog).to_have_count(0)
        expect(owner.get_by_role("heading", name="渲染集群")).to_be_visible()
        expect(owner.locator(".org-nav-row")).to_have_count(2)

        # Full-width Organization table sheet in center workbench.
        members_card_box = owner.locator("#members-card").bounding_box()
        assert members_card_box["width"] >= 900, (
            f"Organization members table must fill center column (>=900px), got {members_card_box}"
        )

        owner.get_by_role("button", name="邀请成员", exact=True).click()
        invite_code = owner.get_by_label("邀请码", exact=True).input_value()
        assert len(invite_code) >= 32
        owner.keyboard.press("Escape")

        # Enroll 3 devices in 渲染集群 (1 live + 2 offline) to verify >=3 columns miniature screen tiles grid!
        owner.get_by_role("button", name="我的设备", exact=True).click()
        owner.locator("#pair").click()
        code_live = owner.get_by_label("配对码", exact=True).input_value()
        assert len(code_live) >= 32
        code_clipped = owner.locator("#pair-code").evaluate("el => el.scrollWidth > el.clientWidth")
        assert not code_clipped, "Pairing code input clipped horizontally inside petite modal"
        owner.keyboard.press("Escape")

        for idx, host_name in enumerate(("Render-Node-02", "Build-Server-03")):
            owner.locator("#pair").click()
            code_off = owner.get_by_label("配对码", exact=True).input_value()
            owner.keyboard.press("Escape")
            off_dir = work / f"offline_host_{idx}"
            off_dir.mkdir()
            app_cmd = [Path("target/debug/raydesk-host"), "--config", off_dir / "machine.json"]
            import subprocess as sp
            sp.run([*app_cmd, "pair", "--server", url, "--name", host_name], input=code_off + "\n", text=True, check=True)

        # Mobile member flow (<760px stacked single-column shell, 0 horizontal overflow).
        member_ctx = browser.new_context(viewport={"width": 360, "height": 740})
        member = member_ctx.new_page()
        attach_guards(member)
        register_account(member, url, "bobby")
        expect(member.locator("aside#inspector")).to_be_hidden()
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
            expect(cards).to_have_count(3, timeout=8000)
            live_card = cards.filter(has_text="在线 · 空闲")
            offline_cards = cards.filter(has_text="离线")
            expect(live_card).to_have_count(1, timeout=8000)
            expect(offline_cards).to_have_count(2)

            # Verify default "grid" view renders multi-column computer tiles (>= 3 columns at 1440px).
            expect(owner.locator("#devices")).to_have_attribute("data-view", "grid")
            boxes = [cards.nth(i).bounding_box() for i in range(3)]
            distinct_cols = {round(b["x"]) for b in boxes}
            assert len(distinct_cols) >= 3, (
                f"Expected >=3 tile columns at 1440x900 in grid mode, got boxes={boxes}"
            )
            screen_box = live_card.locator(".machine-screen").bounding_box()
            assert 88 <= screen_box["height"] <= 104, (
                f"Expected 96px miniature screen preview on computer tile, got {screen_box}"
            )
            bar_box = live_card.locator(".machine-bar").bounding_box()
            assert bar_box["height"] <= 42, f"Tile bottom bar height {bar_box['height']}px exceeded 42px"

            # Owner quick-enroll tile at grid tail uses unique non-colliding label ("签发配对码").
            expect(owner.locator(".enroll-tile")).to_be_visible()
            expect(owner.get_by_role("button", name="添加设备", exact=True)).to_have_count(1)

            expect(live_card.locator(".device-id")).to_contain_text("#")
            expect(live_card.get_by_role("button", name="连接", exact=True)).to_be_enabled()
            expect(offline_cards.first.get_by_role("button", name="连接", exact=True)).to_be_disabled()

            # Zone 3 Right Inspector tracks selected machine and updates on tile click.
            expect(owner.locator("#inspector-device")).to_be_visible()
            expect(owner.locator("#insp-name")).to_have_text("Studio Linux")
            expect(owner.get_by_role("button", name="发起控制会话", exact=True)).to_be_enabled()
            offline_cards.first.click()
            expect(owner.locator("#insp-name")).to_have_text("Render-Node-02")
            expect(owner.get_by_role("button", name="发起控制会话", exact=True)).to_be_disabled()
            live_card.click()
            expect(owner.locator("#insp-name")).to_have_text("Studio Linux")
            expect(owner.get_by_role("button", name="发起控制会话", exact=True)).to_be_enabled()

            # Rename the live device to "Studio-Node".
            live_card.get_by_role("button", name="重命名 Studio Linux", exact=True).click()
            r_dialog = owner.get_by_role("dialog")
            r_dialog.get_by_label("设备名称", exact=True).fill("Studio-Node")
            r_dialog.get_by_role("button", name="保存", exact=True).click()
            expect(r_dialog).to_have_count(0)
            expect(owner.get_by_role("heading", name="Studio-Node")).to_be_visible()
            expect(owner.locator("#insp-name")).to_have_text("Studio-Node")

            # Verify interactive status filter tabs & quick filter input converge Right Inspector, Arrow keys, and Enter quick-connect!
            owner.locator("[data-filter='online']").click()
            expect(owner.locator("article.machine:visible")).to_have_count(1)
            expect(owner.locator("#insp-name")).to_have_text("Studio-Node")
            expect(owner.get_by_role("button", name="发起控制会话", exact=True)).to_be_enabled()

            owner.locator("[data-filter='offline']").click()
            expect(owner.locator("article.machine:visible")).to_have_count(2)
            expect(owner.locator("#insp-name")).to_have_text("Render-Node-02")
            expect(owner.get_by_role("button", name="发起控制会话", exact=True)).to_be_disabled()
            owner.locator("[data-filter='offline']").evaluate("el => el.blur()")
            owner.keyboard.press("ArrowDown")
            expect(owner.locator("#insp-name")).to_have_text("Build-Server-03")
            owner.keyboard.press("ArrowDown")
            expect(owner.locator("#insp-name")).to_have_text("Render-Node-02")
            owner.keyboard.press("Enter")
            expect(owner.locator("#session")).to_be_hidden()

            owner.locator("[data-filter='all']").click()
            expect(owner.locator("article.machine:visible")).to_have_count(3)
            offline_cards.first.click()
            expect(owner.locator("#insp-name")).to_have_text("Render-Node-02")

            owner.locator("#device-filter").fill("Build-Server")
            expect(owner.locator("article.machine:visible")).to_have_count(1)
            expect(owner.locator("#insp-name")).to_have_text("Build-Server-03")
            expect(owner.get_by_role("button", name="发起控制会话", exact=True)).to_be_disabled()

            owner.locator("#device-filter").fill("Studio-Node")
            expect(owner.locator("article.machine:visible")).to_have_count(1)
            expect(owner.locator("#insp-name")).to_have_text("Studio-Node")
            expect(owner.get_by_role("button", name="发起控制会话", exact=True)).to_be_enabled()
            owner.locator("#device-filter").evaluate("el => el.blur()")
            owner.keyboard.press("Enter")
            pixel(owner, 2)
            owner.get_by_role("button", name="断开", exact=True).click()
            expect(owner.get_by_role("heading", name="我的设备")).to_be_visible()

            owner.locator("#device-filter").fill("")
            expect(owner.locator("article.machine:visible")).to_have_count(3)
            expect(owner.locator("article.machine").filter(has_text="在线 · 空闲")).to_have_count(
                1, timeout=6000
            )

            # Toggle to "list" mode -> full-width compact hairline rows across center column!
            owner.locator("#view-list").click()
            expect(owner.locator("#devices")).to_have_attribute("data-view", "list")
            list_row_box = cards.first.bounding_box()
            assert list_row_box["width"] >= 900 and list_row_box["height"] <= 46, (
                f"Expected full-width <=46px row in list view, got {list_row_box}"
            )
            owner.locator("#view-grid").click()
            expect(owner.locator("#devices")).to_have_attribute("data-view", "grid")

            member.get_by_role("button", name="我的设备", exact=True).click()
            expect(member.locator("article.machine")).to_have_count(3, timeout=8000)
            check_no_horizontal_overflow(member, "mobile populated device tiles")

            # Medium viewport (760..1059px -> 900x760): right inspector collapses cleanly, 2-zone shell fills 900px.
            member_desktop = browser.new_context(viewport={"width": 900, "height": 760})
            peer = member_desktop.new_page()
            attach_guards(peer)
            peer.goto(url, wait_until="networkidle")
            peer.get_by_label("用户名", exact=True).fill("bobby")
            peer.get_by_label("密码", exact=True).fill("test-passphrase-long")
            peer.get_by_role("button", name="登录", exact=True).click()
            expect(peer.locator("aside#inspector")).to_be_hidden()
            check_no_horizontal_overflow(peer, "medium 2-zone workbench")

            # Switch org via 1-click sidebar row on peer, then connect to occupy Studio-Node.
            peer.get_by_role("button", name="切换组织 渲染集群", exact=True).click()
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
            expect(owner.locator("#stat-offline")).to_have_text("2")

            peer.get_by_role("button", name="断开", exact=True).click()
            member_desktop.close()
            expect(owner.locator("article.machine").filter(has_text="在线 · 空闲")).to_have_count(
                1, timeout=6000
            )

            # Switch owner back to default empty org via #org select, toggle theme via Ctrl+K palette,
            # then fuzzy-search "Studio-Node" across organizations and connect directly with Enter!
            owner.locator("#org").select_option(index=0)
            expect(owner.locator("#empty")).to_be_visible()

            owner.keyboard.press("Control+k")
            palette = owner.locator("#palette")
            expect(palette).to_be_visible()
            pal_box = palette.bounding_box()
            assert pal_box["width"] <= 432, f"Palette width {pal_box['width']}px exceeded 432px"
            expect(palette.get_by_role("button", name="切换组织 渲染集群")).to_be_visible()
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

            verify_session_hud_and_tools(owner)

            owner.get_by_role("button", name="断开", exact=True).click()
            expect(owner.get_by_role("heading", name="我的设备")).to_be_visible()

            # Forgetting all devices clears stale text everywhere in DOM (including hidden inspector & closed dialogs).
            for target_name in ("Build-Server-03", "Render-Node-02", "Studio-Node"):
                owner.get_by_role("button", name=f"忘记 {target_name}", exact=True).click()
                f_dialog = owner.get_by_role("dialog")
                f_dialog.get_by_role("button", name="忘记设备", exact=True).click()
                expect(f_dialog).to_have_count(0)
                expect(owner.get_by_text(target_name, exact=True)).to_have_count(0)
            expect(owner.locator("#empty")).to_be_visible()
            expect(owner.locator("#inspector-empty")).to_be_visible()

        assert not warnings_and_errors, f"Browser emitted warnings/errors: {warnings_and_errors}"
        print("All 3-zone desktop workbench, Split Auth, theme, HUD, and CSP checks passed.")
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
