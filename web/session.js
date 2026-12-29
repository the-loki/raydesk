import {transfers} from './transfer.js'

const $ = id => document.getElementById(id)
const DOCKS = ['top-center', 'top-right', 'bottom-center', 'top-left']

export function connect(device, finish, notice) {
    const view = $('session')
    const hud = $('session-hud')
    const video = $('screen')
    const url = new URL('/api/control/' + device.id, location.href)
    url.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:'
    const signal = new WebSocket(url)
    const lifecycle = new AbortController()
    const on = (target, type, handler) => target.addEventListener(type, handler, {signal: lifecycle.signal})
    let pc, control, pointer, timer, seq = 0, order = 0, lastStats
    let orderedMotion = false, positionedWheel = false, afterPointer = 0
    let refreshVideo = false, cancelProbe
    let compactTimer, hoverTimer, hudHovered = false
    const copies = new Map()
    const candidates = []
    const pending = $('waiting')

    function setFullscreenLabel(isFullscreen) {
        const label = isFullscreen ? '退出全屏' : '全屏'
        $('fullscreen').setAttribute('aria-label', label)
        $('fullscreen-label').textContent = label
        const use = $('fullscreen').querySelector('use')
        if (use) use.setAttribute('href', isFullscreen ? '#i-minimize' : '#i-maximize')
    }

    function setDock(dock) {
        hud.dataset.dock = dock
        view.dataset.dock = dock
    }

    function closePopovers() {
        $('diagnostics-popover').hidden = true
        $('keys-popover').hidden = true
        $('telemetry-btn').setAttribute('aria-expanded', 'false')
        $('keys-btn').setAttribute('aria-expanded', 'false')
    }

    function scheduleCompact() {
        clearTimeout(compactTimer)
        compactTimer = setTimeout(() => {
            if (
                lifecycle.signal.aborted ||
                hudHovered ||
                !$('diagnostics-popover').hidden ||
                !$('keys-popover').hidden ||
                !$('tools').hidden ||
                document.fullscreenElement === view ||
                hud.matches(':focus-within')
            ) {
                return
            }
            hud.dataset.hudState = 'compact'
        }, 3200)
    }

    pending.textContent = '等待被控端授权…'
    pending.hidden = false
    $('device-title').textContent = device.name
    $('route').textContent = '正在连接'
    $('quality').textContent = ''
    delete $('telemetry-btn').dataset.relay
    $('diag-route-badge').textContent = '正在连接'
    $('diag-route-badge').className = 'badge badge-offline mono'
    for (const id of ['diag-rtt', 'diag-fps', 'diag-res', 'diag-decode', 'diag-bitrate']) {
        $(id).textContent = '–'
    }

    setDock(hud.dataset.dock || 'top-center')
    hud.dataset.hudState = 'expanded'
    closePopovers()
    view.classList.remove('show-bar')
    setFullscreenLabel(false)
    view.hidden = false
    $('tools').hidden = true
    $('files').setAttribute('aria-expanded', 'false')
    $('clipboard').setAttribute('aria-expanded', 'false')
    delete $('stage').dataset.drop
    $('file-status').textContent = ''
    $('inbox').replaceChildren()
    $('progress').hidden = true
    $('clip-text').value = ''

    function close(message) {
        if (lifecycle.signal.aborted) return
        lifecycle.abort()
        clearInterval(timer)
        clearTimeout(compactTimer)
        clearTimeout(hoverTimer)
        cancelProbe?.()
        for (const t of copies.values()) clearTimeout(t)
        copies.clear()
        signal.close()
        pc?.close()
        video.srcObject = null
        closePopovers()
        $('tools').hidden = true
        delete $('stage').dataset.drop
        $('device-title').textContent = ''
        $('file-status').textContent = ''
        $('inbox').replaceChildren()
        $('clip-text').value = ''
        $('upload').value = ''
        if (document.fullscreenElement) document.exitFullscreen().catch(() => {})
        view.hidden = true
        finish()
        if (message) notice(message)
    }

    async function status() {
        if (video.videoWidth) {
            $('diag-res').textContent = `${video.videoWidth} × ${video.videoHeight}`
        }
        if (!pc || pc.connectionState !== 'connected') return
        const stats = await pc.getStats()
        if (lifecycle.signal.aborted) return
        for (const stat of stats.values()) {
            const pair = stat.type === 'transport'
                ? stats.get(stat.selectedCandidatePairId)
                : stat.type === 'candidate-pair' && stat.selected && stat
            if (pair) {
                const types = [pair.localCandidateId, pair.remoteCandidateId].map(id => stats.get(id)?.candidateType)
                const isRelay = types.includes('relay')
                const route = isRelay ? '中继' : types.every(Boolean) ? '直连' : '已连接'
                const rttMs = Number.isFinite(pair.currentRoundTripTime)
                    ? Math.round(pair.currentRoundTripTime * 1000)
                    : null
                $('route').textContent = route + (rttMs !== null ? ' ' + rttMs + ' ms' : '')
                $('telemetry-btn').dataset.relay = String(isRelay)
                $('diag-route-badge').textContent = isRelay ? 'TURN 中继' : route === '直连' ? 'ICE P2P 直连' : '已连接'
                $('diag-route-badge').className = 'badge mono ' + (isRelay ? 'badge-warning' : 'badge-online')
                $('diag-rtt').textContent = rttMs !== null ? rttMs + ' ms' : '–'
            }
            if (stat.type === 'inbound-rtp' && stat.kind === 'video' && stat.framesDecoded && video.videoWidth) {
                const frames = stat.framesDecoded - (lastStats?.framesDecoded || 0)
                const delta = stat.totalDecodeTime - (lastStats?.totalDecodeTime || 0)
                const ms = frames && Number.isFinite(delta) ? (delta * 1000 / frames).toFixed(1) : '–'
                const fps = stat.framesPerSecond !== undefined ? Math.round(stat.framesPerSecond) : null
                $('quality').textContent = `${video.videoWidth}×${video.videoHeight} · ${fps ?? '–'} fps`
                $('diag-res').textContent = `${video.videoWidth} × ${video.videoHeight}`
                $('diag-fps').textContent = fps !== null ? `${fps} FPS` : '静止节能'
                $('diag-decode').textContent = ms !== '–' ? `${ms} ms` : '–'
                if (lastStats && stat.timestamp > lastStats.timestamp && stat.bytesReceived >= lastStats.bytesReceived) {
                    const bps = ((stat.bytesReceived - lastStats.bytesReceived) * 8000) / (stat.timestamp - lastStats.timestamp)
                    $('diag-bitrate').textContent = bps >= 1e6
                        ? (bps / 1e6).toFixed(1) + ' Mbps'
                        : Math.round(bps / 1000) + ' kbps'
                }
                lastStats = stat
            }
        }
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
            on(pointer, 'message', ({data}) => {
                if (typeof data !== 'string' || !/^\d{1,16}$/.test(data)) return
                const id = Number(data)
                clearTimeout(copies.get(id))
                copies.delete(id)
            })
            transfers(pc.createDataChannel('files'), on, notice, input, lifecycle.signal, scheduleCompact)
            const offer = await pc.createOffer()
            await pc.setLocalDescription(offer)
            if (lifecycle.signal.aborted) return
            signal.send(JSON.stringify(offer))
            timer = setInterval(() => status().catch(() => {}), 1000)
        } else if (msg.type === 'answer') {
            orderedMotion = msg.orderedMotion === true
            positionedWheel = msg.positionedWheel === true
            refreshVideo = msg.refreshVideo === true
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
        chain = chain.then(() => handle(JSON.parse(event.data))).catch(error => {
            if (lifecycle.signal.aborted) return
            console.error(error.message)
            close('无法建立连接，请检查两端的媒体支持')
        })
    }
    signal.onclose = () => close(pc ? '远程会话已结束' : '连接未获批准，或设备正在使用中')

    on(video, 'playing', () => {
        pending.hidden = true
        status().catch(() => {})
        scheduleCompact()
        video.focus({preventScroll: true})
    })
    on($('end'), 'click', () => close())
    on(window, 'pagehide', () => close())

    // Hover & focus auto-expand / idle auto-compact
    on(hud, 'pointerenter', () => {
        hudHovered = true
        clearTimeout(compactTimer)
        clearTimeout(hoverTimer)
        hoverTimer = setTimeout(() => {
            if (hudHovered && !lifecycle.signal.aborted) hud.dataset.hudState = 'expanded'
        }, 120)
    })
    on(hud, 'pointerleave', () => {
        hudHovered = false
        clearTimeout(hoverTimer)
        scheduleCompact()
    })

    // 4-Quadrant Magnetic Drag & Snap on .hud-grip (pure data-dock, zero inline styles)
    function nearestDock(x, y) {
        const w = innerWidth || 1
        const h = innerHeight || 1
        const anchors = [
            ['top-left', w * 0.14, h * 0.1],
            ['top-center', w * 0.5, h * 0.1],
            ['top-right', w * 0.86, h * 0.1],
            ['bottom-center', w * 0.5, h * 0.9],
        ]
        let best = 'top-center'
        let bestDist = Infinity
        for (const [name, ax, ay] of anchors) {
            const dist = (x - ax) ** 2 + (y - ay) ** 2
            if (dist < bestDist) {
                bestDist = dist
                best = name
            }
        }
        return best
    }

    let gripStart = null
    let gripDragged = false
    const grip = $('hud-grip')
    on(grip, 'pointerdown', e => {
        e.preventDefault()
        gripStart = {x: e.clientX, y: e.clientY}
        gripDragged = false
        grip.setPointerCapture(e.pointerId)
    })
    on(grip, 'pointermove', e => {
        if (!gripStart) return
        if (Math.hypot(e.clientX - gripStart.x, e.clientY - gripStart.y) >= 8) {
            gripDragged = true
            setDock(nearestDock(e.clientX, e.clientY))
        }
    })
    on(grip, 'pointerup', e => {
        if (!gripStart) return
        if (gripDragged) {
            setDock(nearestDock(e.clientX, e.clientY))
        } else {
            const curr = hud.dataset.dock || 'top-center'
            setDock(DOCKS[(DOCKS.indexOf(curr) + 1) % DOCKS.length])
        }
        gripStart = null
        gripDragged = false
        video.focus({preventScroll: true})
    })
    on(grip, 'pointercancel', () => {
        gripStart = null
        gripDragged = false
    })

    // Telemetry & Special Keys Popovers
    on($('telemetry-btn'), 'click', () => {
        const opening = $('diagnostics-popover').hidden
        closePopovers()
        $('diagnostics-popover').hidden = !opening
        $('telemetry-btn').setAttribute('aria-expanded', String(opening))
        hud.dataset.hudState = 'expanded'
        if (opening) status().catch(() => {})
        else {
            scheduleCompact()
            video.focus({preventScroll: true})
        }
    })

    on($('keys-btn'), 'click', () => {
        const opening = $('keys-popover').hidden
        closePopovers()
        $('keys-popover').hidden = !opening
        $('keys-btn').setAttribute('aria-expanded', String(opening))
        hud.dataset.hudState = 'expanded'
        if (!opening) {
            scheduleCompact()
            video.focus({preventScroll: true})
        }
    })

    for (const btn of $('keys-popover').querySelectorAll('[data-combo]')) {
        on(btn, 'click', () => {
            const codes = btn.dataset.combo.split(',')
            closePopovers()
            video.focus({preventScroll: true})
            for (const code of codes) input({type: 'key', code, down: true})
            for (const code of [...codes].reverse()) input({type: 'key', code, down: false})
            scheduleCompact()
        })
    }

    // Fullscreen edge reveal
    on(document, 'fullscreenchange', () => {
        const fs = document.fullscreenElement === view
        view.classList.remove('show-bar')
        closePopovers()
        setFullscreenLabel(fs)
        if (fs) hud.dataset.hudState = 'expanded'
        else scheduleCompact()
        video.focus({preventScroll: true})
    })
    on($('reveal'), 'click', () => {
        hud.dataset.hudState = 'expanded'
        view.classList.add('show-bar')
    })
    on(view, 'pointermove', e => {
        if (document.fullscreenElement !== view) return
        if (e.clientY <= 4 && Math.abs(e.clientX - innerWidth / 2) < 200 && !e.buttons) {
            hud.dataset.hudState = 'expanded'
            view.classList.add('show-bar')
        }
        if (
            e.clientY > hud.offsetHeight + 24 &&
            $('diagnostics-popover').hidden &&
            $('keys-popover').hidden
        ) {
            view.classList.remove('show-bar')
        }
    })
    on($('fullscreen'), 'click', () => {
        if (document.fullscreenElement) document.exitFullscreen()
        else view.requestFullscreen().catch(() => notice('浏览器不支持全屏'))
        video.focus({preventScroll: true})
    })

    function input(event) {
        if (lifecycle.signal.aborted) return
        // Ordered actions start at one. Slot zero tracks just the last cursor position.
        if (['move', 'button', 'wheelAt', 'reset'].includes(event.type)) {
            clearTimeout(copies.get(0))
            copies.delete(0)
        }
        const channel = event.type === 'move' ? pointer : control
        if (channel?.readyState !== 'open') return
        if (channel === pointer) {
            const text = JSON.stringify(afterPointer ? {order: afterPointer, input: event} : event)
            if (channel.bufferedAmount <= 4096) channel.send(text)
            resend(0, text)
            return
        }
        channel.send(JSON.stringify(event))
        const id = ++order
        if (orderedMotion && (event.type === 'button' || event.type === 'wheelAt')) afterPointer = id
        if (copies.size < 64) resend(id, JSON.stringify({order: id, input: event}))
    }

    // Watch only after a delayed input. A normal video frame stops the probe.
    function watchVideo() {
        if (!refreshVideo || cancelProbe || !video.requestVideoFrameCallback || document.hidden) return
        const frame = video.requestVideoFrameCallback(stop)
        let remaining = 12
        const check = setInterval(() => {
            if (document.hidden || video.paused || pointer.readyState !== 'open') return stop()
            if (pointer.bufferedAmount <= 8192) pointer.send('{"type":"refresh"}')
            if (--remaining === 0) stop()
        }, 100)
        function stop() {
            clearInterval(check)
            video.cancelVideoFrameCallback(frame)
            cancelProbe = undefined
        }
        cancelProbe = stop
    }

    function resend(id, copy) {
        const start = performance.now()
        let watched = false
        const gaps = id === 0 ? [80, 450] : null
        function retry() {
            const age = performance.now() - start
            if (lifecycle.signal.aborted || pointer.readyState !== 'open' || age >= 900) {
                copies.delete(id)
                return
            }
            if (!watched && age >= 90) {
                watchVideo()
                watched = true
            }
            if (pointer.bufferedAmount <= 8192) pointer.send(copy)
            // Retry isolated actions promptly. Back off when more input is outstanding.
            const delay = gaps ? gaps.shift() : copies.size <= 4 ? 40 : 90
            if (delay) copies.set(id, setTimeout(retry, delay))
            else copies.delete(id)
        }
        copies.set(id, setTimeout(retry, id === 0 ? 20 : 4))
    }

    function point(event, clamp = false) {
        if (!video.videoWidth) return
        const r = video.getBoundingClientRect()
        const scale = Math.min(r.width / video.videoWidth, r.height / video.videoHeight)
        if (!scale) return
        const w = video.videoWidth * scale
        const h = video.videoHeight * scale
        const x = (event.clientX - r.left - (r.width - w) / 2) / w
        const y = (event.clientY - r.top - (r.height - h) / 2) / h
        if (!clamp && (x < 0 || x >= 1 || y < 0 || y >= 1)) return
        const axis = n => Math.min(65535, Math.max(0, Math.round(n * 65535)))
        return {x: axis(x), y: axis(y)}
    }

    let held = 0
    const buttonMasks = [1, 4, 2]
    on(video, 'contextmenu', e => e.preventDefault())
    for (const name of ['pointerdown', 'pointermove', 'pointerup']) {
        on(video, name, e => {
            if (!e.isPrimary) return
            if (name === 'pointerdown') {
                closePopovers()
                scheduleCompact()
            }
            const pos = point(e, held !== 0)
            if (!pos) return
            const buttons = e.buttons & 7
            if (name === 'pointerdown' && buttons) {
                e.preventDefault()
                video.focus()
                if (video.paused) video.play()
                video.setPointerCapture(e.pointerId)
            } else if (!held && buttons) {
                return // A drag that began outside the screen.
            }
            // A second button can change state in a pointermove event.
            if (held === buttons) {
                if (name === 'pointermove') input({type: 'move', ...pos, seq: ++seq >>> 0})
                return
            }
            for (let button = 0; button < buttonMasks.length; button++) {
                const mask = buttonMasks[button]
                if ((held ^ buttons) & mask) {
                    input({
                        type: 'button',
                        ...pos,
                        seq: ++seq >>> 0,
                        button,
                        down: Boolean(buttons & mask),
                    })
                }
            }
            held = buttons
        })
    }
    on(video, 'lostpointercapture', () => { if (held) reset() })

    let wheelX = 0, wheelY = 0, wheelUnit
    on(video, 'wheel', e => {
        e.preventDefault()
        const pos = point(e)
        if (!pos) return
        const unit = e.deltaMode === WheelEvent.DOM_DELTA_LINE ? 3 :
            e.deltaMode === WheelEvent.DOM_DELTA_PAGE ? 1 / 8 : 80
        if (unit !== wheelUnit) {
            wheelUnit = unit
            wheelX = wheelY = 0
        }
        // Accumulate trackpad motion, keep a single wheel detent at one tick.
        const amount = d => unit === 80 && Math.abs(d) >= unit ? Math.trunc(d / unit) * unit : d
        wheelX += amount(e.deltaX)
        wheelY += amount(e.deltaY)
        const ticks = d => Math.max(-8, Math.min(8, Math.trunc(d / unit)))
        const dx = ticks(wheelX), dy = ticks(wheelY)
        wheelX %= unit
        wheelY %= unit
        if (!dx && !dy) return
        if (positionedWheel) input({type: 'wheelAt', ...pos, seq: ++seq >>> 0, dx, dy})
        else input({type: 'wheel', dx, dy})
    })

    let remoteCopy = false
    for (const name of ['keydown', 'keyup']) {
        on(video, name, e => {
            if (name === 'keydown' && e.ctrlKey && !e.shiftKey && !e.altKey &&
                (e.code === 'KeyC' || e.code === 'KeyX')) remoteCopy = true
            // Keep an in-session copy and paste entirely on the remote desktop.
            if (e.code === 'KeyV' && (e.metaKey || (e.ctrlKey && !remoteCopy)) && !e.shiftKey) return
            e.preventDefault()
            if (!e.repeat) input({type: 'key', code: e.code, down: name === 'keydown'})
        })
    }

    function reset() {
        held = 0
        wheelX = wheelY = 0
        remoteCopy = false
        input({type: 'reset'})
    }
    for (const name of ['blur', 'pointercancel']) on(video, name, reset)
    on(window, 'blur', reset)
}
