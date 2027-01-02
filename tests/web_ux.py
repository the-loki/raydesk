"""Walk through the web interface in Chromium: connect card, sign-in, organizations, computers and a live session."""
from pathlib import Path
import re
import subprocess as sp
import sys
import tempfile

from playwright.sync_api import expect, sync_playwright

from browser_page import connect, disconnect, open_session_menu, pixel, sign_up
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
from page_checks import check_look, check_no_horizontal_overflow, picture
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
    """What the page says about a call, over the list of computers."""
    return page.locator("#toast")


def question(page):
    """The question for the password of another computer."""
    return page.get_by_role("dialog")


def wait_until_free(page):
    """A computer is away for a moment after a session."""
    wait_for(lambda: page.evaluate("""() => fetch('/api/session').then(answer => answer.json()).then(profile =>
        profile.orgs.flatMap(org => org.devices).some(device => device.online && !device.busy))"""), 5)


def check_phone_guest(phone, url):
    phone.goto(url, wait_until="networkidle")
    assert phone.locator("link[rel='icon']").get_attribute("href") == "/logo.png"
    check_look(phone, "phone start page")
    picture(phone, "web-phone-start")

    button(phone, "登录").click()
    expect(phone.get_by_role("heading", name="登录", exact=True)).to_be_visible()
    expect(phone.get_by_role("switch", name="保持登录")).to_be_checked()
    phone.get_by_label("用户名", exact=True).fill("nobody")
    phone.get_by_label("密码", exact=True).fill("wrong-passphrase-123")
    phone.locator("#auth").get_by_role("button", name="登录", exact=True).click()
    expect(phone.get_by_role("alert")).to_have_text("用户名或密码不正确")
    check_look(phone, "phone sign-in with an error")
    picture(phone, "web-phone-sign-in")


def check_invitation(page, url):
    """An invitation fills in the number and the password, as a link and as pasted text, and never
    connects by itself."""
    number = page.get_by_label("对方的设备号", exact=True)
    password = page.get_by_label("对方的密码", exact=True)
    page.goto(url, wait_until="networkidle")
    check_look(page, "start page")
    picture(page, "web-start")
    expect(number).to_be_focused()
    button(page, "连接").click()
    expect(message(page)).to_have_text("请输入对方的设备号")
    number.fill("384272776")
    button(page, "连接").click()
    expect(question(page)).to_contain_text("8 位随机密码")
    expect(password).to_be_focused()
    picture(page, "web-question")
    page.keyboard.press("Enter")
    expect(question(page).get_by_role("alert")).to_have_text("请输入对方的密码")
    page.keyboard.press("Escape")
    expect(question(page)).to_have_count(0)

    connects = button(question(page), "连接")
    page.goto(f"{url}/#384272776.29468559")
    expect(password).to_have_value("29468559")
    expect(connects).to_be_focused()
    expect(page.locator("#dial-number")).to_have_value("384 272 776")
    page.wait_for_function("() => !location.hash")
    expect(page.locator("#session")).to_be_hidden()

    # Nobody is called once the question was left, however late the server answers.
    held = []
    page.route("**/api/guest", lambda route: held.append(route))
    other = f"{url}/#670573637.12345678"
    for leave in (lambda: page.goto(other), lambda: page.keyboard.press("Escape")):
        connects.click()
        wait_for(lambda: page.wait_for_timeout(20) or held)
        leave()
        with page.expect_response("**/api/guest"):
            held.pop().continue_()
        page.wait_for_timeout(100)
        expect(page.locator("#call-submit")).to_be_enabled()
        expect(page.locator("#session")).to_be_hidden()
    expect(question(page)).to_have_count(0)
    page.unroute("**/api/guest")

    # The password leaves the address before the server has answered anything.
    page.route("**/locale.json", lambda route: held.append(route))
    page.goto(f"{url}/?#384272776.29468560", wait_until="commit")
    page.wait_for_function("() => !location.hash")
    assert page.locator("#call-password").input_value() == ""
    wait_for(lambda: page.wait_for_timeout(20) or held)
    held[0].continue_()
    page.unroute("**/locale.json")
    expect(password).to_have_value("29468560")
    page.keyboard.press("Escape")

    number.fill("")
    page.evaluate("text => navigator.clipboard.writeText(text)", f"""用 Raydesk 连接我的电脑
设备号 670 573 637
密码 12345678
在浏览器打开 {url}/#670573637.12345678 ，或把这段内容粘贴到 Raydesk。""")
    number.focus()
    page.keyboard.press("Control+v")
    expect(password).to_have_value("12345678")
    expect(page.locator("#dial-number")).to_have_value("670 573 637")
    page.keyboard.press("Escape")

    number.fill("https://desk.example.com/#670573637.12345678")
    expect(message(page)).to_contain_text("desk.example.com")
    expect(question(page)).to_have_count(0)
    number.fill("")


