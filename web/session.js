import {$, notice} from './dom.js'
import {t} from './i18n.js'
import {createInputChannel, mapViewportPoint} from './input_channel.js'
import {mountOverlay} from './session_controls.js'
import {mountGamepads} from './session_gamepads.js'
import {mountMouse} from './session_mouse.js'
import {createPeer} from './session_peer.js'
import {createPicture} from './session_picture.js'
import {mountPicture} from './session_picture_view.js'
import {showTelemetry, summarizeTelemetry} from './session_telemetry.js'
import {transfers} from './transfer.js'

function wireInput({video, on, overlay, mouse, inputChannel, area}) {
    on(video, 'contextmenu', e => e.preventDefault())
    // The side buttons would leave the page.
    for (const name of ['mousedown', 'mouseup']) {
        on(video, name, e => {
            if (e.button > 2) e.preventDefault()
        })
    }
    // The picture shows the remote pointer already, but not the edges beside it.
    on(video, 'pointermove', e => {
        const inside = mapViewportPoint(e, ...area()) !== null
        video.toggleAttribute('data-over-picture', inside)
    })
    for (const name of ['pointerdown', 'pointermove', 'pointerup']) {
        on(video, name, e => {
            if (!e.isPrimary) return
            if (name === 'pointerdown') overlay.closeMenu()
            if (mouse.isIdle(e)) return
            // Fingers and pens always have a place.
            const {isHeld} =
                mouse.isWanted() && e.pointerType === 'mouse'
                    ? inputChannel.captured(e)
                    : inputChannel.pointer(name, e, ...area())
            if (isHeld) {
                e.preventDefault()
                video.focus()
                if (video.paused) video.play()
                // So the release arrives from outside the picture as well.
                if (!mouse.isLocked()) video.setPointerCapture(e.pointerId)
            }
        })
    }
    // A lock takes over from it while the buttons stay down.
    on(video, 'lostpointercapture', () => {
        if (!mouse.isLocked()) inputChannel.lostPointerCapture()
    })

    on(video, 'wheel', e => {
        e.preventDefault()
        inputChannel.wheel(e, ...(mouse.isWanted() ? [] : area()))
    })

    on(video, 'keydown', e => {
        if (overlay.shortcut(e)) return
        if (inputChannel.key('keydown', e).handled) e.preventDefault()
    })
    on(video, 'keyup', e => {
        if (overlay.released(e) || inputChannel.key('keyup', e).handled) e.preventDefault()
    })

    for (const name of ['blur', 'pointercancel']) on(video, name, () => inputChannel.reset())
    on(window, 'blur', () => inputChannel.reset())
}

const PICTURE_WIDTH = 480

/** The frame that the video shows now, small enough to be kept, or null before the first one. */
function lastPicture(video) {
    if (!video.videoWidth) return null
    const canvas = document.createElement('canvas')
    canvas.width = PICTURE_WIDTH
    canvas.height = Math.round((PICTURE_WIDTH * video.videoHeight) / video.videoWidth)
    canvas.getContext('2d').drawImage(video, 0, 0, canvas.width, canvas.height)
    return canvas
}

/**
 * Runs one session. At its end, finish gets the last picture if there was one, a message if the
 * user did not end it, and whether a wrong password was the reason.
 */
