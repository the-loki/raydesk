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
        throw new Error(response.status === 401 && path === 'login' ? '用户名或密码不正确' : result.error || '请求失败，请重试')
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
let team = false
let refreshNumber = 0
function currentOrg() {
    return profile.orgs.find(org => String(org.id) === $('org').value)
}

async function refresh(select) {
    const request = ++refreshNumber
    const next = await api('session') || null
    if (request !== refreshNumber || !$('session').hidden) return
    if (!select && profile !== undefined && JSON.stringify(next) === JSON.stringify(profile)) return
    profile = next
    $('entry').hidden = !!profile
    $('desk').hidden = !profile
    if (!profile) {
        document.querySelectorAll('dialog[open]').forEach(dialog => dialog.close())
        $('devices').replaceChildren()
        $('people').replaceChildren()
        team = false
        return
    }
    $('account').textContent = profile.name
    $('avatar').textContent = profile.name.slice(0, 1).toUpperCase()
    const selected = String(select || $('org').value)
    $('org').replaceChildren(...profile.orgs.map(org => new Option(org.name, org.id)))
    if (profile.orgs.some(org => String(org.id) === selected)) $('org').value = selected
    show(team)
}

function show(manage) {
    team = manage
    $('fleet').hidden = team
    $('team').hidden = !team
    for (const [id, selected] of [['devices-tab', !team], ['org-tab', team]]) {
        $(id).classList.toggle('selected', selected)
        $(id).setAttribute('aria-pressed', String(selected))
    }
    const org = currentOrg()
    if (org) (team ? showMembers : showDevices)(org)
}

function element(tag, text, className) {
    const node = document.createElement(tag)
    if (text) node.textContent = text
    if (className) node.className = className
    return node
}

function management(text, name, handler, style) {
    const button = element('button', text, style)
    button.setAttribute('aria-label', name)
    button.onclick = handler
    return button
}

function showDevices(org) {
    const owner = org.role === 'owner'
    $('pair').hidden = !owner
    $('empty').hidden = org.devices.length !== 0
    $('empty-title').textContent = owner ? '添加第一台设备' : '这个组织还没有设备'
    $('empty-note').textContent = owner
        ? '生成配对码，在被控机上打开 Raydesk 完成登记。'
        : '组织所有者添加设备后，你就能在这里发起连接。'
    $('devices').replaceChildren(...org.devices.map(device => {
        const item = element('article', '', 'machine' + (device.online ? ' online' : ''))
        const details = element('div')
        details.append(element('h2', device.name), element('p', device.online ? '在线' : '离线'))
        const button = element('button', '连接', 'primary')
        button.disabled = !device.online
        button.onclick = () => {
            $('desk').hidden = true
            connect(device, () => {
                $('desk').hidden = false
                refresh().catch(e => notice(e.message))
            }, notice)
        }
        item.append(element('span', '', 'monitor'), details, button)
        if (owner) {
            const tools = element('div', '', 'manage')
            const path = 'devices/' + device.id
            tools.append(
                management('重命名', '重命名 ' + device.name, () => edit({
                    title:'重命名设备', label:'设备名称', value:device.name, submit:'保存',
                    apply:name => api(path, {name}),
                })),
                management('忘记设备', '忘记 ' + device.name, () => edit({
                    title:'忘记设备', submit:'忘记设备', danger:true,
                    note:'忘记「' + device.name + '」将终止当前连接，原配对凭据会立即失效。再次添加需要重新配对。',
                    apply:() => api(path, null, 'DELETE'),
                }), 'forget')
            )
            item.append(tools)
        }
        return item
    }))
}