def check_desktop_pages(owner, url):
    owner.goto(url, wait_until="networkidle")
    sign_up(owner, "alice")
    check_look(owner, "computers without any")
    expect(owner.locator("#empty")).to_be_visible()
    button(owner, "alice").click()
    expect(owner.get_by_role("heading", name="账号", exact=True)).to_be_visible()
    expect(button(owner, "中文")).to_have_attribute("aria-pressed", "true")
    check_look(owner, "account")
    owner.keyboard.press("Escape")
    expect(owner.locator("#empty")).to_be_visible()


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
    button(owner, "alice").click()
    expect(owner.get_by_role("heading", name="alice 的电脑", exact=True)).to_be_visible()
    owner.keyboard.press("Escape")
    expect(owner.locator("#dial-number")).to_be_focused()
    button(owner, "alice").click()
    button(owner, "创建组织").click()
    dialog = owner.get_by_role("dialog")
    dialog.get_by_label("组织名称", exact=True).fill("4K 渲染集群")
    button(dialog, "创建").click()
    expect(dialog).to_have_count(0)
    expect(owner.locator("#org-choice option:checked")).to_have_text("4K 渲染集群")
    check_look(owner, "organization")
    picture(owner, "web-settings")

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
            expect(field).not_to_have_value(re.compile(f"^({first})?$"))
        code_off = field.input_value()
        owner.keyboard.press("Escape")
        off_dir = work / f"offline_host_{idx}"
        off_dir.mkdir()
        app_cmd = [Path("target/debug/raydesk"), "--config", off_dir / "machine.json"]
        sp.run([*app_cmd, "pair", "--server", url, "--name", host_name], input=code_off + "\n", text=True, check=True)
        # The button of the empty list gives way to another one.
        expect(owner.get_by_text(host_name, exact=True).first).to_be_visible(timeout=7000)
    return code_live


def check_phone_member(member, url, invite_code):
    member.goto(url, wait_until="networkidle")
    sign_up(member, "bobby")
    check_look(member, "phone computers without any")
    button(member, "bobby").click()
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
    button(owner, "alice").click()
    expect(button(owner, "移除 bobby")).to_be_visible(timeout=7000)
    button(owner, "电脑").click()


def check_machine_cards(owner):
    cards = owner.locator("article.machine")
    expect(cards).to_have_count(3, timeout=8000)
    live = card(owner, "Studio Linux 工作站")
    expect(button(live, "连接 Studio Linux 工作站")).to_be_visible(timeout=8000)
    expect(live).to_contain_text("4K 渲染集群")
    expect(cards.first).to_contain_text("Studio Linux 工作站")
    away = card(owner, "Archive Linux 备份机")
    expect(away).to_contain_text("不在线")
    expect(away.locator("button.connect")).to_have_count(0)
    check_look(owner, "computers of two organizations")
    picture(owner, "web-computers")
    for i in range(3):
        assert cards.nth(i).bounding_box()["height"] < 70, "No computer takes more room than another"
        name = cards.nth(i).get_by_role("heading")
        assert not name.evaluate("el => el.scrollWidth > el.clientWidth"), f"Name of card {i} is cut off"

    # A part of a name leaves the computers with it, and Enter connects to the first one.
    address = owner.get_by_label("对方的设备号", exact=True)
    address.fill("archive")
    expect(cards).to_have_count(1)
    address.fill("")
    expect(cards).to_have_count(3)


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
    owner.get_by_role("img", name="Raydesk").click()
    expect(menu).to_have_count(0)

    choose_action(owner, "Studio Linux 工作站", "重命名")
    dialog = owner.get_by_role("dialog")
    dialog.get_by_label("电脑名称", exact=True).fill("Studio-Node")
    button(dialog, "保存").click()
    expect(dialog).to_have_count(0)
    expect(owner.get_by_role("heading", name="Studio-Node")).to_be_visible()


