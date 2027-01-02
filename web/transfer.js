import {$, element, icon, notice} from './dom.js'
import {t} from './i18n.js'
import {CHUNK_BYTES, createTransferProtocol, prettyBytes} from './transfer_protocol.js'

export function transfers(dc, on, inputChannel, session, overlay) {
    const view = $('session')
    dc.binaryType = 'arraybuffer'
    dc.bufferedAmountLowThreshold = CHUNK_BYTES

    let toastTimer = null
    let transferStartMs = 0
    let transferActive = false
    clear()

    /** Nothing of a session is left for the next one, nor what the browser kept from an earlier page. */
    function clear() {
        clearTimeout(toastTimer)
        view.dataset.toast = 'hidden'
        delete $('stage').dataset.drop
        for (const id of ['file-status', 'transfer-meta', 'inbox-count']) $(id).textContent = ''
        $('inbox').replaceChildren()
        $('inbox-empty').hidden = false
        $('progress').hidden = true
        $('clip-text').value = ''
        $('upload').value = ''
    }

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

    async function clipboardContent() {
        const items = navigator.clipboard.read ? await navigator.clipboard.read() : []
        const holder = type => items.find(item => item.types.includes(type))
        // Cells of a spreadsheet come with a picture of them, while a copied picture has no text.
        const source = holder('text/plain')
        let text = ''
        if (source) text = await (await source.getType('text/plain')).text()
        else if (!items.length) text = await navigator.clipboard.readText()
        if (text) return {text}
        const picture = holder('image/png')
        return picture ? {picture: await picture.getType('image/png')} : null
    }

    const hasFocus = () => document.hasFocus() && document.activeElement === $('screen')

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
            let content
            try {
                content = await clipboardContent()
            } catch {
                // Without HTTPS or the consent of the user, the clipboard stays closed.
                session.throwIfAborted()
                offerText(t('session.paste_text'), '')
                return null
            }
            if (!content) throw new Error(t('error.clipboard.paste_files'))
            return content
        },
        // Reads only where the browser does not ask the user about it.
        async peekClipboard() {
            try {
                const {state} = await navigator.permissions.query({name: 'clipboard-read'})
                return state === 'granted' ? await clipboardContent() : null
            } catch {
                return null
            }
        },
        async writeClipboard({blob, text}) {
            if (text !== null) await navigator.clipboard.writeText(text)
            else await navigator.clipboard.write([new ClipboardItem({'image/png': blob})])
        },
        onClipboardFallback({text}) {
            offerText(t('transfer.copy_by_hand'), text)
        },
        onRemoteCopied(has) {
            if (hasFocus() || !has) inputChannel.remoteCopied(has)
        },
        startPaste: inputChannel.startPaste,
    })

    session.addEventListener(
        'abort',
        () => {
            protocol.abort(session.reason)
            dc.onbufferedamountlow?.()
            dc.onmessage = null
            clear()
        },
        {once: true}
    )

    dc.onclose = () => protocol.handleClose()
    dc.onmessage = ({data}) => protocol.handleMessage(data)
    dc.onopen = () => protocol.watchClipboard()
    if (hasFocus()) protocol.sendNewClipboard()
    on($('screen'), 'focus', () => protocol.sendNewClipboard())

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
            const data = e.clipboardData
            const text = data.getData('text/plain')
            const isCells = text && data.getData('text/html')
            e.preventDefault()
            protocol.paste({files: isCells ? [] : data.files, text})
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