function showMembers(org) {
    const owner = org.role === 'owner'
    $('team-title').textContent = org.name
    $('invite').hidden = !owner
    $('member-title').textContent = owner ? '组织成员  ·  ' + org.members.length : '你的身份为组织成员'
    $('membership').textContent = owner
        ? '成员可以连接组织内所有设备。仅所有者可管理设备和成员。'
        : '你可以连接组织内的设备。如需新增设备或邀请成员，请联系组织所有者。'
    $('people').replaceChildren(...org.members.map(person => {
        const item = element('li')
        item.append(element('span', person.name.slice(0,1).toUpperCase()), element('b', person.name),
            element('small', person.role === 'owner' ? '所有者' : '成员'))
        if (owner && person.role === 'member') {
            item.append(management('移除', '移除 ' + person.name, () => edit({
                title:'移除成员', submit:'移除成员', danger:true,
                note:'移除「' + person.name + '」后，此账号将失去本组织全部设备的访问权限，正在使用的连接也会断开。',
                apply:() => api('orgs/' + org.id + '/members/' + person.id, null, 'DELETE'),
            }), 'remove-member'))
        }
        return item
    }))
}

function edit({title, label, submit, value, note, apply, danger, password}) {
    const dialog = $('edit')
    const input = $('edit-value')
    $('edit-title').textContent = title
    $('edit-note').textContent = note || ''
    $('edit-note').hidden = !note
    $('edit-error').textContent = ''
    $('edit-field').hidden = !label
    $('password-fields').hidden = $('password-fields').disabled = !password
    if (password) $('edit-user').value = profile.name
    $('edit-label').textContent = label || ''
    input.required = !!label
    input.value = value || ''
    $('edit-go').textContent = submit
    $('edit-go').classList.toggle('danger', !!danger)
    $('edit-form').onsubmit = async event => {
        event.preventDefault()
        if ($('edit-go').disabled) return
        $('edit-go').disabled = true
        try {
            const result = await apply(input.value.trim())
            dialog.close()
            await refresh(result?.id)
        } catch (err) {
            if (dialog.open) $('edit-error').textContent = err.message
            else notice(err.message)
        } finally {
            $('edit-go').disabled = false
        }
    }
    dialog.showModal()
    if (label) {
        input.focus()
        input.select()
    } else if (password) $('current-password').focus()
    else $('edit-cancel').focus()
}

$('edit-cancel').onclick = () => $('edit').close()
$('edit').onclose = () => {
    $('edit-form').reset()
    $('edit-form').onsubmit = null
}
$('org').onchange = () => show(team)
$('devices-tab').onclick = () => show(false)
$('org-tab').onclick = () => show(true)
$('change-password').onclick = () => edit({
    title:'修改密码', password:true, submit:'保存并退出',
    note:'保存后，此账号的所有主控将退出登录，正在使用的连接会断开。已配对的设备会保留。',
    async apply() {
        const currentPassword = $('current-password').value
        const newPassword = $('new-password').value
        if (newPassword !== $('confirm-password').value) throw new Error('两次输入的新密码不一致')
        await api('password', {currentPassword, newPassword})
        $('username').value = profile.name
        notice('密码已修改，请重新登录')
    },
})
$('create-org').onclick = () => edit({
    title:'创建组织', label:'组织名称', submit:'创建',
    apply:name => api('orgs', {name}),
})
$('join-org').onclick = () => edit({
    title:'加入组织', label:'邀请码', submit:'加入',
    note:'请输入组织所有者发给你的一次性邀请码。', apply:code => api('join', {code}),
})

async function issue(pair) {
    const org = currentOrg()
    const {code} = await api('orgs/' + org.id + (pair ? '/pairings' : '/invites'), {})
    const label = pair ? '配对码' : '邀请码'
    $('code-title').textContent = pair ? '添加设备' : '邀请成员'
    $('code-note').textContent = pair
        ? '在要控制的机器上打开 Raydesk，选择「本机共享」，输入下方配对码。设备会加入「' + org.name + '」。'
        : '对方加入「' + org.name + '」后，可以请求控制组织内的所有设备。只邀请你信任的成员。'
    $('code-label').textContent = label
    $('pair-code').value = code
    $('copy-code').textContent = '复制' + label
    $('pairing').showModal()
}

action('pair', () => issue(true))
action('invite', () => issue(false))
$('pairing').onclose = () => { $('pair-code').value = '' }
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
