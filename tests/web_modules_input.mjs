import assert from 'node:assert/strict'
import {test} from 'node:test'

// Comes first, as the modules look for the page as soon as they are loaded.
import {createFakeClock} from './web_modules_support.mjs'
import {createInputChannel, mapViewportPoint} from '../web/input_channel.js'

test('input channel maps letterbox coordinates, clamps active drags, and tracks chorded buttons', () => {
    const rect = {left: 0, top: 0, width: 1920, height: 1080}
    // 800x600 (4:3) scaled inside 1920x1080 leaves 240px horizontal letterbox margins (active x: 240..1680).
    assert.equal(mapViewportPoint({clientX: 100, clientY: 540}, rect, 800, 600, false), null)
    assert.deepEqual(mapViewportPoint({clientX: 240, clientY: 0}, rect, 800, 600, false), {x: 0, y: 0})
    assert.deepEqual(mapViewportPoint({clientX: 960, clientY: 540}, rect, 800, 600, false), {x: 32768, y: 32768})
    assert.deepEqual(mapViewportPoint({clientX: 50, clientY: 540}, rect, 800, 600, true), {x: 0, y: 32768})

    const clock = createFakeClock()
    const controls = []
    const pointers = []
    const channel = createInputChannel({
        sendControl: text => controls.push(JSON.parse(text)),
        sendPointer: text => pointers.push(JSON.parse(text)),
        now: clock.now,
        schedule: clock.schedule,
    })

    // Click and drag starting outside active desktop are ignored.
    assert.equal(
        channel.pointer('pointerdown', {clientX: 120, clientY: 540, buttons: 1}, rect, 800, 600).captured,
        false
    )
    channel.pointer('pointermove', {clientX: 960, clientY: 540, buttons: 1}, rect, 800, 600)
    assert.equal(controls.length, 0)

    // Chorded left + right click inside active desktop, then drag release clamped in letterbox margin.
    assert.equal(
        channel.pointer('pointerdown', {clientX: 960, clientY: 540, buttons: 1}, rect, 800, 600).captured,
        true
    )
    channel.pointer('pointermove', {clientX: 960, clientY: 540, buttons: 3}, rect, 800, 600)
    channel.pointer('pointermove', {clientX: 100, clientY: 540, buttons: 3}, rect, 800, 600)
    channel.pointer('pointerup', {clientX: 100, clientY: 540, buttons: 2}, rect, 800, 600)
    channel.pointer('pointerup', {clientX: 100, clientY: 540, buttons: 0}, rect, 800, 600)

    assert.deepEqual(
        controls.map(e => [e.type, e.button, e.down, e.x]),
        [
            ['button', 0, true, 32768],
            ['button', 2, true, 32768],
            ['button', 0, false, 0],
            ['button', 2, false, 0],
        ]
    )
    assert.equal(pointers.at(-1).x, 0)
    channel.close()
})

test('a captured mouse tells how far it has moved since the beginning, and clicks without a place', () => {
    const clock = createFakeClock()
    const controls = []
    const pointers = []
    const channel = createInputChannel({
        sendControl: text => controls.push(JSON.parse(text)),
        sendPointer: text => pointers.push(JSON.parse(text)),
        now: clock.now,
        schedule: clock.schedule,
    })
    channel.negotiate({orderedMotion: true, positionedWheel: true})
    const moved = (movementX, movementY, buttons = 0) =>
        channel.captured({movementX, movementY, buttons})

    moved(10.5, -3)
    assert.deepEqual(pointers.at(-1), {type: 'moveBy', x: 10, y: -3, seq: 1})
    moved(10.5, 0)
    assert.deepEqual(pointers.at(-1), {type: 'moveBy', x: 21, y: -3, seq: 2})
    moved(4, 0, 1)
    assert.deepEqual(controls, [{type: 'buttonBy', x: 25, y: -3, seq: 3, button: 0, down: true}])
    moved(0, 2, 1)
    assert.deepEqual(pointers.at(-1), {order: 1, input: {type: 'moveBy', x: 25, y: -1, seq: 4}})
    const sent = pointers.length
    moved(0.2, 0, 1)
    assert.equal(pointers.length, sent, 'Less than one step is kept for later')
    moved(0, 0, 0)
    assert.equal(controls.at(-1).down, false)

    // An older host would end the session over a button that it does not know.
    const count = controls.length
    moved(0, 0, 8)
    assert.equal(controls.length, count)
    moved(0, 0, 0)
    channel.useSideButtons(true)
    moved(0, 0, 8)
    moved(0, 0, 24)
    assert.deepEqual(controls.slice(count).map(e => [e.button, e.down]), [[3, true], [4, true]])
    moved(0, 0, 0)

    assert.equal(channel.wheel({deltaMode: 1, deltaX: 0, deltaY: 3}), true)
    assert.deepEqual(controls.at(-1), {type: 'wheel', dx: 0, dy: 1})
    channel.close()
})

