import {EDGE_MARGIN, FAB_SIZE, clampFabPos, computeOverlayLayout} from '../web/session_layout.js'
import {createSessionOverlay} from '../web/session_overlay.js'
import {
    decodeHealth,
    parseCodecName,
    rttHealth,
    summarizeTelemetry,
} from '../web/session_telemetry.js'
import {assert, test} from './web_modules_support.mjs'

const WINDOW = {width: 1280, height: 800}

test('session overlay opens one popover at a time and closes them together with the menu', () => {
    const overlay = createSessionOverlay()
    assert.deepEqual(overlay.snapshot(), {
        menuOpen: false,
        popover: 'none',
        manualClip: false,
        perfVisible: false,
    })

    overlay.toggleMenu()
    overlay.togglePopover('keys')
    assert.equal(overlay.snapshot().popover, 'keys')
    overlay.togglePopover('files')
    assert.equal(overlay.snapshot().popover, 'files')
    overlay.togglePopover('files')
    assert.equal(overlay.snapshot().popover, 'none')
    assert.equal(overlay.snapshot().menuOpen, true)

    overlay.togglePopover('clipboard')
    overlay.toggleMenu()
    assert.equal(overlay.snapshot().menuOpen, false)
    assert.equal(overlay.snapshot().popover, 'none')

    // A clipboard the browser refuses to write is offered as text, wherever the user was.
    overlay.showManualClipboard()
    assert.equal(overlay.snapshot().menuOpen, true)
    assert.equal(overlay.snapshot().popover, 'clipboard')
    assert.equal(overlay.snapshot().manualClip, true)
})

test('session overlay takes one step back for each press of Escape', () => {
    const overlay = createSessionOverlay()
    const escape = {code: 'Escape', repeat: false}
    overlay.toggleMenu()
    overlay.togglePopover('files')

    assert.equal(overlay.keydown(escape).handled, true)
    assert.equal(overlay.snapshot().popover, 'none')
    assert.equal(overlay.snapshot().menuOpen, true)
    assert.equal(overlay.keydown({...escape, repeat: true}).handled, true)
    assert.equal(overlay.snapshot().menuOpen, true, 'Holding Escape must not take a second step')
    overlay.keyup('Escape')

    assert.equal(overlay.keydown(escape).handled, true)
    assert.equal(overlay.snapshot().menuOpen, false)
    overlay.keyup('Escape')

    assert.equal(overlay.keydown(escape).handled, false, 'Escape belongs to the remote desktop now')
})

test('session overlay recognizes its shortcuts only with their exact modifiers', () => {
    const overlay = createSessionOverlay()
    const chord = {ctrlKey: true, shiftKey: true, altKey: false}

    assert.equal(overlay.keydown({...chord, code: 'KeyM'}).handled, true)
    assert.equal(overlay.snapshot().perfVisible, true)
    assert.equal(overlay.keydown({...chord, code: 'KeyO'}).handled, true)
    assert.equal(overlay.snapshot().menuOpen, true)
    assert.equal(overlay.keydown({...chord, altKey: true, code: 'KeyO'}).handled, false)
    assert.equal(overlay.keydown({ctrlKey: true, code: 'KeyM'}).handled, false)

    // Ending the session wins over closing the open menu.
    assert.deepEqual(overlay.keydown({ctrlKey: true, altKey: true, code: 'Escape'}), {
        handled: true,
        end: true,
    })
    assert.equal(overlay.snapshot().menuOpen, true)
})

test('session overlay withholds the release of a shortcut key once and never that of a later press', () => {
    const overlay = createSessionOverlay()
    const chord = {ctrlKey: true, shiftKey: true, code: 'KeyM'}

    overlay.keydown(chord)
    assert.equal(overlay.keyup('KeyM'), true)
    assert.equal(overlay.keydown({code: 'KeyM'}).handled, false)
    assert.equal(overlay.keyup('KeyM'), false)

    // The release is lost when another window takes the focus while the key is held.
    overlay.keydown(chord)
    assert.equal(overlay.keydown({code: 'KeyM'}).handled, false)
    assert.equal(overlay.keyup('KeyM'), false)
})

