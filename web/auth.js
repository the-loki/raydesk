import {$, action} from './dom.js'

const SERVER_KEY = 'raydesk-server-key'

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
        $('password').autocomplete = signup ? 'new-password' : 'current-password'
        $('password').minLength = signup ? 12 : 1
        $('submit').textContent = signup ? '创建账号' : '登录'
        $('switch-note').textContent = signup ? '已有账号？' : '还没有账号？'
        $('switch-auth').textContent = signup ? '返回登录' : '注册账号'
    }

    $('server-key').value = localStorage.getItem(SERVER_KEY) || ''
    $('switch-auth').addEventListener('click', () => authMode(!registration))
    for (const id of ['username', 'password', 'server-key']) {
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
                serverKey: $('server-key').value,
            })
            localStorage.setItem(SERVER_KEY, $('server-key').value.trim())
            $('username').value = $('password').value = ''
            authMode(false)
            await refresh()
        } catch (e) {
            setAuthError(e.message)
            // Most servers need no key, so the field waits until one asks for it.
            if (e.status === 403) {
                $('server-key-field').hidden = false
                $('server-key').focus()
            }
        } finally {
            $('submit').disabled = false
        }
    })

    action('logout', async () => {
        await workbench.logout()
        location.reload()
    })
}
