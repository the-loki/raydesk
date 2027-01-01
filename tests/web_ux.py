"""Walk through the web interface in Chromium: connect card, sign-in, organizations, computers and a live session."""
from pathlib import Path
import subprocess as sp
import sys
import tempfile

from playwright.sync_api import expect, sync_playwright

from browser_page import connect, open_session_menu, pixel
from harness import (
    add_resolution,
    host,
    process,
    random_password,
    remote_screen,
    server,
    verify_assets,
    wait_for,
)
from page_checks import check_look, check_no_horizontal_overflow, register_account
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


def button(page, name):
    return page.get_by_role("button", name=name, exact=True)


def card(page, name):
    return page.locator("article.machine").filter(has_text=name)


def message(page):
    return page.locator("#dial-message")


def wait_until_free(page):
    """A computer is away for a moment after a session."""
    wait_for(lambda: page.evaluate("""() => fetch('/api/session').then(answer => answer.json()).then(profile =>
        profile.orgs.flatMap(org => org.devices).some(device => device.online && !device.busy))"""), 5)


def check_phone_guest(phone, url):
    phone.goto(url, wait_until="networkidle")
    assert phone.locator("link[rel='icon']").get_attribute("href") == "/logo.png"
    check_look(phone, "phone start page")
    rail = phone.get_by_role("navigation").bounding_box()
    assert rail["width"] == 360 and rail["y"] + rail["height"] == 740, f"Expected a bar at the bottom, got {rail}"
    expect(button(phone, "组织")).to_be_hidden()

    button(phone, "登录").click()
    expect(phone.get_by_role("heading", name="登录", exact=True)).to_be_visible()
    phone.get_by_label("用户名", exact=True).fill("nobody")
    phone.get_by_label("密码", exact=True).fill("wrong-passphrase-123")
    phone.locator("#auth").get_by_role("button", name="登录", exact=True).click()
    expect(phone.get_by_role("alert")).to_have_text("用户名或密码不正确")
    check_look(phone, "phone sign-in with an error")


def check_invitation(page, url):
    """An invitation fills in the card, as a link and as pasted text, and never connects by itself."""
    number = page.get_by_label("对方的设备号", exact=True)
    password = page.get_by_label("对方的密码", exact=True)
    page.goto(url, wait_until="networkidle")
    check_look(page, "start page")
    expect(number).to_be_focused()
    button(page, "连接").click()
    expect(message(page)).to_have_text("请输入对方的设备号")
    number.fill("384272776")
    expect(message(page)).to_be_hidden()
    button(page, "连接").click()
    expect(message(page)).to_contain_text("8 位随机密码")
    expect(password).to_be_focused()

    page.goto(f"{url}/#384272776.29468559")
    expect(number).to_have_value("384 272 776")
    expect(password).to_have_value("29468559")
    expect(button(page, "连接")).to_be_focused()
    page.wait_for_function("() => !location.hash")
    expect(page.locator("#session")).to_be_hidden()

    # The password leaves the address before the server has answered anything.
    held = []
    page.route("**/locale.json", lambda route: held.append(route))
    page.goto(f"{url}/?#384272776.29468560", wait_until="commit")
    page.wait_for_function("() => !location.hash")
    assert page.locator("#dial-password").input_value() == ""
    wait_for(lambda: page.wait_for_timeout(20) or held)
    held[0].continue_()
    page.unroute("**/locale.json")
    expect(password).to_have_value("29468560")

    number.fill("")
    password.fill("")
    page.evaluate("text => navigator.clipboard.writeText(text)", f"""用 Raydesk 连接我的电脑
设备号 670 573 637
密码 12345678
在浏览器打开 {url}/#670573637.12345678 ，或把这段内容粘贴到 Raydesk。""")
    number.focus()
    page.keyboard.press("Control+v")
    expect(number).to_have_value("670 573 637")
    expect(password).to_have_value("12345678")

    number.fill("https://desk.example.com/#670573637.12345678")
    expect(message(page)).to_contain_text("desk.example.com")


def check_desktop_pages(owner, url):
    register_account(owner, url, "alice")
    check_look(owner, "computers without any")
    rail = owner.get_by_role("navigation").bounding_box()
    assert rail["x"] == 0 and rail["width"] == 72, f"Expected a 72 px rail, got {rail}"
    expect(owner.locator("#empty")).to_be_visible()
    button(owner, "设置").click()
    expect(owner.get_by_role("heading", name="设置", exact=True)).to_be_visible()
    expect(button(owner, "中文")).to_have_attribute("aria-pressed", "true")
    check_look(owner, "settings")


def read_code(page, label):
    """The code in the open dialog, which has to be readable as a whole."""
    field = page.get_by_label(label, exact=True)
    expect(field).to_be_visible()
    code = field.input_value()
    assert len(code) >= 32
    assert not field.evaluate("el => el.scrollWidth > el.clientWidth || el.scrollHeight > el.clientHeight"), (
        f"Part of the {label} is hidden"
    )
    return code


