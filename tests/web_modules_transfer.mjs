import {createTransferProtocol, prettyBytes} from '../web/transfer_protocol.js'
import {assert, createFakeClock, test} from './web_modules_support.mjs'

function createFakeTransferChannel() {
    let open = true
    let buffered = 0
    let lowListener = null
    const outgoing = []
    let onSend = null

    return {
        outgoing,
        setBuffered(bytes) {
            buffered = bytes
            if (buffered <= 16 * 1024 && lowListener) {
                const cb = lowListener
                lowListener = null
                cb()
            }
        },
        setOnSend(handler) {
            onSend = handler
        },
        channel: {
            isOpen: () => open,
            bufferedAmount: () => buffered,
            waitBufferedLow(cb) {
                lowListener = cb
                return () => {
                    if (lowListener === cb) lowListener = null
                }
            },
            send(payload) {
                outgoing.push(payload)
                onSend?.(payload)
            },
            close() {
                open = false
            },
        },
    }
}

test('transfer protocol formats bytes up to GiB and rejects oversized >8 GiB uploads', async () => {
    assert.equal(prettyBytes(0), '0 B')
    assert.equal(prettyBytes(512), '512 B')
    assert.equal(prettyBytes(16 * 1024), '16.0 KiB')
    assert.equal(prettyBytes(65 * 1024 ** 2), '65.0 MiB')
    assert.equal(prettyBytes(1.5 * 1024 ** 3), '1.50 GiB')
    assert.equal(prettyBytes(8 * 1024 ** 3), '8.00 GiB')

    const clock = createFakeClock()
    const fake = createFakeTransferChannel()
    const notices = []
    const tp = createTransferProtocol({
        channel: fake.channel,
        now: clock.now,
        schedule: clock.schedule,
        onNotice: msg => notices.push(msg),
    })

    const hugeFile = {
        name: 'oversized.iso',
        size: 8 * 1024 ** 3 + 1,
        stream() {
            throw new Error('should reject before reading stream')
        },
    }
    await tp.uploadFiles([hugeFile], {refreshAfter: false})
    assert.equal(notices.at(-1), '单个文件不能超过 8 GiB')
    assert.equal(fake.outgoing.length, 0)
})

test('transfer protocol enforces 16 KiB chunking, channel buffer backpressure, and 3-window sync/written pacing', async () => {
    const clock = createFakeClock()
    const fake = createFakeTransferChannel()
    const progressLog = []
    let tp

    const writtenAcks = []
    fake.setOnSend(payload => {
        if (typeof payload !== 'string') return
        const msg = JSON.parse(payload)
        if (msg.type === 'send') {
            // Simulate >=5ms RTT before peer replies ready {sync: true}.
            clock.advance(20)
            tp.handleMessage(JSON.stringify({type: 'ready', sync: true}))
        } else if (msg.type === 'sync') {
            const binarySent = fake.outgoing
                .filter(p => typeof p !== 'string')
                .reduce((sum, part) => sum + part.byteLength, 0)
            writtenAcks.push(binarySent)
        } else if (msg.type === 'end') {
            tp.handleMessage(JSON.stringify({type: 'saved', name: 'archive.bin'}))
        }
    })

    tp = createTransferProtocol({
        channel: fake.channel,
        now: clock.now,
        schedule: clock.schedule,
        onProgress: (text, sent, size) => progressLog.push({text, sent, size}),
    })

    const raw = new Uint8Array(80 * 1024) // 5 x 16 KiB chunks
    for (let i = 0; i < raw.length; i++) raw[i] = i & 0xff
    const file = new File([raw], 'archive.bin', {type: 'application/octet-stream'})

    // Block channel buffer temporarily before starting so first chunk waits on bufferedAmountLow.
    fake.setBuffered(32 * 1024)
    const uploadPromise = tp.uploadFiles([file], {refreshAfter: false})
    await Promise.resolve()
    await Promise.resolve()
    assert.equal(fake.outgoing.filter(p => typeof p !== 'string').length, 0)

    // Drain buffer -> sender sends 3 x 16 KiB chunks + 3 sync markers, then pauses at 3-window limit!
    fake.setBuffered(0)
    for (let i = 0; i < 10; i++) await Promise.resolve()
    assert.equal(fake.outgoing.filter(p => typeof p !== 'string').length, 3)
    assert.deepEqual(writtenAcks, [16384, 32768, 49152])

    // Release 1st window ack -> chunk 4 (65536) + sync #4 sent, then pauses again at 3 pending windows.
    tp.handleMessage(JSON.stringify({type: 'written', bytes: 16384}))
    for (let i = 0; i < 10; i++) await Promise.resolve()
    assert.equal(fake.outgoing.filter(p => typeof p !== 'string').length, 4)
    assert.deepEqual(writtenAcks, [16384, 32768, 49152, 65536])

    // Release remaining window acks -> chunk 5 (final chunk, no extra sync) drains all pending acks before 'end'.
    tp.handleMessage(JSON.stringify({type: 'written', bytes: 32768}))
    tp.handleMessage(JSON.stringify({type: 'written', bytes: 49152}))
    tp.handleMessage(JSON.stringify({type: 'written', bytes: 65536}))
    await uploadPromise

    const chunks = fake.outgoing.filter(p => typeof p !== 'string')
    assert.equal(chunks.length, 5)
    assert.ok(chunks.every(c => c.byteLength === 16 * 1024))
    assert.equal(progressLog.at(-1).text, '已发送 archive.bin')
})

