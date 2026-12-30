import {createInputChannel} from './input_channel.js'
import {transfers} from './transfer.js'

const $ = id => document.getElementById(id)

export const DOCKS = [
    'top-left',
    'top-center',
    'top-right',
    'bottom-left',
    'bottom-center',
    'bottom-right',
]

export function nearestDock(x, y, width, height) {
    const w = width || 1
    const h = height || 1
    const anchors = [
        ['top-left', w * 0.14, h * 0.14],
        ['top-center', w * 0.5, h * 0.14],
        ['top-right', w * 0.86, h * 0.14],
        ['bottom-left', w * 0.14, h * 0.86],
        ['bottom-center', w * 0.5, h * 0.86],
        ['bottom-right', w * 0.86, h * 0.86],
    ]
    let best = 'top-left'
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

export function nextDock(current) {
    const idx = DOCKS.indexOf(current)
    return DOCKS[(idx + 1 + DOCKS.length) % DOCKS.length]
}

export function parseCodecName(mimeType) {
    const raw = String(mimeType || '').trim()
    if (!raw) return null
    const sub = raw.includes('/') ? raw.split('/')[1] : raw
    const upper = sub.toUpperCase()
    if (upper === 'H264') return 'H.264'
    if (upper === 'H265' || upper === 'HEVC') return 'H.265'
    return upper || null
}

export function decodeHealth(ms) {
    if (ms === null || !Number.isFinite(ms)) return 'neutral'
    if (ms < 8) return 'good'
    if (ms <= 16) return 'warn'
    return 'bad'
}

export function rttHealth(ms) {
    if (ms === null || !Number.isFinite(ms)) return 'neutral'
    if (ms < 25) return 'good'
    if (ms <= 60) return 'warn'
    return 'bad'
}

function shortResolution(width, height, fps) {
    const standard =
        (width === 1920 && height === 1080 && '1080p') ||
        (width === 1280 && height === 720 && '720p') ||
        (width === 2560 && height === 1440 && '1440p') ||
        (width === 3840 && height === 2160 && '2160p')
    if (standard) return fps !== null ? `${standard}${fps}` : standard
    const dims = `${width}×${height}`
    return fps !== null ? `${dims} · ${fps}fps` : dims
}

export function summarizeTelemetry(stats, prevInbound, videoWidth, videoHeight) {
    let routeKind = 'connecting'
    let routeLabel = '正在连接'
    let routeHealth = 'neutral'
    let rttMs = null
    let inbound = null

    if (stats) {
        for (const stat of stats.values()) {
            const pair =
                stat.type === 'transport'
                    ? stats.get(stat.selectedCandidatePairId)
                    : stat.type === 'candidate-pair' && stat.selected && stat
            if (pair) {
                const types = [pair.localCandidateId, pair.remoteCandidateId].map(
                    id => stats.get(id)?.candidateType
                )
                const isRelay = types.includes('relay')
                routeKind = isRelay ? 'relay' : types.every(Boolean) ? 'direct' : 'connected'
                routeLabel = isRelay
                    ? 'TURN 中继'
                    : routeKind === 'direct'
                      ? 'ICE 直连'
                      : '已连接'
                routeHealth = isRelay ? 'warn' : routeKind === 'direct' ? 'good' : 'neutral'
                rttMs = Number.isFinite(pair.currentRoundTripTime)
                    ? Math.round(pair.currentRoundTripTime * 1000)
                    : null
            }
            if (stat.type === 'inbound-rtp' && stat.kind === 'video') {
                inbound = stat
            }
        }
    }

    let codecLabel = ''
    let decodeMs = null
    let fps = null
    let bitrateText = '—'

    if (inbound) {
        const mime = inbound.codecId ? stats?.get(inbound.codecId)?.mimeType : null
        const codec = parseCodecName(mime)
        const rawDecoder = String(inbound.decoderImplementation || '').trim()
        const decoder = rawDecoder && rawDecoder.toLowerCase() !== 'unknown' ? rawDecoder : ''
        codecLabel = [codec, decoder].filter(Boolean).join(' · ')

        const frames = (inbound.framesDecoded || 0) - (prevInbound?.framesDecoded || 0)
        const delta = (inbound.totalDecodeTime || 0) - (prevInbound?.totalDecodeTime || 0)
        if (frames > 0 && Number.isFinite(delta) && delta >= 0) {
            decodeMs = (delta * 1000) / frames
        }

        if (Number.isFinite(inbound.framesPerSecond)) {
            fps = Math.round(inbound.framesPerSecond)
        }

        if (
            prevInbound &&
            inbound.timestamp > prevInbound.timestamp &&
            inbound.bytesReceived >= prevInbound.bytesReceived
        ) {
            const bps =
                ((inbound.bytesReceived - prevInbound.bytesReceived) * 8000) /
                (inbound.timestamp - prevInbound.timestamp)
            bitrateText =
                bps >= 1e6 ? (bps / 1e6).toFixed(1) + ' Mbps' : Math.round(bps / 1000) + ' kbps'
        }
    }

    const resText = videoWidth && videoHeight ? `${videoWidth}×${videoHeight}` : '—'
    const decodeText = decodeMs !== null ? decodeMs.toFixed(1) + 'ms' : '—'
    const rttText = rttMs !== null ? rttMs + 'ms' : '—'
    const fpsText = fps !== null ? `${fps} FPS` : inbound ? '静止' : '—'

    const summaryParts = []
    if (codecLabel) summaryParts.push(codecLabel)
    if (videoWidth && videoHeight) summaryParts.push(shortResolution(videoWidth, videoHeight, fps))
    if (decodeMs !== null) summaryParts.push(decodeText)

    return {
        inbound,
        routeKind,
        routeLabel,
        routeHealth,
        codecLabel,
        decodeMs,
        decodeText,
        decodeHealth: decodeHealth(decodeMs),
        rttMs,
        rttText,
        rttHealth: rttHealth(rttMs),
        resText,
        fps,
        fpsText,
        bitrateText,
        menuSummary: summaryParts.join(' · ') || '等待远端画面…',
    }
}

export function connect(device, finish, notice) {
    const view = $('session')
    const fab = $('session-fab')
    const video = $('screen')
    const url = new URL('/api/control/' + device.id, location.href)
    url.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:'
    const signal = new WebSocket(url)
    const lifecycle = new AbortController()
    const on = (target, type, handler, opts) =>
        target.addEventListener(type, handler, {signal: lifecycle.signal, ...opts})
    let pc, control, pointer, timer, lastInbound
    let pulseTimer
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

    function setFullscreenState(isFullscreen) {
        view.dataset.fullscreen = String(isFullscreen)
        const label = isFullscreen ? '退出全屏' : '全屏'
        $('fullscreen').setAttribute('aria-label', label)
        $('fullscreen-label').textContent = isFullscreen ? '退出全屏' : '全屏模式'
        const use = $('fullscreen').querySelector('use')
        if (use) use.setAttribute('href', isFullscreen ? '#i-minimize' : '#i-maximize')
    }

    function setDock(dock) {
        view.dataset.dock = DOCKS.includes(dock) ? dock : 'top-left'
    }

    function setMenuOpen(open) {
        view.dataset.menu = open ? 'open' : 'closed'
        fab.setAttribute('aria-expanded', String(open))
        if (!open && !lifecycle.signal.aborted) {
            video.focus({preventScroll: true})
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

    function applyTelemetry(summary) {
        view.dataset.route =
            summary.routeKind === 'direct' || summary.routeKind === 'relay'
                ? summary.routeKind
                : 'connecting'
        $('route').textContent = summary.routeLabel
        $('route').dataset.health = summary.routeHealth
        $('menu-summary').textContent = summary.menuSummary

        $('perf-route').textContent = summary.routeLabel
        $('perf-route').dataset.health = summary.routeHealth
        $('perf-route-dot').className =
            'status-dot ' +
            (summary.routeKind === 'direct'
                ? 'dot-online'
                : summary.routeKind === 'relay'
                  ? 'dot-warn'
                  : 'dot-accent')

        const hasCodec = Boolean(summary.codecLabel)
        $('perf-codec-seg').hidden = !hasCodec
        $('perf-codec-sep').hidden = !hasCodec
        $('perf-codec').textContent = summary.codecLabel

        $('perf-decode').textContent = summary.decodeText
        $('perf-decode').dataset.health = summary.decodeHealth
        $('perf-rtt').textContent = summary.rttText
        $('perf-rtt').dataset.health = summary.rttHealth
        $('perf-res').textContent = summary.resText
        $('perf-fps').textContent = summary.fpsText
        $('perf-bitrate').textContent = summary.bitrateText
    }

    pending.textContent = '等待被控端授权…'
    pending.hidden = false
    $('device-title').textContent = device.name
    applyTelemetry(summarizeTelemetry(null, null, 0, 0))
    setDock('top-left')
    setMenuOpen(false)
    setPerfVisible(false)
    setFullscreenState(false)
    view.dataset.inbox = 'closed'
    view.dataset.manualClip = 'closed'
    view.dataset.toast = 'hidden'
    view.dataset.pulse = 'idle'
    $('inbox-toggle').setAttribute('aria-expanded', 'false')
    $('inbox-toggle').classList.remove('is-active')
    $('inbox-toggle-label').textContent = '收件箱'
    $('toggle-manual-clip').setAttribute('aria-expanded', 'false')
    delete $('stage').dataset.drop
    $('file-status').textContent = ''
    $('transfer-meta').textContent = ''
    $('inbox').replaceChildren()
    $('inbox-empty').hidden = false
    $('progress').hidden = true
    $('clip-text').value = ''
    view.hidden = false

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
        view.dataset.inbox = 'closed'
        view.dataset.manualClip = 'closed'
        view.dataset.perf = 'hidden'
        view.dataset.toast = 'hidden'
        view.dataset.pulse = 'idle'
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
        applyTelemetry(summary)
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
            transfers(
                pc.createDataChannel('files'),
                on,
                notice,
                ev => inputChannel.send(ev),
                lifecycle.signal,
                {
                    openMenu: () => setMenuOpen(true),
                    pulsePaste: pulsePasteDot,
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

    // 34x34 Floating Raydesk Emblem Button: click toggles menu, >=6px drag snaps across 6 docks.
    let dragStart = null
    let dragged = false
    on(fab, 'pointerdown', e => {
        if (e.button !== 0) return
        e.preventDefault()
        dragStart = {x: e.clientX, y: e.clientY}
        dragged = false
        fab.setPointerCapture(e.pointerId)
    })
    on(fab, 'pointermove', e => {
        if (!dragStart) return
        if (Math.hypot(e.clientX - dragStart.x, e.clientY - dragStart.y) >= 6) {
            dragged = true
            setDock(nearestDock(e.clientX, e.clientY, innerWidth, innerHeight))
        }
    })
    on(fab, 'pointerup', e => {
        if (!dragStart) return
        const wasDragged = dragged
        dragStart = null
        dragged = false
        if (wasDragged) {
            setDock(nearestDock(e.clientX, e.clientY, innerWidth, innerHeight))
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

    on($('dock-cycle'), 'click', () => {
        setDock(nextDock(view.dataset.dock || 'top-left'))
    })

    for (const btn of $('session-menu').querySelectorAll('[data-combo]')) {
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
            setMenuOpen(false)
            return true
        }
        return false
    }

    on(document, 'keydown', e => {
        if (e.target === video) return
        handleSessionShortcut(e)
    })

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
