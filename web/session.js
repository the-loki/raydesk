import {transfers} from './transfer.js'
const $ = id => document.getElementById(id)

export function connect(device, finish, notice) {
    const view = $('session')
    const video = $('screen')
    const url = new URL('/api/control/' + device.id, location.href)
    url.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:'
    const signal = new WebSocket(url)
    const lifecycle = new AbortController()
    const on = (target, type, handler) => target.addEventListener(type, handler, {signal: lifecycle.signal})
    let pc, control, pointer, timer, seq = 0, order = 0, lastStats
    let orderedMotion = false, positionedWheel = false, afterPointer = 0
    let refreshVideo = false, cancelProbe
    const copies = new Map()
    const candidates = []
    const pending = $('waiting')
    pending.textContent = '等待被控端授权…'
    pending.hidden = false
    $('device-title').textContent = device.name
    $('route').textContent = '正在连接'
    $('quality').textContent = ''
    view.classList.remove('show-bar')
    $('fullscreen').textContent='全屏'
    view.hidden = false
    $('tools').hidden = true
    $('file-status').textContent = ''
    $('inbox').replaceChildren()
    $('progress').hidden = true
    $('clip-text').value = ''

    function close(message) {
        if (lifecycle.signal.aborted) return
        lifecycle.abort()
        clearInterval(timer)
        cancelProbe?.()
        for (const timer of copies.values()) clearTimeout(timer)
        copies.clear()
        signal.close()
        pc?.close()
        video.srcObject = null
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
        if (!pc || pc.connectionState !== 'connected') return
        const stats = await pc.getStats()
        if (lifecycle.signal.aborted) return
        for (const stat of stats.values()) {
            const pair = stat.type === 'transport' ? stats.get(stat.selectedCandidatePairId) :
                stat.type === 'candidate-pair' && stat.selected && stat
            if (pair) {
                const types = [pair.localCandidateId, pair.remoteCandidateId].map(id => stats.get(id)?.candidateType)
                const route = types.includes('relay') ? '中继' : types.every(Boolean) ? '直连' : '已连接'
                const rtt = Number.isFinite(pair.currentRoundTripTime) ? '  ' + Math.round(pair.currentRoundTripTime*1000) + ' ms' : ''
                $('route').textContent = route + rtt
            }
            if (stat.type === 'inbound-rtp' && stat.kind === 'video' && stat.framesDecoded && video.videoWidth) {
                const frames = stat.framesDecoded - (lastStats?.framesDecoded || 0)
                const delta = stat.totalDecodeTime - (lastStats?.totalDecodeTime || 0)
                const ms = frames && Number.isFinite(delta) ? (delta*1000/frames).toFixed(1) : '–'
                $('quality').textContent = video.videoWidth + ' × ' + video.videoHeight + '   ' +
                    (stat.framesPerSecond ?? '–') + ' fps   解码 ' + ms + ' ms'
                lastStats = stat
            }
        }
    }

    async function handle(msg) {
        if (lifecycle.signal.aborted) return
        if (msg.type === 'start' && !pc) {
            pending.textContent = '正在建立加密连接…'
            pc = new RTCPeerConnection({
                iceServers: msg.iceServers, iceTransportPolicy: msg.relay ? 'relay' : 'all',
                bundlePolicy: 'max-bundle'
            })
            pc.onicecandidate = ({candidate}) => {
                if (candidate && signal.readyState === WebSocket.OPEN) {
                    signal.send(JSON.stringify({type:'candidate',candidate}))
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
            pc.ontrack = ({track,receiver}) => {
                if (lifecycle.signal.aborted) return
                if ('jitterBufferTarget' in receiver) receiver.jitterBufferTarget = 0
                if ('playoutDelayHint' in receiver) receiver.playoutDelayHint = 0
                video.srcObject = new MediaStream([track])
                video.play().catch(() => notice('请点击视频播放'))
            }
            pc.addTransceiver('video', {direction:'recvonly'})
            control = pc.createDataChannel('control')
            pointer = pc.createDataChannel('pointer', {ordered:false, maxRetransmits:0})
            on(pointer, 'message', ({data}) => {
                if (typeof data !== 'string' || !/^\d{1,16}$/.test(data)) return
                const id = Number(data)
                clearTimeout(copies.get(id))
                copies.delete(id)
            })
            transfers(pc.createDataChannel('files'), on, notice, input, lifecycle.signal)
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
        video.focus({preventScroll:true})
    })
    on($('end'), 'click', () => close())
    on(window,'pagehide', () => close())
    on(document,'fullscreenchange', () => {
        view.classList.remove('show-bar')
        $('fullscreen').textContent = document.fullscreenElement === view ? '退出全屏' : '全屏'
        video.focus({preventScroll:true})
    })
    on($('reveal'),'click', () => view.classList.add('show-bar'))
    on(view, 'pointermove', e => {
        if (document.fullscreenElement !== view) return
        if (e.clientY <= 3 && Math.abs(e.clientX-innerWidth/2) < 160 && !e.buttons) view.classList.add('show-bar')
        if (e.clientY > view.querySelector('.toolbar').offsetHeight+18) view.classList.remove('show-bar')
    })
    on($('fullscreen'),'click', () => {
        if (document.fullscreenElement) document.exitFullscreen()
        else view.requestFullscreen().catch(() => notice('浏览器不支持全屏'))
        video.focus()
    })

    function input(event) {
        if (lifecycle.signal.aborted) return
        // Ordered actions start at one. Slot zero tracks just the last cursor position.
        if (['move','button','wheelAt','reset'].includes(event.type)) {
            clearTimeout(copies.get(0))
            copies.delete(0)
        }
        const channel = event.type === 'move' ? pointer : control
        if (channel?.readyState !== 'open') return
        if (channel === pointer) {
            const text = JSON.stringify(afterPointer ? {order:afterPointer, input:event} : event)
            if (channel.bufferedAmount <= 4096) channel.send(text)
            resend(0,text)
            return
        }
        channel.send(JSON.stringify(event))
        const id = ++order
        if (orderedMotion && (event.type === 'button' || event.type === 'wheelAt')) afterPointer = id
        if (copies.size < 64) resend(id,JSON.stringify({order:id,input:event}))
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

    function resend(id,copy) {
        const start = performance.now()
        let watched = false
        const gaps = id === 0 ? [80,450] : null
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
            if (delay) copies.set(id, setTimeout(retry,delay))
            else copies.delete(id)
        }
        copies.set(id, setTimeout(retry, id === 0 ? 20 : 4))
    }

    function point(event, clamp = false) {
        if (!video.videoWidth) return
        const r = video.getBoundingClientRect()
        const scale = Math.min(r.width/video.videoWidth, r.height/video.videoHeight)
        if (!scale) return
        const w = video.videoWidth * scale, h = video.videoHeight * scale
        const x = (event.clientX - r.left - (r.width-w)/2) / w
        const y = (event.clientY - r.top - (r.height-h)/2) / h
        if (!clamp && (x < 0 || x >= 1 || y < 0 || y >= 1)) return
        const axis = n => Math.min(65535, Math.max(0, Math.round(n*65535)))
        return {x:axis(x), y:axis(y)}
    }
    let held = 0
    const buttonMasks = [1, 4, 2]
    on(video,'contextmenu', e => e.preventDefault())
    for (const name of ['pointerdown','pointermove','pointerup']) {
        on(video,name, e => {
            if (!e.isPrimary) return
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
                if (name === 'pointermove') input({type:'move',...pos,seq:++seq >>> 0})
                return
            }
            for (let button = 0; button < buttonMasks.length; button++) {
                const mask = buttonMasks[button]
                if ((held ^ buttons) & mask) {
                    input({type:'button',...pos,seq:++seq >>> 0,button,down:Boolean(buttons & mask)})
                }
            }
            held = buttons
        })
    }
    on(video,'lostpointercapture', () => { if (held) reset() })
    let wheelX = 0, wheelY = 0, wheelUnit
    on(video,'wheel', e => {
        e.preventDefault()
        const pos = point(e)
        if (!pos) return
        const unit = e.deltaMode === WheelEvent.DOM_DELTA_LINE ? 3 :
            e.deltaMode === WheelEvent.DOM_DELTA_PAGE ? 1/8 : 80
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
        if (positionedWheel) input({type:'wheelAt',...pos,seq:++seq >>> 0,dx,dy})
        else input({type:'wheel',dx,dy})
    })
    let remoteCopy = false
    for (const name of ['keydown','keyup']) {
        on(video,name,e => {
            if (name === 'keydown' && e.ctrlKey && !e.shiftKey && !e.altKey &&
                (e.code === 'KeyC' || e.code === 'KeyX')) remoteCopy = true
            // Keep an in-session copy and paste entirely on the remote desktop.
            if (e.code === 'KeyV' && (e.metaKey || (e.ctrlKey && !remoteCopy)) && !e.shiftKey) return
            e.preventDefault()
            if (!e.repeat) input({type:'key',code:e.code,down:name==='keydown'})
        })
    }
    function reset() {
        held = 0
        wheelX = wheelY = 0
        remoteCopy = false
        input({type:'reset'})
    }
    for (const name of ['blur','pointercancel']) on(video,name,reset)
    on(window,'blur',reset)
}