test('input channel accumulates 3-mode wheel ticks and guards smart remote copy vs local paste', () => {
    const rect = {left: 0, top: 0, width: 800, height: 600}
    const clock = createFakeClock()
    const controls = []
    const channel = createInputChannel({
        sendControl: text => controls.push(JSON.parse(text)),
        sendPointer: () => {},
        now: clock.now,
        schedule: clock.schedule,
    })

    // Ten 8px pixel-mode events accumulate to 1 tick; switching to line mode resets fine remainder and emits 2 ticks for 6 lines.
    for (let i = 0; i < 9; i++) {
        assert.equal(channel.wheel({clientX: 400, clientY: 300, deltaMode: 0, deltaX: 0, deltaY: 8}, rect, 800, 600), false)
    }
    assert.equal(channel.wheel({clientX: 400, clientY: 300, deltaMode: 0, deltaX: 0, deltaY: 8}, rect, 800, 600), true)
    assert.equal(controls.at(-1).type, 'wheel')
    assert.equal(controls.at(-1).dy, 1)

    channel.negotiate({orderedMotion: true, positionedWheel: true, refreshVideo: false})
    assert.equal(channel.wheel({clientX: 400, clientY: 300, deltaMode: 1, deltaX: 0, deltaY: 6}, rect, 800, 600), true)
    assert.equal(controls.at(-1).type, 'wheelAt')
    assert.equal(controls.at(-1).dy, 2)

    assert.equal(channel.wheel({clientX: 400, clientY: 300, deltaMode: 2, deltaX: 0, deltaY: 0.25}, rect, 800, 600), true)
    assert.equal(controls.at(-1).dy, 2)

    // Local Ctrl+V initially bypasses remote key stream so browser paste uploads clipboard.
    assert.equal(
        channel.key('keydown', {code: 'KeyV', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, repeat: false}).handled,
        false
    )
    // After in-session Ctrl+C, Ctrl+V goes directly to remote desktop until focus reset.
    assert.equal(
        channel.key('keydown', {code: 'KeyC', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, repeat: false}).handled,
        true
    )
    assert.equal(
        channel.key('keydown', {code: 'KeyV', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, repeat: false}).handled,
        true
    )
    assert.equal(controls.at(-1).code, 'KeyV')

    channel.reset()
    assert.equal(controls.at(-1).type, 'reset')
    assert.equal(
        channel.key('keydown', {code: 'KeyV', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, repeat: false}).handled,
        false
    )
    // So does what was copied there in any other way.
    channel.remoteCopied()
    assert.equal(
        channel.key('keydown', {code: 'KeyV', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, repeat: false}).handled,
        true
    )
    // Unless nothing is left there.
    channel.remoteCopied(false)
    assert.equal(
        channel.key('keydown', {code: 'KeyV', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, repeat: false}).handled,
        false
    )
    channel.close()
})

const ctrl = {ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, repeat: false}
const plain = {...ctrl, ctrlKey: false}

/** An input channel with what it sent, as `+` for a pressed and `-` for a released key. */
function createTypist() {
    const clock = createFakeClock()
    const sent = []
    const channel = createInputChannel({
        sendControl: text => {
            const {type, code, down} = JSON.parse(text)
            sent.push(type === 'key' ? (down ? '+' : '-') + code : type)
        },
        sendPointer: () => {},
        isPointerOpen: () => false,
        now: clock.now,
        schedule: clock.schedule,
    })
    const press = (code, mods) => channel.key('keydown', {code, ...mods}).handled
    const release = (code, mods) => channel.key('keyup', {code, ...mods}).handled
    const take = () => sent.splice(0).join(' ')
    /** What the browser does with Ctrl+V: the key is left to it and a paste event follows. */
    const paste = (mods = ctrl) => {
        press('ControlLeft', ctrl)
        assert.equal(press('KeyV', mods), false)
        return channel.startPaste()
    }
    return {channel, clock, press, release, take, paste}
}