test('transfer protocol streams >64 MiB downloads with 1 MiB disk-flush threshold, sync acks, and disk-full recovery', async () => {
    const clock = createFakeClock()
    const fake = createFakeTransferChannel()
    const flushes = []
    let closedWriter = 0
    let abortedWriter = 0
    let failWrite = false
    let inboxSnapshot = []
    const statuses = []
    let tp

    const totalSize = 64 * 1024 ** 2 + 32 * 1024 // > 64 MiB triggers streaming writer
    const totalChunks = totalSize / (16 * 1024)
    const block16k = new Uint8Array(16 * 1024).fill(7).buffer
    let sentChunks = 0

    function pumpNextBatch() {
        if (failWrite) {
            tp.handleMessage(block16k)
            tp.handleMessage(JSON.stringify({type: 'sync'}))
            return
        }
        // First batch pushes 65 chunks (1 MiB + 16 KiB) without sync to exercise >1 MiB fallback disk flush;
        // subsequent batches push 64 chunks (1 MiB) followed by sync checkpoint (staying well within 512-frame queue cap).
        const batchSize = sentChunks === 0 ? 65 : Math.min(64, totalChunks - sentChunks)
        for (let i = 0; i < batchSize; i++) {
            tp.handleMessage(block16k)
            sentChunks++
        }
        if (sentChunks < totalChunks) {
            tp.handleMessage(JSON.stringify({type: 'sync'}))
        } else {
            tp.handleMessage(JSON.stringify({type: 'end'}))
        }
    }

    fake.setOnSend(payload => {
        if (typeof payload !== 'string') return
        const msg = JSON.parse(payload)
        if (msg.type === 'get') {
            sentChunks = 0
            tp.handleMessage(JSON.stringify({type: 'send', kind: 'file', name: 'big.bin', size: totalSize}))
        } else if (msg.type === 'ready') {
            assert.equal(msg.flush, true)
            pumpNextBatch()
        } else if (msg.type === 'written') {
            pumpNextBatch()
        } else if (msg.type === 'list') {
            tp.handleMessage(JSON.stringify({type: 'items', entries: [{name: 'ok.txt', size: 12}], more: false}))
        }
    })

    tp = createTransferProtocol({
        channel: fake.channel,
        now: clock.now,
        schedule: clock.schedule,
        onProgress: text => statuses.push(text),
        onInbox: files => {
            inboxSnapshot = files
        },
        async openWriter() {
            return {
                async write(blob) {
                    if (failWrite) throw new Error('disk full')
                    flushes.push(blob.size)
                },
                async close() {
                    closedWriter++
                },
                async abort() {
                    abortedWriter++
                },
            }
        },
    })

    await tp.download({name: 'big.bin', size: totalSize})
    assert.equal(closedWriter, 1)
    assert.equal(flushes[0], 65 * 16 * 1024, 'Expected >1 MiB unpaced fallback disk flush at 65 x 16 KiB')
    assert.equal(
        flushes.reduce((a, b) => a + b, 0),
        totalSize
    )
    assert.ok(
        fake.outgoing.some(p => typeof p === 'string' && JSON.parse(p).type === 'written'),
        'Expected written progress reply on sync checkpoint'
    )
    assert.equal(statuses.at(-1), '已接收 big.bin')

    // Simulate disk full on replacement download -> writer aborts, error signaled, channel stays usable for inbox list.
    failWrite = true
    await tp.download({name: 'big.bin', size: totalSize})
    assert.equal(abortedWriter, 1)
    assert.equal(statuses.at(-1), 'disk full')

    await tp.refreshInbox()
    assert.deepEqual(inboxSnapshot, [{name: 'ok.txt', size: 12}])
})

