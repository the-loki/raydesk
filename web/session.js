import {createInputChannel} from './input_channel.js'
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
    const on = (target, type, handler) =>
        target.addEventListener(type, handler, {signal: lifecycle.signal})
    let pc, control, pointer, timer, lastStats
    let compactTimer, hoverTimer, hudHovered = false
    const candidates = []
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
        inputChannel.close()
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
            const pair =
                stat.type === 'transport'
                    ? stats.get(stat.selectedCandidatePairId)
                    : stat.type === 'candidate-pair' && stat.selected && stat
            if (pair) {
                const types = [pair.localCandidateId, pair.remoteCandidateId].map(
                    id => stats.get(id)?.candidateType
                )
                const isRelay = types.includes('relay')
                const route = isRelay ? '中继' : types.every(Boolean) ? '直连' : '已连接'
                const rttMs = Number.isFinite(pair.currentRoundTripTime)
                    ? Math.round(pair.currentRoundTripTime * 1000)
                    : null
                $('route').textContent = route + (rttMs !== null ? ' ' + rttMs + ' ms' : '')
                $('telemetry-btn').dataset.relay = String(isRelay)
                $('diag-route-badge').textContent = isRelay
                    ? 'TURN 中继'
                    : route === '直连'
                      ? 'ICE P2P 直连'
                      : '已连接'
                $('diag-route-badge').className =
                    'badge mono ' + (isRelay ? 'badge-warning' : 'badge-online')
                $('diag-rtt').textContent = rttMs !== null ? rttMs + ' ms' : '–'
            }
            if (
                stat.type === 'inbound-rtp' &&
                stat.kind === 'video' &&
                stat.framesDecoded &&
                video.videoWidth
            ) {
                const frames = stat.framesDecoded - (lastStats?.framesDecoded || 0)
                const delta = stat.totalDecodeTime - (lastStats?.totalDecodeTime || 0)
                const ms =
                    frames && Number.isFinite(delta) ? ((delta * 1000) / frames).toFixed(1) : '–'
                const fps =
                    stat.framesPerSecond !== undefined ? Math.round(stat.framesPerSecond) : null
                $('quality').textContent = `${video.videoWidth}×${video.videoHeight} · ${fps ?? '–'} fps`
                $('diag-res').textContent = `${video.videoWidth} × ${video.videoHeight}`
                $('diag-fps').textContent = fps !== null ? `${fps} FPS` : '静止节能'
                $('diag-decode').textContent = ms !== '–' ? `${ms} ms` : '–'
                if (
                    lastStats &&
                    stat.timestamp > lastStats.timestamp &&
                    stat.bytesReceived >= lastStats.bytesReceived
                ) {
                    const bps =
                        ((stat.bytesReceived - lastStats.bytesReceived) * 8000) /
                        (stat.timestamp - lastStats.timestamp)
                    $('diag-bitrate').textContent =
                        bps >= 1e6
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
            on(pointer, 'message', ({data}) => inputChannel.acknowledge(data))
            transfers(
                pc.createDataChannel('files'),
                on,
                notice,
                ev => inputChannel.send(ev),
                lifecycle.signal,
                scheduleCompact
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
        scheduleCompact()
        video.focus({preventScroll: true})
    })
    on($('end'), 'click', () => close())
    on(window, 'pagehide', () => close())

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
            for (const code of codes) inputChannel.send({type: 'key', code, down: true})
            for (const code of [...codes].reverse()) {
                inputChannel.send({type: 'key', code, down: false})
            }
            scheduleCompact()
        })
    }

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

    on(video, 'contextmenu', e => e.preventDefault())
    for (const name of ['pointerdown', 'pointermove', 'pointerup']) {
        on(video, name, e => {
            if (!e.isPrimary) return
            if (name === 'pointerdown') {
                closePopovers()
                scheduleCompact()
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
            const {handled} = inputChannel.key(name, e)
            if (handled) e.preventDefault()
        })
    }

    for (const name of ['blur', 'pointercancel']) on(video, name, () => inputChannel.reset())
    on(window, 'blur', () => inputChannel.reset())
}
