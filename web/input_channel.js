const DELTA_LINE = 1
const DELTA_PAGE = 2
const BUTTON_MASKS = [1, 4, 2, 8, 16]
// How long keys wait behind a paste whose contents are still on their way.
const PASTE_WAIT_MS = 2000
// How long an application gets to fetch what it pastes before the next key.
const PASTE_PAUSE_MS = 150
const MODIFIERS = {Control: 'ctrlKey', Shift: 'shiftKey', Alt: 'altKey', Meta: 'metaKey'}
const modifierFlag = code => MODIFIERS[code.replace(/Left|Right/, '')]

function defaultSchedule(fn, delayMs) {
    const id = setTimeout(fn, delayMs)
    return () => clearTimeout(id)
}

export function mapViewportPoint(event, rect, videoWidth, videoHeight, clamp = false) {
    if (!videoWidth || !videoHeight || !rect) return null
    const scale = Math.min(rect.width / videoWidth, rect.height / videoHeight)
    if (!scale || !Number.isFinite(scale)) return null
    const w = videoWidth * scale
    const h = videoHeight * scale
    const x = (event.clientX - rect.left - (rect.width - w) / 2) / w
    const y = (event.clientY - rect.top - (rect.height - h) / 2) / h
    if (!clamp && (x < 0 || x >= 1 || y < 0 || y >= 1)) return null
    const axis = n => Math.min(65535, Math.max(0, Math.round(n * 65535)))
    return {x: axis(x), y: axis(y)}
}

