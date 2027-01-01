"""Where things are in Raydesk's own windows, in window or screen coordinates."""

LAUNCHER_SIZE = (640, 432)
TOP_HEIGHT = 50
DOCK_HEIGHT = 54
PAGE_MARGIN = 20
TILE_GAP = 14
TILE_ROW_GAP = 18
TILE_CAPTION = 25
TILE_NARROWEST = 180
SETTING_HEIGHT = 46
MEMBER_HEIGHT = 38
FAB_SIZE = 30
FAB_DEFAULT_ORIGIN = 12
EDGE_MARGIN = 8
OVERLAY_GAP = 8
MENU_ROW = 26
MENU_WIDTH = 212
MENU_HEIGHT = 394
# Nothing leads to the resolutions of a computer that has only one.
MENU_HEIGHT_WITHOUT_SCREEN = MENU_HEIGHT - MENU_ROW
# Around the lines of a menu, and between its groups.
_MENU_FRAME = 5
_MENU_LINE = 9
_MENU_GROUPS = (
    ("fullscreen", "perf"),
    ("screen", "lines", "fps", "mbps", "fit"),
    ("upload", "files", "clipboard", "keys"),
    ("disconnect",),
)
# How many lines of a list are in sight before it scrolls.
LIST_ROWS = 7
_CLIPBOARD = ("push", "pull")
_KEYS = ("key-cad", "key-win", "key-alttab", "key-prtsc")
# Each list opens beside its line of the menu. The inbox grows with its files, and the lists with
# what the other computer offers.
POPOVER_SIZES = {
    "screen": (188, 62),
    "lines": (136, 36),
    "fps": (136, 88),
    "mbps": (136, 114),
    "fit": (136, 88),
    "files": (252, 71),
    "clipboard": (176, 62),
    "keys": (152, 114),
}
SHARING_PILL_SIZE = (248, 34)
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
    lines=None,
    screen=True,
):
    """`lines` is how many the list has, where that differs from the usual. `screen` tells whether
    the other computer offers resolutions."""
    width, height = viewport

    def beside(left, own, needed):
        furthest = width - needed - EDGE_MARGIN
        right = left + own + OVERLAY_GAP
        x = right if right <= furthest else left - OVERLAY_GAP - needed
        return round(min(max(x, EDGE_MARGIN), max(EDGE_MARGIN, furthest)))

    def level(top, needed):
        return round(min(max(top, EDGE_MARGIN), max(EDGE_MARGIN, height - needed - EDGE_MARGIN)))

    fab = clamp_fab_pos(*raw_fab, width, height)
    menu = (beside(fab[0], FAB_SIZE, MENU_WIDTH), level(fab[1], MENU_HEIGHT if screen else MENU_HEIGHT_WITHOUT_SCREEN))
    pop_w, pop_h = POPOVER_SIZES[popover]
    if lines is not None:
        pop_h = 2 * _MENU_FRAME + max(1, min(lines, LIST_ROWS)) * MENU_ROW
        # The folder stands below the files.
        pop_h += _MENU_LINE + MENU_ROW if popover == "files" else 0
    return {
        "fab": fab,
        "menu": menu,
        "popover": (beside(menu[0], MENU_WIDTH, pop_w), level(menu[1] + _above(popover, screen), pop_h)),
    }


def session_fab_point(
    pos=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    width=LAUNCHER_SIZE[0],
    height=LAUNCHER_SIZE[1],
):
    ox, oy = clamp_fab_pos(pos[0], pos[1], width, height)
    half = FAB_SIZE // 2
    return (ox + half, oy + half)


def _above(control, screen=True):
    """The lines of the menu over this one."""
    above = 0
    for group in _MENU_GROUPS:
        group = [each for each in group if screen or each != "screen"]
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
    screen=True,
):
    menu = compute_overlay_layout(fab_pos, (width, height), screen=screen)["menu"]
    return _line(menu, _above(control, screen), MENU_WIDTH)


