import {$, action, button} from './dom.js'
import {onSubmit} from './forms.js'
import {languages, locale, switchLanguage, t} from './i18n.js'

/** Who is signed in, or the form to do that, and the language. */
export function mountAccount({workbench, refresh, showView}) {
    let registration = false

    function setMode(signup) {
        registration = signup
        showError('')
        const title = signup ? t('auth.create_account') : t('auth.sign_in')
        $('auth-title').textContent = title
        $('submit').textContent = title
        $('password').autocomplete = signup ? 'new-password' : 'current-password'
        $('password').minLength = signup ? 12 : 1
        $('password').placeholder = signup ? t('account.new_password_hint') : ''
        $('switch-note').textContent = signup ? t('auth.have_account') : t('auth.no_account')
        $('switch-auth').textContent = signup ? t('auth.back_to_sign_in') : t('auth.register')
    }

    function showError(message) {
        $('auth-error').textContent = message
    }

    setMode(false)
    $('switch-auth').onclick = () => {
        setMode(!registration)
        $('username').focus()
    }
    onSubmit(
        {form: 'auth', submit: 'submit', key: 'server-key'},
        showError,
        async (serverKey, keepKey) => {
            await workbench.authenticate({
                signup: registration,
                name: $('username').value,
                password: $('password').value,
                serverKey,
                remember: $('remember').checked,
            })
            keepKey()
            $('username').value = $('password').value = ''
            setMode(false)
            await refresh()
            showView('computers')
        }
    )

    action('logout', async () => {
        await workbench.logout()
        location.reload()
    })
    $('languages').append(
        ...languages.map(language => {
            const choice = button(language.name, 'segment', () => switchLanguage(language.locale))
            choice.lang = language.locale
            choice.setAttribute('aria-pressed', String(language.locale === locale))
            return choice
        })
    )

    return {
        render({account}) {
            const name = account?.name || ''
            $('account-name').textContent = name
            $('account').textContent = [...name.toUpperCase()][0] || ''
            $('account').setAttribute('aria-label', name)
            $('account').hidden = $('signed-in').hidden = !account
            $('open-sign-in').hidden = $('auth').hidden = Boolean(account)
        },
    }
}
