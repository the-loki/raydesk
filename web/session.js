import {$} from './dom.js'
import {t} from './i18n.js'
import {createInputChannel} from './input_channel.js'
import {DEFAULT_MENU_SIZE, POPOVER_FALLBACK_SIZES, applyLayoutVars} from './session_layout.js'
import {POPOVER_NAMES, createSessionOverlay} from './session_overlay.js'
import {applyTelemetry, summarizeTelemetry} from './session_telemetry.js'
import {transfers} from './transfer.js'

function measured(el, fallback) {
    return {
        width: el?.offsetWidth || fallback.width,
        height: el?.offsetHeight || fallback.height,
    }
}

function showFullscreenState(view, isFullscreen) {
    view.dataset.fullscreen = String(isFullscreen)
    const label = isFullscreen ? t('session.exit_full_screen') : t('session.full_screen_short')
    $('fullscreen').setAttribute('aria-label', label)
    $('fullscreen-label').textContent = isFullscreen
        ? t('session.exit_full_screen')
        : t('session.full_screen')
    const use = $('fullscreen').querySelector('use')
    if (use) use.setAttribute('href', isFullscreen ? '#i-minimize' : '#i-maximize')
}

// Draws the session overlay and feeds it clicks, drags and shortcuts.
function mountOverlay({view, video, on, notice, onStatusShown, onFilesOpened, onCombo, onEnd}) {
    const overlay = createSessionOverlay()
    const fab = $('session-fab')
    const menu = $('session-menu')
    const popovers = Object.fromEntries(POPOVER_NAMES.map(name => [name, $('popover-' + name)]))
    const triggers = Object.fromEntries(POPOVER_NAMES.map(name => [name, $('menu-' + name)]))
    let drawn = overlay.snapshot()

    const focusVideo = () => video.focus({preventScroll: true})

    function relayout() {
        const {popover} = overlay.snapshot()
        const layout = overlay.layout(
            {width: view.clientWidth || innerWidth, height: view.clientHeight || innerHeight},
            measured(menu, DEFAULT_MENU_SIZE),
            measured(popovers[popover], POPOVER_FALLBACK_SIZES[popover] || {width: 0, height: 0})
        )
        applyLayoutVars(layout, {fab, menu, popovers: Object.values(popovers)})
        view.dataset.toastSide = layout.toastSide
    }

    function draw() {
        const {menuOpen, popover, manualClip, perfVisible} = overlay.snapshot()
        view.dataset.menu = menuOpen ? 'open' : 'closed'
        view.dataset.popover = popover
        view.dataset.manualClip = manualClip ? 'open' : 'closed'
        view.dataset.perf = perfVisible ? 'visible' : 'hidden'
        fab.setAttribute('aria-expanded', String(menuOpen))
        $('toggle-manual-clip').setAttribute('aria-expanded', String(manualClip))
        $('perf-switch').setAttribute('aria-checked', String(perfVisible))
        for (const name of POPOVER_NAMES) {
            triggers[name].setAttribute('aria-expanded', String(name === popover))
            triggers[name].classList.toggle('is-active', name === popover)
        }
        relayout()
    }

    // Draws a change the user made, together with what follows from it.
    function update() {
        const before = drawn
        drawn = overlay.snapshot()
        draw()
        if (before.menuOpen && !drawn.menuOpen) focusVideo()
        if ((!before.menuOpen && drawn.menuOpen) || (!before.perfVisible && drawn.perfVisible))
            onStatusShown()
        if (before.popover !== 'files' && drawn.popover === 'files') onFilesOpened()
    }

    function act(change) {
        change()
        update()
    }

    // 36x36 Floating Raydesk Emblem Button: <=4px click toggles compact menu, >4px drags freely anywhere.
    const point = e => ({x: e.clientX, y: e.clientY})
    on(fab, 'pointerdown', e => {
        if (e.button !== 0) return
        e.preventDefault()
        overlay.dragStart(point(e))
        fab.setPointerCapture(e.pointerId)
    })
    on(fab, 'pointermove', e => {
        if (!overlay.dragMove(point(e))) return
        if (drawn.menuOpen) update()
        else relayout()
    })
    on(fab, 'pointerup', e => {
        const dragged = overlay.dragEnd(point(e))
        update()
        if (dragged) focusVideo()
    })
    on(fab, 'pointercancel', () => overlay.dragCancel())
    on(fab, 'keydown', e => {
        if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault()
            act(overlay.toggleMenu)
        }
    })

    on($('perf-switch'), 'click', () => act(overlay.togglePerf))
    on($('menu-perf-row'), 'click', e => {
        if (!e.target.closest('button')) act(overlay.togglePerf)
    })
    for (const name of POPOVER_NAMES) {
        on(triggers[name], 'click', () => act(() => overlay.togglePopover(name)))
    }
    on($('toggle-manual-clip'), 'click', () => {
        act(overlay.toggleManualClip)
        if (drawn.manualClip) $('clip-text').focus()
    })
    for (const btn of popovers.keys.querySelectorAll('[data-combo]')) {
        on(btn, 'click', () => {
            act(overlay.closeMenu)
            onCombo(btn.dataset.combo.split(','))
        })
    }

    on(document, 'fullscreenchange', () => {
        showFullscreenState(view, document.fullscreenElement === view)
        act(overlay.closeMenu)
        focusVideo()
    })
    on($('fullscreen'), 'click', () => {
        if (document.fullscreenElement) document.exitFullscreen()
        else view.requestFullscreen().catch(() => notice(t('error.session.full_screen')))
        act(overlay.closeMenu)
    })
    on(window, 'resize', relayout)

    // Whether the key press was a shortcut and is dealt with.
    function shortcut(e) {
        const {handled, end} = overlay.keydown(e)
        if (!handled) return false
        e.preventDefault()
        if (end) onEnd()
        else update()
        return true
    }
    on(document, 'keydown', e => {
        if (e.target !== video) shortcut(e)
    })
    // The release may land on whichever element has focus by then.
    on(document, 'keyup', e => overlay.keyup(e.code))

    return {
        relayout,
        focusVideo,
        shortcut,
        released: e => overlay.keyup(e.code),
        closeMenu() {
            if (drawn.menuOpen) act(overlay.closeMenu)
        },
        showManualClipboard: () => act(overlay.showManualClipboard),
        reset() {
            overlay.reset()
            drawn = overlay.snapshot()
            showFullscreenState(view, false)
            draw()
        },
    }
}

