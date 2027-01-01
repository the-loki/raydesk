import {t} from './i18n.js'

export const CHUNK_BYTES = 16 * 1024
const MAX_BLOB_BYTES = 64 * 1024 ** 2
const MAX_FILE_BYTES = 8 * 1024 ** 3
const FLUSH_BYTES = 1024 * 1024
const MAX_CLIPBOARD_FILES = 32
// What a clipboard takes, on any computer.
const CLIPBOARD_BYTES = {text: 1024 ** 2, png: 16 * 1024 ** 2}
const MAX_PARTS = 4096
const MAX_QUEUE_ITEMS = 512
// Less than this arrives at once, so nobody has to hear about it.
const QUIET_BYTES = 256 * 1024

function defaultSchedule(fn, delayMs) {
    const id = setTimeout(fn, delayMs)
    return () => clearTimeout(id)
}

function makeAbortError(reason) {
    if (reason instanceof Error) return reason
    const err = new Error(t('transfer.canceled'))
    err.name = 'AbortError'
    return err
}

export function prettyBytes(bytes) {
    if (bytes < 1024) return bytes + ' B'
    if (bytes < 1024 ** 2) return (bytes / 1024).toFixed(1) + ' KiB'
    if (bytes < 1024 ** 3) return (bytes / 1024 ** 2).toFixed(1) + ' MiB'
    return (bytes / 1024 ** 3).toFixed(2) + ' GiB'
}

// Windows ends lines with two characters, which other systems show.
function plain(text) {
    return text?.replaceAll('\r\n', '\n')
}

async function sameContent({text, picture}, other) {
    if (!picture) return plain(text) === plain(other?.text)
    if (picture.size !== other?.picture?.size) return false
    const [a, b] = await Promise.all(
        [picture, other.picture].map(async blob => new Uint8Array(await blob.arrayBuffer()))
    )
    return a.every((byte, i) => byte === b[i])
}

