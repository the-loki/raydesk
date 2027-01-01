"""Where things are in Raydesk's own windows, in window or screen coordinates."""

LAUNCHER_SIZE = (800, 520)
RAIL_WIDTH = 72
PAGE_MARGIN = 24
PAGE_TOP = 52
PAGE_MAX_WIDTH = 1040
CARD_GAP = 14
HERO_HEIGHT = 146
COMPUTERS_TOP = PAGE_TOP + HERO_HEIGHT + 50
COMPUTER_HEIGHT = 152
SETTING_HEIGHT = 48
MEMBER_HEIGHT = 42
FAB_SIZE = 36
FAB_DEFAULT_ORIGIN = 12
EDGE_MARGIN = 8
OVERLAY_GAP = 8
MENU_ROW = 28
MENU_WIDTH = 220
MENU_HEIGHT = 366
# Around the lines of a menu, and between its groups.
_MENU_FRAME = 5
_MENU_LINE = 9
_MENU_GROUPS = (
    ("fullscreen", "perf", "picture"),
    ("upload", "files", "push", "pull"),
    ("key-cad", "keys"),
    ("disconnect",),
)
_OTHER_KEYS = ("key-win", "key-alttab", "key-prtsc")
SETTINGS_LINE = 34
_PICTURE_LINES = ("screen", "lines", "fit", "fps", "mbps")
# Each list opens beside its line of the menu. The inbox grows with its files.
POPOVER_SIZES = {"keys": (176, 94), "files": (264, 75), "picture": (304, 180)}
SHARING_PILL_SIZE = (280, 40)
FLOATING_RIGHT_MARGIN = 12
SHARING_PILL_TOP_MARGIN = 12

DEFAULT_SCREEN_CANVAS_PROBE = (352, 320)
FULLSCREEN_TOP_PROBE = (576, 22)