def session_popover_point(
    control,
    fab_pos=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    width=LAUNCHER_SIZE[0],
    height=LAUNCHER_SIZE[1],
    screen=True,
):
    """A line of the list about the clipboard or the keys."""
    for popover, lines in (("clipboard", _CLIPBOARD), ("keys", _KEYS)):
        if control in lines:
            layout = compute_overlay_layout(fab_pos, (width, height), popover=popover, screen=screen)
            return _line(layout["popover"], lines.index(control) * MENU_ROW, POPOVER_SIZES[popover][0])
    raise ValueError(f"unknown session popover control: {control}")


def inbox_download_point(
    row=0,
    files=1,
    fab_pos=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    width=LAUNCHER_SIZE[0],
    height=LAUNCHER_SIZE[1],
    screen=True,
):
    layout = compute_overlay_layout(fab_pos, (width, height), "files", files, screen)
    return _line(layout["popover"], row * MENU_ROW, POPOVER_SIZES["files"][0])


def picture_choice_point(
    setting,
    row,
    choices,
    fab_pos=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    width=LAUNCHER_SIZE[0],
    height=LAUNCHER_SIZE[1],
    screen=True,
):
    """A line of the list with that many choices for a setting of the picture."""
    layout = compute_overlay_layout(fab_pos, (width, height), setting, choices, screen)
    return _line(layout["popover"], row * MENU_ROW, POPOVER_SIZES[setting][0])


