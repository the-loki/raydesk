import {$, element} from './dom.js'
import {t} from './i18n.js'
import {divideDelay} from './session_layout.js'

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

// Short delays with a digit more, because there it counts.
const milliseconds = value =>
    t('session.milliseconds', {count: value.toFixed(value < 9.95 ? 1 : 0)})

// Browsers wrap the decoder of the system in one of their own, and some keep it to themselves.
const decoderName = inbound =>
    (inbound.decoderImplementation || '').replace(/^ExternalDecoder \((.+)\)$/, '$1')

/**
 * From the capture on the host until the picture is decoded here: what the host spent, one way
 * through the network, and from the first packet to the decoded picture.
 */
function totalDelay(report, route, received) {
    if (!report || route?.delay == null || received === null) return null
    return report.delayMs + route.delay / 2 + received
}

// Null while there is nothing to compare with.
function bitrateOf(inbound, before) {
    const elapsed = inbound.timestamp - before?.timestamp
    const bytes = inbound.bytesReceived - before?.bytesReceived
    return elapsed > 0 && bytes >= 0 ? (bytes * 8) / elapsed : null
}

const rate = kbps =>
    kbps >= 1000 ? (kbps / 1000).toFixed(1) + ' Mbps' : Math.round(kbps) + ' kbps'

const CURVE = {width: 40, height: 16}

/** Where the last values lie in a curve, the newest at the right and the greatest at the top. */
export function curve(values) {
    const right = CURVE.width - 3
    const step = (right - 1) / Math.max(values.length - 1, 1)
    const bottom = CURVE.height - 1.5
    const top = Math.max(...values, 1)
    return values.map((value, n) => ({
        x: right - (values.length - 1 - n) * step,
        y: bottom - (value / top) * (bottom - 3.5),
    }))
}

function drawCurve(svg, values) {
    const points = curve(values)
    const [area, line] = svg.querySelectorAll('path')
    const path = points.map(({x, y}) => `${x.toFixed(1)} ${y.toFixed(1)}`).join('L')
    const last = points.at(-1) || {x: 0, y: -CURVE.height}
    line.setAttribute('d', path && `M${path}`)
    area.setAttribute('d', path && `M${path}V${CURVE.height}H${points[0].x.toFixed(1)}Z`)
    const dot = svg.querySelector('circle')
    dot.setAttribute('cx', last.x)
    dot.setAttribute('cy', last.y)
}

/** What is known about the running session. A value that is not measured yet shows as a dash. */
export function summarizeTelemetry(stats, before, report = null) {
    const route = stats && routeOf(stats)
    const inbound =
        (stats &&
            [...stats.values()].find(
                stat => stat.type === 'inbound-rtp' && stat.kind === 'video'
            )) ||
        null
    const name = route ? route.name : t('session.connecting_route')
    const measured = route && route.delay !== null
    const decode = inbound && perPicture('totalDecodeTime', inbound, before)
    const received = inbound && perPicture('totalProcessingDelay', inbound, before)
    const total = totalDelay(report, route, received)
    const shares = {network: 0, encode: 0, decode: 0, rest: 1}
    if (total !== null) {
        const [network, encode] = [route.delay / 2, report.encodeMs]
        const rest = Math.max(0, total - network - encode - decode)
        Object.assign(shares, {network, encode, decode, rest})
    }
    const kbps = inbound && bitrateOf(inbound, before)
    let frameRate = NONE
    if (inbound) {
        frameRate = Number.isFinite(inbound.framesPerSecond)
            ? Math.round(inbound.framesPerSecond) + ' FPS'
            : t('session.still')
    }
    return {
        inbound,
        line: measured
            ? t('session.latency', {route: name, delay: Math.round(route.delay)})
            : name,
        frameRate,
        fps: inbound?.framesPerSecond || 0,
        total: total === null ? NONE : milliseconds(total),
        // The parts of the delay that have a name, and the rest of it.
        shares,
        network: measured ? milliseconds(route.delay) : NONE,
        encode: report ? milliseconds(report.encodeMs) : NONE,
        decode: decode === null ? NONE : milliseconds(decode),
        bitrate: kbps === null ? NONE : rate(kbps),
        kbps: kbps || 0,
        encoder: report?.encoder || NONE,
        decoder: inbound ? decoderName(inbound) || t('session.browser') : NONE,
        codec: report?.codec || NONE,
    }
}

/** How many summaries the curves show. */
export const REMEMBERED = 30

export function showTelemetry(summary, recent = []) {
    drawCurve($('perf-fps-curve'), recent.map(({fps}) => fps))
    drawCurve($('perf-bitrate-curve'), recent.map(({kbps}) => kbps))
    divideDelay(summary.shares)
    for (const [id, text] of [
        ['route', summary.line],
        ['perf-fps', summary.frameRate],
        ['perf-total', summary.total],
        ['perf-rtt', summary.network],
        ['perf-encode', summary.encode],
        ['perf-decode', summary.decode],
        ['perf-bitrate', summary.bitrate],
        ['perf-encoder', summary.encoder],
        ['perf-decoder', summary.decoder],
        ['perf-codec', summary.codec],
    ]) {
        // A unit is smaller than its number.
        const [, count, unit] = /^([\d.]+)( \D+)$/.exec(text) || [null, text]
        $(id).replaceChildren(count, ...(unit ? [element('small', unit)] : []))
    }
}
