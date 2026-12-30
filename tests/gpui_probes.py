"""Recognizes Raydesk's own surfaces and test pictures by color."""


def is_twilight_slate(rgb):
    r, g, b = rgb
    return 30 <= r <= 68 and 36 <= g <= 78 and 52 <= b <= 104 and b > g > r


def is_hub_background(rgb):
    return is_twilight_slate(rgb)


def is_modal_scrim_clear(rgb):
    r, g, b = rgb
    return 38 <= r <= 54 and 46 <= g <= 62 and 64 <= b <= 84


def is_primary_accent(rgb):
    return 45 <= rgb[0] <= 100 and 82 <= rgb[1] <= 145 and rgb[2] >= 195


def bgrx_has_primary_accent(bgrx, min_hits=40):
    hits = 0
    for i in range(0, len(bgrx), 4):
        if is_primary_accent((bgrx[i + 2], bgrx[i + 1], bgrx[i])):
            hits += 1
            if hits >= min_hits:
                return True
    return False


def is_brand_blue(rgb):
    return rgb[0] <= 125 and 78 <= rgb[1] <= 185 and rgb[2] >= 195


def is_dominant_channel(rgb, index, high=150, low=115):
    return (
        rgb[index] > high
        and rgb[(index + 1) % 3] < low
        and rgb[(index + 2) % 3] < low
    )