test('keys pressed after a paste follow it, and repeat it', () => {
    const {channel, clock, press, release, take, paste} = createTypist()
    const finish = paste()
    assert.equal(take(), '+ControlLeft reset')
    release('KeyV', ctrl)
    assert.equal(press('KeyV', ctrl), true)
    release('KeyV', ctrl)
    release('ControlLeft', plain)
    press('Enter', plain)
    release('Enter', plain)
    assert.equal(take(), '')
    // The application needs a moment to fetch what it pastes before it sees the next key.
    const shortcut = '+ControlLeft +KeyV -KeyV -ControlLeft'
    finish(true)
    assert.equal(take(), shortcut)
    clock.advance(150)
    assert.equal(take(), shortcut)
    press('KeyA', plain)
    assert.equal(take(), '')
    clock.advance(150)
    assert.equal(take(), '-ControlLeft +Enter -Enter +KeyA')
    press('KeyB', plain)
    assert.equal(take(), '+KeyB')

    // Once the contents are there, the next paste may be of something newer.
    paste()(true)
    paste()
    channel.close()
})

test('a modifier that is still held after a paste counts for the next key', () => {
    const {channel, clock, press, release, take, paste} = createTypist()
    paste()(true)
    clock.advance(150)
    take()
    press('KeyS', ctrl)
    release('KeyS', ctrl)
    release('ControlLeft', plain)
    assert.equal(take(), '+ControlLeft +KeyS -KeyS -ControlLeft')

    const finish = paste()
    take()
    press('KeyS', ctrl)
    finish(true)
    clock.advance(150)
    assert.equal(take(), '+ControlLeft +KeyV -KeyV -ControlLeft +ControlLeft +KeyS')
    channel.close()
})

test('keys wait only so long and then go without the paste', () => {
    const {channel, clock, press, release, take, paste} = createTypist()
    let finish = paste()
    release('ControlLeft', plain)
    press('KeyV', ctrl)
    press('Enter', plain)
    take()
    clock.advance(2000)
    assert.equal(take(), '+Enter')
    finish(true)
    assert.equal(take(), '')

    // Nobody typed during this one, so it still happens whenever it arrives.
    finish = paste()
    release('ControlLeft', plain)
    clock.advance(5000)
    take()
    assert.equal(press('KeyV', ctrl), true)
    finish(true)
    clock.advance(150)
    assert.equal(take(), '+ControlLeft +KeyV -KeyV -ControlLeft')

    finish = paste()
    release('ControlLeft', plain)
    clock.advance(5000)
    take()
    press('KeyA', plain)
    finish(true)
    assert.equal(take(), '+KeyA')
    channel.close()
})

test('a click, a lost focus and refused contents end a paste', () => {
    const rect = {left: 0, top: 0, width: 800, height: 600}
    const {channel, press, take, paste} = createTypist()
    let finish = paste()
    press('KeyA', plain)
    take()
    channel.pointer('pointerdown', {clientX: 400, clientY: 300, buttons: 1}, rect, 800, 600)
    finish(true)
    assert.equal(take(), '+KeyA button')

    finish = paste()
    press('KeyB', plain)
    take()
    channel.reset()
    finish(true)
    assert.equal(take(), 'reset')

    finish = paste()
    press('KeyC', plain)
    take()
    finish(false)
    assert.equal(take(), '+KeyC')
    channel.close()
})

test('a terminal is pasted into with Shift', () => {
    const {channel, press, take, paste} = createTypist()
    const shifted = {...ctrl, shiftKey: true}
    const finish = paste(shifted)
    take()
    finish(true)
    assert.equal(take(), '+ControlLeft +ShiftLeft +KeyV -KeyV -ShiftLeft -ControlLeft')
    press('KeyC', shifted)
    assert.equal(press('KeyV', shifted), true)
    channel.close()
})