def create_org_and_invite(owner):
    button(owner, "组织").click()
    expect(owner.get_by_role("heading", name="alice 的电脑", exact=True)).to_be_visible()
    button(owner, "创建组织").click()
    dialog = owner.get_by_role("dialog")
    dialog.get_by_label("组织名称", exact=True).fill("4K 渲染集群")
    button(dialog, "创建").click()
    expect(dialog).to_have_count(0)
    expect(owner.locator("#org-choice option:checked")).to_have_text("4K 渲染集群")
    check_look(owner, "organization")

    button(owner, "邀请成员").click()
    code = read_code(owner, "邀请码")
    button(owner, "复制邀请码").click()
    expect(button(owner, "已复制")).to_be_visible()
    assert owner.evaluate("navigator.clipboard.readText()") == code
    button(owner, "关闭").click()
    return code


def enroll_machines(owner, work, url):
    """Enroll two machines that stay offline and return the enrollment code for the live one."""
    button(owner, "电脑").click()
    button(owner, "添加电脑").click()
    code_live = read_code(owner, "登记码")
    owner.keyboard.press("Escape")

    for idx, (host_name, org) in enumerate((("Render-Node-02", "4K 渲染集群"), ("Archive Linux 备份机", "alice 的电脑"))):
        button(owner, "添加电脑").click()
        field = owner.get_by_label("登记码", exact=True)
        first = read_code(owner, "登记码")
        if org != "4K 渲染集群":
            owner.get_by_role("dialog").get_by_label("组织", exact=True).select_option(label=org)
            expect(field).not_to_have_value(first)
        code_off = field.input_value()
        owner.keyboard.press("Escape")
        off_dir = work / f"offline_host_{idx}"
        off_dir.mkdir()
        app_cmd = [Path("target/debug/raydesk"), "--config", off_dir / "machine.json"]
        sp.run([*app_cmd, "pair", "--server", url, "--name", host_name], input=code_off + "\n", text=True, check=True)
    return code_live


def check_phone_member(member, url, invite_code):
    register_account(member, url, "bobby")
    check_look(member, "phone computers without any")
    button(member, "组织").click()
    button(member, "加入组织").click()
    dialog = member.get_by_role("dialog")
    dialog.get_by_label("邀请码", exact=True).fill(invite_code)
    button(dialog, "加入").click()
    expect(dialog).to_have_count(0)
    expect(member.locator("#org-choice option:checked")).to_have_text("4K 渲染集群")
    expect(button(member, "邀请成员")).to_be_hidden()
    expect(member.locator("#people")).to_be_hidden()
    expect(member.get_by_text("成员和电脑由所有者管理")).to_be_visible()
    check_look(member, "phone organization of a member")


def check_member_row(owner):
    button(owner, "组织").click()
    expect(button(owner, "移除 bobby")).to_be_visible(timeout=7000)
    button(owner, "电脑").click()


def check_machine_cards(owner):
    cards = owner.locator("article.machine")
    expect(cards).to_have_count(3, timeout=8000)
    live = card(owner, "Studio Linux 工作站")
    expect(button(live, "连接")).to_be_enabled(timeout=8000)
    expect(live).to_contain_text("4K 渲染集群")
    expect(cards.first).to_contain_text("Studio Linux 工作站")
    expect(card(owner, "Archive Linux 备份机")).to_contain_text("alice 的电脑")
    expect(button(card(owner, "Render-Node-02"), "不在线")).to_be_disabled()
    check_look(owner, "computers of two organizations")
    boxes = [cards.nth(i).bounding_box() for i in range(3)]
    assert len({round(box["x"]) for box in boxes}) == 3, f"Expected three cards in a row, got {boxes}"
    for i in range(3):
        name = cards.nth(i).get_by_role("heading")
        assert not name.evaluate("el => el.scrollWidth > el.clientWidth"), f"Name of card {i} is cut off"


def choose_action(page, name, choice):
    button(page, f"{name} 的更多操作").click()
    page.get_by_role("menuitem", name=choice, exact=True).click()


def check_menu_and_rename(owner):
    more = button(owner, "Studio Linux 工作站 的更多操作")
    menu = owner.get_by_role("menu")
    more.click()
    expect(menu).to_be_visible()
    more.click()
    expect(menu).to_have_count(0)
    more.click()
    owner.keyboard.press("Escape")
    expect(menu).to_have_count(0)
    more.click()
    owner.get_by_role("heading", name="常用电脑").click()
    expect(menu).to_have_count(0)

    choose_action(owner, "Studio Linux 工作站", "重命名")
    dialog = owner.get_by_role("dialog")
    dialog.get_by_label("电脑名称", exact=True).fill("Studio-Node")
    button(dialog, "保存").click()
    expect(dialog).to_have_count(0)
    expect(owner.get_by_role("heading", name="Studio-Node")).to_be_visible()