def check_late_answers(owner):
    """What comes back for a question that was left changes nothing in the next one."""
    held = []

    def answer():
        wait_for(lambda: owner.wait_for_timeout(20) or held)
        held.pop().continue_()

    dialog, name = question(owner), owner.get_by_label("电脑名称", exact=True)
    owner.route("**/api/devices/*", lambda route: held.append(route))
    choose_action(owner, "Render-Node-02", "重命名")
    name.press("Enter")
    wait_for(lambda: owner.wait_for_timeout(20) or held)
    owner.keyboard.press("Escape")
    choose_action(owner, "Studio-Node", "重命名")
    expect(button(dialog, "保存")).to_be_enabled()
    with owner.expect_response("**/api/session"):
        answer()
    owner.wait_for_timeout(100)
    expect(name).to_have_value("Studio-Node")
    owner.keyboard.press("Escape")
    owner.unroute("**/api/devices/*")

    button(owner, "添加电脑").click()
    read_code(owner, "登记码")
    owner.route("**/api/orgs/*/pairings", lambda route: held.append(route))
    dialog.get_by_label("组织", exact=True).select_option(label="alice 的电脑")
    expect(owner.get_by_label("登记码", exact=True)).to_have_value("")
    expect(button(dialog, "复制登记码")).to_be_disabled()
    owner.keyboard.press("Escape")
    with owner.expect_response("**/api/orgs/*/pairings"):
        answer()
    owner.wait_for_timeout(100)
    expect(dialog).to_have_count(0)

    button(owner, "添加电脑").click()
    answer()
    read_code(owner, "登记码")
    dialog.get_by_label("组织", exact=True).select_option(label="alice 的电脑")
    wait_for(lambda: owner.wait_for_timeout(20) or held)
    owner.keyboard.press("Escape")
    button(owner, "alice").click()
    button(owner, "邀请成员").click()
    invite = read_code(owner, "邀请码")
    with owner.expect_response("**/api/orgs/*/pairings"):
        answer()
    owner.wait_for_timeout(100)
    assert read_code(owner, "邀请码") == invite
    owner.keyboard.press("Escape")
    owner.keyboard.press("Escape")

    # Without the code there is nothing to copy, and the next try begins with the button.
    button(owner, "添加电脑").click()
    answer()
    read_code(owner, "登记码")
    dialog.get_by_label("组织", exact=True).select_option(label="alice 的电脑")
    wait_for(lambda: owner.wait_for_timeout(20) or held)
    held.pop().abort()
    expect(dialog).to_have_count(0)
    expect(message(owner)).to_be_visible()
    owner.unroute("**/api/orgs/*/pairings")


def check_last_picture(owner):
    """The card of a computer shows how it looked when the session ended, until the page is closed."""
    connect(owner, name="Studio-Node")
    pixel(owner, 2)
    owner.keyboard.press("Control+Shift+M")
    open_session_menu(owner)
    owner.mouse.move(640, 12)
    expect(owner.locator("#perf-bar")).to_have_attribute("data-hovered", "")
    owner.keyboard.press("Control+Alt+Escape")
    picture(owner, "web-last-picture")
    last = card(owner, "Studio-Node").locator("canvas")
    expect(last).to_be_visible()
    color = last.evaluate("el => [...el.getContext('2d').getImageData(el.width / 4, el.height / 4, 1, 1).data]")
    assert color[2] > 140 and color[0] < 125, f"Expected the blue desktop, got {color}"
    kept = owner.evaluate("() => JSON.stringify({...localStorage}) + JSON.stringify({...sessionStorage})")
    assert "Studio-Node" not in kept and "data:image" not in kept, kept


def check_member_password(member, log):
    """The computer of somebody else asks for its password, and tells there what was wrong."""
    button(member, "电脑").click()
    expect(member.locator("article.machine")).to_have_count(2, timeout=8000)
    check_look(member, "phone computers")
    picture(member, "web-phone-computers")
    member.locator("#dial-number").fill("Nowhere")
    member.locator("#dial-number").press("Enter")
    expect(message(member)).to_be_visible()
    said, entries = (member.locator(part).bounding_box() for part in ("#toast", ".entries"))
    assert said["y"] + said["height"] <= entries["y"], f"The message covers the entries: {said} {entries}"
    member.locator("#dial-number").fill("")
    expect(member.get_by_role("button", name="更多操作")).to_have_count(0)
    password = member.get_by_label("对方的密码", exact=True)
    connect(member, "00000000", name="Studio-Node")
    expect(question(member).get_by_role("alert")).to_contain_text("密码不对", timeout=8000)
    expect(member.locator("#session")).to_be_hidden()
    expect(password).to_be_focused()
    expect(password).to_have_value("")
    check_no_horizontal_overflow(member, "phone question after a wrong password")
    password.fill(random_password(log))
    expect(question(member).get_by_role("alert")).to_be_hidden()
    button(question(member), "连接").click()
    member.wait_for_function("() => document.querySelector('video').videoWidth === 1280")
    open_session_menu(member)
    picture(member, "web-phone-menu")
    disconnect(member)


def check_recent(guest, url, number, log):
    """Computers reached by their number stay in the list of this browser until they are removed."""
    guest.goto(f"{url}/#{number}.{random_password(log)}")
    button(question(guest), "连接").click()
    guest.wait_for_function("() => document.querySelector('video').videoWidth === 1280")
    disconnect(guest)
    grouped = f"{number[:-6]} {number[-6:-3]} {number[-3:]}".strip()
    expect(card(guest, grouped)).to_be_visible()
    expect(guest.locator("#empty")).to_be_hidden()
    guest.reload()
    button(guest, f"连接 {grouped}").click()
    expect(question(guest)).to_contain_text(f"连接 {grouped}")
    expect(guest.get_by_label("对方的密码", exact=True)).to_be_focused()
    guest.keyboard.press("Escape")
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
        owner = open_page(browser, problems, 1280, 800, expected="net::ERR_FAILED", permissions=clipboard)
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
            check_late_answers(owner)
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
            disconnect(owner)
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