test('session overlay tells a jittery click on the logo from a drag', () => {
    const overlay = createSessionOverlay()
    const place = () => overlay.layout(WINDOW).fab

    overlay.dragStart({x: 30, y: 30})
    assert.equal(overlay.dragMove({x: 34, y: 30}), false)
    assert.equal(overlay.dragEnd({x: 34, y: 30}), false)
    assert.equal(overlay.snapshot().menuOpen, true)
    assert.deepEqual(place(), {x: 12, y: 12})

    // The menu closes as soon as the drag begins, and the release does not open it again.
    overlay.dragStart({x: 30, y: 30})
    assert.equal(overlay.dragMove({x: 35, y: 30}), true)
    assert.equal(overlay.snapshot().menuOpen, false)
    assert.equal(overlay.dragMove({x: 31, y: 31}), true, 'A drag stays a drag near its origin')
    assert.equal(overlay.dragEnd({x: 838, y: 478}), true)
    assert.equal(overlay.snapshot().menuOpen, false)
    assert.deepEqual(place(), {x: 820, y: 460})

    // The next drag starts from where the window edge stopped the previous one.
    overlay.dragStart({x: 0, y: 0})
    overlay.dragMove({x: 5000, y: 5000})
    assert.deepEqual(place(), {x: 1236, y: 756})
    overlay.dragCancel()
    assert.equal(overlay.dragMove({x: 0, y: 0}), false)
    assert.equal(overlay.dragEnd({x: 0, y: 0}), false)
    assert.equal(overlay.snapshot().menuOpen, false, 'A cancelled drag is not a click')
    overlay.dragStart({x: 0, y: 0})
    overlay.dragEnd({x: 0, y: 0})
    assert.deepEqual(place(), {x: 1236, y: 756})
})

test('session overlay starts every session from the same state', () => {
    const overlay = createSessionOverlay()
    const fresh = overlay.snapshot()
    overlay.showManualClipboard()
    overlay.togglePerf()
    overlay.dragStart({x: 0, y: 0})
    overlay.dragMove({x: 300, y: 300})
    overlay.keydown({ctrlKey: true, shiftKey: true, code: 'KeyM'})

    overlay.reset()
    assert.deepEqual(overlay.snapshot(), fresh)
    assert.deepEqual(overlay.layout(WINDOW).fab, {x: 12, y: 12})
    assert.equal(overlay.dragMove({x: 600, y: 600}), false)
    assert.equal(overlay.keyup('KeyM'), false)
})

test('session layout clamps the logo and keeps menu and popovers inside the viewport', () => {
    // Clamping preserves interior coordinates and restricts out-of-bounds or resized positions.
    assert.deepEqual(clampFabPos(820, 460, 1280, 800), {x: 820, y: 460})
    assert.deepEqual(clampFabPos(-40, -10, 1280, 800), {x: 8, y: 8})
    assert.deepEqual(clampFabPos(2000, 1500, 1280, 800), {x: 1236, y: 756})
    // Viewport shrink clamps previously parked bottom-right position cleanly inside 8px margin.
    assert.deepEqual(clampFabPos(1236, 756, 800, 600), {x: 756, y: 556})

    const menuSize = {width: 188, height: 244}
    const popoverSizes = [
        {width: 216, height: 106},
        {width: 232, height: 168},
        {width: 256, height: 236},
    ]
    const viewports = [
        {width: 1280, height: 800},
        {width: 640, height: 480},
        {width: 420, height: 380},
    ]
    const rawPoints = [
        {x: 12, y: 12},
        {x: 620, y: 12},
        {x: 1230, y: 12},
        {x: 12, y: 400},
        {x: 820, y: 460},
        {x: 1230, y: 400},
        {x: 12, y: 760},
        {x: 620, y: 760},
        {x: 1230, y: 760},
        {x: -50, y: -50},
        {x: 5000, y: 5000},
    ]

    for (const vp of viewports) {
        for (const popSize of popoverSizes) {
            for (const raw of rawPoints) {
                const {fab, menu, popover} = computeOverlayLayout(raw, vp, menuSize, popSize)
                assert.ok(fab.x >= EDGE_MARGIN && fab.x + FAB_SIZE <= vp.width - EDGE_MARGIN)
                assert.ok(fab.y >= EDGE_MARGIN && fab.y + FAB_SIZE <= vp.height - EDGE_MARGIN)
                assert.ok(menu.x >= EDGE_MARGIN && menu.x + menuSize.width <= vp.width - EDGE_MARGIN)
                assert.ok(menu.y >= EDGE_MARGIN && menu.y + menuSize.height <= vp.height - EDGE_MARGIN)
                assert.ok(
                    popover.x >= EDGE_MARGIN && popover.x + popSize.width <= vp.width - EDGE_MARGIN
                )
                assert.ok(
                    popover.y >= EDGE_MARGIN && popover.y + popSize.height <= vp.height - EDGE_MARGIN
                )
            }
        }
    }

    // Specific quadrant flipping checks at 1280x800:
    // Top-left -> menu below FAB, popover to the right of menu.
    const tl = computeOverlayLayout({x: 12, y: 12}, {width: 1280, height: 800}, menuSize, {
        width: 256,
        height: 180,
    })
    assert.equal(tl.toastSide, 'right')
    assert.deepEqual(tl.menu, {x: 12, y: 56})
    assert.deepEqual(tl.popover, {x: 208, y: 56})

    // Bottom-right -> menu flips above & right-aligned with FAB, popover flips left of menu.
    const br = computeOverlayLayout({x: 1236, y: 756}, {width: 1280, height: 800}, menuSize, {
        width: 256,
        height: 180,
    })
    assert.equal(br.toastSide, 'left', 'The transfer toast makes room for the logo')
    assert.equal(br.menu.x + menuSize.width, 1236 + FAB_SIZE)
    assert.equal(br.menu.y + menuSize.height, 756 - 8)
    assert.equal(br.popover.x + 256, br.menu.x - 8)
    assert.equal(br.popover.y, br.menu.y)

    // Center-right near right edge -> menu below FAB, popover flips to left of menu.
    const cr = computeOverlayLayout({x: 1050, y: 120}, {width: 1280, height: 800}, menuSize, {
        width: 256,
        height: 180,
    })
    assert.equal(cr.menu.x, 1050)
    assert.equal(cr.popover.x + 256, cr.menu.x - 8)
})

