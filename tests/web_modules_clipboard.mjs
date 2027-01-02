import assert from 'node:assert/strict'
import {test} from 'node:test'

// Comes first, as the modules look for the page as soon as they are loaded.
import {createFakeClock} from './web_modules_support.mjs'
// The clipboard exchange that nobody asks for, between a page and a host played by the test.
import {createTransferProtocol} from '../web/transfer_protocol.js'

const picture = bytes => new Blob([new Uint8Array(bytes)], {type: 'image/png'})

function connect({tells = true, mayRead = true, mayWrite = true} = {}) {
    const clock = createFakeClock()
    const host = {text: '', received: [], commands: [], asked: [], hold: null, kept: false}
    const page = {here: null, shown: [], pastes: [], newer: 0, reads: 0, writes: 0}
    const say = message => tp.handleMessage(JSON.stringify(message))
    let incoming = null

    async function deliver(data) {
        const length = host.block || data.length
        for (let i = 0; i < data.length; i += length) {
            // A page reads what has come before more does.
            if (i && i % (length * 256) === 0) await new Promise(resolve => setImmediate(resolve))
            tp.handleMessage(data.slice(i, i + length).buffer)
        }
        say({type: 'end'})
    }

    function answer(payload) {
        if (typeof payload !== 'string') {
            incoming.parts.push(payload.slice())
            return
        }
        const message = JSON.parse(payload)
        host.commands.push(message.type)
        if (message.type === 'watch') say({type: tells ? 'watching' : 'error'})
        else if (message.type === 'pull' && host.fails) {
            host.fails()
        } else if (message.type === 'pull') {
            host.asked.push(message.unasked !== true)
            const size = new TextEncoder().encode(host.text).length
            say({type: 'send', kind: 'text', name: '', size, more: false})
        } else if (message.type === 'ready') {
            deliver(new TextEncoder().encode(host.text))
        } else if (message.type === 'send') {
            incoming = {kind: message.kind, parts: []}
            host.onSend?.()
            say({type: 'ready'})
        } else if (message.type === 'end') {
            host.received.push([incoming.kind, Buffer.concat(incoming.parts).toString()])
            say({type: 'saved', name: '', kept: host.kept})
        }
    }

    const tp = createTransferProtocol({
        channel: {
            isOpen: () => true,
            bufferedAmount: () => 0,
            send: payload => (host.hold ? host.hold.push(payload) : answer(payload)),
        },
        now: clock.now,
        schedule: clock.schedule,
        onProgress: text => page.shown.push(text),
        onNotice: text => page.shown.push(text),
        onRemoteCopied: has => (page.newer = has ? page.newer + 1 : 0),
        async peekClipboard() {
            page.reads++
            return mayRead ? page.here : null
        },
        async writeClipboard({text, blob}) {
            if (!mayWrite) throw new Error('NotAllowedError')
            page.writes++
            page.here = text === null ? {picture: blob} : {text}
        },
        saveBlob: () => page.shown.push('saved'),
        onClipboardFallback: () => page.shown.push('fallback'),
        startPaste: () => arrived => page.pastes.push(arrived),
    })
    return {
        host,
        page,
        tp,
        copyThere(text) {
            host.text = text
            say({type: 'changed', kind: 'text', size: new TextEncoder().encode(text).length})
        },
        say,
        answer,
        async settle() {
            for (let i = 0; i < 20; i++) await new Promise(resolve => setImmediate(resolve))
        },
    }
}

test('what is copied there is here without a word, and does not go back', async () => {
    const s = connect()
    await s.tp.watchClipboard()
    for (const text of ['first', 'zweites ½']) {
        s.copyThere(text)
        await s.settle()
        assert.deepEqual(s.page.here, {text})
    }
    // The same contents are left alone, with all the formats that their application offers.
    s.copyThere('zweites ½')
    await s.settle()
    assert.equal(s.page.writes, 2)
    s.tp.sendNewClipboard()
    await s.settle()
    assert.deepEqual([s.host.received, s.page.shown, s.page.newer], [[], [], 3])
})

test('what is copied here is there after the return, once', async () => {
    const s = connect()
    await s.tp.watchClipboard()
    s.page.here = {text: 'a\r\nb'}
    for (let i = 0; i < 2; i++) {
        s.tp.sendNewClipboard()
        await s.settle()
    }
    assert.deepEqual(s.host.received, [['text', 'a\nb']])
    await s.tp.paste({text: 'a\r\nb'})
    await s.tp.paste({text: 'c'})
    assert.deepEqual(s.host.received, [
        ['text', 'a\nb'],
        ['text', 'c'],
    ])
    assert.deepEqual([s.page.pastes, s.page.shown], [[true, true], []])

    for (const bytes of [[1, 2], [1, 2], [1, 3]]) {
        s.page.here = {picture: picture(bytes)}
        s.tp.sendNewClipboard()
        await s.settle()
    }
    assert.deepEqual(
        s.host.received.slice(2).map(([kind]) => kind),
        ['png', 'png']
    )
})

test('a command waits for an exchange that nobody asked for', async () => {
    const s = connect()
    await s.tp.watchClipboard()
    s.host.hold = []
    s.copyThere('slow')
    const pasted = s.tp.paste({text: 'mine'})
    await s.settle()
    const held = s.host.hold
    s.host.hold = null
    held.forEach(s.answer)
    await pasted
    assert.deepEqual([s.page.here, s.page.pastes], [{text: 'slow'}, [true]])
    assert.deepEqual([s.host.received, s.page.shown], [[['text', 'mine']], []])
})