export function createTransferProtocol({
    channel,
    now = () => performance.now(),
    schedule = defaultSchedule,
    onProgress = () => {},
    onNotice = () => {},
    onInbox = () => {},
    onError = () => {},
    openWriter = null,
    saveBlob = () => {},
    readClipboard = null,
    writeClipboard = null,
    peekClipboard = async () => null,
    onRemoteCopied = () => {},
    onClipboardFallback = null,
    startPaste = () => () => {},
}) {
    let busy = false
    let aborted = false
    let abortReason = null
    let wake = null
    let wakeBuffered = null
    let failed = null
    let listing = null
    // The exchange that nobody asked for. Commands wait for it without a word.
    let unasked = null
    let quiet = false
    // Whether the host tells about its clipboard, and its last news that is not handled yet.
    let watched = false
    let news = null
    // Whether someone has come back, perhaps with something copied elsewhere.
    let returned = false
    // What the clipboard here had at the last look, and both clipboards after the last exchange.
    let here = null
    let seen = null
    // What came here from there at last.
    let brought = null
    // What the clipboard here had when contents set out that nobody asked for.
    let before = null
    const queue = []

    function throwIfAborted() {
        if (aborted) throw abortReason || makeAbortError()
    }

    function stop(error) {
        failed = error
        wake?.()
    }

    function signal(data) {
        throwIfAborted()
        channel.send(JSON.stringify(data))
    }

    function progress(text, sent, size) {
        if (aborted || quiet) return
        onProgress(text, sent, size)
    }

    async function waitForBuffer() {
        if ((channel.bufferedAmount?.() ?? 0) <= CHUNK_BYTES) return
        await new Promise((resolve, reject) => {
            let cancelSub = null
            const cancelTimer = schedule(() => {
                wakeBuffered = null
                cancelSub?.()
                reject(new Error(t('error.transfer.upload_timeout')))
            }, 25000)
            const done = () => {
                cancelTimer()
                wakeBuffered = null
                cancelSub?.()
                resolve()
            }
            wakeBuffered = done
            cancelSub = channel.waitBufferedLow ? channel.waitBufferedLow(done) : null
        })
    }

    async function receive() {
        if (!queue.length && !failed) {
            await new Promise(resolve => {
                const cancelTimer = schedule(
                    () => stop(new Error(t('error.transfer.timeout'))),
                    40000
                )
                wake = () => {
                    cancelTimer()
                    wake = null
                    resolve()
                }
            })
        }
        if (failed) throw failed
        const data = queue.shift()
        if (typeof data !== 'string') return data
        const message = JSON.parse(data)
        if (message.type === 'error') {
            // The other side may speak another language, so its own words are not shown.
            throw new Error(t('error.transfer.failed_hint'))
        }
        return message
    }

    async function expect(type) {
        const msg = await receive()
        if (msg.type !== type) throw new Error(t('error.transfer.order'))
        return msg
    }

    async function run(task, {isListing = false} = {}) {
        if (!isListing && listing) await listing
        while (unasked) await unasked
        if (aborted) return false
        if (busy) {
            onNotice(t('transfer.wait'))
            return false
        }
        if (!channel.isOpen()) {
            onNotice(t('transfer.not_ready'))
            return false
        }
        busy = true
        try {
            await task()
            return true
        } catch (err) {
            quiet = false
            if (aborted) return false
            onError(err)
            if (err?.name !== 'AbortError') progress(err.message)
            return false
        } finally {
            quiet = false
            busy = false
            catchUp()
        }
    }

    function runUnasked(task) {
        busy = true
        quiet = true
        unasked = task()
            .catch(() => {})
            .finally(() => {
                busy = false
                quiet = false
                unasked = null
                catchUp()
            })
        return unasked
    }

    // Exchanges what was copied on either side, as soon as nothing else runs.
    function catchUp() {
        if (busy || aborted || !watched || !(news || returned)) return
        runUnasked(async () => {
            while (news || returned) {
                if (news) {
                    const {kind, empty} = news
                    news = null
                    if (empty) {
                        seen = null
                        continue
                    }
                    // Even if it stays there, it is newer than what was here at the last look.
                    seen = here
                    before = await peekClipboard()
                    // So it is if someone came back before it was heard of.
                    if (returned) here = seen = before
                    returned = false
                    if (kind === 'text' || kind === 'png') await pullImpl()
                } else {
                    returned = false
                    const content = await peekClipboard()
                    // What came from there may have been cleared there on purpose.
                    if (content && (await sameContent(content, brought))) here = content
                    else if (content) await sendIfNew(content)
                }
            }
        })
    }

    function takeNews(data) {
        if (typeof data !== 'string' || !data.includes('changed')) return false
        const message = JSON.parse(data)
        if (message.type !== 'changed') return false
        news = message
        onRemoteCopied(!message.empty)
        catchUp()
        return true
    }

    async function sendImpl(blob, kind, name = '', more = false) {
        if (blob.size > MAX_FILE_BYTES) throw new Error(t('error.transfer.file_too_large'))
        const start = now()
        signal({type: 'send', kind, name, size: blob.size, more, unasked: Boolean(unasked)})
        const ready = await expect('ready')
        if (unasked && news) {
            signal({type: 'error'})
            throw new Error('something newer was copied there before these contents set out')
        }
        // Browser bufferedAmount can reach zero before the peer receives any bytes.
        const paced = Boolean(ready.sync) && now() - start >= 5
        const reader = blob.stream().getReader()
        const pending = []
        let sent = 0
        try {
            while (true) {
                const {value, done} = await reader.read()
                if (done) break
                for (let i = 0; i < value.length; i += CHUNK_BYTES) {
                    await waitForBuffer()
                    throwIfAborted()
                    const part = value.subarray(i, i + CHUNK_BYTES)
                    channel.send(part)
                    sent += part.length
                    if (paced && sent < blob.size) {
                        signal({type: 'sync'})
                        pending.push(sent)
                    }
                    while (pending.length >= 3 || (sent === blob.size && pending.length)) {
                        if ((await expect('written')).bytes !== pending.shift()) {
                            throw new Error(t('error.transfer.progress'))
                        }
                    }
                }
                progress(t('transfer.sending', {name}), sent, blob.size)
            }
            signal({type: 'end'})
        } catch (e) {
            if (!aborted && channel.isOpen()) signal({type: 'error'})
            throw e
        } finally {
            reader.releaseLock()
        }
        const {name: saved, kept} = await expect('saved')
        progress(
            kind === 'file' ? t('transfer.sent', {name: saved}) : t('transfer.clipboard_updated')
        )
        // Whether the clipboard there kept something newer instead.
        return kept === true
    }

    async function sendIfNew(content) {
        here = content
        if (!watched || !(await sameContent(content, seen))) await sendContent(content)
    }

    async function sendContent(content) {
        const {text, picture} = content
        const kept = picture
            ? await sendImpl(picture, 'png')
            : await sendImpl(new Blob([plain(text)]), 'text')
        here = content
        if (kept) return
        seen = content
        brought = null
    }

    async function readOffer(offer, writer = null) {
        const {size, name} = offer
        const limit = writer ? MAX_FILE_BYTES : (CLIPBOARD_BYTES[offer.kind] ?? MAX_BLOB_BYTES)
        if (!Number.isSafeInteger(size) || size < 0 || size > limit) {
            signal({type: 'error'})
            throw new Error(t('error.transfer.browser_too_large'))
        }
        signal({type: 'ready', flush: Boolean(writer)})
        let received = 0
        let written = 0
        const parts = []

        async function flush() {
            await writer.write(new Blob(parts))
            parts.length = 0
            written = received
        }

        for (;;) {
            const block = await receive()
            if (block.type === 'end') break
            if (writer && block.type === 'sync') {
                if (parts.length) await flush()
                signal({type: 'written', bytes: written})
                continue
            }
            if (
                !(block instanceof ArrayBuffer) ||
                !block.byteLength ||
                received + block.byteLength > size
            ) {
                throw new Error(t('error.transfer.content'))
            }
            parts.push(block)
            received += block.byteLength
            // Very small blocks would take far more memory than what they contain.
            if (parts.length === MAX_PARTS) parts.splice(0, MAX_PARTS, new Blob(parts))
            // Bound pending buffered data even when peers do not emit sync checkpoints.
            if (writer && received - written > FLUSH_BYTES) await flush()
            if (received % (256 * 1024) === 0)
                progress(t('transfer.receiving', {name}), received, size)
        }
        if (received !== size) throw new Error(t('error.transfer.file_incomplete'))
        if (writer && parts.length) await flush()
        return writer
            ? null
            : new Blob(parts, {
                  type: offer.kind === 'png' ? 'image/png' : 'application/octet-stream',
              })
    }

    async function listImpl() {
        signal({type: 'list'})
        const files = []
        let batch
        do {
            batch = await expect('items')
            files.push(...batch.entries)
        } while (batch.more && files.length <= 1024)
        throwIfAborted()
        onInbox(files)
        return files
    }

    async function downloadImpl(file) {
        let writer = null
        if (file.size > MAX_BLOB_BYTES) {
            if (!openWriter) throw new Error(t('error.transfer.browser_save'))
            writer = await openWriter(file)
        }
        try {
            signal({type: 'get', name: file.name})
            const offer = await expect('send')
            if (offer.kind !== 'file' || offer.name !== file.name || offer.size !== file.size) {
                signal({type: 'error'})
                throw new Error(t('error.transfer.file_changed'))
            }
            const blob = await readOffer(offer, writer)
            throwIfAborted()
            if (writer) await writer.close()
            else saveBlob(blob, file.name)
            signal({type: 'saved'})
            progress(t('transfer.received', {name: file.name}))
        } catch (e) {
            if (writer) {
                if (!aborted && channel.isOpen()) signal({type: 'error'})
                await writer.abort().catch(() => {})
            }
            throw e
        }
    }

    async function pullImpl() {
        signal({type: 'pull', unasked: quiet})
        for (let i = 0; ; i++) {
            const offer = await expect('send')
            if (i >= MAX_CLIPBOARD_FILES) {
                signal({type: 'error'})
                throw new Error(t('error.transfer.file_count'))
            }
            const isFile = offer.kind === 'copy' && !quiet
            if (
                !(isFile || offer.kind === 'text' || offer.kind === 'png') ||
                (!isFile && offer.more)
            ) {
                signal({type: 'error'})
                throw new Error(t('error.clipboard.unreadable'))
            }
            const data = await readOffer(offer)
            signal({type: 'saved'})
            if (isFile) {
                throwIfAborted()
                saveBlob(data, offer.name)
                progress(t('transfer.downloaded', {name: offer.name}))
            } else {
                const text = offer.kind === 'text' ? await data.text() : null
                const now = quiet && (await peekClipboard())
                // Something else was copied here in the meantime.
                if (now && !(await sameContent(now, before))) return
                // What is here already may come in more formats than those that arrive.
                if (now && (await sameContent(now, text === null ? {picture: data} : {text}))) {
                    here = seen = brought = now
                    return
                }
                throwIfAborted()
                try {
                    if (!writeClipboard) throw new Error('clipboard unavailable')
                    await writeClipboard({kind: offer.kind, blob: data, text})
                    // The browser may write a picture in its own way.
                    here = seen = brought = text === null ? await peekClipboard() : {text}
                    progress(t('transfer.copied_to_computer'))
                } catch {
                    throwIfAborted()
                    // Nobody waits for it, and the menu still brings it.
                    if (quiet) return
                    if (text !== null) {
                        onClipboardFallback?.({kind: 'text', blob: data, text})
                        progress(t('transfer.copy_by_hand'))
                    } else {
                        saveBlob(data, 'raydesk.png')
                        progress(t('transfer.picture_downloaded'))
                    }
                }
            }
            if (!offer.more) return
        }
    }

    return {
        isBusy: () => busy && !unasked,
        isListing: () => Boolean(listing),
        handleClose() {
            stop(new Error(t('error.transfer.channel_closed')))
        },
        handleMessage(data) {
            if (takeNews(data)) return
            const len = data?.byteLength ?? data?.length ?? 0
            if (!busy || queue.length >= MAX_QUEUE_ITEMS || len > CHUNK_BYTES) {
                stop(new Error(t('error.transfer.state')))
                channel.close?.()
                return
            }
            queue.push(data)
            wake?.()
        },
        abort(reason) {
            if (aborted) return
            aborted = true
            abortReason = makeAbortError(reason)
            queue.length = 0
            stop(abortReason)
            wakeBuffered?.()
        },
        uploadFiles(files, {refreshAfter = true} = {}) {
            const items = [...files]
            return run(async () => {
                for (const file of items) await sendImpl(file, 'file', file.name)
                if (refreshAfter) await listImpl()
            })
        },
        download(file) {
            return run(() => downloadImpl(file))
        },
        refreshInbox() {
            if ((busy && !unasked) || listing) return null
            listing = run(listImpl, {isListing: true}).finally(() => {
                listing = null
            })
            return listing
        },
        sendClipboard() {
            return run(async () => {
                // Null when the browser keeps the clipboard closed and the user was offered a way out.
                const content = await readClipboard()
                if (content) await sendContent(content)
            })
        },
        sendText(text) {
            return run(() => sendContent({text}))
        },
        /** Has the host tell about its clipboard from now on. Older ones refuse. */
        async watchClipboard() {
            await runUnasked(async () => {
                signal({type: 'watch'})
                await expect('watching')
                watched = true
            })
        },
        /** Sends what was copied here since the last exchange, without asking or telling anyone. */
        sendNewClipboard() {
            returned = true
            catchUp()
        },
        pullClipboard() {
            return run(pullImpl)
        },
        async paste({files = [], text = ''} = {}) {
            const finish = startPaste()
            const list = [...files]
            const [first] = list
            const isPicture =
                list.length === 1 && first.type === 'image/png' && first.name === 'image.png'
            const sent = await run(async () => {
                if (isPicture || (text && !list.length)) {
                    const content = isPicture ? {picture: first} : {text}
                    quiet = (isPicture ? first.size : text.length) <= QUIET_BYTES
                    await sendIfNew(content)
                } else if (list.length) {
                    if (list.length > MAX_CLIPBOARD_FILES) {
                        throw new Error(t('error.clipboard.file_count'))
                    }
                    for (const [n, file] of list.entries()) {
                        await sendImpl(file, 'copy', file.name, n + 1 < list.length)
                    }
                    if (!aborted) progress(t('transfer.files_sent', {count: list.length}))
                } else {
                    throw new Error(t('error.clipboard.nothing_to_send'))
                }
            })
            finish(sent && channel.isOpen())
        },
    }
}
