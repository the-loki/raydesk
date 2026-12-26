import {connect} from './session.js'
export const $ = id => document.getElementById(id)
let toastTimer
export function notice(message) {
    const toast = $('toast')
    toast.textContent = message
    toast.hidden = false
    clearTimeout(toastTimer)
    toastTimer = setTimeout(() => { toast.hidden = true }, 4000)
}

async function api(path, data, method = data ? 'POST' : 'GET') {
    const response = await fetch('/api/' + path, {
        method, headers: { 'Content-Type': 'application/json' },
        body: data ? JSON.stringify(data) : undefined,
    })
    if (response.status === 204) return
    const result = await response.json().catch(() => ({}))
    if (!response.ok) {
        if (response.status === 401 && path === 'me') return null
        throw new Error(response.status === 401 ? '用户名或密码不正确' : result.error || '请求失败，请重试')
    }
    return result
}

function action(element, fn) {
    $(element).addEventListener('click', async event => {
        const button = event.currentTarget
        button.disabled = true
        try { await fn() } catch (e) { notice(e.message) } finally { button.disabled = false }
    })
}

let registration = false
function authMode(signup) {
    registration = signup
    $('auth-title').textContent = signup ? '创建 Raydesk 账号' : '登录 Raydesk'
    $('auth-subtitle').textContent = signup ? '创建账号后即可添加自己的设备' : '使用你的账号访问已配对的设备'
    $('signup-label').hidden = !signup
    $('password').autocomplete = signup ? 'new-password' : 'current-password'
    $('password').minLength = signup ? 12 : 1
    $('password').placeholder = signup ? '至少 12 个字符' : '输入密码'
    $('submit').textContent = signup ? '创建账号' : '登录'
    $('switch-note').textContent = signup ? '已有账号？' : '还没有账号？'
    $('switch-auth').textContent = signup ? '返回登录' : '注册账号'
}

action('switch-auth', () => authMode(!registration))
$('auth').addEventListener('submit', async event => {
    event.preventDefault()
    $('submit').disabled = true
    try {
        await api(registration ? 'register' : 'login', {
            name: $('username').value.trim(), password: $('password').value,
            signupKey: registration ? $('signup').value : undefined,
        })
        $('auth').reset()
        authMode(false)
        await refresh()
    } catch (e) {
        notice(e.message)
    } finally {
        $('submit').disabled = false
    }
})
action('logout', async () => {
    await api('logout', {})
    location.reload()
})

let profile
function currentOrg() {
    return profile.orgs.find(org => String(org.id) === $('org').value)
}

async function refresh() {
    const next = await api('me')
    if (!$('session').hidden) return
    profile = next
    $('entry').hidden = !!profile
    $('desk').hidden = !profile
    if (!profile) return
    $('account').textContent = profile.name
    $('avatar').textContent = profile.name.slice(0, 1).toUpperCase()
    const selected = $('org').value
    $('org').replaceChildren(...profile.orgs.map(org => new Option(org.name, org.id)))
    if (profile.orgs.some(org => String(org.id) === selected)) $('org').value = selected
    showDevices()
}

function showDevices() {
    const org = currentOrg()
    $('pair').hidden = org.role !== 'owner'
    $('empty').hidden = org.devices.length !== 0
    $('devices').replaceChildren(...org.devices.map(device => {
        const item = document.createElement('article')
        item.className = 'machine' + (device.online ? ' online' : '')
        const picture = document.createElement('span')
        picture.className = 'monitor'
        const details = document.createElement('div')
        const title = document.createElement('h2')
        title.textContent = device.name
        const state = document.createElement('p')
        state.textContent = device.online ? '在线' : '离线'
        details.append(title,state)
        const button = document.createElement('button')
        button.textContent = '连接'
        button.className = 'primary'
        button.disabled = !device.online
        button.onclick = () => {
            $('desk').hidden = true
            connect(device, () => {
                $('desk').hidden = false
                refresh().catch(e => notice(e.message))
            }, notice)
        }
        item.append(picture,details,button)
        return item
    }))
}
$('org').addEventListener('change', showDevices)
action('pair', async () => {
    const {code} = await api('orgs/' + currentOrg().id + '/pairings', {})
    $('pair-code').value = code
    $('copy-code').textContent = '复制配对码'
    $('pairing').showModal()
})
$('pairing').addEventListener('close', () => { $('pair-code').value = '' })
action('copy-code', async () => {
    $('pair-code').select()
    try {
        await navigator.clipboard.writeText($('pair-code').value)
        $('copy-code').textContent = '已复制'
    } catch {
        $('copy-code').textContent = '请按 Ctrl+C 复制'
    }
})
for (const button of document.querySelectorAll('dialog .dismiss')) {
    button.addEventListener('click', () => button.closest('dialog').close())
}
refresh().catch(error => {
    $('entry').hidden = false
    notice(error.message)
})

setInterval(() => {
    if (profile && $('session').hidden && !document.hidden && !document.querySelector('dialog[open]')) {
        refresh().catch(e => notice(e.message))
    }
}, 2000)