test('contents on their way give way to a newer copy', async () => {
    const s = connect()
    await s.tp.watchClipboard()
    s.host.hold = []
    s.copyThere('slow')
    await s.settle()
    s.page.here = {text: 'newer'}
    const held = s.host.hold
    s.host.hold = null
    held.forEach(s.answer)
    await s.settle()
    assert.deepEqual(s.page.here, {text: 'newer'})
    s.tp.sendNewClipboard()
    await s.settle()
    assert.deepEqual(s.host.received, [['text', 'newer']])
})

test('a failure leaves no later news behind', async () => {
    const s = connect()
    await s.tp.watchClipboard()
    s.host.fails = () => {
        s.host.fails = null
        s.copyThere('second')
        s.say({type: 'error'})
    }
    s.copyThere('first')
    await s.settle()
    assert.deepEqual([s.page.here, s.page.shown], [{text: 'second'}, []])
})

test('files and secrets stay there, but are still newer than what is here', async () => {
    const s = connect()
    await s.tp.watchClipboard()
    s.page.here = {text: 'older'}
    s.tp.sendNewClipboard()
    await s.settle()
    for (const news of [{type: 'changed', kind: 'copy', size: 5}, {type: 'changed'}]) {
        s.say(news)
        await s.settle()
    }
    s.tp.sendNewClipboard()
    await s.settle()
    await s.tp.paste({text: 'older'})
    assert.deepEqual(s.host.commands, ['watch', 'send', 'end'])
    assert.deepEqual([s.page.newer, s.page.pastes, s.page.shown], [2, [true], []])
})

test('only what a clipboard can hold arrives, and the host knows that nobody asked', async () => {
    const s = connect()
    await s.tp.watchClipboard()
    s.host.block = 1
    for (const [text, arrives] of [['a'.repeat(5000), true], ['b'.repeat(1024 ** 2 + 1), false]]) {
        if (!arrives) s.host.block = 16 * 1024
        s.copyThere(text)
        for (let i = 0; i < 5; i++) await s.settle()
        assert.equal(s.page.here.text === text, arrives)
    }
    assert.deepEqual(s.host.asked, [false, false])
    assert.equal(s.host.commands.at(-1), 'error')
    s.host.text = 'asked'
    await s.tp.pullClipboard()
    assert.equal(s.host.asked.at(-1), true)
    assert.equal(s.page.here.text, 'asked')
})

test('older contents do not replace what was copied there while they set out', async () => {
    const s = connect()
    await s.tp.watchClipboard()
    s.page.here = {text: 'older'}
    s.host.onSend = () => {
        s.host.onSend = null
        s.say({type: 'changed'})
    }
    for (let i = 0; i < 2; i++) {
        s.tp.sendNewClipboard()
        await s.settle()
    }
    await s.tp.paste({text: 'older'})
    assert.deepEqual(s.host.received, [])

    // The same during a transfer that makes the news and the return wait for each other.
    s.page.here = {text: 'old'}
    s.host.onSend = () => {
        s.host.onSend = null
        s.tp.sendNewClipboard()
        s.say({type: 'changed'})
    }
    await s.tp.uploadFiles([new File(['12345'], 'file')], {refreshAfter: false})
    await s.settle()
    await s.tp.paste({text: 'old'})
    assert.deepEqual(s.host.received, [['file', '12345']])
})

test('contents that gave way there or are gone are sent with the next paste', async () => {
    const s = connect()
    await s.tp.watchClipboard()
    s.page.here = {text: 'mine'}
    s.host.kept = true
    s.tp.sendNewClipboard()
    await s.settle()
    s.host.kept = false
    await s.tp.paste({text: 'mine'})
    await s.tp.paste({text: 'mine'})
    assert.equal(s.host.received.length, 2)
    s.say({type: 'changed', empty: true})
    await s.settle()
    await s.tp.paste({text: 'mine'})
    assert.equal(s.host.received.length, 3)
})

test('what was cleared there only returns with a paste', async () => {
    const s = connect()
    await s.tp.watchClipboard()
    s.copyThere('password')
    await s.settle()
    s.say({type: 'changed', empty: true})
    await s.settle()
    s.tp.sendNewClipboard()
    await s.settle()
    assert.deepEqual([s.host.received, s.page.newer], [[], 0])
    await s.tp.paste({text: 'password'})
    assert.deepEqual(s.host.received, [['text', 'password']])

    // Copied again after something else, it is as new as anything.
    s.copyThere('theirs')
    await s.settle()
    for (const text of ['mine', 'theirs']) {
        s.page.here = {text}
        s.tp.sendNewClipboard()
        await s.settle()
        assert.deepEqual(s.host.received.at(-1), ['text', text])
    }
})

test('an older host and a browser that keeps its clipboard closed change nothing', async () => {
    const old = connect({tells: false})
    await old.tp.watchClipboard()
    old.page.here = {text: 'here'}
    old.tp.sendNewClipboard()
    await old.settle()
    await old.tp.paste({text: 'here'})
    await old.tp.paste({text: 'here'})
    assert.equal(old.host.received.length, 2)
    assert.equal(old.page.reads, 0)

    const closed = connect({mayRead: false, mayWrite: false})
    await closed.tp.watchClipboard()
    closed.copyThere('there')
    await closed.settle()
    closed.tp.sendNewClipboard()
    await closed.settle()
    assert.deepEqual([closed.page.here, closed.page.shown], [null, []])
    assert.deepEqual(closed.host.received, [])
})
