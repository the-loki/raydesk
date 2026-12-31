import {$, element, icon} from './dom.js'
import {t} from './i18n.js'
import {CHUNK_BYTES, createTransferProtocol, prettyBytes} from './transfer_protocol.js'

export function transfers(dc, on, notice, input, session, overlay) {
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

    // The text of a clipboard that the browser does not open is moved by hand.
    function offerText(note, text) {
        overlay.showClipboardText()
        $('clip-note').textContent = note
        $('clip-text').value = text
        $('clip-text').select()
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
        onError: err => console.error(t('error.transfer.exchange'), err.message),
        onInbox(files) {
            $('inbox-count').textContent = files.length || ''
            $('inbox').replaceChildren(
                ...files.map(file => {
                    const row = element('button', '', 'menu-row')
                    row.type = 'button'
                    row.setAttribute('aria-label', t('session.download', {name: file.name}))
                    row.append(
                        element('span', file.name),
                        element('small', prettyBytes(file.size)),
                        icon('download')
                    )
                    row.onclick = () => protocol.download(file)
                    const item = element('li')
                    item.append(row)
                    return item
                })
            )
            $('inbox-empty').hidden = files.length > 0
            overlay.relayout()
        },
        async openWriter(file) {
            if (!window.showSaveFilePicker) {
                throw new Error(t('error.transfer.browser_save'))
            }
            const handle = await window.showSaveFilePicker({suggestedName: file.name})
            return handle.createWritable()
        },
        saveBlob,
        async readClipboard() {
            let items, text
            try {
                items = navigator.clipboard.read ? await navigator.clipboard.read() : []
                if (!items.length) text = await navigator.clipboard.readText()
            } catch {
                // Without HTTPS or the consent of the user, the clipboard stays closed.
                session.throwIfAborted()
                offerText(t('session.paste_text'), '')
                return null
            }
            for (const type of ['image/png', 'text/plain']) {
                const item = items.find(value => value.types.includes(type))
                if (item) {
                    return {
                        blob: await item.getType(type),
                        kind: type === 'image/png' ? 'png' : 'text',
                    }
                }
            }
            if (!text) throw new Error(t('error.clipboard.paste_files'))
            return {blob: new Blob([text]), kind: 'text'}
        },
        async writeClipboard({blob, text}) {
            if (text !== null) await navigator.clipboard.writeText(text)
            else await navigator.clipboard.write([new ClipboardItem({'image/png': blob})])
        },
        onClipboardFallback({text}) {
            offerText(t('transfer.copy_by_hand'), text)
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
        if (dc.readyState !== 'open' || protocol.isBusy() || protocol.isListing()) return
        $('inbox-empty').hidden = true
        protocol.refreshInbox()
    }

    on($('send-clip'), 'click', () => protocol.sendClipboard())
    on($('pull-clip'), 'click', () => protocol.pullClipboard())
    on($('send-text'), 'click', async () => {
        const ok = await protocol.sendText($('clip-text').value)
        if (ok && !session.aborted) overlay.closeMenu()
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

    return {refreshInbox: refresh}
}
