import {$} from './dom.js'

const SERVER_KEY = 'raydesk-server-key'
/** Every field that takes the key of the server. */
const KEY_FIELDS = ['server-key', 'call-key', 'own-key']

export const savedKey = () => localStorage.getItem(SERVER_KEY) || ''

/** Most servers need no key, so its fields wait in other forms until the server asks for it. */
export function revealKeys() {
    for (const id of KEY_FIELDS) $(id + '-field').hidden = false
}

function keep(serverKey) {
    localStorage.setItem(SERVER_KEY, serverKey)
    for (const id of KEY_FIELDS) $(id).value = serverKey
}

/** Submits a form that works without an account. The key is kept once the server took it. */
export function onSubmit({form, submit, key}, showError, send) {
    $(key).value = savedKey()
    $(form).addEventListener('input', () => showError(''))
    $(form).addEventListener('submit', async event => {
        event.preventDefault()
        showError('')
        $(submit).disabled = true
        try {
            const serverKey = $(key).value.trim()
            await send(serverKey, () => keep(serverKey))
        } catch (e) {
            showError(e.message)
            if (e.status === 403) {
                revealKeys()
                $(key).focus()
            }
        } finally {
            $(submit).disabled = false
        }
    })
}