export function createInputChannel({
    sendControl,
    sendPointer,
    isControlOpen = () => true,
    isPointerOpen = () => true,
    pointerBufferedAmount = () => 0,
    now = () => performance.now(),
    schedule = defaultSchedule,
    requestVideoFrame = null,
    isVideoActive = () => true,
    isPageVisible = () => true,
}) {
    let closed = false
    let seq = 0
    // How far the captured mouse has moved since the beginning, which makes up for lost messages.
    const moved = {x: 0, y: 0}
    let order = 0
    let afterPointer = 0
    let orderedMotion = false
    let positionedWheel = false
    let refreshVideo = false
    let cancelProbe = null
    let held = 0
    // All but the side buttons, which older hosts do not know.
    let known = 7
    let wheelX = 0
    let wheelY = 0
    let wheelUnit
    let remoteCopy = false
    let paste = null
    // Terminals paste with Shift held too.
    let pasteShift = false
    // The modifiers that are held here, and whether a paste released them on the other side.
    const modifiers = new Set()
    let released = false
    const copies = new Map()

    function clearCopy(id) {
        const cancel = copies.get(id)
        if (cancel) {
            cancel()
            copies.delete(id)
        }
    }

    function watchVideo() {
        if (!refreshVideo || cancelProbe || !requestVideoFrame || !isPageVisible()) return
        let active = true
        let cancelTimer = null
        let remaining = 12
        const cancelFrame = requestVideoFrame(stop)

        function stop() {
            if (!active) return
            active = false
            cancelTimer?.()
            cancelTimer = null
            cancelFrame?.()
            cancelProbe = null
        }

        function tick() {
            if (!active) return
            if (closed || !isPageVisible() || !isVideoActive() || !isPointerOpen()) {
                stop()
                return
            }
            if (pointerBufferedAmount() <= 8192) sendPointer('{"type":"refresh"}')
            if (--remaining === 0) {
                stop()
                return
            }
            cancelTimer = schedule(tick, 100)
        }

        cancelTimer = schedule(tick, 100)
        cancelProbe = stop
    }

    function resend(id, copy) {
        const start = now()
        let watched = false
        const gaps = id === 0 ? [80, 450] : null

        function retry() {
            const age = now() - start
            if (closed || !isPointerOpen() || age >= 900) {
                copies.delete(id)
                return
            }
            if (!watched && age >= 90) {
                watchVideo()
                watched = true
            }
            if (pointerBufferedAmount() <= 8192) sendPointer(copy)
            // Retry isolated actions promptly and back off when more input is outstanding.
            const delay = gaps ? gaps.shift() : copies.size <= 4 ? 40 : 90
            if (delay) copies.set(id, schedule(retry, delay))
            else copies.delete(id)
        }

        clearCopy(id)
        copies.set(id, schedule(retry, id === 0 ? 20 : 4))
    }

    function send(event) {
        if (closed) return
        // Ordered actions start at one; slot zero tracks only the latest cursor position.
        if (['move', 'moveBy', 'button', 'buttonBy', 'wheelAt', 'reset'].includes(event.type)) {
            clearCopy(0)
        }
        if (event.type === 'move' || event.type === 'moveBy') {
            if (!isPointerOpen()) return
            const text = JSON.stringify(afterPointer ? {order: afterPointer, input: event} : event)
            if (pointerBufferedAmount() <= 4096) sendPointer(text)
            resend(0, text)
            return
        }
        if (!isControlOpen()) return
        sendControl(JSON.stringify(event))
        const id = ++order
        if (orderedMotion && ['button', 'buttonBy', 'wheelAt'].includes(event.type)) {
            afterPointer = id
        }
        if (copies.size < 64) {
            resend(id, JSON.stringify({order: id, input: event}))
        }
    }

    function sendButtons(type, place, buttons) {
        for (let button = 0; button < BUTTON_MASKS.length; button++) {
            const mask = BUTTON_MASKS[button]
            if ((held ^ buttons) & mask) {
                const down = Boolean(buttons & mask)
                // A click may change where a paste would go, so it goes ahead instead of it.
                if (down) paste?.finish(false)
                send({type, ...place, seq: ++seq >>> 0, button, down})
            }
        }
        held = buttons
    }

    function releaseAll() {
        held = 0
        wheelX = 0
        wheelY = 0
        remoteCopy = false
        send({type: 'reset'})
    }

    function reset() {
        paste?.cancelTimer()
        paste = null
        modifiers.clear()
        released = false
        releaseAll()
    }

    // Keys stay behind a paste that is still on its way.
    function sendKey(code, down) {
        if (paste && (down || paste.keys.length)) {
            if (!paste.late) {
                paste.keys.push({type: 'key', code, down})
                return
            }
            paste.finish(false)
        }
        send({type: 'key', code, down})
    }

    function pressModifiersAgain(event) {
        if (!released) return
        released = false
        for (const code of modifiers) {
            if (code !== event.code && event[modifierFlag(code)]) sendKey(code, true)
        }
    }

    function sendPaste() {
        const codes = pasteShift ? ['ControlLeft', 'ShiftLeft', 'KeyV'] : ['ControlLeft', 'KeyV']
        for (const code of codes) send({type: 'key', code, down: true})
        for (const code of codes.reverse()) send({type: 'key', code, down: false})
    }

    function startPaste() {
        releaseAll()
        released = true
        const current = {keys: [], late: false, arrived: false}
        current.cancelTimer = schedule(() => {
            if (current.keys.length) current.finish(false)
            else current.late = true
        }, PASTE_WAIT_MS)
        current.finish = arrived => {
            if (paste !== current) return
            current.cancelTimer()
            if (arrived) {
                current.arrived = true
                current.late = false
                pasteAndPause()
                return
            }
            paste = null
            // Without the new contents, a repeated shortcut would paste old ones.
            for (const key of current.keys) {
                if (key !== 'paste') send(key)
                else if (current.arrived) sendPaste()
            }
        }
        // The next keys follow after a pause, up to another paste among them.
        function pasteAndPause() {
            sendPaste()
            current.cancelTimer = schedule(() => {
                while (current.keys.length) {
                    const key = current.keys.shift()
                    if (key === 'paste') {
                        pasteAndPause()
                        return
                    }
                    send(key)
                }
                paste = null
            }, PASTE_PAUSE_MS)
        }
        paste?.cancelTimer()
        paste = current
        return current.finish
    }

    return {
        negotiate(capabilities = {}) {
            orderedMotion = capabilities.orderedMotion === true
            positionedWheel = capabilities.positionedWheel === true
            refreshVideo = capabilities.refreshVideo === true
        },
        useSideButtons(on) {
            known = on ? 31 : 7
        },
        acknowledge(data) {
            if (typeof data !== 'string' || !/^\d{1,16}$/.test(data)) return false
            clearCopy(Number(data))
            return true
        },
        send,
        // Something of which only the newest counts, like a position.
        sendState(text) {
            if (!closed && isPointerOpen() && pointerBufferedAmount() <= 8192) sendPointer(text)
        },
        pointer(kind, event, rect, videoWidth, videoHeight) {
            if (event.isPrimary === false) return {isHeld: false}
            const pos = mapViewportPoint(event, rect, videoWidth, videoHeight, held !== 0)
            if (!pos) return {isHeld: false}
            const buttons = (event.buttons || 0) & known
            // Ignore drags that began outside the remote screen.
            if (kind !== 'pointerdown' && !held && buttons) return {isHeld: false}
            if (held !== buttons) sendButtons('button', pos, buttons)
            else if (kind === 'pointermove') send({type: 'move', ...pos, seq: ++seq >>> 0})
            return {isHeld: held !== 0}
        },
        // Any event of a mouse that has no place, only movements and buttons.
        captured(event) {
            const steps = () => ({x: Math.trunc(moved.x) | 0, y: Math.trunc(moved.y) | 0})
            const before = steps()
            moved.x += event.movementX || 0
            moved.y += event.movementY || 0
            const now = steps()
            const buttons = (event.buttons || 0) & known
            if (held !== buttons) sendButtons('buttonBy', now, buttons)
            else if (now.x !== before.x || now.y !== before.y) {
                send({type: 'moveBy', ...now, seq: ++seq >>> 0})
            }
            return {isHeld: held !== 0}
        },
        lostPointerCapture() {
            if (held) reset()
        },
        wheel(event, rect, videoWidth, videoHeight) {
            // A captured mouse scrolls wherever the pointer is there.
            const pos = rect && mapViewportPoint(event, rect, videoWidth, videoHeight, false)
            if (rect && !pos) return false
            const unit =
                event.deltaMode === DELTA_LINE ? 3 : event.deltaMode === DELTA_PAGE ? 1 / 8 : 80
            if (unit !== wheelUnit) {
                wheelUnit = unit
                wheelX = 0
                wheelY = 0
            }
            // Accumulate trackpad motion while keeping a single wheel detent at one tick.
            const amount = d =>
                unit === 80 && Math.abs(d) >= unit ? Math.trunc(d / unit) * unit : d
            wheelX += amount(event.deltaX || 0)
            wheelY += amount(event.deltaY || 0)
            const ticks = d => Math.max(-8, Math.min(8, Math.trunc(d / unit)))
            const dx = ticks(wheelX)
            const dy = ticks(wheelY)
            wheelX %= unit
            wheelY %= unit
            if (!dx && !dy) return false
            if (pos && positionedWheel) send({type: 'wheelAt', ...pos, seq: ++seq >>> 0, dx, dy})
            else send({type: 'wheel', dx, dy})
            return true
        },
        key(kind, event) {
            const {code} = event
            const down = kind === 'keydown'
            if (modifierFlag(code)) {
                if (down) modifiers.add(code)
                else modifiers.delete(code)
            }
            if (down && event.ctrlKey && !event.altKey && (code === 'KeyC' || code === 'KeyX')) {
                remoteCopy = true
            }
            // Keep an in-session copy and paste entirely on the remote desktop.
            if (
                code === 'KeyV' &&
                !event.altKey &&
                (event.metaKey || (event.ctrlKey && !remoteCopy))
            ) {
                const typed = paste?.keys.some(key => key === 'paste' || !modifierFlag(key.code))
                if (!down || !paste || (paste.arrived && !typed)) {
                    pasteShift = event.shiftKey
                    return {handled: false}
                }
                // These are still the newest contents, so only the shortcut comes again.
                if (!event.repeat && !paste.late) {
                    paste.keys.push('paste')
                    released = true
                }
                return {handled: true}
            }
            if (!event.repeat) {
                if (down) pressModifiersAgain(event)
                sendKey(code, down)
            }
            return {handled: true}
        },
        startPaste,
        // What was copied there is newer than what is here, until the focus was elsewhere.
        remoteCopied(has = true) {
            remoteCopy = has
        },
        reset,
        close() {
            if (closed) return
            closed = true
            cancelProbe?.()
            paste?.cancelTimer()
            paste = null
            for (const cancel of copies.values()) cancel()
            copies.clear()
        },
    }
}
