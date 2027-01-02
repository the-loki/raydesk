import assert from 'node:assert/strict'
import {test} from 'node:test'

// Comes first, as the modules look for the page as soon as they are loaded.
import './web_modules_support.mjs'
import {createGamepads} from '../web/session_gamepads.js'
import {EDGE_MARGIN, FAB_SIZE, clampFabPos, computeOverlayLayout} from '../web/session_layout.js'
import {createSessionOverlay} from '../web/session_overlay.js'
import {createPicture, originalArea} from '../web/session_picture.js'
import {summarizeTelemetry} from '../web/session_telemetry.js'

const WINDOW = {width: 1280, height: 800}

test('session overlay opens one popover at a time and closes them together with the menu', () => {
    const overlay = createSessionOverlay()
    assert.deepEqual(overlay.snapshot(), {
        menuOpen: false,
        popover: 'none',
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

    overlay.togglePopover('keys')
    overlay.toggleMenu()
    assert.equal(overlay.snapshot().menuOpen, false)
    assert.equal(overlay.snapshot().popover, 'none')

    // A clipboard the browser refuses to write is offered as text, wherever the user was.
    overlay.showClipboardText()
    assert.equal(overlay.snapshot().menuOpen, true)
    assert.equal(overlay.snapshot().popover, 'text')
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
    assert.deepEqual(place(), {x: 1242, y: 762})
    overlay.dragCancel()
    assert.equal(overlay.dragMove({x: 0, y: 0}), false)
    assert.equal(overlay.dragEnd({x: 0, y: 0}), false)
    assert.equal(overlay.snapshot().menuOpen, false, 'A cancelled drag is not a click')
    overlay.dragStart({x: 0, y: 0})
    overlay.dragEnd({x: 0, y: 0})
    assert.deepEqual(place(), {x: 1242, y: 762})
})

test('session overlay starts every session from the same state', () => {
    const last = createSessionOverlay()
    last.showClipboardText()
    last.togglePerf()
    last.dragStart({x: 0, y: 0})
    last.dragMove({x: 300, y: 300})
    last.keydown({ctrlKey: true, shiftKey: true, code: 'KeyM'})

    const overlay = createSessionOverlay()
    assert.deepEqual(overlay.snapshot(), {menuOpen: false, popover: 'none', perfVisible: false})
    assert.deepEqual(overlay.layout(WINDOW).fab, {x: 12, y: 12})
    assert.equal(overlay.dragMove({x: 600, y: 600}), false)
    assert.equal(overlay.keyup('KeyM'), false)
})

test('session layout clamps the logo and keeps menu and popovers inside the window', () => {
    assert.deepEqual(clampFabPos(820, 460, 1280, 800), {x: 820, y: 460})
    assert.deepEqual(clampFabPos(-40, -10, 1280, 800), {x: 8, y: 8})
    assert.deepEqual(clampFabPos(2000, 1500, 1280, 800), {x: 1242, y: 762})
    assert.deepEqual(clampFabPos(1242, 762, 800, 600), {x: 762, y: 562})

    const menuSize = {width: 220, height: 336}
    const popSize = {width: 288, height: 236}
    for (const viewport of [
        {width: 1280, height: 800},
        {width: 640, height: 480},
        {width: 390, height: 844},
        {width: 320, height: 568},
    ]) {
        for (const x of [-50, 14, 160, 620, 820, 5000]) {
            for (const y of [-50, 14, 400, 5000]) {
                const {fab, menu, popover} = computeOverlayLayout(
                    {x, y},
                    viewport,
                    menuSize,
                    popSize,
                    {top: 74, height: 28}
                )
                for (const [box, size] of [
                    [fab, {width: FAB_SIZE, height: FAB_SIZE}],
                    [menu, menuSize],
                    [popover, popSize],
                ]) {
                    assert.ok(
                        box.x >= EDGE_MARGIN && box.x + size.width <= viewport.width - EDGE_MARGIN
                    )
                    assert.ok(
                        box.y >= EDGE_MARGIN && box.y + size.height <= viewport.height - EDGE_MARGIN
                    )
                }
            }
        }
    }
})

test('session layout opens the menu beside the logo and a second level beside its row', () => {
    const menuSize = {width: 220, height: 336}
    const popSize = {width: 288, height: 120}
    const at = (x, y, viewport = WINDOW) =>
        computeOverlayLayout({x, y}, viewport, menuSize, popSize, {top: 74, height: 28})

    const left = at(12, 12)
    assert.deepEqual(left.menu, {x: 50, y: 12})
    assert.deepEqual(left.popover, {x: 278, y: 86})
    assert.equal(left.toastSide, 'right')

    const right = at(1242, 762)
    assert.equal(right.menu.x + menuSize.width, 1242 - 8)
    assert.equal(right.menu.y + menuSize.height, 800 - EDGE_MARGIN)
    assert.equal(right.popover.x + popSize.width, right.menu.x - 8)
    assert.equal(right.toastSide, 'left', 'The transfer toast makes room for the logo')

    // A phone has no room at either side of the menu, so the second level opens below its row.
    const phone = at(12, 12, {width: 390, height: 844})
    assert.deepEqual(phone.menu, {x: 50, y: 12})
    assert.deepEqual(phone.popover, {x: 50, y: 12 + 74 + 28})
})

test('session telemetry names route and values without inventing missing ones', () => {
    assert.deepEqual(summarizeTelemetry(null, null), {
        inbound: null,
        line: '正在连接',
        frameRate: '—',
        total: '—',
        network: '—',
        encode: '—',
        decode: '—',
        bitrate: '—',
        encoder: '—',
        decoder: '—',
        codec: '—',
        paces: {total: '', network: '', encode: '', decode: ''},
    })

    const before = {
        timestamp: 1000,
        framesDecoded: 100,
        totalDecodeTime: 0.2,
        totalProcessingDelay: 0.5,
        bytesReceived: 1_000_000,
    }
    const measured = (types, pair, inbound) =>
        new Map([
            ['t1', {type: 'transport', selectedCandidatePairId: 'cp1'}],
            ['cp1', {type: 'candidate-pair', localCandidateId: 'l', remoteCandidateId: 'r', ...pair}],
            ['l', {type: 'local-candidate', candidateType: types[0]}],
            ['r', {type: 'remote-candidate', candidateType: types[1]}],
            ['in', {type: 'inbound-rtp', kind: 'video', timestamp: 2000, ...inbound}],
        ])
    const {inbound, ...direct} = summarizeTelemetry(
        measured(['host', 'srflx'], {currentRoundTripTime: 0.012}, {
            framesDecoded: 160,
            totalDecodeTime: 0.23,
            totalProcessingDelay: 0.8,
            decoderImplementation: 'ExternalDecoder (VaapiVideoDecoder)',
            framesPerSecond: 60,
            bytesReceived: 2_850_000,
        }),
        before,
        REPORT
    )
    assert.equal(inbound.framesDecoded, 160)
    assert.deepEqual(direct, {
        line: '直连，延迟 12 毫秒',
        frameRate: '60FPS',
        // 11.2 on the host, 6 through the network, 5 from the first packet to the picture.
        total: '22ms',
        network: '12ms',
        encode: '8.7ms',
        decode: '0.5ms',
        bitrate: '14.8Mbps',
        encoder: 'VA-API',
        decoder: 'VaapiVideoDecoder',
        codec: 'H.264',
        paces: {total: 'good', network: 'good', encode: 'good', decode: 'good'},
    })

    const far = summarizeTelemetry(
        measured(['host', 'host'], {currentRoundTripTime: 0.085}, {
            framesDecoded: 160,
            totalDecodeTime: 0.8,
            totalProcessingDelay: 1.1,
        }),
        before,
        {...REPORT, encodeMs: 17.2}
    )
    assert.equal(far.total, '64ms')
    assert.deepEqual(
        far.paces,
        {total: 'fair', network: 'slow', encode: 'slow', decode: 'fair'},
        'Each delay is judged by what is usual for it'
    )

    const relay = summarizeTelemetry(
        measured(['relay', 'host'], {}, {
            framesDecoded: 100,
            totalDecodeTime: 0.2,
            bytesReceived: 1_062_500,
        }),
        before
    )
    assert.equal(relay.line, '中继', 'A delay that is not measured is not shown')
    assert.equal(relay.frameRate, '静止')
    assert.equal(relay.decode, '—')
    assert.equal(relay.total, '—')
    assert.equal(relay.encode, '—', 'Older hosts do not tell')
    assert.equal(relay.encoder, '—')
    assert.equal(relay.decoder, '浏览器', 'Some browsers do not name theirs')
    assert.equal(relay.bitrate, '500kbps')
})

function pictureWith(saved) {
    const store = new Map(saved ? [['raydesk-picture', JSON.stringify(saved)]] : [])
    const sent = []
    const storage = {getItem: key => store.get(key) ?? null, setItem: (key, text) => store.set(key, text)}
    const picture = createPicture({storage, send: text => sent.push(JSON.parse(text))})
    return {picture, sent, saved: () => JSON.parse(store.get('raydesk-picture'))}
}

const REPORT = {
    type: 'report',
    revision: 0,
    codec: 'H.264',
    encoder: 'VA-API',
    encodeMs: 8.74,
    delayMs: 11.2,
    fps: 60,
    mbps: 15,
    picture: [2560, 1440],
    screen: [2560, 1440],
    screens: [[2560, 1440], [1920, 1080]],
}

test('picture settings reach a host that has them and are remembered, except for its resolution', () => {
    const {picture, sent, saved} = pictureWith()
    picture.receive(JSON.stringify(REPORT))
    assert.deepEqual(sent, [], 'Nothing was chosen before')

    picture.set('fps', 30)
    picture.set('screen', [1920, 1080])
    const all = {type: 'video', fps: 30, mbps: null, lines: null, sound: false}
    assert.deepEqual(sent, [
        {...all, revision: 1, screen: null},
        {...all, revision: 2, screen: [1920, 1080]},
    ])
    assert.deepEqual(saved(), {fit: 'contain', mouse: 'auto', fps: 30, mbps: null, lines: null, sound: true})

    const next = pictureWith(saved())
    next.picture.receive(JSON.stringify(REPORT))
    assert.deepEqual(next.sent, [{...all, revision: 1, screen: null}])
    next.picture.receive(JSON.stringify({...REPORT, revision: 1}))
    assert.equal(next.sent.length, 1)
})

test('the sound is wanted unless it was switched off', () => {
    const loud = JSON.stringify({...REPORT, sound: true})
    const {picture, sent, saved} = pictureWith()
    picture.receive(loud)
    assert.deepEqual(sent.map(wish => wish.sound), [true])
    picture.set('sound', false)
    assert.deepEqual(sent.map(wish => wish.sound), [true, false])
    assert.deepEqual(picture.choices().sound, [[true, false], false])

    const next = pictureWith(saved())
    next.picture.receive(loud)
    assert.deepEqual(next.sent, [])

    const silent = pictureWith().picture
    silent.receive(JSON.stringify(REPORT))
    assert.equal(silent.choices().sound, undefined, 'The host cannot send any')
})

test('older hosts are asked for nothing and only the fit can be chosen', () => {
    const {picture, sent, saved} = pictureWith({fps: 30, fit: 'sideways'})
    assert.equal(picture.receive('17'), false)
    assert.equal(picture.receive('{"type":"other"}'), false)
    assert.deepEqual(Object.keys(picture.choices()), ['fit'])
    picture.set('fit', 'stretch')
    assert.deepEqual(sent, [])
    assert.equal(saved().fit, 'stretch')
})

test('the mouse is captured while the program there hides the pointer, always or never', () => {
    const {picture, sent, saved} = pictureWith({mouse: 'sideways'})
    const told = (fullMouse, pointerHidden) => {
        picture.receive(JSON.stringify({...REPORT, fullMouse, pointerHidden}))
        return picture.capturesMouse()
    }
    // An older host would not understand the movements.
    picture.set('mouse', 'captured')
    assert.equal(told(undefined, undefined), false)
    assert.equal(picture.choices().mouse, undefined)
    assert.equal(told(true, null), true)
    assert.deepEqual(picture.choices().mouse, [['auto', 'captured', 'free'], 'captured'])

    picture.set('mouse', 'auto')
    assert.deepEqual([null, false, true].map(hidden => told(true, hidden)), [false, false, true])
    picture.set('mouse', 'free')
    assert.equal(picture.capturesMouse(), false)
    assert.equal(saved().mouse, 'free')
    assert.deepEqual(sent, [], 'The host has no part in it')
})

test('a report that makes no sense is cut to what can be shown', () => {
    const {picture, sent} = pictureWith({fps: 30})
    for (const wrong of [{screen: undefined}, {screen: ['a', 1]}, {encodeMs: 'x'}, {fps: 1e9}]) {
        assert.equal(picture.receive(JSON.stringify({...REPORT, ...wrong})), true)
        assert.equal(picture.report(), null)
    }
    assert.deepEqual(sent, [])
    const long = {...REPORT, encoder: 'x'.repeat(5000), screens: Array(5000).fill([800, 600])}
    picture.receive(JSON.stringify(long))
    assert.equal(picture.report().encoder.length, 32)
    assert.equal(picture.choices().screen[0].length, 32)
})

test('the choices contain what the host uses and no picture larger than its screen', () => {
    const {picture} = pictureWith({lines: 1080})
    picture.receive(JSON.stringify({...REPORT, fps: 45}))
    assert.deepEqual(picture.choices().lines, [[null, 1080, 720], 1080])
    assert.deepEqual(picture.choices().fps, [[30, 45, 60, 120], 45])
    picture.receive(JSON.stringify({...REPORT, screen: [1280, 1024]}))
    assert.deepEqual(picture.choices().lines, [[null, 720], null])
})

test('a picture in its original size is centered, or follows the pointer when it is larger', () => {
    const stage = {width: 1000, height: 600}
    const at = (size, density, x, y) => originalArea(size, density, stage, {x, y})
    assert.deepEqual(at({width: 800, height: 400}, 1, 900, 10), {x: 100, y: 100, width: 800, height: 400})
    const large = {width: 2000, height: 1200}
    assert.deepEqual(at(large, 1, 0, 0), {x: 0, y: 0, width: 2000, height: 1200})
    assert.deepEqual(at(large, 1, 1000, 300), {x: -1000, y: -300, width: 2000, height: 1200})
    assert.deepEqual(at(large, 2, 700, 300), {x: 0, y: 0, width: 1000, height: 600})
})

// A gamepad as browsers show it, with the buttons that are pressed and how far each trigger is.
function padWith({index = 0, mapping = 'standard', pressed = [], axes = [0, 0, 0, 0], triggers = [0, 0]}) {
    const buttons = Array.from({length: 17}, (_, i) => {
        const value = i === 6 || i === 7 ? triggers[i - 6] : Number(pressed.includes(i))
        return {pressed: value > 0, value}
    })
    const played = []
    const vibrationActuator = {
        playEffect: async (kind, effect) => played.push([kind, effect]),
        reset: async () => played.push('reset'),
    }
    return {index, mapping, buttons, axes, vibrationActuator, played}
}

function gamepadsWith(taken = true) {
    const world = {pads: [null, null, null, null], isInFront: true, taken, time: 0, sent: [], refused: 0}
    const gamepads = createGamepads({
        gamepads: () => world.pads,
        isInFront: () => world.isInFront,
        isTaken: () => world.taken,
        send: text => world.sent.push(JSON.parse(text)),
        onRefused: () => world.refused++,
        now: () => world.time,
    })
    return {world, gamepads}
}

test('the host gets the state of all gamepads when it changes, and copies while there are any', () => {
    const {world, gamepads} = gamepadsWith()
    assert.equal(gamepads.look(), false)
    assert.deepEqual(world.sent, [])

    world.pads[1] = padWith({index: 1, pressed: [0, 6, 14, 16], axes: [-1, 0.5, 0, 1], triggers: [0.2, 1]})
    assert.equal(gamepads.look(), true)
    const pad = {buttons: 1 | (1 << 14) | (1 << 16), sticks: [-32767, 16384, 0, 32767], triggers: [51, 255]}
    assert.deepEqual(world.sent, [{type: 'gamepads', seq: 1, pads: [null, pad, null, null]}])
    for (world.time = 1; world.time < 560; world.time++) gamepads.look()
    assert.deepEqual(world.sent.map(state => state.seq), [1, 1, 1, 1])
    // Nobody may hear the first copies, as in a network that fails for a moment.
    for (; world.time < 60_000; world.time++) gamepads.look()
    world.sent.length = 0
    for (; world.time < 61_000; world.time++) gamepads.look()
    assert.deepEqual(world.sent.map(state => state.seq), [1, 1])

    world.pads[1] = null
    assert.equal(gamepads.look(), true, 'Copies are still to come')
    assert.deepEqual(world.sent.at(-1), {type: 'gamepads', seq: 2, pads: [null, null, null, null]})
    for (; world.time < 63_000; world.time++) gamepads.look()
    assert.equal(gamepads.look(), false)
})

test('gamepads rest while another window is in front', () => {
    const {world, gamepads} = gamepadsWith()
    world.pads[0] = padWith({pressed: [3], axes: [1, 0, 0, 0]})
    gamepads.look()
    world.isInFront = false
    gamepads.look()
    assert.deepEqual(world.sent.at(-1).pads[0], {buttons: 0, sticks: [0, 0, 0, 0], triggers: [0, 0]})
})

test('a host that cannot emulate gamepads gets nothing, and the user is told once', () => {
    const {world, gamepads} = gamepadsWith(null)
    world.pads[0] = padWith({pressed: [0]})
    gamepads.look()
    assert.equal(world.refused, 0, 'It has not answered yet')
    world.taken = false
    gamepads.look()
    gamepads.look()
    assert.equal(world.refused, 1)
    assert.deepEqual(world.sent, [])
})

test('a gamepad without the standard order of buttons is left out', () => {
    const {world, gamepads} = gamepadsWith()
    world.pads[0] = padWith({mapping: '', pressed: [0]})
    assert.equal(gamepads.look(), false)
    assert.deepEqual(world.sent, [])
})

test('programs there turn the motors of the gamepad they belong to', () => {
    const {world, gamepads} = gamepadsWith()
    const [first, second] = [padWith({}), padWith({index: 1})]
    world.pads = [first, second, null, null]
    gamepads.receive('{"type":"rumble","motors":[[0,0],[255,51],[0,0],[0,0]]}')
    assert.deepEqual(first.played, ['reset'])
    const effect = {duration: 1000, strongMagnitude: 1, weakMagnitude: 0.2}
    assert.deepEqual(second.played, [['dual-rumble', effect]])
    for (const wrong of ['{', '{"type":"rumble"}', '{"type":"rumble","motors":[["x",1]]}']) gamepads.receive(wrong)
    assert.equal(first.played.length, 1)
})
