import {$} from './dom.js'
import {onSubmit} from './forms.js'
import {t} from './i18n.js'
import {parseInvitation} from './invitation.js'

export const groupDigits = number => String(number).replace(/\B(?=(\d{3})+$)/g, ' ')

/** Connects to a computer by its number and password. That works without an account. */
export function mountConnectForm({workbench, request, call}) {
    const number = $('dial-number')
    const password = $('dial-password')

    // A message takes the place of the title, so the fields stay where they are.
    function say(message, isError = false) {
        $('dial-message').textContent = message
        $('dial-message').classList.toggle('error', isError)
        $('dial-title').hidden = Boolean(message)
    }

    function accept(invitation) {
        if (invitation.server && invitation.server !== location.host) {
            return say(t('home.other_server', {server: invitation.server}), true)
        }
        say('')
        number.value = groupDigits(invitation.number)
        password.value = invitation.password
        $('dial-submit').focus()
    }

    function show(device, field) {
        number.value = groupDigits(device.id)
        $('dial').scrollIntoView({block: 'nearest'})
        field.focus()
        field.select()
    }

    number.addEventListener('input', event => {
        const invitation = parseInvitation(number.value)
        if (!invitation) return
        event.stopPropagation()
        accept(invitation)
    })

    onSubmit(
        {form: 'dial', submit: 'dial-submit', key: 'dial-key'},
        message => say(message, true),
        async (serverKey, keepKey) => {
            const digits = number.value.replace(/[\s-]/g, '')
            if (!/^\d+$/.test(digits)) {
                number.focus()
                throw new Error(t('home.dial_missing'))
            }
            const device = workbench.computer(Number(digits)) || {
                id: Number(digits),
                name: groupDigits(digits),
            }
            if (!password.value && !device.own) {
                password.focus()
                throw new Error(t('access.enter'))
            }
            if (!workbench.snapshot().account) {
                await request('guest', {serverKey: serverKey || undefined})
                keepKey()
            }
            call(device, password.value)
        }
    )

    return {
        accept,
        askPassword(device) {
            password.value = ''
            show(device, password)
            say(t('access.enter_named', {name: device.name}))
        },
        /** Tells why nothing came of a call, next to what has to be corrected. */
        fail(device, message, wrongPassword) {
            show(device, wrongPassword ? password : number)
            say(message, true)
        },
        focus: () => number.focus(),
        clear() {
            number.value = password.value = ''
            say('')
        },
    }
}
