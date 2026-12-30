"""Every language has every text, and the programs show the language of their user."""
from pathlib import Path
import json
import re
import subprocess as sp
import tempfile
import time

from playwright.sync_api import expect, sync_playwright

from gpui_driver import GpuiDriver
from harness import ART, BIN, AccountClient, DEFAULT_PASSWORD, process, server, wait_for
from tray_host import tray_host

CHINESE = re.compile("[\u4e00-\u9fff]")
ENGLISH = {"LC_MESSAGES": "en_US.UTF-8"}
# How each language is offered to those who read it.
OFFERS = {"中文", "切换到中文"}


def flatten(tree, path=""):
    for key, value in tree.items():
        if isinstance(value, dict):
            yield from flatten(value, f"{path}{key}.")
        else:
            yield path + key, value


def check_catalogs():
    catalogs = {path.stem: dict(flatten(json.loads(path.read_text())))
                for path in sorted(Path("locales").glob("*.json"))}
    assert set(catalogs) >= {"zh", "en"}
    keys = catalogs["en"].keys()
    values = lambda text: sorted(set(re.findall(r"%\{\w+\}", text)))
    for locale, texts in catalogs.items():
        assert texts.keys() == keys, f"{locale} and en differ in {sorted(texts.keys() ^ keys)}"
        for key, text in texts.items():
            assert values(text) == values(catalogs["en"][key]), f"{locale} {key} shows other values than en"
    chinese = [key for key, text in catalogs["en"].items() if CHINESE.search(text)]
    assert not chinese, f"English texts in Chinese: {chinese}"

    section = "|".join(sorted({key.split(".")[0] for key in keys}))
    key = re.compile(rf"""["'](({section})(\.(?!js\b|css\b)[a-z_]+)+)["']""")
    used = set()
    for path in [*Path("crates").glob("*/src/**/*.rs"), *Path("web").glob("*.js"), Path("web/index.html")]:
        if path.name == "tests.rs":
            continue
        text = path.read_text().split("#[cfg(test)]\nmod tests {")[0]
        assert not CHINESE.search(text), f"{path} has a text that belongs into locales/"
        found = {match[0] for match in key.findall(text)}
        assert found <= keys, f"{path} uses texts that no language has: {sorted(found - keys)}"
        used |= found
    assert used == keys, f"Nothing uses the texts {sorted(keys - used)}"
    print(f"All {len(keys)} texts exist in {' and '.join(catalogs)}, and the sources use every one.")


def chinese_on(page):
    """Chinese texts anywhere in the page, shown or not."""
    found = page.evaluate("""() => {
        const texts = [document.title]
        const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT)
        while (walk.nextNode()) texts.push(walk.currentNode.textContent)
        for (const node of document.querySelectorAll('*'))
            for (const name of ['aria-label', 'title', 'placeholder', 'alt', 'value'])
                if (node.hasAttribute(name)) texts.push(node.getAttribute(name))
        return texts.map(text => text.trim())
    }""")
    return [text for text in found if CHINESE.search(text) and text not in OFFERS]


def check_page(browser, url):
    page = browser.new_page(locale="en-US", viewport={"width": 1280, "height": 800})
    page.goto(url)
    button = lambda name: page.get_by_role("button", name=name, exact=True)
    page.get_by_label("Username", exact=True).fill("alice")
    page.get_by_label("Password", exact=True).fill("wrong")
    button("Sign in").click()
    expect(page.get_by_text("The username or password is wrong")).to_be_visible()
    page.screenshot(path=ART / "english-sign-in.png")
    button("Create one").click()
    page.get_by_label("Password", exact=True).fill(DEFAULT_PASSWORD)
    button("Create account").click()
    expect(page.locator("#org-current-name")).to_have_text("alice's devices")
    assert not chinese_on(page), chinese_on(page)
    page.locator("#pair").click()
    expect(button("Copy pairing code")).to_be_visible()
    page.screenshot(path=ART / "english-pairing.png")
    assert not chinese_on(page), chinese_on(page)
    page.keyboard.press("Escape")
    button("Organization").click()
    page.screenshot(path=ART / "english-organization.png")
    assert not chinese_on(page), chinese_on(page)
    button("Change password").click()
    assert not chinese_on(page), chinese_on(page)
    page.keyboard.press("Escape")
    page.keyboard.press("Control+k")
    page.screenshot(path=ART / "english-palette.png")
    assert not chinese_on(page), chinese_on(page)
    page.locator("#palette-input").fill("chinese")
    page.keyboard.press("Enter")
    expect(page.get_by_role("heading", name="我的设备")).to_be_visible()
    page.reload()
    expect(page.get_by_role("heading", name="我的设备")).to_be_visible()
    print("The page is entirely English until its reader switches to Chinese, which it remembers.")


def check_program(work, url):
    show = lambda env: sp.run([BIN / "raydesk", "run", "--help"], env={"HOME": str(work), **env},
                              capture_output=True, text=True, check=True).stdout
    assert not CHINESE.search(show(ENGLISH)) and "hardware encoding" in show({})
    assert "关闭硬件编码" in show({"LANG": "zh_CN.UTF-8"})

    env = {"HOME": str(work), "RAYDESK_SERVER": url, **ENGLISH}
    settings = work / ".config/raydesk/settings.json"
    with tray_host() as tray:
        with process(BIN / "raydesk", env=env) as app:
            wait_for(lambda: tray.items, 15)
            assert not any(CHINESE.search(label) for label in tray.menu()), tray.menu()
            drv = GpuiDriver()
            drv.wait_main_window(app)
            wait_for(drv.is_signed_out, 15)
            drv.save_native_screenshot("english-sign-in")
            drv.login_keyboard()
            wait_for(drv.is_signed_in, 15)
            time.sleep(0.5)
            for tab in ("org", "sharing"):
                drv.switch_rail_tab(tab)
                drv.save_native_screenshot(f"english-{tab}")
            drv.enroll_local_host("Study")
            wait_for((work / ".config/raydesk/machine.json").exists, 15)
            time.sleep(0.5)
            drv.save_native_screenshot("english-studio")
            drv.start_host_sharing()
            drv.save_native_screenshot("english-live")
            drv.xdo("key", "Escape")
            drv.switch_rail_tab("devices")
            time.sleep(3.3)
            drv.save_native_screenshot("english-devices")
            drv.xdo("key", "ctrl+k")
            time.sleep(0.3)
            drv.save_native_screenshot("english-palette")
            drv.xdo("type", "chinese")
            drv.xdo("key", "Return")
            wait_for(lambda: "打开 Raydesk" in tray.menu(), 5)
            assert json.loads(settings.read_text())["language"] == "zh"
        tray.items.clear()
        with process(BIN / "raydesk", "--tray", env=env):
            wait_for(lambda: tray.items, 15)
            assert "打开 Raydesk" in tray.menu()
    print("The program follows the system until its user switches, in its windows and in the tray.")


if __name__ == "__main__":
    check_catalogs()
    with tempfile.TemporaryDirectory() as folder, sync_playwright() as pw:
        with server(folder) as url:
            browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
            check_page(browser, url)
            browser.close()
            check_program(Path(folder), url)
