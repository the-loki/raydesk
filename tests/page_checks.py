"""Visual and layout assertions shared by the web interface tests."""
from playwright.sync_api import expect

from harness import ART

PAGE_BG = "rgb(236, 236, 238)"


def picture(page, name):
    """Hiding the caret, as screenshots do otherwise, would leave inline styles in the page."""
    page.screenshot(path=ART / f"{name}.png", caret="initial", animations="disabled")


def check_no_inline_styles(page):
    styled = page.evaluate("() => document.querySelectorAll('[style]').length")
    assert styled == 0, f"Found {styled} elements with inline style attributes"


def check_no_horizontal_overflow(page, label):
    overflow = page.evaluate(
        "() => document.documentElement.scrollWidth - document.documentElement.clientWidth"
    )
    assert overflow <= 0, f"Horizontal overflow ({overflow}px) on {label}"


def check_look(page, label):
    """The page is light, fits its window and shows its pictures."""
    background = page.evaluate("() => getComputedStyle(document.body).backgroundColor")
    assert background == PAGE_BG, f"Expected {PAGE_BG} on {label}, got {background}"
    missing = page.evaluate("""() => [...document.images]
        .filter(image => image.checkVisibility() && !image.naturalWidth).map(image => image.src)""")
    assert not missing, f"Missing pictures on {label}: {missing}"
    cropped = page.evaluate("""() => [...document.images].filter(image => {
        if (!image.checkVisibility()) return false
        const inner = image.getBoundingClientRect()
        let frame = image.parentElement
        while (getComputedStyle(frame).display === 'contents') frame = frame.parentElement
        const outer = frame.getBoundingClientRect()
        return inner.left < outer.left - 1 || inner.right > outer.right + 1 ||
            inner.top < outer.top - 1 || inner.bottom > outer.bottom + 1
    }).map(image => image.src)""")
    assert not cropped, f"Cropped pictures on {label}: {cropped}"
    # Only the small lights are round.
    round_ones = page.evaluate("""() => [...document.querySelectorAll('body *')].flatMap(el =>
        ['', '::before', '::after'].map(part => [el, part, getComputedStyle(el, part)])
    ).filter(([el, part, style]) => el.checkVisibility() && style.content !== 'none' &&
        parseFloat(style.borderRadius) > 4 && !(parseFloat(style.width) <= 6)
    ).map(([el, part, style]) => `${el.tagName}#${el.id}.${el.className}${part} ${style.borderRadius}`)""")
    assert not round_ones, f"Round corners on {label}: {round_ones}"
    check_no_inline_styles(page)
    check_no_horizontal_overflow(page, label)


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
    page.get_by_role("button", name="登录或注册", exact=True).click()
    page.get_by_role("button", name="注册账号", exact=True).click()
    page.get_by_label("用户名", exact=True).fill(username)
    page.get_by_label("密码", exact=True).fill(password)
    page.locator("#auth").get_by_role("button", name="创建账号", exact=True).click()
    expect(page.get_by_role("button", name="添加电脑", exact=True)).to_be_visible()