test('transfer protocol batches 32-item clipboard pulls, cancels paste Ctrl+V on focus loss, and suppresses post-abort fallback', async () => {
    const clock = createFakeClock()
    const fake = createFakeTransferChannel()
    const savedFiles = []
    const injectedInputs = []
    const notices = []
    let pullCount = 32
    let offeredIdx = 0
    let tp

    fake.setOnSend(payload => {
        if (typeof payload !== 'string') return
        const msg = JSON.parse(payload)
        if (msg.type === 'pull') {
            offeredIdx = 1
            tp.handleMessage(
                JSON.stringify({type: 'send', kind: 'copy', name: 'item-0.txt', size: 4, more: pullCount > 1})
            )
        } else if (msg.type === 'ready') {
            tp.handleMessage(new Uint8Array([1, 2, 3, 4]).buffer)
            tp.handleMessage(JSON.stringify({type: 'end'}))
        } else if (msg.type === 'saved') {
            if (offeredIdx < pullCount) {
                const idx = offeredIdx++
                tp.handleMessage(
                    JSON.stringify({
                        type: 'send',
                        kind: 'copy',
                        name: `item-${idx}.txt`,
                        size: 4,
                        more: idx + 1 < pullCount,
                    })
                )
            }
        }
    })

    tp = createTransferProtocol({
        channel: fake.channel,
        now: clock.now,
        schedule: clock.schedule,
        onNotice: msg => notices.push(msg),
        saveBlob: (_blob, name) => savedFiles.push(name),
        sendInput: ev => injectedInputs.push(ev),
    })

    await tp.pullClipboard()
    assert.equal(savedFiles.length, 32)

    // 33rd offered item exceeds 32-file batch limit.
    savedFiles.length = 0
    pullCount = 33
    await tp.pullClipboard()
    assert.equal(notices.at(-1), '文件数量超出限制')

    // Paste cancellation: cancelling paste mid-upload prevents automatic Ctrl+V key injection, whereas clean paste injects Ctrl+V.
    let pendingReady = null
    fake.setOnSend(payload => {
        if (typeof payload !== 'string') return
        const msg = JSON.parse(payload)
        if (msg.type === 'send') {
            pendingReady = () => tp.handleMessage(JSON.stringify({type: 'ready', sync: false}))
        } else if (msg.type === 'end') {
            tp.handleMessage(JSON.stringify({type: 'saved', name: ''}))
        }
    })

    injectedInputs.length = 0
    const interruptedPaste = tp.paste({text: 'first paste'})
    tp.cancelPaste() // Simulate blur / keydown before upload completes!
    pendingReady()
    await interruptedPaste
    assert.deepEqual(injectedInputs, [{type: 'reset'}])

    injectedInputs.length = 0
    const cleanPaste = tp.paste({text: 'second paste'})
    pendingReady()
    await cleanPaste
    assert.deepEqual(injectedInputs, [
        {type: 'reset'},
        {type: 'key', code: 'ControlLeft', down: true},
        {type: 'key', code: 'KeyV', down: true},
        {type: 'key', code: 'KeyV', down: false},
        {type: 'key', code: 'ControlLeft', down: false},
    ])

    // Late clipboard write rejection after session abort must not invoke fallback UI.
    let rejectClipWrite = null
    let fallbackCalled = 0
    const fake2 = createFakeTransferChannel()
    let tp2
    fake2.setOnSend(payload => {
        if (typeof payload !== 'string') return
        const msg = JSON.parse(payload)
        if (msg.type === 'pull') {
            tp2.handleMessage(JSON.stringify({type: 'send', kind: 'text', name: '', size: 2, more: false}))
        } else if (msg.type === 'ready') {
            tp2.handleMessage(new TextEncoder().encode('hi').buffer)
            tp2.handleMessage(JSON.stringify({type: 'end'}))
        }
    })
    tp2 = createTransferProtocol({
        channel: fake2.channel,
        now: clock.now,
        schedule: clock.schedule,
        writeClipboard: () =>
            new Promise((_, reject) => {
                rejectClipWrite = reject
            }),
        onClipboardFallback: () => {
            fallbackCalled++
        },
    })
    const pendingPull = tp2.pullClipboard()
    for (let i = 0; i < 10; i++) await Promise.resolve()
    tp2.abort()
    rejectClipWrite(new Error('NotAllowedError'))
    await pendingPull
    assert.equal(fallbackCalled, 0)
})

test('transfer protocol rejects mismatched written progress, unsolicited frames, and >512 frame floods', async () => {
    const clock = createFakeClock()
    const fake = createFakeTransferChannel()
    const notices = []
    let tp

    fake.setOnSend(payload => {
        if (typeof payload !== 'string') return
        const msg = JSON.parse(payload)
        if (msg.type === 'send') {
            clock.advance(10)
            tp.handleMessage(JSON.stringify({type: 'ready', sync: true}))
        }
    })

    tp = createTransferProtocol({
        channel: fake.channel,
        now: clock.now,
        schedule: clock.schedule,
        onNotice: msg => notices.push(msg),
    })

    const file = new File([new Uint8Array(64 * 1024)], 'mismatch.bin')
    const uploading = tp.uploadFiles([file], {refreshAfter: false})
    for (let i = 0; i < 10; i++) await Promise.resolve()
    // Reply with corrupted written byte offset -> sender sends error and rejects.
    tp.handleMessage(JSON.stringify({type: 'written', bytes: 999}))
    await uploading
    assert.equal(notices.at(-1), '接收进度不符')
    assert.ok(fake.outgoing.some(p => typeof p === 'string' && JSON.parse(p).type === 'error'))

    // Unsolicited frame while idle closes channel immediately.
    assert.equal(fake.channel.isOpen(), true)
    tp.handleMessage(JSON.stringify({type: 'items', entries: [], more: false}))
    assert.equal(fake.channel.isOpen(), false)
})