def check_last_picture(owner):
    """The card of a computer shows how it looked when the session ended, until the page is closed."""
    connect(owner, name="Studio-Node")
    pixel(owner, 2)
    open_session_menu(owner)
    button(owner, "断开").click()
    picture = card(owner, "Studio-Node").locator("canvas")
    expect(picture).to_be_visible()
    color = picture.evaluate("el => [...el.getContext('2d').getImageData(el.width / 4, el.height / 4, 1, 1).data]")
    assert color[2] > 140 and color[0] < 125, f"Expected the blue desktop, got {color}"
    kept = owner.evaluate("() => JSON.stringify({...localStorage}) + JSON.stringify({...sessionStorage})")
    assert "Studio-Node" not in kept and "data:image" not in kept, kept


def check_member_password(member, log):
    """The computer of somebody else asks for its password in the card, and tells there what was wrong."""
    button(member, "电脑").click()
    expect(member.locator("article.machine")).to_have_count(2, timeout=8000)
    check_look(member, "phone computers")
    expect(member.get_by_role("button", name="更多操作")).to_have_count(0)
    password = member.get_by_label("对方的密码", exact=True)
    connect(member, "00000000", name="Studio-Node")
    expect(message(member)).to_contain_text("密码不对", timeout=8000)
    expect(member.locator("#session")).to_be_hidden()
    expect(password).to_be_focused()
    check_no_horizontal_overflow(member, "phone card after a wrong password")
    password.fill(random_password(log))
    expect(message(member)).to_be_hidden()
    member.locator("#dial-submit").click()
    member.wait_for_function("() => document.querySelector('video').videoWidth === 1280")
    open_session_menu(member)
    button(member, "断开").click()
    expect(password).to_have_value("")


def check_recent(guest, url, number, log):
    """Computers reached by their number stay in the list of this browser until they are removed."""
    guest.goto(f"{url}/#{number}.{random_password(log)}")
    button(guest, "连接").click()
    guest.wait_for_function("() => document.querySelector('video').videoWidth === 1280")
    open_session_menu(guest)
    button(guest, "断开").click()
    grouped = f"{number[:-6]} {number[-6:-3]} {number[-3:]}".strip()
    expect(card(guest, grouped)).to_be_visible()
    expect(guest.locator("#empty")).to_be_hidden()
    guest.reload()
    button(card(guest, grouped), "连接").click()
    expect(guest.get_by_label("对方的设备号", exact=True)).to_have_value(grouped)
    expect(guest.get_by_label("对方的密码", exact=True)).to_be_focused()
    choose_action(guest, grouped, "移除")
    expect(guest.locator("#empty")).to_be_visible()


def check_forget(owner):
    for target_name in ("Archive Linux 备份机", "Render-Node-02", "Studio-Node"):
        choose_action(owner, target_name, "移除")
        dialog = owner.get_by_role("dialog")
        button(dialog, "移除").click()
        expect(dialog).to_have_count(0)
        expect(owner.get_by_text(target_name, exact=True)).to_have_count(0)
    expect(owner.locator("#empty")).to_be_visible()


def verify_all_ux_flows(pw, work, url):
    browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
    problems = []
    clipboard = ["clipboard-read", "clipboard-write"]
    try:
        phone = open_page(browser, problems, 360, 740, expected="401 (Unauthorized)")
        check_phone_guest(phone, url)
        phone.context.close()

        guest = open_page(browser, problems, 1024, 700, permissions=clipboard)
        check_invitation(guest, url)
        owner = open_page(browser, problems, 1280, 800, permissions=clipboard)
        check_desktop_pages(owner, url)
        invite_code = create_org_and_invite(owner)
        code_live = enroll_machines(owner, work, url)

        member = open_page(browser, problems, 390, 844)
        check_phone_member(member, url, invite_code)
        check_member_row(owner)

        log = work / "host.log"
        with log.open("w") as out, process(sys.executable, "tests/surface.py"), host(
            work, url, code_live, name="Studio Linux 工作站", log=out
        ):
            check_machine_cards(owner)
            number = card(owner, "Studio Linux 工作站").get_attribute("data-device-id")
            check_menu_and_rename(owner)
            check_last_picture(owner)
            wait_until_free(owner)
            check_member_password(member, log)
            wait_until_free(owner)
            check_recent(guest, url, number, log)

            wait_until_free(owner)
            add_resolution(1024, 768)
            connect(owner, name="Studio-Node")
            pixel(owner, 2)
            verify_session(owner, work)
            button(owner, "断开").click()
            expect(owner.get_by_role("heading", name="电脑", exact=True)).to_be_visible()
            wait_for(lambda: remote_screen()[0] == (1280, 800), timeout=5)
            check_forget(owner)

        assert not problems, f"Browser reported problems: {problems}"
        print("Web pages, invitations, organizations, computers and session overlay checks passed.")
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
