import {$} from './dom.js'
import {mountForm} from './forms.js'
import {t} from './i18n.js'

const SERVER_KEY = 'raydesk-server-key'
/** Every field that takes the key of the server. */
const KEY_FIELDS = ['server-key', 'call-key', 'own-key']

/** The server that this page belongs to, whether it lets this browser in, and its key. */
export function mountServer({request}) {
    const fillIn = serverKey => {
        for (const id of KEY_FIELDS) $(id).value = serverKey
    }

    function show(known) {
        $('app').dataset.server = known ? 'known' : 'locked'
        $('server-entry').textContent = known ? t('settings.server') : t('server.key_needed')
        $('server-state').textContent = known ? t('server.connected') : t('server.key_needed')
    }

    /**
     * Lets this browser in with the key in the field, by sending it along with `use` or alone. It is
     * kept once the server took it.
     */
    async function admit(field, use = serverKey => request('guest', {serverKey})) {
        const serverKey = $(field).value.trim()
        try {
            await use(serverKey || undefined)
        } catch (error) {
            if (error.status === 403) {
                show(false)
                // Most servers need no key, so its fields wait in other forms until one asks for it.
                for (const id of KEY_FIELDS) $(id + '-field').hidden = false
                error.field = field
            }
            throw error
        }
        localStorage.setItem(SERVER_KEY, serverKey)
        fillIn(serverKey)
        show(true)
    }

    show(true)
    fillIn(localStorage.getItem(SERVER_KEY) || '')
    $('server-host').textContent = location.host
    mountForm({form: 'server-form', submit: 'server-save', error: 'server-error'}).ask(() =>
        admit('own-key')
    )

    return {
        admit,
        /** Finds out whether the server wants a key that this browser does not have. */
        async check() {
            try {
                await admit('own-key')
            } catch (error) {
                if (error.status !== 403) throw error
            }
        },
    }
}