test('input channel schedules slot-0 coalescing, orderedMotion barriers, adaptive retries, ACKs, and 12-attempt video stall probes', () => {
    const clock = createFakeClock()
    const controls = []
    const pointers = []
    let onVideoFrame = null
    let cancelledFrame = 0

    const channel = createInputChannel({
        sendControl: text => controls.push(JSON.parse(text)),
        sendPointer: text => pointers.push(JSON.parse(text)),
        now: clock.now,
        schedule: clock.schedule,
        requestVideoFrame: cb => {
            onVideoFrame = cb
            return () => {
                cancelledFrame++
                onVideoFrame = null
            }
        },
    })
    channel.negotiate({orderedMotion: true, positionedWheel: true, refreshVideo: true})

    // Slot 0 final cursor move sends immediately and retries at 20ms, +80ms (100ms), +450ms (550ms), then stops (4 total).
    channel.send({type: 'move', x: 50000, y: 20000, seq: 1})
    assert.equal(pointers.length, 1)
    clock.advance(20)
    assert.equal(pointers.length, 2)
    clock.advance(150)
    assert.equal(pointers.length, 3)
    // At age=100ms (>=90ms), video stall watch armed; a normal rendered video frame cancels the probe immediately.
    assert.equal(typeof onVideoFrame, 'function')
    onVideoFrame()
    assert.equal(onVideoFrame, null)
    cancelledFrame = 0
    clock.advance(450)
    assert.equal(pointers.length, 4)
    clock.advance(500)
    assert.equal(pointers.length, 4)

    // Ordered button action establishes afterPointer barrier on subsequent moves and retries at 4ms, +40ms, +40ms...
    pointers.length = 0
    channel.send({type: 'button', x: 10000, y: 10000, seq: 2, button: 0, down: true})
    assert.equal(controls.length, 1)
    const buttonOrder = 1
    channel.send({type: 'move', x: 20000, y: 10000, seq: 3})
    assert.deepEqual(pointers[0], {order: buttonOrder, input: {type: 'move', x: 20000, y: 10000, seq: 3}})
    // Clear slot 0 via a second ordered action? No, let's keep button (order 1) and clear slot 0 via reset? No:
    // Notice slot 0 move was scheduled at t+20; let's inspect button copies (order 1, type 'button') specifically!
    clock.advance(4)
    const copyAt4 = pointers.filter(p => p.order === 1 && p.input?.type === 'button')
    assert.equal(copyAt4.length, 1)
    assert.equal(onVideoFrame, null)

    clock.advance(40) // t+44ms
    clock.advance(40) // t+84ms
    assert.equal(onVideoFrame, null)

    clock.advance(40) // t+124ms -> age >= 90ms, arms video stall probe!
    assert.equal(typeof onVideoFrame, 'function')

    // Acknowledge order 1 -> button copies stop immediately!
    assert.equal(channel.acknowledge('1'), true)
    const buttonCopiesAfterAck = pointers.filter(p => p.order === 1 && p.input?.type === 'button').length
    clock.advance(300) // 3 x 100ms stall probes fire while video remains stalled
    assert.equal(
        pointers.filter(p => p.order === 1 && p.input?.type === 'button').length,
        buttonCopiesAfterAck,
        'Acknowledged input copy must never retransmit again'
    )
    assert.equal(pointers.filter(p => p.type === 'refresh').length, 3)

    // Advancing past remaining 9 probes caps total refresh requests at 12 and cancels video callback.
    clock.advance(1200)
    assert.equal(pointers.filter(p => p.type === 'refresh').length, 12)
    assert.equal(cancelledFrame, 1)

    // Backoff switches from 40ms to 90ms when >4 unacknowledged ordered actions are pending, and stops at 900ms.
    pointers.length = 0
    for (let i = 0; i < 5; i++) {
        channel.send({type: 'key', code: 'KeyA', down: i % 2 === 0})
    }
    clock.advance(4) // initial copies at +4ms for all 5 actions
    assert.equal(pointers.filter(p => p.input?.code === 'KeyA').length, 5)
    clock.advance(45) // at +49ms, 40ms would have fired, 90ms backoff has NOT fired yet!
    assert.equal(pointers.filter(p => p.input?.code === 'KeyA').length, 5)
    clock.advance(45) // at +94ms (+90ms after 4ms), second wave fires!
    assert.equal(pointers.filter(p => p.input?.code === 'KeyA').length, 10)

    // Advance past 900ms lifetime -> all pending retries expire cleanly.
    clock.advance(1500)
    assert.equal(clock.pendingCount(), 0)
})
