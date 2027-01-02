// The gamepads here, which act on the other computer, and their motors, which programs there turn.

const PADS = 4
// Browsers have no events for gamepads, so this is how often they are looked at.
const PERIOD_MS = 4
// Nobody confirms a state, so copies of the last one follow after these gaps, and then for as long
// as there is a gamepad. Otherwise a button would stay down after the network had failed for longer.
const COPY_GAPS_MS = [20, 80, 450]
const REPEAT_MS = 500
// The host tells again before this is over if the motors are to turn on.
const RUMBLE_MS = 1000
const BUTTONS = 17
const TRIGGERS = [6, 7]
const AT_REST = {buttons: 0, sticks: [0, 0, 0, 0], triggers: [0, 0]}

function read(pad) {
    const bits = pad.buttons
        .slice(0, BUTTONS)
        .map((button, i) => (button.pressed && !TRIGGERS.includes(i) ? 1 << i : 0))
    const stick = value => Math.round(Math.max(-1, Math.min(1, value || 0)) * 32767)
    return {
        buttons: bits.reduce((all, bit) => all | bit, 0),
        sticks: AT_REST.sticks.map((_, i) => stick(pad.axes[i])),
        triggers: TRIGGERS.map(i => Math.round((pad.buttons[i]?.value || 0) * 255)),
    }
}

/**
 * Sends the state of all gamepads whenever it changes. isTaken tells whether the host emulates
 * them, or nothing before it has answered. They rest while the page is not in front.
 */
export function createGamepads({gamepads, isInFront, isTaken, send, onRefused, now}) {
    let seq = 0
    let last = JSON.stringify(Array(PADS).fill(null))
    let text = null
    let due = null
    let gaps = []
    let isRefused = false

    // Nobody knows where the buttons of the others are.
    const known = () => [...gamepads()].filter(pad => pad?.mapping === 'standard')

    return {
        // Whether there is anything to come back for.
        look() {
            const here = known()
            const taken = isTaken()
            if (taken === false && here.length && !isRefused) {
                isRefused = true
                onRefused()
            }
            if (!taken) return here.length > 0
            const pads = AT_REST.sticks.map((_, i) => {
                const pad = here.find(pad => pad.index === i)
                return pad ? (isInFront() ? read(pad) : AT_REST) : null
            })
            const state = JSON.stringify(pads)
            if (state !== last) {
                last = state
                text = JSON.stringify({type: 'gamepads', seq: ++seq >>> 0, pads})
                due = now()
                gaps = [...COPY_GAPS_MS]
            }
            if (due !== null && now() >= due) {
                send(text)
                const gap = gaps.shift() ?? (pads.some(Boolean) ? REPEAT_MS : null)
                due = gap && now() + gap
            }
            return here.length > 0 || due !== null
        },
        // Takes a message of the host if it is about the motors.
        receive(text) {
            let message
            try {
                message = JSON.parse(text)
            } catch {
                return
            }
            if (message?.type !== 'rumble' || !Array.isArray(message.motors)) return
            for (const pad of known()) {
                const [strong, weak] = message.motors[pad.index] ?? []
                const motors = pad.vibrationActuator
                if (!motors || !Number.isFinite(strong) || !Number.isFinite(weak)) continue
                const done = strong || weak
                    ? motors.playEffect('dual-rumble', {
                          duration: RUMBLE_MS,
                          strongMagnitude: Math.min(1, strong / 255),
                          weakMagnitude: Math.min(1, weak / 255),
                      })
                    : motors.reset()
                done?.catch(() => {})
            }
        },
    }
}

/** Looks at the gamepads for as long as there are any during the session. */
export function mountGamepads({on, ended, ...rest}) {
    const pads = createGamepads({
        ...rest,
        gamepads: () => navigator.getGamepads?.() ?? [],
        isInFront: () => document.hasFocus() && !document.hidden,
        now: () => performance.now(),
    })
    let timer = null
    const stop = () => {
        clearInterval(timer)
        timer = null
    }
    const start = () => {
        timer ??= setInterval(() => {
            if (!pads.look()) stop()
        }, PERIOD_MS)
    }
    on(window, 'gamepadconnected', start)
    ended.addEventListener('abort', stop)
    start()
    return pads
}