// The media connection and data channels of one session, set up by the signalling messages.
function createPeer({
    signal,
    on,
    ended,
    inputChannel,
    onOpening,
    onConnected,
    onFailed,
    onTrack,
    onFiles,
}) {
    let pc, control, pointer
    const candidates = []

    async function start(msg) {
        pc = new RTCPeerConnection({
            iceServers: msg.iceServers,
            iceTransportPolicy: msg.relay ? 'relay' : 'all',
            bundlePolicy: 'max-bundle',
        })
        pc.onicecandidate = ({candidate}) => {
            if (candidate && signal.readyState === WebSocket.OPEN) {
                signal.send(JSON.stringify({type: 'candidate', candidate}))
            }
        }
        pc.onconnectionstatechange = () => {
            if (ended.aborted) return
            if (pc.connectionState === 'failed') onFailed()
            if (pc.connectionState === 'connected') onConnected()
        }
        pc.ontrack = ({track, receiver}) => {
            if (ended.aborted) return
            if ('jitterBufferTarget' in receiver) receiver.jitterBufferTarget = 0
            if ('playoutDelayHint' in receiver) receiver.playoutDelayHint = 0
            onTrack(track)
        }
        pc.addTransceiver('video', {direction: 'recvonly'})
        control = pc.createDataChannel('control')
        pointer = pc.createDataChannel('pointer', {ordered: false, maxRetransmits: 0})
        on(pointer, 'message', ({data}) => inputChannel.acknowledge(data))
        onFiles(pc.createDataChannel('files'))
        const offer = await pc.createOffer()
        await pc.setLocalDescription(offer)
        if (ended.aborted) return
        signal.send(JSON.stringify(offer))
    }

    return {
        get control() {
            return control
        },
        get pointer() {
            return pointer
        },
        started: () => Boolean(pc),
        // Null until media is connected.
        stats: async () => (pc?.connectionState === 'connected' ? pc.getStats() : null),
        close: () => pc?.close(),
        async handle(msg) {
            if (ended.aborted) return
            if (msg.type === 'start' && !pc) {
                onOpening()
                await start(msg)
            } else if (msg.type === 'answer') {
                inputChannel.negotiate(msg)
                await pc.setRemoteDescription(msg)
                for (const c of candidates) await pc.addIceCandidate(c)
                candidates.length = 0
            } else if (msg.type === 'candidate') {
                if (pc?.remoteDescription) await pc.addIceCandidate(msg.candidate)
                else candidates.push(msg.candidate)
            }
        },
    }
}

