import {createInputChannel} from './input_channel.js'
import {
    DEFAULT_FAB_POS,
    DEFAULT_MENU_SIZE,
    POPOVER_FALLBACK_SIZES,
    applyLayoutVars,
    computeOverlayLayout,
} from './session_layout.js'
import {applyTelemetry, summarizeTelemetry} from './session_telemetry.js'
import {transfers} from './transfer.js'

const $ = id => document.getElementById(id)

export const DRAG_THRESHOLD = 4
const POPOVER_NAMES = ['keys', 'clipboard', 'files']

export function connect(device, finish, notice) {
    const view = $('session')
    const fab = $('session-fab')
    const menu = $('session-menu')
    const video = $('screen')
    const popovers = {
        keys: $('popover-keys'),
        clipboard: $('popover-clipboard'),
        files: $('popover-files'),
    }
    const menuTriggers = {
        keys: $('menu-keys'),
        clipboard: $('menu-clipboard'),
        files: $('menu-files'),
    }
    const overlayElements = {fab, menu, popovers: Object.values(popovers)}

    const url = new URL('/api/control/' + device.id, location.href)
    url.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:'
    const signal = new WebSocket(url)
    const lifecycle = new AbortController()
    const on = (target, type, handler, opts) =>
        target.addEventListener(type, handler, {signal: lifecycle.signal, ...opts})
    let pc, control, pointer, timer, lastInbound, transferCtrl
    let pulseTimer
    let fabPos = {...DEFAULT_FAB_POS}
    const candidates = []
    const suppressedKeys = new Set()
    const pending = $('waiting')

    const inputChannel = createInputChannel({
        isControlOpen: () => control?.readyState === 'open',
        isPointerOpen: () => pointer?.readyState === 'open',
        pointerBufferedAmount: () => pointer?.bufferedAmount ?? Infinity,
        sendControl: text => control.send(text),
        sendPointer: text => pointer.send(text),
        requestVideoFrame: video.requestVideoFrameCallback
            ? cb => {
                  const handle = video.requestVideoFrameCallback(cb)
                  return () => video.cancelVideoFrameCallback(handle)
              }
            : null,
        isVideoActive: () => !document.hidden && !video.paused,
        isPageVisible: () => !document.hidden,
    })

    function viewportSize() {
        return {
            width: view.clientWidth || innerWidth,
            height: view.clientHeight || innerHeight,
        }
    }

    function relayout() {
        const vp = viewportSize()
        const activePop = view.dataset.popover
        const popEl = POPOVER_NAMES.includes(activePop) ? popovers[activePop] : null
        const menuSize = {
            width: menu.offsetWidth || DEFAULT_MENU_SIZE.width,
            height: menu.offsetHeight || DEFAULT_MENU_SIZE.height,
        }
        const fallbackPop = POPOVER_FALLBACK_SIZES[activePop] || {width: 0, height: 0}
        const popSize = popEl
            ? {
                  width: popEl.offsetWidth || fallbackPop.width,
                  height: popEl.offsetHeight || fallbackPop.height,
              }
            : {width: 0, height: 0}
        const layout = computeOverlayLayout(fabPos, vp, menuSize, popSize)
        fabPos = layout.fab
        applyLayoutVars(layout, overlayElements)
        view.dataset.toastSide =
            fabPos.x > vp.width - 280 && fabPos.y > vp.height - 120 ? 'left' : 'right'
    }

    function setFullscreenState(isFullscreen) {
        view.dataset.fullscreen = String(isFullscreen)
        const label = isFullscreen ? '退出全屏' : '全屏'
        $('fullscreen').setAttribute('aria-label', label)
        $('fullscreen-label').textContent = isFullscreen ? '退出全屏' : '全屏模式'
        const use = $('fullscreen').querySelector('use')
        if (use) use.setAttribute('href', isFullscreen ? '#i-minimize' : '#i-maximize')
    }

    function setPopover(name) {
        const next = POPOVER_NAMES.includes(name) ? name : 'none'
        view.dataset.popover = next
        for (const key of POPOVER_NAMES) {
            const active = next === key
            menuTriggers[key].setAttribute('aria-expanded', String(active))
            menuTriggers[key].classList.toggle('is-active', active)
        }
        relayout()
        if (next === 'files') transferCtrl?.refreshInbox()
    }

    function setMenuOpen(open) {
        view.dataset.menu = open ? 'open' : 'closed'
        fab.setAttribute('aria-expanded', String(open))
        if (!open) {
            setPopover('none')
            if (!lifecycle.signal.aborted) video.focus({preventScroll: true})
        } else {
            relayout()
        }
    }

    function setPerfVisible(visible) {
        view.dataset.perf = visible ? 'visible' : 'hidden'
        $('perf-switch').setAttribute('aria-checked', String(visible))
        if (visible) status().catch(() => {})
    }

    function pulsePasteDot() {
        view.dataset.pulse = 'paste'
        clearTimeout(pulseTimer)
        pulseTimer = setTimeout(() => {
            if (!lifecycle.signal.aborted) view.dataset.pulse = 'idle'
        }, 1500)
    }

    pending.textContent = '等待被控端授权…'
    pending.hidden = false
    $('device-title').textContent = device.name
    applyTelemetry(view, summarizeTelemetry(null, null, 0, 0))
    fabPos = {...DEFAULT_FAB_POS}
    view.dataset.manualClip = 'closed'
    view.dataset.toast = 'hidden'
    view.dataset.toastSide = 'right'
    view.dataset.pulse = 'idle'
    $('inbox-toggle-label').textContent = '文件与收件箱'
    $('toggle-manual-clip').setAttribute('aria-expanded', 'false')
    delete $('stage').dataset.drop
    $('file-status').textContent = ''
    $('transfer-meta').textContent = ''
    $('inbox').replaceChildren()
    $('inbox-empty').hidden = false
    $('progress').hidden = true
    $('clip-text').value = ''
    setFullscreenState(false)
    setPerfVisible(false)
    view.hidden = false
    setMenuOpen(false)
    relayout()

    function close(message) {
        if (lifecycle.signal.aborted) return
        lifecycle.abort()
        clearInterval(timer)
        clearTimeout(pulseTimer)
        inputChannel.close()
        signal.close()
        pc?.close()
        video.srcObject = null
        view.dataset.menu = 'closed'
        view.dataset.popover = 'none'
        view.dataset.manualClip = 'closed'
        view.dataset.perf = 'hidden'
        view.dataset.toast = 'hidden'
        view.dataset.toastSide = 'right'
        view.dataset.pulse = 'idle'
        for (const key of POPOVER_NAMES) {
            menuTriggers[key].setAttribute('aria-expanded', 'false')
            menuTriggers[key].classList.remove('is-active')
        }
        delete $('stage').dataset.drop
        $('device-title').textContent = ''
        $('file-status').textContent = ''
        $('transfer-meta').textContent = ''
        $('inbox').replaceChildren()
        $('clip-text').value = ''
        $('upload').value = ''
        $('progress').hidden = true
        if (document.fullscreenElement) document.exitFullscreen().catch(() => {})
        view.hidden = true
        finish()
        if (message) notice(message)
    }

    async function status() {
        if (!pc || pc.connectionState !== 'connected') {
            if (video.videoWidth) {
                $('perf-res').textContent = `${video.videoWidth}×${video.videoHeight}`
            }
            return
        }
        const stats = await pc.getStats()
        if (lifecycle.signal.aborted) return
        const summary = summarizeTelemetry(stats, lastInbound, video.videoWidth, video.videoHeight)
        if (summary.inbound) lastInbound = summary.inbound
        applyTelemetry(view, summary)
    }

    async function handle(msg) {
        if (lifecycle.signal.aborted) return
        if (msg.type === 'start' && !pc) {
            pending.textContent = '正在建立加密连接…'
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
                if (lifecycle.signal.aborted) return
                if (pc.connectionState === 'failed') close('媒体连接失败，请检查中继配置')
                if (pc.connectionState === 'connected') {
                    pending.textContent = '等待远端画面…'
                    $('route').textContent = '已连接'
                    status().catch(() => {})
                }
            }
            pc.ontrack = ({track, receiver}) => {
                if (lifecycle.signal.aborted) return
                if ('jitterBufferTarget' in receiver) receiver.jitterBufferTarget = 0
                if ('playoutDelayHint' in receiver) receiver.playoutDelayHint = 0
                video.srcObject = new MediaStream([track])
                video.play().catch(() => notice('请点击视频播放'))
            }
            pc.addTransceiver('video', {direction: 'recvonly'})
            control = pc.createDataChannel('control')
            pointer = pc.createDataChannel('pointer', {ordered: false, maxRetransmits: 0})
            on(pointer, 'message', ({data}) => inputChannel.acknowledge(data))
            transferCtrl = transfers(
                pc.createDataChannel('files'),
                on,
                notice,
                ev => inputChannel.send(ev),
                lifecycle.signal,
                {
                    openClipboardFallback() {
                        setMenuOpen(true)
                        setPopover('clipboard')
                        view.dataset.manualClip = 'open'
                        $('toggle-manual-clip').setAttribute('aria-expanded', 'true')
                        relayout()
                    },
                    pulsePaste: pulsePasteDot,
                    relayout,
                }
            )
            const offer = await pc.createOffer()
            await pc.setLocalDescription(offer)
            if (lifecycle.signal.aborted) return
            signal.send(JSON.stringify(offer))
            timer = setInterval(() => status().catch(() => {}), 1000)
        } else if (msg.type === 'answer') {
            inputChannel.negotiate(msg)
            await pc.setRemoteDescription(msg)
            for (const c of candidates) await pc.addIceCandidate(c)
            candidates.length = 0
        } else if (msg.type === 'candidate') {
            if (pc?.remoteDescription) await pc.addIceCandidate(msg.candidate)
            else candidates.push(msg.candidate)
        }
    }

    let chain = Promise.resolve()
    signal.onmessage = event => {
        chain = chain
            .then(() => handle(JSON.parse(event.data)))
            .catch(error => {
                if (lifecycle.signal.aborted) return
                console.error(error.message)
                close('无法建立连接，请检查两端的媒体支持')
            })
    }
    signal.onclose = () => close(pc ? '远程会话已结束' : '连接未获批准，或设备正在使用中')

    on(video, 'playing', () => {
        pending.hidden = true
        status().catch(() => {})
        video.focus({preventScroll: true})
    })
    on($('end'), 'click', () => close())
    on(window, 'pagehide', () => close())
    on(window, 'resize', relayout)

    // 36x36 Floating Raydesk Emblem Button: <=4px click toggles compact menu, >4px drags freely anywhere.
    let dragStart = null
    let dragged = false
    on(fab, 'pointerdown', e => {
        if (e.button !== 0) return
        e.preventDefault()
        dragStart = {
            startX: e.clientX,
            startY: e.clientY,
            originX: fabPos.x,
            originY: fabPos.y,
        }
        dragged = false
        fab.setPointerCapture(e.pointerId)
    })
    on(fab, 'pointermove', e => {
        if (!dragStart) return
        const dx = e.clientX - dragStart.startX
        const dy = e.clientY - dragStart.startY
        if (!dragged && Math.hypot(dx, dy) > DRAG_THRESHOLD) {
            dragged = true
            setMenuOpen(false)
        }
        if (dragged) {
            fabPos = {x: dragStart.originX + dx, y: dragStart.originY + dy}
            relayout()
        }
    })
    on(fab, 'pointerup', e => {
        if (!dragStart) return
        const wasDragged = dragged
        const dx = e.clientX - dragStart.startX
        const dy = e.clientY - dragStart.startY
        const originX = dragStart.originX
        const originY = dragStart.originY
        dragStart = null
        dragged = false
        if (wasDragged) {
            fabPos = {x: originX + dx, y: originY + dy}
            relayout()
            video.focus({preventScroll: true})
        } else {
            const nextOpen = view.dataset.menu !== 'open'
            setMenuOpen(nextOpen)
            if (nextOpen) status().catch(() => {})
        }
    })
    on(fab, 'pointercancel', () => {
        dragStart = null
        dragged = false
    })
    on(fab, 'keydown', e => {
        if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault()
            const nextOpen = view.dataset.menu !== 'open'
            setMenuOpen(nextOpen)
            if (nextOpen) status().catch(() => {})
        }
    })

    on($('perf-switch'), 'click', () => {
        setPerfVisible(view.dataset.perf !== 'visible')
    })
    on($('menu-perf-row'), 'click', e => {
        if (e.target.closest('button')) return
        setPerfVisible(view.dataset.perf !== 'visible')
    })

    for (const key of POPOVER_NAMES) {
        on(menuTriggers[key], 'click', () => {
            setPopover(view.dataset.popover === key ? 'none' : key)
        })
    }

    for (const btn of popovers.keys.querySelectorAll('[data-combo]')) {
        on(btn, 'click', () => {
            const codes = btn.dataset.combo.split(',')
            setMenuOpen(false)
            for (const code of codes) inputChannel.send({type: 'key', code, down: true})
            for (const code of [...codes].reverse()) {
                inputChannel.send({type: 'key', code, down: false})
            }
        })
    }

    on(document, 'fullscreenchange', () => {
        const fs = document.fullscreenElement === view
        setFullscreenState(fs)
        setMenuOpen(false)
        relayout()
    })
    on($('fullscreen'), 'click', () => {
        if (document.fullscreenElement) document.exitFullscreen()
        else view.requestFullscreen().catch(() => notice('浏览器不支持全屏'))
        setMenuOpen(false)
    })

    function handleSessionShortcut(e) {
        if (e.ctrlKey && e.shiftKey && !e.altKey && e.code === 'KeyM') {
            e.preventDefault()
            suppressedKeys.add(e.code)
            setPerfVisible(view.dataset.perf !== 'visible')
            return true
        }
        if (e.ctrlKey && e.shiftKey && !e.altKey && e.code === 'KeyO') {
            e.preventDefault()
            suppressedKeys.add(e.code)
            const nextOpen = view.dataset.menu !== 'open'
            setMenuOpen(nextOpen)
            if (nextOpen) status().catch(() => {})
            return true
        }
        if (e.ctrlKey && e.altKey && !e.shiftKey && e.code === 'Escape') {
            e.preventDefault()
            suppressedKeys.add(e.code)
            close()
            return true
        }
        if (e.code === 'Escape' && view.dataset.menu === 'open') {
            e.preventDefault()
            suppressedKeys.add(e.code)
            if (view.dataset.popover && view.dataset.popover !== 'none') {
                setPopover('none')
            } else {
                setMenuOpen(false)
            }
            return true
        }
        return false
    }

    on(document, 'keydown', e => {
        if (e.target === video) return
        handleSessionShortcut(e)
    })
    // The release may land on whichever element has focus by then.
    on(document, 'keyup', e => suppressedKeys.delete(e.code))

    on(video, 'contextmenu', e => e.preventDefault())
    for (const name of ['pointerdown', 'pointermove', 'pointerup']) {
        on(video, name, e => {
            if (!e.isPrimary) return
            if (name === 'pointerdown' && view.dataset.menu === 'open') {
                setMenuOpen(false)
            }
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

    for (const name of ['keydown', 'keyup']) {
        on(video, name, e => {
            if (name === 'keydown' && handleSessionShortcut(e)) return
            if (name === 'keyup' && suppressedKeys.delete(e.code)) {
                e.preventDefault()
                return
            }
            const {handled} = inputChannel.key(name, e)
            if (handled) e.preventDefault()
        })
    }

    for (const name of ['blur', 'pointercancel']) on(video, name, () => inputChannel.reset())
    on(window, 'blur', () => inputChannel.reset())
}
