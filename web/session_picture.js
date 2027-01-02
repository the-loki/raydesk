// What the user sets about the picture of a session, and what the host tells about it.

const SAVED = 'raydesk-picture'
const FITS = ['contain', 'stretch', 'original']
const MOUSE = ['auto', 'captured', 'free']
const LINES = [1440, 1080, 720]
const RATES = [30, 60, 120]
const MEGABITS = [5, 15, 30, 50]
const MAX_SCREENS = 32
const MAX_NAME = 32

const number = value => (Number.isInteger(value) && value > 0 ? value : null)

function load(storage) {
    let saved
    try {
        saved = JSON.parse(storage.getItem(SAVED)) || {}
    } catch {
        saved = {}
    }
    return {
        fit: FITS.includes(saved.fit) ? saved.fit : 'contain',
        mouse: MOUSE.includes(saved.mouse) ? saved.mouse : 'auto',
        fps: number(saved.fps),
        mbps: number(saved.mbps),
        lines: number(saved.lines),
        sound: saved.sound !== false,
    }
}

const isWithin = (value, most) => number(value) !== null && value <= most
const isSize = value =>
    Array.isArray(value) && value.length === 2 && value.every(side => number(side) !== null)

// What can be shown of a report, or null if it makes no sense.
function checked(report) {
    const {codec, encoder, encodeMs, delayMs, fps, mbps, screen, screens} = report
    const sizes = screens.slice(0, MAX_SCREENS)
    const isValid =
        Number.isFinite(encodeMs) &&
        Number.isFinite(delayMs) &&
        isWithin(fps, 120) &&
        isWithin(mbps, 100) &&
        [screen, ...sizes].every(isSize)
    if (!isValid) return null
    return {
        codec: String(codec).slice(0, MAX_NAME),
        encoder: String(encoder).slice(0, MAX_NAME),
        encodeMs,
        delayMs,
        fps,
        mbps,
        screen,
        screens: sizes,
        fullMouse: report.fullMouse === true,
        pointerHidden: report.pointerHidden === true,
        gamepads: report.gamepads === true,
        sound: report.sound === true,
    }
}

// The usual choices, and the one in force if it is none of them.
const withCurrent = (choices, current) =>
    [...new Set(current ? [...choices, current] : choices)].sort((a, b) => a - b)

/**
 * The settings of one session. All but the resolution of the other screen are remembered for the
 * next one. An older host never reports, and is asked for nothing.
 */
export function createPicture({storage, send}) {
    const kept = load(storage)
    let screen = null
    let original = null
    let report = null
    let revision = 0

    function ask() {
        const {fps, mbps, lines} = kept
        const sound = report.sound && kept.sound
        send(JSON.stringify({type: 'video', revision: ++revision, fps, mbps, lines, screen, sound}))
    }

    return {
        report: () => report,
        fit: () => kept.fit,
        // Games hide the pointer and only want to know how far the mouse moves.
        capturesMouse() {
            if (!report?.fullMouse) return false
            return kept.mouse === 'auto' ? report.pointerHidden : kept.mouse === 'captured'
        },
        // Whether the message was a report of the host.
        receive(text) {
            let message
            try {
                message = JSON.parse(text)
            } catch {
                return false
            }
            if (message?.type !== 'report' || !Array.isArray(message.screens)) return false
            const valid = checked(message)
            if (!valid) return true
            const first = report === null
            report = valid
            if (first) {
                original = report.screen
                if (kept.fps || kept.mbps || kept.lines || (report.sound && kept.sound)) ask()
            }
            return true
        },
        set(name, value) {
            if (name === 'screen') screen = value
            else {
                kept[name] = value
                storage.setItem(SAVED, JSON.stringify(kept))
            }
            if (report && name !== 'fit' && name !== 'mouse') ask()
        },
        // What there is to choose from, and what is chosen. Only the fit works with older hosts.
        choices() {
            if (!report) return {fit: [FITS, kept.fit]}
            const fps = kept.fps ?? report.fps
            const mbps = kept.mbps ?? report.mbps
            const fewer = LINES.filter(lines => lines < report.screen[1])
            return {
                fit: [FITS, kept.fit],
                ...(report.sound && {sound: [[true, false], kept.sound]}),
                ...(report.fullMouse && {mouse: [MOUSE, kept.mouse]}),
                lines: [[null, ...fewer], fewer.includes(kept.lines) ? kept.lines : null],
                fps: [withCurrent(RATES, fps), fps],
                mbps: [withCurrent(MEGABITS, mbps), mbps],
                screen: [report.screens, screen, original],
            }
        },
    }
}

/**
 * Where a picture shows that keeps one pixel for each of the screen. A larger one than the stage
 * follows the pointer, so that its edges come into sight where the pointer reaches those of the stage.
 */
export function originalArea(size, density, stage, pointer) {
    const axis = (length, room, at) => {
        const part = length <= room ? 1 / 2 : Math.min(1, Math.max(0, at / room))
        return room * part - length * part
    }
    const width = size.width / density
    const height = size.height / density
    return {
        x: Math.round(axis(width, stage.width, pointer.x)),
        y: Math.round(axis(height, stage.height, pointer.y)),
        width,
        height,
    }
}