export function connect(device, secret, finish) {
    const view = $('session')
    const video = $('screen')
    // Its parts measure the page as soon as they are mounted.
    view.hidden = false
    const url = new URL('/api/control/' + device.id, location.href)
    url.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:'
    const signal = new WebSocket(url)
    const lifecycle = new AbortController()
    const ended = lifecycle.signal
    const on = (target, type, handler, opts) =>
        target.addEventListener(type, handler, {signal: ended, ...opts})
    const sound = new Audio()
    let statusTimer, lastInbound, files

    const inputChannel = createInputChannel({
        isControlOpen: () => peer.control?.readyState === 'open',
        isPointerOpen: () => peer.pointer?.readyState === 'open',
        pointerBufferedAmount: () => peer.pointer?.bufferedAmount ?? Infinity,
        sendControl: text => peer.control.send(text),
        sendPointer: text => peer.pointer.send(text),
        requestVideoFrame: video.requestVideoFrameCallback
            ? cb => {
                  const handle = video.requestVideoFrameCallback(cb)
                  return () => video.cancelVideoFrameCallback(handle)
              }
            : null,
        isVideoActive: () => !document.hidden && !video.paused,
        isPageVisible: () => !document.hidden,
    })

    const picture = createPicture({
        storage: localStorage,
        send: text => peer.control.send(text),
    })
    const pictureView = mountPicture({
        view,
        video,
        on,
        picture,
        onChosen: () => mouse.update(),
    })

    const overlay = mountOverlay({
        view,
        video,
        on,
        showChoices: pictureView.show,
        onMenu: () => mouse.update(),
        onOpened({menuOpen}) {
            refreshStatus()
            if (menuOpen) files?.refreshInbox()
        },
        onCombo(codes) {
            for (const code of codes) inputChannel.send({type: 'key', code, down: true})
            for (const code of [...codes].reverse()) {
                inputChannel.send({type: 'key', code, down: false})
            }
        },
        onEnd: () => close(),
    })

    const mouse = mountMouse({
        video,
        on,
        isWanted: () => picture.capturesMouse(),
        isMenuOpen: () => view.dataset.menu === 'open',
        onEscape() {
            for (const down of [true, false]) inputChannel.send({type: 'key', code: 'Escape', down})
        },
    })
    for (const name of ['focus', 'blur']) on(video, name, () => mouse.update())

    const gamepads = mountGamepads({
        on,
        ended,
        isTaken: () => picture.report()?.gamepads,
        send: text => inputChannel.sendState(text),
        onRefused: () => notice(t('session.no_gamepads')),
    })

    const peer = createPeer({
        signal,
        on,
        ended,
        inputChannel,
        onOpening() {
            statusTimer = setInterval(refreshStatus, 1000)
        },
        onConnected() {
            $('waiting').textContent = t('session.waiting_remote')
            refreshStatus()
        },
        onFailed: () => close(t('error.session.media_failed')),
        onTrack(track) {
            if (track.kind === 'audio') {
                // Together with the picture, each would wait for the other one.
                sound.srcObject = new MediaStream([track])
                // Some browsers play sound only from within a click or a key press.
                const play = () => sound.play()
                play().catch(() => {
                    for (const type of ['pointerdown', 'keydown'])
                        on(document, type, () => play().catch(() => {}), {once: true, capture: true})
                })
                return
            }
            video.srcObject = new MediaStream([track])
            video.play().catch(() => notice(t('session.click_to_play')))
        },
        onReport(text) {
            if (!picture.receive(text)) return gamepads.receive(text)
            pictureView.draw()
            overlay.relayout()
            inputChannel.useSideButtons(picture.report()?.fullMouse)
            mouse.update()
        },
        onFiles(channel) {
            files = transfers(channel, on, inputChannel, ended, overlay)
        },
    })

    async function status() {
        const stats = await peer.stats()
        if (ended.aborted) return
        const summary = summarizeTelemetry(stats, lastInbound, picture.report())
        if (summary.inbound) lastInbound = summary.inbound
        showTelemetry(summary)
    }

    function refreshStatus() {
        status().catch(() => {})
    }

    function close(message, wrongPassword = false) {
        if (ended.aborted) return
        const last = lastPicture(video)
        lifecycle.abort()
        clearInterval(statusTimer)
        inputChannel.close()
        signal.close()
        peer.close()
        video.srcObject = sound.srcObject = null
        video.removeAttribute('data-over-picture')
        showTelemetry(summarizeTelemetry(null, null))
        $('waiting-name').textContent = $('device-title').textContent = ''
        if (document.fullscreenElement) document.exitFullscreen().catch(() => {})
        if (document.pointerLockElement) document.exitPointerLock()
        view.hidden = true
        finish({message, wrongPassword, picture: last})
    }

    $('waiting-name').textContent = device.name
    $('waiting').textContent = t('session.waiting_host')
    $('connecting').hidden = false
    $('device-title').textContent = device.name
    overlay.focusVideo()

    let chain = Promise.resolve()
    signal.onopen = () => {
        if (secret) signal.send(JSON.stringify({type: 'unlock', secret}))
    }
    signal.onmessage = event => {
        const message = JSON.parse(event.data)
        if (message.type === 'refused') return close(t('error.access.refused'), true)
        chain = chain
            .then(() => peer.handle(message))
            .catch(error => {
                if (ended.aborted) return
                console.error(error.message)
                close(t('error.session.media_support'))
            })
    }
    signal.onclose = () =>
        close(peer.started() ? t('session.ended') : t('error.session.not_approved'))

    on(video, 'playing', () => {
        $('connecting').hidden = true
        refreshStatus()
        overlay.focusVideo()
    })
    for (const id of ['cancel', 'end']) on($(id), 'click', () => close())
    on(window, 'pagehide', () => close())
    wireInput({video, on, overlay, mouse, inputChannel, area: pictureView.area})
}
