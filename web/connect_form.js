import {$, notice} from './dom.js'
import {onSubmit} from './forms.js'
import {t} from './i18n.js'
import {parseInvitation} from './invitation.js'

export const groupDigits = number => String(number).replace(/\B(?=(\d{3})+$)/g, ' ')

/** What the text in the address bar looks for among the names, if it is not a number itself. */
export const namePart = text => (/^[\d\s-]*$/.test(text) ? '' : text.trim())

/**
 * The address bar, which takes the number or the name of a computer, and the question for its
 * password. Connecting by number works without an account.
 */
export function mountConnectForm({workbench, server, request, find, call, onTyped}) {
    const address = $('dial-number')
    const password = $('call-password')
    const dialog = $('call')
    let wanted

    function say(message) {
        $('call-error').textContent = message
    }

    function ask(device) {
        // An answer that comes late can tell this question from another one about the same computer.
        wanted = {...device}
        $('call-title').textContent = t('devices.connect_named', {name: device.name})
        password.value = ''
        say('')
        if (!dialog.open) dialog.showModal()
        password.focus()
    }

    const byNumber = number =>
        workbench.computer(number) || {id: number, name: groupDigits(number)}

    /** Fills in what someone sent. Connecting stays the decision of whoever reads it. */
    function accept(invitation) {
        if (invitation.server && invitation.server !== location.host) {
            return notice(t('home.other_server', {server: invitation.server}))
        }
        address.value = groupDigits(invitation.number)
        onTyped()
        ask(byNumber(invitation.number))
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
        const part = namePart(address.value)
        const named = part && find(part)
        const digits = address.value.replace(/[\s-]/g, '')
        if (named) start(named)
        else if (/^\d+$/.test(digits)) start(byNumber(Number(digits)))
        else notice(t('home.dial_missing'))
    }

    $('call-cancel').onclick = () => dialog.close()
    // The event comes late enough for the next question to be open by then.
    dialog.onclose = () => {
        if (!dialog.open) password.value = ''
    }
    onSubmit({form: 'call-form', submit: 'call-submit', key: 'call-key'}, say, async (serverKey, keepKey) => {
        const secret = password.value.trim()
        if (!secret) {
            password.focus()
            throw new Error(t('access.missing'))
        }
        const device = wanted
        if (!workbench.snapshot().account) {
            await request('guest', {serverKey: serverKey || undefined})
            keepKey()
            server.accepted()
            if (!dialog.open || wanted !== device) return
        }
        dialog.close()
        call(device, secret)
    })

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
            say(message)
        },
        typed: () => namePart(address.value),
        focus: () => address.focus(),
        clear() {
            address.value = ''
        },
    }
}
