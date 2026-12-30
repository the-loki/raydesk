export const CHUNK_BYTES = 16 * 1024
const MAX_BLOB_BYTES = 64 * 1024 ** 2
const MAX_FILE_BYTES = 8 * 1024 ** 3
const FLUSH_BYTES = 1024 * 1024
const MAX_CLIPBOARD_FILES = 32
const MAX_QUEUE_ITEMS = 512

function defaultSchedule(fn, delayMs) {
    const id = setTimeout(fn, delayMs)
    return () => clearTimeout(id)
}

function makeAbortError(reason) {
    if (reason instanceof Error) return reason
    const err = new Error('操作已取消')
    err.name = 'AbortError'
    return err
}

export function prettyBytes(bytes) {
    if (bytes < 1024) return bytes + ' B'
    if (bytes < 1024 ** 2) return (bytes / 1024).toFixed(1) + ' KiB'
    if (bytes < 1024 ** 3) return (bytes / 1024 ** 2).toFixed(1) + ' MiB'
    return (bytes / 1024 ** 3).toFixed(2) + ' GiB'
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
    onClipboardFallback = null,
    sendInput = () => {},
    isPasteTargetFocused = () => true,
}) {
    let busy = false
    let aborted = false
    let abortReason = null
    let wake = null
    let wakeBuffered = null
    let failed = null
    let listing = null
    let pasteId = 0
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
        if (aborted) return
        onProgress(text, sent, size)
    }

    async function waitForBuffer() {
        if ((channel.bufferedAmount?.() ?? 0) <= CHUNK_BYTES) return
        await new Promise((resolve, reject) => {
            let cancelSub = null
            const cancelTimer = schedule(() => {
                wakeBuffered = null
                cancelSub?.()
                reject(new Error('上传超时'))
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
                const cancelTimer = schedule(() => stop(new Error('文件传输超时')), 40000)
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
        if (message.type === 'error') throw new Error(message.message)
        return message
    }

    async function expect(type) {
        const msg = await receive()
        if (msg.type !== type) throw new Error('传输顺序异常')
        return msg
    }

    async function run(task, {isListing = false} = {}) {
        if (!isListing && listing) await listing
        if (aborted) return false
        if (busy) {
            onNotice('请等待当前传输完成')
            return false
        }
        if (!channel.isOpen()) {
            onNotice('文件通道尚未就绪')
            return false
        }
        busy = true
        try {
            await task()
            return true
        } catch (err) {
            if (aborted) return false
            onError(err)
            if (err?.name !== 'AbortError') {
                progress(err.message)
                onNotice(err.message)
            }
            return false
        } finally {
            busy = false
        }
    }

    async function sendImpl(blob, kind, name = '', more = false) {
        if (blob.size > MAX_FILE_BYTES) throw new Error('单个文件不能超过 8 GiB')
        const start = now()
        signal({type: 'send', kind, name, size: blob.size, more})
        const ready = await expect('ready')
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
                            throw new Error('接收进度不符')
                        }
                    }
                }
                progress('正在发送 ' + name, sent, blob.size)
            }
            signal({type: 'end'})
        } catch (e) {
            if (!aborted && channel.isOpen()) signal({type: 'error'})
            throw e
        } finally {
            reader.releaseLock()
        }
        const {name: saved} = await expect('saved')
        progress(kind === 'file' ? '已发送 ' + saved : '已更新远端剪贴板')
    }

    async function readOffer(offer, writer = null) {
        const {size, name} = offer
        if (
            !Number.isSafeInteger(size) ||
            size < 0 ||
            size > (writer ? MAX_FILE_BYTES : MAX_BLOB_BYTES)
        ) {
            signal({type: 'error'})
            throw new Error('大小超出限制，请使用桌面端')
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
                throw new Error('文件内容异常')
            }
            parts.push(block)
            received += block.byteLength
            // Bound pending buffered data even when peers do not emit sync checkpoints.
            if (writer && received - written > FLUSH_BYTES) await flush()
            if (received % (256 * 1024) === 0) progress('正在接收 ' + name, received, size)
        }
        if (received !== size) throw new Error('文件不完整')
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
            if (!openWriter) throw new Error('大文件请使用桌面端，或支持直接保存的浏览器')
            writer = await openWriter(file)
        }
        try {
            signal({type: 'get', name: file.name})
            const offer = await expect('send')
            if (offer.kind !== 'file' || offer.name !== file.name || offer.size !== file.size) {
                signal({type: 'error'})
                throw new Error('文件已更改，请刷新列表')
            }
            const blob = await readOffer(offer, writer)
            throwIfAborted()
            if (writer) await writer.close()
            else saveBlob(blob, file.name)
            signal({type: 'saved'})
            progress('已接收 ' + file.name)
        } catch (e) {
            if (writer) {
                if (!aborted && channel.isOpen()) signal({type: 'error'})
                await writer.abort().catch(() => {})
            }
            throw e
        }
    }

    async function pullImpl() {
        signal({type: 'pull'})
        for (let i = 0; ; i++) {
            const offer = await expect('send')
            if (i >= MAX_CLIPBOARD_FILES) {
                signal({type: 'error'})
                throw new Error('文件数量超出限制')
            }
            if (
                !['text', 'png', 'copy'].includes(offer.kind) ||
                (offer.kind !== 'copy' && offer.more)
            ) {
                signal({type: 'error'})
                throw new Error('无法识别远端剪贴板')
            }
            const data = await readOffer(offer)
            signal({type: 'saved'})
            if (offer.kind === 'copy') {
                throwIfAborted()
                saveBlob(data, offer.name)
                progress('已下载 ' + offer.name)
            } else {
                const text = offer.kind === 'text' ? await data.text() : null
                throwIfAborted()
                try {
                    if (!writeClipboard) throw new Error('clipboard unavailable')
                    await writeClipboard({kind: offer.kind, blob: data, text})
                    progress('已复制到本机')
                } catch {
                    throwIfAborted()
                    if (text !== null) {
                        onClipboardFallback?.({kind: 'text', blob: data, text})
                        progress('请按 Ctrl+C 复制选中的内容')
                    } else {
                        saveBlob(data, 'raydesk.png')
                        progress('浏览器未允许写入，图片已下载')
                    }
                }
            }
            if (!offer.more) return
        }
    }

    return {
        isBusy: () => busy,
        isListing: () => Boolean(listing),
        handleClose() {
            stop(new Error('文件通道已关闭'))
        },
        handleMessage(data) {
            const len = data?.byteLength ?? data?.length ?? 0
            if (!busy || queue.length >= MAX_QUEUE_ITEMS || len > CHUNK_BYTES) {
                stop(new Error('传输状态异常，请重新连接'))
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
            if (busy || listing) return null
            listing = run(listImpl, {isListing: true}).finally(() => {
                listing = null
            })
            return listing
        },
        sendClipboard() {
            return run(async () => {
                if (!readClipboard) throw new Error('需要 HTTPS，或使用下方文本框')
                const {blob, kind} = await readClipboard()
                await sendImpl(blob, kind)
            })
        },
        sendText(text) {
            return run(() => sendImpl(new Blob([text]), 'text'))
        },
        pullClipboard() {
            return run(pullImpl)
        },
        cancelPaste() {
            pasteId++
        },
        paste({files = [], text = ''} = {}) {
            const id = ++pasteId
            const list = [...files]
            sendInput({type: 'reset'})
            return run(async () => {
                if (
                    list.length === 1 &&
                    list[0].type === 'image/png' &&
                    list[0].name === 'image.png'
                ) {
                    await sendImpl(list[0], 'png')
                } else if (list.length) {
                    if (list.length > MAX_CLIPBOARD_FILES) {
                        throw new Error('一次最多复制 32 个文件')
                    }
                    for (const [n, file] of list.entries()) {
                        await sendImpl(file, 'copy', file.name, n + 1 < list.length)
                    }
                    if (!aborted) onNotice('已发送 ' + list.length + ' 个文件到远端剪贴板')
                } else if (text) {
                    await sendImpl(new Blob([text]), 'text')
                } else {
                    throw new Error('剪贴板中没有可发送的内容')
                }
                if (pasteId !== id || !isPasteTargetFocused() || !channel.isOpen()) return
                for (const [code, down] of [
                    ['ControlLeft', true],
                    ['KeyV', true],
                    ['KeyV', false],
                    ['ControlLeft', false],
                ]) {
                    sendInput({type: 'key', code, down})
                }
            })
        },
    }
}
