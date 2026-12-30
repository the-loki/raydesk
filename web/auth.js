import {$, action} from './dom.js'

export function mountAuth({workbench, refresh}) {
    function setAuthError(message = '') {
        const box = $('auth-error')
        box.textContent = message
        box.hidden = !message
    }

    let registration = false
    function authMode(signup) {
        registration = signup
        setAuthError('')
        $('auth-sub').textContent = signup ? '创建新账号' : '登录到工作空间'
        $('signup-label').hidden = !signup
        $('password').autocomplete = signup ? 'new-password' : 'current-password'
        $('password').minLength = signup ? 12 : 1
        $('submit').textContent = signup ? '创建账号' : '登录'
        $('switch-note').textContent = signup ? '已有账号？' : '还没有账号？'
        $('switch-auth').textContent = signup ? '返回登录' : '注册账号'
    }

    $('switch-auth').addEventListener('click', () => authMode(!registration))
    for (const id of ['username', 'password', 'signup']) {
        $(id).addEventListener('input', () => setAuthError(''))
    }

    $('auth').addEventListener('submit', async event => {
        event.preventDefault()
        setAuthError('')
        $('submit').disabled = true
        try {
            await workbench.authenticate({
                signup: registration,
                name: $('username').value,
                password: $('password').value,
                signupKey: $('signup').value,
            })
            $('auth').reset()
            authMode(false)
            await refresh()
        } catch (e) {
            setAuthError(e.message)
        } finally {
            $('submit').disabled = false
        }
    })

    action('logout', async () => {
        await workbench.logout()
        location.reload()
    })
}
