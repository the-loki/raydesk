import {CHUNK_BYTES, createTransferProtocol, prettyBytes} from './transfer_protocol.js'

const $ = id => document.getElementById(id)
const SVG_NS = 'http://www.w3.org/2000/svg'

function svgIcon(name, sizeClass = 'icon-xs') {
    const svg = document.createElementNS(SVG_NS, 'svg')
    svg.setAttribute('class', `icon ${sizeClass}`.trim())
    svg.setAttribute('aria-hidden', 'true')
    const use = document.createElementNS(SVG_NS, 'use')
    use.setAttribute('href', '#i-' + name)
    svg.append(use)
    return svg
}

export function transfers(dc, on, notice, input, session, hooks = {}) {
    const view = $('session')
    dc.binaryType = 'arraybuffer'
    dc.bufferedAmountLowThreshold = CHUNK_BYTES

    let toastTimer = null
    let transferStartMs = 0
    let transferActive = false

    function hideToastLater() {
        clearTimeout(toastTimer)
        toastTimer = setTimeout(() => {
            if (!session.aborted && !transferActive) {
                view.dataset.toast = 'hidden'
            }
        }, 3500)
    }

    function renderProgress(text, n, size) {
        if (session.aborted) return
        clearTimeout(toastTimer)
        $('file-status').textContent = text
        const progressEl = $('progress')
        const metaEl = $('transfer-meta')

        if (!text) {
            transferActive = false
            transferStartMs = 0
            progressEl.hidden = true
            metaEl.textContent = ''
            view.dataset.toast = 'hidden'
            return
        }

        view.dataset.toast = 'visible'
        if (size !== undefined) {
            if (!transferActive) {
                transferActive = true
                transferStartMs = performance.now()
            }
            progressEl.hidden = false
            progressEl.max = size || 1
            progressEl.value = n || 0
            const pct = size > 0 ? Math.min(100, Math.round(((n || 0) / size) * 100)) : 100
            const elapsedSec = (performance.now() - transferStartMs) / 1000
            if (elapsedSec >= 0.25 && n > 0) {
                const rate = n / elapsedSec
                const rateText =
                    rate >= 1024 ** 2
                        ? (rate / 1024 ** 2).toFixed(1) + ' MB/s'
                        : Math.round(rate / 1024) + ' KB/s'
                metaEl.textContent = `${pct}% · ${rateText}`
            } else {
                metaEl.textContent = `${pct}%`
            }
        } else {
            transferActive = false
            transferStartMs = 0
            progressEl.hidden = true
            metaEl.textContent = ''
            hideToastLater()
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
            $('inbox-toggle-label').textContent = files.length
                ? `收件箱 (${files.length})`
                : '收件箱'
            $('inbox').replaceChildren(
                ...files.map(file => {
                    const row = document.createElement('li')
                    row.className = 'inbox-row'
                    const name = document.createElement('span')
                    name.className = 'inbox-file-name'
                    name.textContent = file.name
                    name.title = file.name
                    const size = document.createElement('span')
                    size.className = 'inbox-file-size mono'
                    size.textContent = prettyBytes(file.size)

                    const button = document.createElement('button')
                    button.type = 'button'
                    button.className = 'inbox-dl-btn'
                    button.setAttribute('aria-label', '下载 ' + file.name)
                    button.title = '下载 ' + file.name
                    button.append(svgIcon('download'))
                    button.onclick = () => protocol.download(file)
                    row.append(name, size, button)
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
            if (!navigator.clipboard) throw new Error('需要 HTTPS，或点击「手动」输入文本')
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
            hooks.openMenu?.()
            view.dataset.manualClip = 'open'
            $('toggle-manual-clip').setAttribute('aria-expanded', 'true')
            $('clip-text').value = text
            $('clip-text').select()
        },
        sendInput: input,
        isPasteTargetFocused: () => document.activeElement === $('screen'),
    })

    session.addEventListener(
        'abort',
        () => {
            clearTimeout(toastTimer)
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

    on($('send-clip'), 'click', () => protocol.sendClipboard())
    on($('pull-clip'), 'click', () => protocol.pullClipboard())
    on($('toggle-manual-clip'), 'click', () => {
        const opening = view.dataset.manualClip !== 'open'
        view.dataset.manualClip = opening ? 'open' : 'closed'
        $('toggle-manual-clip').setAttribute('aria-expanded', String(opening))
        if (opening) $('clip-text').focus()
    })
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
            protocol.paste({files, text}).then(ok => {
                if (ok && !session.aborted) hooks.pulsePaste?.()
            })
        },
        {capture: true, signal: session}
    )

    on($('inbox-toggle'), 'click', () => {
        const opening = view.dataset.inbox !== 'open'
        view.dataset.inbox = opening ? 'open' : 'closed'
        $('inbox-toggle').setAttribute('aria-expanded', String(opening))
        $('inbox-toggle').classList.toggle('is-active', opening)
        if (opening) refresh()
    })
    on($('reload-files'), 'click', refresh)
    on($('upload'), 'change', event => {
        const files = [...event.target.files]
        event.target.value = ''
        if (!files.length) return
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
        protocol.uploadFiles(files)
    })
}
