const DELTA_LINE = 1
const DELTA_PAGE = 2
const BUTTON_MASKS = [1, 4, 2]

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
    let order = 0
    let afterPointer = 0
    let orderedMotion = false
    let positionedWheel = false
    let refreshVideo = false
    let cancelProbe = null
    let held = 0
    let wheelX = 0
    let wheelY = 0
    let wheelUnit
    let remoteCopy = false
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
        if (['move', 'button', 'wheelAt', 'reset'].includes(event.type)) {
            clearCopy(0)
        }
        if (event.type === 'move') {
            if (!isPointerOpen()) return
            const text = JSON.stringify(afterPointer ? {order: afterPointer, input: event} : event)
            if (pointerBufferedAmount() <= 4096) sendPointer(text)
            resend(0, text)
            return
        }
        if (!isControlOpen()) return
        sendControl(JSON.stringify(event))
        const id = ++order
        if (orderedMotion && (event.type === 'button' || event.type === 'wheelAt')) {
            afterPointer = id
        }
        if (copies.size < 64) {
            resend(id, JSON.stringify({order: id, input: event}))
        }
    }

    function reset() {
        held = 0
        wheelX = 0
        wheelY = 0
        remoteCopy = false
        send({type: 'reset'})
    }

    return {
        negotiate(capabilities = {}) {
            orderedMotion = capabilities.orderedMotion === true
            positionedWheel = capabilities.positionedWheel === true
            refreshVideo = capabilities.refreshVideo === true
        },
        acknowledge(data) {
            if (typeof data !== 'string' || !/^\d{1,16}$/.test(data)) return false
            clearCopy(Number(data))
            return true
        },
        send,
        pointer(kind, event, rect, videoWidth, videoHeight) {
            if (event.isPrimary === false) return {captured: false}
            const pos = mapViewportPoint(event, rect, videoWidth, videoHeight, held !== 0)
            if (!pos) return {captured: false}
            const buttons = (event.buttons || 0) & 7
            let captured = false
            if (kind === 'pointerdown' && buttons) {
                captured = true
            } else if (!held && buttons) {
                // Ignore drags that began outside the remote screen.
                return {captured: false}
            }
            if (held === buttons) {
                if (kind === 'pointermove') send({type: 'move', ...pos, seq: ++seq >>> 0})
                return {captured}
            }
            for (let button = 0; button < BUTTON_MASKS.length; button++) {
                const mask = BUTTON_MASKS[button]
                if ((held ^ buttons) & mask) {
                    send({
                        type: 'button',
                        ...pos,
                        seq: ++seq >>> 0,
                        button,
                        down: Boolean(buttons & mask),
                    })
                }
            }
            held = buttons
            return {captured}
        },
        lostPointerCapture() {
            if (held) reset()
        },
        wheel(event, rect, videoWidth, videoHeight) {
            const pos = mapViewportPoint(event, rect, videoWidth, videoHeight, false)
            if (!pos) return false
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
            if (positionedWheel) send({type: 'wheelAt', ...pos, seq: ++seq >>> 0, dx, dy})
            else send({type: 'wheel', dx, dy})
            return true
        },
        key(kind, event) {
            if (
                kind === 'keydown' &&
                event.ctrlKey &&
                !event.shiftKey &&
                !event.altKey &&
                (event.code === 'KeyC' || event.code === 'KeyX')
            ) {
                remoteCopy = true
            }
            // Keep an in-session copy and paste entirely on the remote desktop.
            if (
                event.code === 'KeyV' &&
                (event.metaKey || (event.ctrlKey && !remoteCopy)) &&
                !event.shiftKey
            ) {
                return {handled: false}
            }
            if (!event.repeat) {
                send({type: 'key', code: event.code, down: kind === 'keydown'})
            }
            return {handled: true}
        },
        reset,
        close() {
            if (closed) return
            closed = true
            cancelProbe?.()
            for (const cancel of copies.values()) cancel()
            copies.clear()
        },
    }
}