def clamp_fab_pos(x, y, width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    max_x = max(EDGE_MARGIN, width - FAB_SIZE - EDGE_MARGIN)
    max_y = max(EDGE_MARGIN, height - FAB_SIZE - EDGE_MARGIN)
    return (
        round(min(max(x, EDGE_MARGIN), max_x)),
        round(min(max(y, EDGE_MARGIN), max_y)),
    )


def compute_overlay_layout(
    raw_fab=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    viewport=LAUNCHER_SIZE,
    popover="files",
    files=1,
):
    width, height = viewport

    def beside(left, own, needed):
        furthest = width - needed - EDGE_MARGIN
        right = left + own + OVERLAY_GAP
        x = right if right <= furthest else left - OVERLAY_GAP - needed
        return round(min(max(x, EDGE_MARGIN), max(EDGE_MARGIN, furthest)))

    def level(top, needed):
        return round(min(max(top, EDGE_MARGIN), max(EDGE_MARGIN, height - needed - EDGE_MARGIN)))

    fab = clamp_fab_pos(*raw_fab, width, height)
    menu = (beside(fab[0], FAB_SIZE, MENU_WIDTH), level(fab[1], MENU_HEIGHT))
    pop_w, pop_h = POPOVER_SIZES[popover]
    if popover == "files":
        pop_h += (max(1, min(files, 5)) - 1) * MENU_ROW
    return {
        "fab": fab,
        "menu": menu,
        "popover": (beside(menu[0], MENU_WIDTH, pop_w), level(menu[1] + _above(popover), pop_h)),
    }


def session_fab_point(
    pos=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    width=LAUNCHER_SIZE[0],
    height=LAUNCHER_SIZE[1],
):
    ox, oy = clamp_fab_pos(pos[0], pos[1], width, height)
    half = FAB_SIZE // 2
    return (ox + half, oy + half)


def _above(control):
    """The lines of the menu over this one."""
    above = 0
    for group in _MENU_GROUPS:
        if control in group:
            return above + group.index(control) * MENU_ROW
        above += len(group) * MENU_ROW + _MENU_LINE
    raise ValueError(f"unknown session menu control: {control}")


def _line(origin, above, width):
    return (origin[0] + width // 2, origin[1] + _MENU_FRAME + above + MENU_ROW // 2)


def session_menu_point(
    control,
    fab_pos=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    width=LAUNCHER_SIZE[0],
    height=LAUNCHER_SIZE[1],
):
    menu = compute_overlay_layout(fab_pos, (width, height))["menu"]
    return _line(menu, _above(control), MENU_WIDTH)


def session_popover_point(
    control,
    fab_pos=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    width=LAUNCHER_SIZE[0],
    height=LAUNCHER_SIZE[1],
):
    if control not in _OTHER_KEYS:
        raise ValueError(f"unknown session popover control: {control}")
    at = compute_overlay_layout(fab_pos, (width, height), popover="keys")["popover"]
    return _line(at, _OTHER_KEYS.index(control) * MENU_ROW, POPOVER_SIZES["keys"][0])


def inbox_download_point(
    row=0,
    files=1,
    fab_pos=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    width=LAUNCHER_SIZE[0],
    height=LAUNCHER_SIZE[1],
):
    layout = compute_overlay_layout(fab_pos, (width, height), popover="files", files=files)
    return _line(layout["popover"], row * MENU_ROW, POPOVER_SIZES["files"][0])


def picture_setting_point(
    line,
    from_right=0,
    fab_pos=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    width=LAUNCHER_SIZE[0],
    height=LAUNCHER_SIZE[1],
):
    """The last choice of a line of the picture settings, or one this far to the left of it."""
    left, top = compute_overlay_layout(fab_pos, (width, height), popover="picture")["popover"]
    below = _PICTURE_LINES.index(line) * SETTINGS_LINE + SETTINGS_LINE // 2
    return (left + POPOVER_SIZES["picture"][0] - 31 - from_right, top + _MENU_FRAME + below)


def remote_resolution_point(
    row,
    fab_pos=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    width=LAUNCHER_SIZE[0],
    height=LAUNCHER_SIZE[1],
):
    """A line of the open list with the resolutions of the other screen."""
    left, top = compute_overlay_layout(fab_pos, (width, height), popover="picture")["popover"]
    return _line((left, top), SETTINGS_LINE + row * MENU_ROW, POPOVER_SIZES["picture"][0])


def centered_origin(
    screen_width,
    screen_height,
    window_width=LAUNCHER_SIZE[0],
    window_height=LAUNCHER_SIZE[1],
):
    return ((screen_width - window_width) // 2, (screen_height - window_height) // 2)


def rail_tab_point(tab, height=LAUNCHER_SIZE[1], signed_in=True):
    x = RAIL_WIDTH // 2
    tabs = ["home", "org", "settings"] if signed_in else ["home", "settings"]
    if tab in tabs:
        return (x, 79 + 50 * tabs.index(tab))
    if tab == ("account" if signed_in else "login"):
        return (x, height - 35)
    raise ValueError(f"unknown rail tab: {tab}")


def account_menu_point(action, height=LAUNCHER_SIZE[1]):
    rows = ("password", "logout")
    return (RAIL_WIDTH + 90, height - 12 - 66 + _MENU_FRAME + MENU_ROW // 2 + MENU_ROW * rows.index(action))


def _page(width):
    """Left edge and width of the content of a page."""
    room = width - RAIL_WIDTH - 2 * PAGE_MARGIN
    content = min(room, PAGE_MAX_WIDTH)
    return RAIL_WIDTH + PAGE_MARGIN + (room - content) // 2, content


def form_point(control, width=LAUNCHER_SIZE[0]):
    """The fields and the button of the page to sign in on."""
    left, _ = _page(width)
    y = {"user": 117, "password": 182, "submit": 228}[control]
    return (left + 40, y)


def home_point(control, width=LAUNCHER_SIZE[0]):
    left, content = _page(width)
    half = content / 2
    # The two halves of the panel: this computer, and the way to another one.
    this, other = left + 18, left + half + 19
    password = this + (half - 36) * 0.54
    step = (this + 40, PAGE_TOP + 114)
    points = {
        "copy-number": (this + 50, PAGE_TOP + 49),
        "renew-random": (password + 38, PAGE_TOP + 49),
        # Both change what the button does.
        "share": step,
        "copy-invitation": step,
        "stop": step,
        # Left of the knob, where the switch shows its color.
        "unshare": (left + half - 40, PAGE_TOP + 23),
        "edge": (left + 9, PAGE_TOP + 90),
        "number": (other + 150, PAGE_TOP + 64),
        "secret": (other + 80, PAGE_TOP + 112),
        "dial": (left + content - 47, PAGE_TOP + 112),
        "add": (left + content - 24, PAGE_TOP + HERO_HEIGHT + 31),
    }
    if control not in points:
        raise ValueError(f"unknown control of the home page: {control}")
    x, y = points[control]
    return round(x), round(y)


def computer_point(action, index=0, width=LAUNCHER_SIZE[0]):
    """Something on the card of a computer, counted along the rows."""
    left, content = _page(width)
    columns = int((content + CARD_GAP) // (210 + CARD_GAP))
    card = (content - (columns - 1) * CARD_GAP) / columns
    row, column = divmod(index, columns)
    x = left + column * (card + CARD_GAP)
    y = COMPUTERS_TOP + row * (COMPUTER_HEIGHT + CARD_GAP)
    menu_top = y + 31
    points = {
        "picture": (x + card / 2, y + 56),
        "connect": (x + card - 32, y + 128),
        "light": (x + 15, y + 137),
        "more": (x + card - 16, y + 16),
        "rename": (x + card - 80, menu_top + 19),
        "remove": (x + card - 80, menu_top + 47),
        # The only entry in the menu of a computer that was reached by its number.
        "remove-recent": (x + card - 80, menu_top + 19),
    }
    if action not in points:
        raise ValueError(f"unknown action on a computer: {action}")
    x, y = points[action]
    return round(x), round(y)


def settings_point(control, width=LAUNCHER_SIZE[0], owned=False):
    left, content = _page(width)
    right = left + content - 14
    first = PAGE_TOP + 22 + SETTING_HEIGHT // 2
    row = lambda i: first + SETTING_HEIGHT * i
    # What belongs to the program stands below everything about sharing.
    program = lambda i: row((5 if owned else 4) + i) + 40
    points = {
        "password": (right - 22, row(0)),
        "change-password": (right - 62, row(0)),
        "each-use": (right - 42, row(1)),
        "daily": (right - 121, row(1)),
        "fps-120": (right - 29, row(2)),
        "fps-60": (right - 83, row(2)),
        "fps-30": (right - 133, row(2)),
        "belongs": (right - 22, row(4)),
        "autostart": (right - 22, program(0)),
        "chinese": (right - 24, program(1)),
        "server": (right - 22, program(2)),
    }
    if control not in points:
        raise ValueError(f"unknown setting: {control}")
    return points[control]


def org_point(control, row=1, width=LAUNCHER_SIZE[0], members=1, tabs=False):
    """`tabs` tells that names of several organizations stand over the members."""
    left, content = _page(width)
    top = PAGE_TOP + (35 if tabs else 0)
    points = {
        "invite": (left + content - 38, 29),
        "remove": (left + content - 36, top + MEMBER_HEIGHT // 2 + MEMBER_HEIGHT * row),
        "create": (left + 24, top + MEMBER_HEIGHT * members + 23),
        "join": (left + 90, top + MEMBER_HEIGHT * members + 23),
    }
    if control not in points:
        raise ValueError(f"unknown control of the organization page: {control}")
    return points[control]


def empty_add_point(width=LAUNCHER_SIZE[0]):
    """The button that stands where computers will be."""
    left, content = _page(width)
    return (left + content - 54, COMPUTERS_TOP + 32)


def elsewhere_point(width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    """The link of the dialog that adds this computer, for adding another one."""
    return (width // 2 - 135, height // 2 + 62)


def removal_confirm_point(width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    """The red button of a dialog that asks before something is removed."""
    return (width // 2 + 123, height // 2 + 36)


def sharing_pill_button_point(action="stop", screen_width=None):
    points = {"stop": (236, 20), "main": (22, 20)}
    if action not in points:
        raise ValueError(f"unknown sharing pill action: {action}")
    lx, ly = points[action]
    if screen_width is None:
        return (lx, ly)
    return (screen_width - FLOATING_RIGHT_MARGIN - SHARING_PILL_SIZE[0] + lx, SHARING_PILL_TOP_MARGIN + ly)


def hub_surface_probe_point(width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    """Bare page, right of the rail."""
    return (RAIL_WIDTH + 12, height // 2)


def modal_scrim_probe_point(width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    return (RAIL_WIDTH + 12, height - 12)


def window_canvas_probe_point(width=800, height=600):
    return canvas_point(width, height, 0.4125, 0.4567)


def session_release_point(height=664):
    return (3, height // 2)


def direct_surface_bounds(width, height, source_size=(800, 600)):
    src_w, src_h = source_size
    ratio = min(width / max(1, src_w), height / max(1, src_h))
    view_w = int(src_w * ratio + 0.5)
    view_h = int(src_h * ratio + 0.5)
    left = int((width - view_w) * 0.5 + 0.5)
    top = int((height - view_h) * 0.5 + 0.5)
    return (left, top, view_w, view_h)


def canvas_point(width, height, rx=0.5, ry=0.5, source_size=None):
    """A point in the picture, which is letterboxed when its source size is given."""
    if source_size is None:
        return (round(width * rx), round(height * ry))
    src_w, src_h = source_size
    scale = min(width / src_w, height / src_h)
    view_w = src_w * scale
    view_h = src_h * scale
    left = (width - view_w) / 2.0
    top = (height - view_h) / 2.0
    return (round(left + view_w * rx), round(top + view_h * ry))
