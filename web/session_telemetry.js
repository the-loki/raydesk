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
                ? Math.round(pair.currentRoundTripTime * 1000)
                : null,
        }
    }
    return null
}

function decodeTime(inbound, before) {
    const frames = inbound.framesDecoded - (before?.framesDecoded || 0)
    const seconds = inbound.totalDecodeTime - (before?.totalDecodeTime || 0)
    if (!(frames > 0 && seconds >= 0)) return NONE
    return t('session.milliseconds', {count: ((seconds * 1000) / frames).toFixed(1)})
}

function bitrateOf(inbound, before) {
    const elapsed = inbound.timestamp - before?.timestamp
    const bytes = inbound.bytesReceived - before?.bytesReceived
    if (!(elapsed > 0 && bytes >= 0)) return NONE
    const rate = (bytes * 8000) / elapsed
    return rate >= 1e6 ? (rate / 1e6).toFixed(1) + ' Mbps' : Math.round(rate / 1000) + ' kbps'
}

/** The texts about the running session. A value that is not measured yet shows as a dash. */
export function summarizeTelemetry(stats, before, videoWidth, videoHeight) {
    const route = stats && routeOf(stats)
    const inbound =
        (stats &&
            [...stats.values()].find(
                stat => stat.type === 'inbound-rtp' && stat.kind === 'video'
            )) ||
        null
    const name = route ? route.name : t('session.connecting_route')
    const measured = route && route.delay !== null
    let frameRate = NONE
    if (inbound) {
        frameRate = Number.isFinite(inbound.framesPerSecond)
            ? String(Math.round(inbound.framesPerSecond))
            : t('session.still')
    }
    return {
        inbound,
        route: name,
        line: measured ? t('session.latency', {route: name, delay: route.delay}) : name,
        frameRate,
        network: measured ? t('session.milliseconds', {count: route.delay}) : NONE,
        decode: inbound ? decodeTime(inbound, before) : NONE,
        bitrate: inbound ? bitrateOf(inbound, before) : NONE,
        size: videoWidth && videoHeight ? `${videoWidth}×${videoHeight}` : NONE,
    }
}

export function showTelemetry(summary) {
    for (const [id, text] of [
        ['route', summary.line],
        ['perf-route', summary.route],
        ['perf-fps', summary.frameRate],
        ['perf-rtt', summary.network],
        ['perf-decode', summary.decode],
        ['perf-bitrate', summary.bitrate],
        ['perf-res', summary.size],
    ]) {
        $(id).textContent = text
    }
}
