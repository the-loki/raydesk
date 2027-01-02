import {$, notice} from './dom.js'

/**
 * A form that sends what was filled in, once at a time, and says why that failed. The form of a
 * dialog asks one thing after the other. What comes back for a question that was left by then is
 * told outside of the dialog, which may already ask something else. An error can name the `field`
 * that has to be filled in.
 */
export function mountForm({form, submit, error, dialog}) {
    let asked

    function say(message) {
        $(error).textContent = message
    }

    $(form).addEventListener('input', () => say(''))
    $(form).addEventListener('submit', async event => {
        event.preventDefault()
        if ($(submit).disabled) return
        const send = asked
        const isAsked = () => asked === send && (!dialog || $(dialog).open)
        say('')
        $(submit).disabled = true
        try {
            await send(isAsked)
        } catch (e) {
            if (isAsked()) {
                say(e.message)
                if (e.field) $(e.field).focus()
            } else {
                notice(e.message)
            }
        } finally {
            if (asked === send) $(submit).disabled = false
        }
    })

    return {
        say,
        /** Has the form run a new `send` from now on. That learns whether it is still waited for. */
        ask(send) {
            asked = send
            say('')
            $(submit).disabled = false
            if (dialog && !$(dialog).open) $(dialog).showModal()
        },
    }
}