def centered_origin(
    screen_width,
    screen_height,
    window_width=LAUNCHER_SIZE[0],
    window_height=LAUNCHER_SIZE[1],
):
    return ((screen_width - window_width) // 2, (screen_height - window_height) // 2)


def top_point(control, width=LAUNCHER_SIZE[0]):
    """The bar at the top: the address and what stands beside it, or the tabs of the settings."""
    points = {
        "logo": (22, 25),
        "address": (200, 25),
        "account": (width - 59, 25),
        "settings": (width - 27, 25),
        "back": (27, 25),
        "sharing-tab": (65, 25),
        "account-tab": (111, 25),
        "program-tab": (157, 25),
    }
    if control not in points:
        raise ValueError(f"unknown control of the top bar: {control}")
    return points[control]


def form_point(control, width=LAUNCHER_SIZE[0]):
    """The fields and the button to sign in with."""
    points = {
        "user": (width // 2, 176),
        "password": (width // 2, 237),
        # Right of the knob while the switch is off, and on its color while it is on.
        "keep-password": (width // 2 + 112, 272),
        "submit": (width // 2, 310),
    }
    return points[control]


def dock_point(control, width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    """The bar about this computer at the bottom of the first page."""
    middle = height - DOCK_HEIGHT // 2
    points = {
        # Left of the knob, where the switch shows its color while it is on.
        "share": (26, middle),
        "copy-number": (221, middle + 7),
        "renew-random": (334, middle + 7),
        "copy-invitation": (width - 60, middle),
        "stop": (width - 52, middle),
        "edge": (8, middle),
    }
    if control not in points:
        raise ValueError(f"unknown control of the bar about this computer: {control}")
    return points[control]


def computer_point(action, index=0, width=LAUNCHER_SIZE[0]):
    """Something about a computer, counted along the rows. Its menu opens below the three dots. The
    first one takes the room of four."""
    content = width - 2 * PAGE_MARGIN
    columns = int((content + TILE_GAP) // (TILE_NARROWEST + TILE_GAP))
    assert columns > 2, "The first picture is as wide as the window"
    tile = (content - (columns - 1) * TILE_GAP) / columns
    picture = tile * 9 / 16
    beside = 2 * (columns - 2)
    if index == 0:
        row, column = 0, 0
    elif index <= beside:
        row, column = divmod(index - 1, columns - 2)
        column += 2
    else:
        row, column = divmod(index - 1 - beside, columns)
        row += 2
    x = PAGE_MARGIN + column * (tile + TILE_GAP)
    y = TOP_HEIGHT + 6 + row * (picture + TILE_CAPTION + TILE_ROW_GAP)
    if index == 0:
        tile = 2 * tile + TILE_GAP
        picture = 2 * picture + TILE_CAPTION + TILE_ROW_GAP
    menu = y + 30 + _MENU_FRAME
    points = {
        "connect": (x + tile / 2, y + picture / 2),
        "light": (x + 3, y + picture + 16),
        "more": (x + tile - 16, y + 16),
        "rename": (x + tile - 80, menu + MENU_ROW / 2),
        "remove": (x + tile - 80, menu + MENU_ROW * 1.5),
        # The only entry in the menu of a computer that was reached by its number.
        "remove-recent": (x + tile - 80, menu + MENU_ROW / 2),
    }
    if action not in points:
        raise ValueError(f"unknown action on a computer: {action}")
    x, y = points[action]
    return round(x), round(y)


def settings_point(control, width=LAUNCHER_SIZE[0]):
    """The tab and the place of a setting."""
    right = width - PAGE_MARGIN
    row = lambda i: TOP_HEIGHT + 4 + SETTING_HEIGHT * i + SETTING_HEIGHT // 2
    points = {
        "password": ("sharing", right - 17, row(0)),
        "change-password": ("sharing", right - 50, row(0)),
        "each-use": ("sharing", right - 38, row(1)),
        "daily": ("sharing", right - 110, row(1)),
        "fps-120": ("sharing", right - 27, row(2)),
        "fps-60": ("sharing", right - 75, row(2)),
        "fps-30": ("sharing", right - 120, row(2)),
        "belongs": ("sharing", right - 24, row(4)),
        "fullscreen": ("program", right - 17, row(0)),
        "autostart": ("program", right - 17, row(1)),
        "chinese": ("program", right - 22, row(2)),
        "server": ("program", right - 12, row(3)),
    }
    if control not in points:
        raise ValueError(f"unknown setting: {control}")
    return points[control]


def account_point(control, row=1, width=LAUNCHER_SIZE[0], members=1):
    """What the account offers while someone is signed in."""
    right = width - PAGE_MARGIN
    first = TOP_HEIGHT + 4 + SETTING_HEIGHT // 2
    people = TOP_HEIGHT + 4 + SETTING_HEIGHT + 8 + 34
    below = people + MEMBER_HEIGHT * members + 21
    points = {
        "password": (right - 88, first),
        "logout": (right - 24, first),
        "invite": (right - 24, people - 17),
        "remove": (right - 12, people + MEMBER_HEIGHT * row + MEMBER_HEIGHT // 2),
        "create": (PAGE_MARGIN + 24, below),
        "join": (PAGE_MARGIN + 88, below),
    }
    if control not in points:
        raise ValueError(f"unknown control of the account: {control}")
    return points[control]


def empty_add_point(width=LAUNCHER_SIZE[0]):
    """The button below the picture that stands where computers will be."""
    return (width - PAGE_MARGIN - 30, TOP_HEIGHT + 6 + 216 + 14 + 18)


def elsewhere_point(width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    """The link of the dialog that adds this computer, for adding another one."""
    return (width // 2 - 95, height // 2 + 66)


def removal_confirm_point(width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    """The red button of a dialog that asks before something is removed."""
    return (width // 2 + 99, height // 2 + 36)


def sharing_pill_button_point(action="stop", screen_width=None):
    points = {"stop": (210, 17), "main": (18, 17)}
    if action not in points:
        raise ValueError(f"unknown sharing pill action: {action}")
    lx, ly = points[action]
    if screen_width is None:
        return (lx, ly)
    return (screen_width - FLOATING_RIGHT_MARGIN - SHARING_PILL_SIZE[0] + lx, SHARING_PILL_TOP_MARGIN + ly)


def hub_surface_probe_point(width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    """Bare page beside its content."""
    return (8, height // 2)


modal_scrim_probe_point = hub_surface_probe_point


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
