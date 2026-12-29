const $ = id => document.getElementById(id)
const chunk = 16 * 1024
const maxBlob = 64 * 1024 ** 2

function pretty(bytes) {
    if (bytes < 1024) return bytes + ' B'
    if (bytes < 1024 ** 2) return (bytes / 1024).toFixed(1) + ' KiB'
    return (bytes / 1024 ** 2).toFixed(1) + ' MiB'
}

export function transfers(dc, on, notice, input, session, onCloseDrawer) {
    dc.binaryType = 'arraybuffer'
    dc.bufferedAmountLowThreshold = chunk
    let busy = false, wake, failed, listing
    const queue = []

    function stop(error) {
        failed = error
        wake?.()
    }

    session.addEventListener('abort', () => {
        queue.length = 0
        delete $('stage').dataset.drop
        stop(session.reason)
        dc.onbufferedamountlow?.()
        dc.onmessage = null
    }, {once: true})

    dc.onclose = () => stop(new Error('文件通道已关闭'))
    dc.onmessage = ({data}) => {
        if (!busy || queue.length >= 512 || (data.byteLength ?? data.length) > chunk) {
            stop(new Error('传输状态异常，请重新连接'))
            dc.close()
            return
        }
        queue.push(data)
        wake?.()
    }

    function signal(data) {
        session.throwIfAborted()
        dc.send(JSON.stringify(data))
    }

    async function receive() {
        if (!queue.length && !failed) {
            await new Promise(resolve => {
                const timeout = setTimeout(() => stop(new Error('文件传输超时')), 40000)
                wake = () => { clearTimeout(timeout); wake = null; resolve() }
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

    function progress(text, n, size) {
        if (session.aborted) return
        $('file-status').textContent = text
        $('progress').hidden = size === undefined
        if (size !== undefined) {
            $('progress').max = size || 1
            $('progress').value = n || 0
        }
    }

    async function run(task) {
        if (listing) await listing
        if (session.aborted) return
        if (busy) return notice('请等待当前传输完成')
        if (dc.readyState !== 'open') return notice('文件通道尚未就绪')
        busy = true
        try {
            await task()
        } catch (err) {
            if (session.aborted) return
            console.error('文件交换异常', err.message)
            if (err.name !== 'AbortError') {
                progress(err.message)
                notice(err.message)
            }
        } finally {
            busy = false
        }
    }

    async function send(blob, kind, name = '', more = false) {
        if (blob.size > 8 * 1024 ** 3) throw new Error('单个文件不能超过 8 GiB')
        const start = performance.now()
        signal({type: 'send', kind, name, size: blob.size, more})
        const ready = await expect('ready')
        // Browser bufferedAmount can reach zero before the peer receives any bytes.
        const paced = ready.sync && performance.now() - start >= 5
        const reader = blob.stream().getReader()
        const pending = []
        let sent = 0
        try {
            while (true) {
                const {value, done} = await reader.read()
                if (done) break
                for (let i = 0; i < value.length; i += chunk) {
                    if (dc.bufferedAmount > chunk) {
                        await new Promise((resolve, reject) => {
                            const timeout = setTimeout(() => reject(new Error('上传超时')), 25000)
                            dc.onbufferedamountlow = () => { clearTimeout(timeout); resolve() }
                        })
                    }
                    session.throwIfAborted()
                    const part = value.subarray(i, i + chunk)
                    dc.send(part)
                    sent += part.length
                    if (paced && sent < blob.size) {
                        signal({type: 'sync'})
                        pending.push(sent)
                    }
                    while (pending.length >= 3 || (sent === blob.size && pending.length)) {
                        if ((await expect('written')).bytes !== pending.shift()) throw new Error('接收进度不符')
                    }
                }
                progress('正在发送 ' + name, sent, blob.size)
            }
            signal({type: 'end'})
        } catch (e) {
            if (dc.readyState === 'open') signal({type: 'error'})
            throw e
        } finally {
            reader.releaseLock()
        }
        const {name: saved} = await expect('saved')
        progress(kind === 'file' ? '已发送 ' + saved : '已更新远端剪贴板')
    }

    async function download(file) {
        let writer
        if (file.size > maxBlob) {
            if (!window.showSaveFilePicker) throw new Error('大文件请使用桌面端，或支持直接保存的浏览器')
            const handle = await window.showSaveFilePicker({suggestedName: file.name})
            writer = await handle.createWritable()
        }
        try {
            signal({type: 'get', name: file.name})
            const offer = await expect('send')
            if (offer.kind !== 'file' || offer.name !== file.name || offer.size !== file.size) {
                signal({type: 'error'})
                throw new Error('文件已更改，请刷新列表')
            }
            const blob = await read(offer, writer)
            session.throwIfAborted()
            if (writer) await writer.close()
            else save(blob, file.name)
            signal({type: 'saved'})
            progress('已接收 ' + file.name)
        } catch (e) {
            if (writer) {
                if (!session.aborted && dc.readyState === 'open') signal({type: 'error'})
                await writer.abort().catch(() => {})
            }
            throw e
        }
    }

    async function read(offer, writer) {
        const {size, name} = offer
        if (!Number.isSafeInteger(size) || size < 0 || size > (writer ? 8 * 1024 ** 3 : maxBlob)) {
            signal({type: 'error'})
            throw new Error('大小超出限制，请使用桌面端')
        }
        signal({type: 'ready', flush: !!writer})
        let received = 0, written = 0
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
            if (!(block instanceof ArrayBuffer) || !block.byteLength || received + block.byteLength > size) {
                throw new Error('文件内容异常')
            }
            parts.push(block)
            received += block.byteLength
            // Older senders don't emit sync. Bound their pending data too.
            if (writer && received - written > 1024 * 1024) await flush()
            if (received % (256 * 1024) === 0) progress('正在接收 ' + name, received, size)
        }
        if (received !== size) throw new Error('文件不完整')
        if (writer && parts.length) await flush()
        return writer ? null : new Blob(parts, {type: offer.kind === 'png' ? 'image/png' : 'application/octet-stream'})
    }

    function save(blob, name) {
        session.throwIfAborted()
        const link = document.createElement('a')
        link.download = name
        link.href = URL.createObjectURL(blob)
        link.click()
        setTimeout(() => URL.revokeObjectURL(link.href), 30000)
    }

    async function list() {
        signal({type: 'list'})
        const files = []
        let batch
        do {
            batch = await expect('items')
            files.push(...batch.entries)
        } while (batch.more && files.length <= 1024)
        session.throwIfAborted()
        $('inbox').replaceChildren(...files.map(file => {
            const row = document.createElement('li')
            const meta = document.createElement('div')
            meta.className = 'inbox-item-meta'
            const name = document.createElement('span')
            name.className = 'inbox-item-name'
            name.textContent = file.name
            const size = document.createElement('small')
            size.className = 'inbox-item-size mono'
            size.textContent = pretty(file.size)
            meta.append(name, size)

            const button = document.createElement('button')
            button.type = 'button'
            button.className = 'btn btn-secondary btn-sm'
            button.textContent = '下载'
            button.setAttribute('aria-label', '下载 ' + file.name)
            button.onclick = () => run(() => download(file))
            row.append(meta, button)
            return row
        }))
        $('inbox-empty').hidden = !!files.length
    }

    function refresh() {
        if (busy || listing) return
        $('inbox-empty').hidden = true
        listing = run(list).finally(() => { listing = null })
    }

    function panel(files) {
        $('diagnostics-popover').hidden = true
        $('keys-popover').hidden = true
        $('telemetry-btn').setAttribute('aria-expanded', 'false')
        $('keys-btn').setAttribute('aria-expanded', 'false')
        $('session-hud').dataset.hudState = 'expanded'
        $('tools').hidden = false
        $('file-tools').hidden = !files
        $('clip-tools').hidden = files
        $('tab-files').setAttribute('aria-selected', String(files))
        $('tab-clip').setAttribute('aria-selected', String(!files))
        $('files').setAttribute('aria-expanded', String(files))
        $('clipboard').setAttribute('aria-expanded', String(!files))
        if (!busy) progress('')
    }

    async function sendClipboard() {
        if (!navigator.clipboard) throw new Error('需要 HTTPS，或使用下方文本框')
        const items = navigator.clipboard.read ? await navigator.clipboard.read() : []
        for (const type of ['image/png', 'text/plain']) {
            const item = items.find(value => value.types.includes(type))
            if (item) return send(await item.getType(type), type === 'image/png' ? 'png' : 'text')
        }
        const text = await navigator.clipboard.readText()
        if (!text) throw new Error('请在远程画面中按 Ctrl+V 粘贴文件')
        await send(new Blob([text]), 'text')
    }

    async function pull() {
        signal({type: 'pull'})
        for (let i = 0; i < 32; i++) {
            const offer = await expect('send')
            if (!['text', 'png', 'copy'].includes(offer.kind) || (offer.kind !== 'copy' && offer.more)) {
                signal({type: 'error'})
                throw new Error('无法识别远端剪贴板')
            }
            const data = await read(offer)
            signal({type: 'saved'})
            if (offer.kind === 'copy') {
                save(data, offer.name)
                progress('已下载 ' + offer.name)
            } else {
                const text = offer.kind === 'text' ? await data.text() : null
                session.throwIfAborted()
                try {
                    if (text !== null) await navigator.clipboard.writeText(text)
                    else await navigator.clipboard.write([new ClipboardItem({'image/png': data})])
                    progress('已复制到本机')
                } catch {
                    session.throwIfAborted()
                    if (text !== null) {
                        $('clip-text').value = text
                        $('clip-text').select()
                        progress('请按 Ctrl+C 复制选中的内容')
                    } else {
                        save(data, 'raydesk.png')
                        progress('浏览器未允许写入，图片已下载')
                    }
                }
            }
            if (!offer.more) return
        }
        throw new Error('文件数量超出限制')
    }

    on($('clipboard'), 'click', () => panel(false))
    on($('tab-clip'), 'click', () => panel(false))
    on($('send-clip'), 'click', () => run(sendClipboard))
    on($('pull-clip'), 'click', () => run(pull))
    on($('send-text'), 'click', () => run(async () => {
        await send(new Blob([$('clip-text').value]), 'text')
        if (!session.aborted) $('clip-text').value = ''
    }))

    let pasteId = 0
    const cancelPaste = () => { pasteId++ }
    for (const event of ['blur', 'keydown', 'pointerdown']) on($('screen'), event, cancelPaste)
    on(window, 'blur', cancelPaste)

    // Firefox can target the stage even when its video has keyboard focus.
    $('stage').addEventListener('paste', e => {
        if (document.activeElement !== $('screen') ||
            (e.target !== $('screen') && e.target !== e.currentTarget)) return
        const id = ++pasteId
        const files = [...e.clipboardData.files]
        const text = e.clipboardData.getData('text/plain')
        e.preventDefault()
        input({type: 'reset'})
        run(async () => {
            if (files.length === 1 && files[0].type === 'image/png' && files[0].name === 'image.png') {
                await send(files[0], 'png')
            } else if (files.length) {
                if (files.length > 32) throw new Error('一次最多复制 32 个文件')
                for (const [n, file] of files.entries()) await send(file, 'copy', file.name, n + 1 < files.length)
                if (!session.aborted) notice('已发送 ' + files.length + ' 个文件到远端剪贴板')
            } else if (text) await send(new Blob([text]), 'text')
            else throw new Error('剪贴板中没有可发送的内容')
            if (pasteId !== id || document.activeElement !== $('screen') || dc.readyState !== 'open') return
            for (const [code, down] of [['ControlLeft', true], ['KeyV', true], ['KeyV', false], ['ControlLeft', false]]) {
                input({type: 'key', code, down})
            }
        })
    }, {capture: true, signal: session})

    on($('files'), 'click', () => {
        panel(true)
        refresh()
    })
    on($('tab-files'), 'click', () => {
        panel(true)
        refresh()
    })
    on($('tools-close'), 'click', () => {
        $('tools').hidden = true
        $('files').setAttribute('aria-expanded', 'false')
        $('clipboard').setAttribute('aria-expanded', 'false')
        onCloseDrawer?.()
        $('screen').focus({preventScroll: true})
    })
    on($('reload-files'), 'click', refresh)
    on($('upload'), 'change', event => {
        const files = [...event.target.files]
        event.target.value = ''
        run(async () => {
            for (const file of files) await send(file, 'file', file.name)
            await list()
        })
    })

    let dragDepth = 0
    on($('stage'), 'dragenter', e => {
        e.preventDefault()
        dragDepth++
        $('stage').dataset.drop = 'active'
    })
    on($('stage'), 'dragover', e => {
        e.preventDefault()
        $('stage').dataset.drop = 'active'
    })
    on($('stage'), 'dragleave', () => {
        if (--dragDepth <= 0) {
            dragDepth = 0
            delete $('stage').dataset.drop
        }
    })
    on($('stage'), 'drop', e => {
        e.preventDefault()
        dragDepth = 0
        delete $('stage').dataset.drop
        const files = [...e.dataTransfer.files]
        if (!files.length) return
        panel(true)
        run(async () => {
            for (const file of files) await send(file, 'file', file.name)
            await list()
        })
    })
}
