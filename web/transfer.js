import {CHUNK_BYTES, createTransferProtocol, prettyBytes} from './transfer_protocol.js'

const $ = id => document.getElementById(id)

export function transfers(dc, on, notice, input, session, onCloseDrawer) {
    dc.binaryType = 'arraybuffer'
    dc.bufferedAmountLowThreshold = CHUNK_BYTES

    function renderProgress(text, n, size) {
        if (session.aborted) return
        $('file-status').textContent = text
        $('progress').hidden = size === undefined
        if (size !== undefined) {
            $('progress').max = size || 1
            $('progress').value = n || 0
        }
    }

    function saveBlob(blob, name) {
        session.throwIfAborted()
        const link = document.createElement('a')
        link.download = name
        link.href = URL.createObjectURL(blob)
        link.click()
        setTimeout(() => URL.revokeObjectURL(link.href), 30000)
    }

    const protocol = createTransferProtocol({
        channel: {
            isOpen: () => dc.readyState === 'open',
            bufferedAmount: () => dc.bufferedAmount,
            waitBufferedLow(cb) {
                dc.onbufferedamountlow = cb
                return () => {
                    if (dc.onbufferedamountlow === cb) dc.onbufferedamountlow = null
                }
            },
            send: data => dc.send(data),
            close: () => dc.close(),
        },
        onProgress: renderProgress,
        onNotice: notice,
        onError: err => console.error('文件交换异常', err.message),
        onInbox(files) {
            $('inbox').replaceChildren(
                ...files.map(file => {
                    const row = document.createElement('li')
                    const meta = document.createElement('div')
                    meta.className = 'inbox-item-meta'
                    const name = document.createElement('span')
                    name.className = 'inbox-item-name'
                    name.textContent = file.name
                    const size = document.createElement('small')
                    size.className = 'inbox-item-size mono'
                    size.textContent = prettyBytes(file.size)
                    meta.append(name, size)

                    const button = document.createElement('button')
                    button.type = 'button'
                    button.className = 'btn btn-secondary btn-sm'
                    button.textContent = '下载'
                    button.setAttribute('aria-label', '下载 ' + file.name)
                    button.onclick = () => protocol.download(file)
                    row.append(meta, button)
                    return row
                })
            )
            $('inbox-empty').hidden = Boolean(files.length)
        },
        async openWriter(file) {
            if (!window.showSaveFilePicker) {
                throw new Error('大文件请使用桌面端，或支持直接保存的浏览器')
            }
            const handle = await window.showSaveFilePicker({suggestedName: file.name})
            return handle.createWritable()
        },
        saveBlob,
        async readClipboard() {
            if (!navigator.clipboard) throw new Error('需要 HTTPS，或使用下方文本框')
            const items = navigator.clipboard.read ? await navigator.clipboard.read() : []
            for (const type of ['image/png', 'text/plain']) {
                const item = items.find(value => value.types.includes(type))
                if (item) {
                    return {
                        blob: await item.getType(type),
                        kind: type === 'image/png' ? 'png' : 'text',
                    }
                }
            }
            const text = await navigator.clipboard.readText()
            if (!text) throw new Error('请在远程画面中按 Ctrl+V 粘贴文件')
            return {blob: new Blob([text]), kind: 'text'}
        },
        async writeClipboard({blob, text}) {
            if (text !== null) await navigator.clipboard.writeText(text)
            else await navigator.clipboard.write([new ClipboardItem({'image/png': blob})])
        },
        onClipboardFallback({text}) {
            $('clip-text').value = text
            $('clip-text').select()
        },
        sendInput: input,
        isPasteTargetFocused: () => document.activeElement === $('screen'),
    })

    session.addEventListener(
        'abort',
        () => {
            delete $('stage').dataset.drop
            protocol.abort(session.reason)
            dc.onbufferedamountlow?.()
            dc.onmessage = null
        },
        {once: true}
    )

    dc.onclose = () => protocol.handleClose()
    dc.onmessage = ({data}) => protocol.handleMessage(data)

    function refresh() {
        if (protocol.isBusy() || protocol.isListing()) return
        $('inbox-empty').hidden = true
        protocol.refreshInbox()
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
        if (!protocol.isBusy()) renderProgress('')
    }

    on($('clipboard'), 'click', () => panel(false))
    on($('tab-clip'), 'click', () => panel(false))
    on($('send-clip'), 'click', () => protocol.sendClipboard())
    on($('pull-clip'), 'click', () => protocol.pullClipboard())
    on($('send-text'), 'click', async () => {
        const ok = await protocol.sendText($('clip-text').value)
        if (ok && !session.aborted) $('clip-text').value = ''
    })

    const cancelPaste = () => protocol.cancelPaste()
    for (const event of ['blur', 'keydown', 'pointerdown']) on($('screen'), event, cancelPaste)
    on(window, 'blur', cancelPaste)

    // Firefox can target the stage even when its video has keyboard focus.
    $('stage').addEventListener(
        'paste',
        e => {
            if (
                document.activeElement !== $('screen') ||
                (e.target !== $('screen') && e.target !== e.currentTarget)
            ) {
                return
            }
            const files = [...e.clipboardData.files]
            const text = e.clipboardData.getData('text/plain')
            e.preventDefault()
            protocol.paste({files, text})
        },
        {capture: true, signal: session}
    )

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
        protocol.uploadFiles(files)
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
        protocol.uploadFiles(files)
    })
}
