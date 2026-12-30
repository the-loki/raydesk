const $ = id => document.getElementById(id)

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

export function applyTelemetry(view, summary) {
    view.dataset.route =
        summary.routeKind === 'direct' || summary.routeKind === 'relay'
            ? summary.routeKind
            : 'connecting'
    $('route').textContent = summary.routeLabel
    $('route').dataset.health = summary.routeHealth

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
