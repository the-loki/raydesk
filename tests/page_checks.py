"""Visual and layout assertions shared by the web interface tests."""
from playwright.sync_api import expect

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


def assert_theme(page, surface_label):
    assert body_bg(page) == TWILIGHT_APP_BG, (
        f"Expected background {TWILIGHT_APP_BG} on {surface_label}, got {body_bg(page)}"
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
