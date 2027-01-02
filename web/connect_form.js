import {groupDigits} from './address.js'
import {$, notice} from './dom.js'
import {mountForm} from './forms.js'
import {t} from './i18n.js'
import {parseInvitation} from './invitation.js'

/**
 * The address bar, which takes the number or the name of a computer, and the question for its
 * password. Connecting by number works without an account.
 */
export function mountConnectForm({workbench, server, lookUp, call, onTyped}) {
    const address = $('dial-number')
    const password = $('call-password')
    const dialog = $('call')
    const question = mountForm({
        form: 'call-form',
        submit: 'call-submit',
        error: 'call-error',
        dialog: 'call',
    })

    function ask(device) {
        $('call-title').textContent = t('devices.connect_named', {name: device.name})
        password.value = ''
        question.ask(async isAsked => {
            const secret = password.value.trim()
            if (!secret) {
                throw Object.assign(new Error(t('access.missing')), {field: 'call-password'})
            }
            if (!workbench.snapshot().account) {
                await server.admit('call-key')
                if (!isAsked()) return
            }
            dialog.close()
            call(device, secret)
        })
        password.focus()
    }

    /** Fills in what someone sent. Connecting stays the decision of whoever reads it. */
    function accept(invitation) {
        if (invitation.server && invitation.server !== location.host) {
            return notice(t('home.other_server', {server: invitation.server}))
        }
        address.value = groupDigits(invitation.number)
        onTyped()
        ask(lookUp(address.value).device)
        password.value = invitation.password
        $('call-submit').focus()
    }

    address.addEventListener('input', () => {
        const invitation = parseInvitation(address.value)
        if (invitation) accept(invitation)
        else onTyped()
    })

    $('dial').onsubmit = event => {
        event.preventDefault()
        const {device} = lookUp(address.value)
        if (device) start(device)
        else notice(t('home.dial_missing'))
    }

    $('call-cancel').onclick = () => dialog.close()
    // The event comes late enough for the next question to be open by then.
    dialog.onclose = () => {
        if (!dialog.open) password.value = ''
    }

    /** Computers of the account open at once, others ask for their password first. */
    function start(device) {
        if (device.busy) notice(t('devices.busy_notice'))
        else if (device.own) call(device)
        else ask(device)
    }

    return {
        accept,
        start,
        /** Asks again after a computer did not take a password. */
        refused(device, message) {
            ask(device)
            question.say(message)
        },
        typed: () => address.value,
        focus: () => address.focus(),
        clear() {
            address.value = ''
        },
    }
}
