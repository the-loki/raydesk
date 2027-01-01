import {$} from './dom.js'
import {t} from './i18n.js'

const NONE = '—'

function routeOf(stats) {
    for (const stat of stats.values()) {
        const pair =
            stat.type === 'transport'
                ? stats.get(stat.selectedCandidatePairId)
                : stat.type === 'candidate-pair' && stat.selected && stat
        if (!pair) continue
        const types = [pair.localCandidateId, pair.remoteCandidateId].map(
            id => stats.get(id)?.candidateType
        )
        if (!types.every(Boolean)) continue
        return {
            name: types.includes('relay') ? t('session.route_relay') : t('session.route_direct'),
            delay: Number.isFinite(pair.currentRoundTripTime)
                ? pair.currentRoundTripTime * 1000
                : null,
        }
    }
    return null
}

// The milliseconds that one picture took on average, or null if none was decoded.
function perPicture(total, inbound, before) {
    const frames = inbound.framesDecoded - (before?.framesDecoded || 0)
    const seconds = inbound[total] - (before?.[total] || 0)
    return frames > 0 && seconds >= 0 ? (seconds * 1000) / frames : null
}

const milliseconds = value => t('session.milliseconds', {count: value.toFixed(1)})

// Browsers wrap the decoder of the system in one of their own, and some keep it to themselves.
const decoderName = inbound =>
    (inbound.decoderImplementation || '').replace(/^ExternalDecoder \((.+)\)$/, '$1')

/**
 * From the capture on the host until the picture is decoded here: what the host spent, one way
 * through the network, and from the first packet to the decoded picture.
 */
function totalDelay(report, route, received) {
    if (!report || route?.delay == null || received === null) return NONE
    const count = Math.round(report.delayMs + route.delay / 2 + received)
    return t('session.milliseconds', {count})
}

function bitrateOf(inbound, before) {
    const elapsed = inbound.timestamp - before?.timestamp
    const bytes = inbound.bytesReceived - before?.bytesReceived
    if (!(elapsed > 0 && bytes >= 0)) return NONE
    const rate = (bytes * 8000) / elapsed
    return rate >= 1e6 ? (rate / 1e6).toFixed(1) + ' Mbps' : Math.round(rate / 1000) + ' kbps'
}

/** The texts about the running session. A value that is not measured yet shows as a dash. */
export function summarizeTelemetry(stats, before, videoWidth, videoHeight, report = null) {
    const route = stats && routeOf(stats)
    const inbound =
        (stats &&
            [...stats.values()].find(
                stat => stat.type === 'inbound-rtp' && stat.kind === 'video'
            )) ||
        null
    const name = route ? route.name : t('session.connecting_route')
    const measured = route && route.delay !== null
    const delay = measured && Math.round(route.delay)
    const decode = inbound && perPicture('totalDecodeTime', inbound, before)
    const received = inbound && perPicture('totalProcessingDelay', inbound, before)
    let frameRate = NONE
    if (inbound) {
        frameRate = Number.isFinite(inbound.framesPerSecond)
            ? String(Math.round(inbound.framesPerSecond))
            : t('session.still')
    }
    return {
        inbound,
        route: name,
        line: measured ? t('session.latency', {route: name, delay}) : name,
        frameRate,
        total: totalDelay(report, route, received),
        network: measured ? t('session.milliseconds', {count: delay}) : NONE,
        encode: report ? `${milliseconds(report.encodeMs)} ${report.encoder}` : NONE,
        decode:
            decode === null ? NONE : `${milliseconds(decode)} ${decoderName(inbound)}`.trimEnd(),
        bitrate: inbound ? bitrateOf(inbound, before) : NONE,
        size:
            videoWidth && videoHeight
                ? `${videoWidth}×${videoHeight} ${report?.codec || ''}`.trimEnd()
                : NONE,
    }
}

export function showTelemetry(summary) {
    for (const [id, text] of [
        ['route', summary.line],
        ['perf-route', summary.route],
        ['perf-fps', summary.frameRate],
        ['perf-total', summary.total],
        ['perf-rtt', summary.network],
        ['perf-encode', summary.encode],
        ['perf-decode', summary.decode],
        ['perf-bitrate', summary.bitrate],
        ['perf-res', summary.size],
    ]) {
        $(id).textContent = text
    }
}
