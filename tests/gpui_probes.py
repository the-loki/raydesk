"""Recognizes Raydesk's own surfaces and test pictures by color."""

PAGE = (27, 27, 30)
FLOATING = (37, 37, 41)
CONTROLLED = (46, 35, 38)


def is_close(rgb, wanted, tolerance=3):
    return all(abs(value - other) <= tolerance for value, other in zip(rgb, wanted))


def is_hub_background(rgb):
    """The bare page of the main window, without a dialog over it."""
    return is_close(rgb, PAGE)


def is_floating_surface(rgb):
    """A menu, a list beside it, or a dialog."""
    return is_close(rgb, FLOATING, 1)


def is_controlled_card(rgb):
    return is_close(rgb, CONTROLLED)


def is_yellow(rgb):
    """The logo and the button for the next step, also while the pointer is over it."""
    return rgb[0] >= 210 and 165 <= rgb[1] <= 220 and rgb[2] <= 95


def is_green(rgb):
    """The light of a computer that is online, and a switch that is on."""
    return rgb[1] >= 150 and rgb[0] <= 120 and rgb[2] <= 140


def is_dominant_channel(rgb, index, high=150, low=115):
    return (
        rgb[index] > high
        and rgb[(index + 1) % 3] < low
        and rgb[(index + 2) % 3] < low
    )