function wireInput({video, on, overlay, inputChannel}) {
    on(video, 'contextmenu', e => e.preventDefault())
    for (const name of ['pointerdown', 'pointermove', 'pointerup']) {
        on(video, name, e => {
            if (!e.isPrimary) return
            if (name === 'pointerdown') overlay.closeMenu()
            const {captured} = inputChannel.pointer(
                name,
                e,
                video.getBoundingClientRect(),
                video.videoWidth,
                video.videoHeight
            )
            if (captured) {
                e.preventDefault()
                video.focus()
                if (video.paused) video.play()
                video.setPointerCapture(e.pointerId)
            }
        })
    }
    on(video, 'lostpointercapture', () => inputChannel.lostPointerCapture())

    on(video, 'wheel', e => {
        e.preventDefault()
        inputChannel.wheel(e, video.getBoundingClientRect(), video.videoWidth, video.videoHeight)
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

export function connect(device, secret, finish, notice) {
    const view = $('session')
    const video = $('screen')
    const pending = $('waiting')
    const url = new URL('/api/control/' + device.id, location.href)
    url.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:'
    const signal = new WebSocket(url)
    const lifecycle = new AbortController()
    const ended = lifecycle.signal
    const on = (target, type, handler, opts) =>
        target.addEventListener(type, handler, {signal: ended, ...opts})
    let statusTimer, pulseTimer, lastInbound, files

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

    const overlay = mountOverlay({
        view,
        video,
        on,
        notice,
        onStatusShown: refreshStatus,
        onFilesOpened: () => files?.refreshInbox(),
        onCombo(codes) {
            for (const code of codes) inputChannel.send({type: 'key', code, down: true})
            for (const code of [...codes].reverse()) {
                inputChannel.send({type: 'key', code, down: false})
            }
        },
        onEnd: () => close(),
    })

    const peer = createPeer({
        signal,
        on,
        ended,
        inputChannel,
        onOpening() {
            pending.textContent = t('session.encrypting')
            statusTimer = setInterval(refreshStatus, 1000)
        },
        onConnected() {
            pending.textContent = t('session.waiting_remote')
            $('route').textContent = t('session.connected')
            refreshStatus()
        },
        onFailed: () => close(t('error.session.media_failed')),
        onTrack(track) {
            video.srcObject = new MediaStream([track])
            video.play().catch(() => notice(t('session.click_to_play')))
        },
        onFiles(channel) {
            files = transfers(channel, on, notice, ev => inputChannel.send(ev), ended, {
                openClipboardFallback: overlay.showManualClipboard,
                pulsePaste: pulsePasteDot,
                relayout: overlay.relayout,
            })
        },
    })

    function pulsePasteDot() {
        view.dataset.pulse = 'paste'
        clearTimeout(pulseTimer)
        pulseTimer = setTimeout(() => {
            view.dataset.pulse = 'idle'
        }, 1500)
    }

    async function status() {
        const stats = await peer.stats()
        if (ended.aborted) return
        if (!stats) {
            if (video.videoWidth) {
                $('perf-res').textContent = `${video.videoWidth}×${video.videoHeight}`
            }
            return
        }
        const summary = summarizeTelemetry(stats, lastInbound, video.videoWidth, video.videoHeight)
        if (summary.inbound) lastInbound = summary.inbound
        applyTelemetry(view, summary)
    }

    function refreshStatus() {
        status().catch(() => {})
    }

    // Leaves nothing of one session behind for the next.
    function resetView() {
        clearTimeout(pulseTimer)
        overlay.reset()
        applyTelemetry(view, summarizeTelemetry(null, null, 0, 0))
        view.dataset.toast = 'hidden'
        view.dataset.pulse = 'idle'
        delete $('stage').dataset.drop
        for (const id of ['device-title', 'file-status', 'transfer-meta']) $(id).textContent = ''
        $('inbox-toggle-label').textContent = t('session.files')
        $('inbox').replaceChildren()
        $('inbox-empty').hidden = false
        $('progress').hidden = true
        $('clip-text').value = ''
        $('upload').value = ''
    }

    function close(message) {
        if (ended.aborted) return
        lifecycle.abort()
        clearInterval(statusTimer)
        inputChannel.close()
        signal.close()
        peer.close()
        video.srcObject = null
        resetView()
        if (document.fullscreenElement) document.exitFullscreen().catch(() => {})
        view.hidden = true
        finish()
        if (message) notice(message)
    }

    view.hidden = false
    resetView()
    pending.textContent = t('session.waiting_host')
    pending.hidden = false
    $('device-title').textContent = device.name
    overlay.focusVideo()

    let chain = Promise.resolve()
    signal.onopen = () => {
        if (secret) signal.send(JSON.stringify({type: 'unlock', secret}))
    }
    signal.onmessage = event => {
        const message = JSON.parse(event.data)
        if (message.type === 'refused') return close(t('error.access.refused'))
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
        pending.hidden = true
        refreshStatus()
        overlay.focusVideo()
    })
    on($('end'), 'click', () => close())
    on(window, 'pagehide', () => close())
    wireInput({video, on, overlay, inputChannel})
}
