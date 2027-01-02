import {$} from './dom.js'
import {onSubmit, revealKeys, savedKey} from './forms.js'
import {t} from './i18n.js'

/** The server that this page belongs to, whether it lets this browser in, and its key. */
export function mountServer({request}) {
    function show(known) {
        $('app').dataset.server = known ? 'known' : 'locked'
        $('server-entry').textContent = known ? t('settings.server') : t('server.key_needed')
        $('server-state').textContent = known ? t('server.connected') : t('server.key_needed')
    }

    const ask = serverKey => request('guest', {serverKey: serverKey || undefined})

    show(true)
    $('server-host').textContent = location.host
    onSubmit(
        {form: 'server-form', submit: 'server-save', key: 'own-key'},
        message => {
            $('server-error').textContent = message
        },
        async (serverKey, keepKey) => {
            await ask(serverKey)
            keepKey()
            show(true)
        }
    )

    return {
        /** Finds out whether the server wants a key that this browser does not have. */
        async check() {
            try {
                await ask(savedKey())
                show(true)
            } catch (error) {
                if (error.status !== 403) throw error
                show(false)
                revealKeys()
            }
        },
        accepted: () => show(true),
    }
}
