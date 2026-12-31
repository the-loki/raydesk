import {$} from './dom.js'

const SERVER_KEY = 'raydesk-server-key'

/**
 * Submits a form that works without an account. Most servers need no key, so its field waits until
 * one asks for it. The key is kept once the server took it.
 */
export function onSubmit({form, submit, key}, showError, send) {
    $(key).value = localStorage.getItem(SERVER_KEY) || ''
    $(form).addEventListener('input', () => showError(''))
    $(form).addEventListener('submit', async event => {
        event.preventDefault()
        showError('')
        $(submit).disabled = true
        try {
            const serverKey = $(key).value.trim()
            await send(serverKey, () => localStorage.setItem(SERVER_KEY, serverKey))
        } catch (e) {
            showError(e.message)
            if (e.status === 403) {
                $(key + '-field').hidden = false
                $(key).focus()
            }
        } finally {
            $(submit).disabled = false
        }
    })
}
