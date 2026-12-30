"""Verify access changes with two independent browser profiles and a live host."""
from pathlib import Path
import sys
import tempfile

from playwright.sync_api import expect, sync_playwright

from browser_page import connect, pixel
from harness import ART, connection_code, host, process, server

KEY="studio server key"


def button(page, name):
    return page.get_by_role("button",name=name,exact=True)


def signup(browser, url, user, width):
    page=browser.new_page(viewport={"width":width,"height":880})
    page.set_default_timeout(5000)
    page.goto(url)
    button(page,"注册账号").click()
    page.get_by_label("用户名",exact=True).fill(user)
    page.get_by_label("密码",exact=True).fill("test-passphrase-long")
    key=page.get_by_label("服务器密钥",exact=True)
    expect(key).to_be_hidden()
    button(page,"创建账号").click()
    expect(page.get_by_text("服务器密钥不正确")).to_be_visible()
    expect(key).to_be_focused()
    page.keyboard.type(KEY)
    page.keyboard.press("Enter")
    expect(page.get_by_role("heading",name="我的设备")).to_be_visible()
    return page


def edit(page, title, label, value, submit):
    button(page,title).click()
    form=page.get_by_role("dialog")
    form.get_by_label(label,exact=True).fill(value)
    button(form,submit).click()
    expect(form).to_have_count(0)


def code(page, label):
    text=page.get_by_label(label,exact=True).input_value()
    page.keyboard.press("Escape")
    assert len(text)>=32
    return text


def change_password(browser, url, active):
    page=browser.new_page(viewport={"width":360,"height":740})
    page.set_default_timeout(5000)
    page.goto(url)

    old="test-passphrase-long"
    new="  a new password for alice "
    page.get_by_label("用户名",exact=True).fill("alice")
    page.get_by_label("密码",exact=True).fill(old)
    page.keyboard.press("Enter")
    page.get_by_label("服务器密钥",exact=True).fill(KEY)
    page.keyboard.press("Enter")
    button(page,"修改密码").click()
    form=page.get_by_role("dialog")
    page.screenshot(path=ART/"mobile-account.png")
    assert page.evaluate("document.documentElement.scrollWidth<=innerWidth")
    current=form.get_by_label("当前密码",exact=True)
    current.fill(old)
    page.keyboard.press("Escape")
    button(page,"修改密码").click()
    expect(current).to_have_value("")
    current.fill("wrong password")
    form.get_by_label("新密码",exact=True).fill(new)
    confirm=form.get_by_label("确认新密码",exact=True)
    confirm.fill(old)
    button(form,"保存并退出").click()
    expect(form.get_by_role("alert")).to_have_text("两次输入的新密码不一致")
    confirm.fill(new)
    button(form,"保存并退出").click()
    expect(form.get_by_role("alert")).to_have_text("当前密码不正确")
    expect(active.locator("#session")).to_be_visible()
    current.fill(old)
    button(form,"保存并退出").click()
    expect(button(page,"登录")).to_be_visible()
    expect(button(active,"登录")).to_be_visible(timeout=6000)
    # The browser remembers the key, so signing in again only takes the password.
    page.get_by_label("用户名",exact=True).fill("alice")
    page.get_by_label("密码",exact=True).fill(new)
    button(page,"登录").click()
    page.locator("#org-trigger").click()
    page.get_by_role("menuitemradio", name="切换组织 设计组", exact=True).click()
    expect(page.get_by_role("heading",name="绘图工作站")).to_be_visible()
    print("Password change disconnected another active browser and retained the device.")
    return page


def main():
    with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
        work=Path(tmp)
        with server(work,{"RAYDESK_SERVER_KEY":KEY}) as url:
            browser=pw.chromium.launch(executable_path="/usr/bin/chromium",headless=True)
            try:
                owner=signup(browser,url,"alice",1340)
                member=signup(browser,url,"bobby",410)
                button(owner,"组织管理").click()
                edit(owner,"创建组织","组织名称","设计组","创建")
                expect(owner.locator("#org-current-name")).to_have_text("设计组")
                button(owner,"邀请成员").click()
                invite=code(owner,"邀请码")
                button(member,"组织管理").click()
                edit(member,"加入组织","邀请码",invite,"加入")
                expect(member.locator("#org-current-name")).to_have_text("设计组")
                expect(button(member,"邀请成员")).not_to_be_visible()
                assert member.evaluate("document.documentElement.scrollWidth<=innerWidth")
                member.screenshot(path=ART/"mobile-organization.png")
                owner.bring_to_front()
                expect(button(owner,"移除 bobby")).to_be_visible(timeout=7000)
                owner.screenshot(path=ART/"organization.png")
                button(owner,"我的设备").click()
                owner.locator("#pair").click()
                pair=code(owner,"配对码")
                log=work/"host.log"
                with log.open("w") as out,process(sys.executable,"tests/surface.py"),host(work,url,pair,log=out):
                    expect(button(owner,"连接")).to_be_enabled(timeout=8000)
                    edit(owner,"重命名 Studio Linux","设备名称","绘图工作站","保存")
                    expect(owner.get_by_role("heading",name="绘图工作站")).to_be_visible()
                    button(owner,"组织管理").click()
                    member.bring_to_front()
                    button(member,"我的设备").click()
                    expect(button(member,"连接")).to_be_enabled(timeout=8000)
                    expect(button(member,"忘记 绘图工作站")).not_to_be_visible()
                    connect(member,connection_code(log))
                    pixel(member,2)
                    owner.bring_to_front()
                    button(owner,"移除 bobby").click()
                    button(owner.get_by_role("dialog"),"移除成员").click()
                    expect(member.locator("#session")).not_to_be_visible(timeout=4000)
                    expect(member.get_by_role("heading",name="绘图工作站")).not_to_be_visible()
                    button(owner,"我的设备").click()
                    button(owner,"连接").click()
                    pixel(owner,2)
                    owner=change_password(browser,url,owner)
                    button(owner,"忘记 绘图工作站").click()
                    button(owner.get_by_role("dialog"),"忘记设备").click()
                    expect(owner.locator("#empty")).to_be_visible()
                    print("Organization creation, invitation, live revocation and device management passed.")
            finally:
                browser.close()

if __name__=="__main__":
    main()
