"""Walk through the web interface in Chromium: sign-in, organizations, machine cards, palette and a live session."""
from pathlib import Path
import subprocess as sp
import sys
import tempfile

from playwright.sync_api import expect, sync_playwright

from browser_page import open_session_menu, pixel
from harness import host, process, server, verify_assets, wait_for
from page_checks import (
    assert_logo_image,
    assert_theme,
    check_no_horizontal_overflow,
    register_account,
)
from web_ux_session import verify_session


def open_page(browser, problems, width, height, expected=None, **options):
    """Open a page of its own account that reports script errors and console warnings."""
    page = browser.new_context(viewport={"width": width, "height": height}, **options).new_page()

    def on_console(msg):
        if msg.type in ("warning", "error") and not (expected and expected in msg.text):
            problems.append(f"console.{msg.type}: {msg.text}")

    page.on("console", on_console)
    page.on("pageerror", lambda err: problems.append(f"pageerror: {err}"))
    page.set_default_timeout(6000)
    return page


def check_phone_sign_in(phone, url):
    phone.goto(url, wait_until="networkidle")
    assert phone.locator("link[rel='icon']").get_attribute("href") == "/logo.png"
    assert_theme(phone, "mobile auth")
    assert_logo_image(phone, "#entry .brand-logo-lg", 44)
    auth_box = phone.locator(".auth-card").bounding_box()
    assert auth_box["width"] <= 344, f"Mobile auth card width {auth_box['width']}px exceeded 344px"
    check_no_horizontal_overflow(phone, "mobile auth")

    phone.get_by_label("用户名", exact=True).fill("nobody")
    phone.get_by_label("密码", exact=True).fill("wrong-passphrase-123")
    phone.get_by_role("button", name="登录", exact=True).click()
    expect(phone.locator("#auth-error")).to_have_text("用户名或密码不正确")
    check_no_horizontal_overflow(phone, "mobile auth error")


def check_desktop_hub(owner, url):
    owner.goto(url, wait_until="networkidle")
    desktop_auth_box = owner.locator(".auth-card").bounding_box()
    assert 340 <= desktop_auth_box["width"] <= 380, (
        f"Expected centered 364px auth card, got {desktop_auth_box}"
    )
    assert_theme(owner, "desktop auth")
    assert_logo_image(owner, "#entry .brand-logo-lg", 44)

    register_account(owner, url, "alice")
    assert_theme(owner, "desktop hub")
    assert_logo_image(owner, ".rail .brand-logo-sm", 32)

    rail_box = owner.locator("aside.rail").bounding_box()
    assert rail_box["x"] == 0 and 52 <= rail_box["width"] <= 60, (
        f"Expected 56px icon rail anchored at x=0, got {rail_box}"
    )
    deck_box = owner.locator(".deck").bounding_box()
    assert deck_box["width"] >= 1210, f"Fluid deck must use full remaining width, got {deck_box}"
    expect(owner.locator("#empty")).to_be_visible()


def create_org_and_invite(owner):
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
    return invite_code


def enroll_machines(owner, work, url):
    """Enroll two machines that stay offline and return the pairing code for the live one."""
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
    return code_live


def check_phone_member(member, url, invite_code):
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


def check_member_row(owner):
    owner.get_by_role("button", name="组织管理", exact=True).click()
    expect(owner.get_by_role("button", name="移除 bobby", exact=True)).to_be_visible(timeout=7000)
    bobby_row = owner.locator(".member-row").filter(has_text="bobby")
    expect(bobby_row.locator(".role-pill")).to_have_count(1)
    owner.get_by_role("button", name="我的设备", exact=True).click()


def check_machine_cards(owner):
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


def check_rename_and_connect(owner):
    live_card = owner.locator("article.machine").filter(has_text="Studio Linux 工作站")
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


def check_filters_and_list(owner):
    # Enter connects to nothing while only offline machines are shown.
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


def connect_through_palette(owner):
    # The palette reaches a machine of another organization than the one shown.
    owner.locator("#org-trigger").click()
    expect(owner.locator("#org-popover")).to_be_visible()
    owner.locator("#org-options button").first.click()
    expect(owner.locator("#empty")).to_be_visible()

    owner.keyboard.press("Control+k")
    palette = owner.locator("#palette")
    expect(palette).to_be_visible()
    owner.locator("#palette-input").fill("没有这样的命令")
    expect(palette.locator(".palette-empty")).to_be_visible()

    owner.locator("#palette-input").fill("Studio-Node")
    active_item = palette.locator(".palette-row[data-active='true']")
    expect(active_item).to_contain_text("Studio-Node")
    expect(active_item).to_contain_text("4K 渲染集群")
    owner.keyboard.press("Enter")
    expect(palette).to_be_hidden()
    pixel(owner, 2)


def check_forget(owner):
    for target_name in ("Archive Linux 备份机", "Render-Node-02", "Studio-Node"):
        card = owner.locator("article.machine").filter(has_text=target_name)
        card.hover()
        card.get_by_role("button", name=f"忘记 {target_name}", exact=True).click()
        f_dialog = owner.get_by_role("dialog")
        f_dialog.get_by_role("button", name="忘记设备", exact=True).click()
        expect(f_dialog).to_have_count(0)
        expect(owner.get_by_text(target_name, exact=True)).to_have_count(0)
    expect(owner.locator("#empty")).to_be_visible()


def verify_all_ux_flows(pw, work, url):
    browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
    problems = []
    try:
        phone = open_page(browser, problems, 360, 740, expected="401 (Unauthorized)")
        check_phone_sign_in(phone, url)
        phone.context.close()

        owner = open_page(browser, problems, 1280, 800, permissions=["clipboard-read", "clipboard-write"])
        check_desktop_hub(owner, url)
        invite_code = create_org_and_invite(owner)
        code_live = enroll_machines(owner, work, url)

        member = open_page(browser, problems, 360, 740)
        check_phone_member(member, url, invite_code)
        check_member_row(owner)

        with process(sys.executable, "tests/surface.py"), host(work, url, code_live, name="Studio Linux 工作站"):
            check_machine_cards(owner)
            check_rename_and_connect(owner)
            check_filters_and_list(owner)

            member.get_by_role("button", name="我的设备", exact=True).click()
            expect(member.locator("article.machine")).to_have_count(3, timeout=8000)
            check_no_horizontal_overflow(member, "mobile populated cards")

            connect_through_palette(owner)
            verify_session(owner, work)
            owner.get_by_role("button", name="断开", exact=True).click()
            expect(owner.get_by_role("heading", name="我的设备")).to_be_visible()
            check_forget(owner)

        assert not problems, f"Browser reported problems: {problems}"
        print("Web sign-in, organizations, machine cards, palette and session overlay checks passed.")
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