test('session telemetry names codec, route and health without inventing missing values', () => {
    assert.equal(parseCodecName('video/H264'), 'H.264')
    assert.equal(parseCodecName('video/VP8'), 'VP8')
    assert.equal(parseCodecName('video/AV1'), 'AV1')
    assert.equal(parseCodecName(''), null)

    assert.equal(decodeHealth(null), 'neutral')
    assert.equal(decodeHealth(1.4), 'good')
    assert.equal(decodeHealth(8), 'good')
    assert.equal(decodeHealth(10.0), 'warn')
    assert.equal(decodeHealth(16), 'warn')
    assert.equal(decodeHealth(18.5), 'bad')
    assert.equal(rttHealth(null), 'neutral')
    assert.equal(rttHealth(6), 'good')
    assert.equal(rttHealth(40), 'warn')
    assert.equal(rttHealth(85), 'bad')

    const prevInbound = {
        timestamp: 1000,
        framesDecoded: 100,
        totalDecodeTime: 0.2,
        bytesReceived: 1_000_000,
    }
    const directStats = new Map([
        ['t1', {type: 'transport', selectedCandidatePairId: 'cp1'}],
        [
            'cp1',
            {
                type: 'candidate-pair',
                selected: true,
                localCandidateId: 'lc1',
                remoteCandidateId: 'rc1',
                currentRoundTripTime: 0.006,
            },
        ],
        ['lc1', {type: 'local-candidate', candidateType: 'host'}],
        ['rc1', {type: 'remote-candidate', candidateType: 'srflx'}],
        ['codec1', {type: 'codec', mimeType: 'video/H264'}],
        [
            'in1',
            {
                type: 'inbound-rtp',
                kind: 'video',
                codecId: 'codec1',
                decoderImplementation: 'FFmpeg',
                timestamp: 2000,
                framesDecoded: 160,
                totalDecodeTime: 0.284,
                framesPerSecond: 60,
                bytesReceived: 2_775_000,
            },
        ],
    ])
    const direct = summarizeTelemetry(directStats, prevInbound, 1920, 1080)
    assert.equal(direct.routeKind, 'direct')
    assert.equal(direct.routeLabel, 'ICE 直连')
    assert.equal(direct.routeHealth, 'good')
    assert.equal(direct.codecLabel, 'H.264 · FFmpeg')
    assert.equal(direct.decodeText, '1.4ms')
    assert.equal(direct.decodeHealth, 'good')
    assert.equal(direct.rttText, '6ms')
    assert.equal(direct.rttHealth, 'good')
    assert.equal(direct.resText, '1920×1080')
    assert.equal(direct.fpsText, '60 FPS')
    assert.equal(direct.bitrateText, '14.2 Mbps')

    // When decoderImplementation is absent and relay is active, never fabricate decoder string.
    const relayStats = new Map([
        [
            'cp2',
            {
                type: 'candidate-pair',
                selected: true,
                localCandidateId: 'lc2',
                remoteCandidateId: 'rc2',
                currentRoundTripTime: 0.042,
            },
        ],
        ['lc2', {type: 'local-candidate', candidateType: 'relay'}],
        ['rc2', {type: 'remote-candidate', candidateType: 'host'}],
        ['codec2', {type: 'codec', mimeType: 'video/VP8'}],
        [
            'in2',
            {
                type: 'inbound-rtp',
                kind: 'video',
                codecId: 'codec2',
                timestamp: 2000,
                framesDecoded: 100,
                totalDecodeTime: 0.2,
                bytesReceived: 1_062_500,
            },
        ],
    ])
    const relay = summarizeTelemetry(relayStats, prevInbound, 1280, 800)
    assert.equal(relay.routeKind, 'relay')
    assert.equal(relay.routeLabel, 'TURN 中继')
    assert.equal(relay.routeHealth, 'warn')
    assert.equal(relay.codecLabel, 'VP8')
    assert.equal(relay.rttText, '42ms')
    assert.equal(relay.rttHealth, 'warn')
    assert.equal(relay.fpsText, '静止')
    assert.equal(relay.bitrateText, '500 kbps')
})
