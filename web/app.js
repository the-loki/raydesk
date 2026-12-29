import {connect} from './session.js'

export const $ = id => document.getElementById(id)

const SVG_NS = 'http://www.w3.org/2000/svg'

let toastTimer
export function notice(message) {
    const toast = $('toast')
    toast.textContent = message
    toast.hidden = false
    clearTimeout(toastTimer)
    toastTimer = setTimeout(() => { toast.hidden = true }, 4000)
}

function icon(name, sizeClass = '') {
    const svg = document.createElementNS(SVG_NS, 'svg')
    svg.setAttribute('class', ('icon ' + sizeClass).trim())
    svg.setAttribute('aria-hidden', 'true')
    const use = document.createElementNS(SVG_NS, 'use')
    use.setAttribute('href', '#i-' + name)
    svg.append(use)
    return svg
}

function element(tag, text, className) {
    const node = document.createElement(tag)
    if (text) node.textContent = text
    if (className) node.className = className
    return node
}

async function api(path, data, method = data ? 'POST' : 'GET') {
    const response = await fetch('/api/' + path, {
        method,
        headers: {'Content-Type': 'application/json'},
        body: data ? JSON.stringify(data) : undefined,
    })
    if (response.status === 204) return
    const result = await response.json().catch(() => ({}))
    if (!response.ok) {
        throw new Error(
            response.status === 401 && path === 'login'
                ? '用户名或密码不正确'
                : result.error || '请求失败，请重试'
        )
    }
    return result
}

function action(id, fn) {
    $(id).addEventListener('click', async event => {
        const button = event.currentTarget
        button.disabled = true
        try {
            await fn()
        } catch (e) {
            notice(e.message)
        } finally {
            button.disabled = false
        }
    })
}

function setAuthError(message = '') {
    const box = $('auth-error')
    box.textContent = message
    box.hidden = !message
}

let registration = false
function authMode(signup) {
    registration = signup
    setAuthError('')
    $('auth-title').textContent = signup ? '创建 Raydesk 账号' : '登录 Raydesk'
    $('auth-subtitle').textContent = signup
        ? '创建账号并加入或管理你的组织被控机'
        : '连接并操作已授权组织内的被控机'
    $('signup-label').hidden = !signup
    $('password').autocomplete = signup ? 'new-password' : 'current-password'
    $('password').minLength = signup ? 12 : 1
    $('password').placeholder = signup ? '至少 12 个字符' : '输入密码'
    $('password-hint').textContent = signup ? '至少 12 个字符' : '输入账号密码'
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
        await api(registration ? 'register' : 'login', {
            name: $('username').value.trim(),
            password: $('password').value,
            signupKey: registration ? $('signup').value : undefined,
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
    await api('logout', {})
    location.reload()
})

let profile
let team = false
let refreshNumber = 0
let selectedDeviceId = null

function currentOrg() {
    return profile?.orgs.find(org => String(org.id) === $('org').value)
}

function deviceStatus(device) {
    if (!device.online) return {key: 'offline', label: '离线', dot: 'dot-offline', badge: 'badge-offline'}
    if (device.busy) return {key: 'busy', label: '控制会话占用中', dot: 'dot-warning', badge: 'badge-warning'}
    return {key: 'online', label: '在线 · 空闲', dot: 'dot-online', badge: 'badge-online'}
}

function startSession(device, orgId) {
    if (!device.online || device.busy) return
    if (orgId !== undefined && String(orgId) !== $('org').value) {
        $('org').value = String(orgId)
        show(false)
    }
    $('desk').hidden = true
    connect(device, () => {
        $('desk').hidden = false
        refresh().catch(e => notice(e.message))
    }, notice)
}

function renderOrgRail() {
    if (!profile) return
    $('org-count-badge').textContent = String(profile.orgs.length)
    const activeId = $('org').value
    $('org-list').replaceChildren(...profile.orgs.map(org => {
        const idle = org.devices.filter(d => d.online && !d.busy).length
        const anyOnline = org.devices.some(d => d.online)
        const anyBusy = org.devices.some(d => d.online && d.busy)
        const dotClass = idle > 0 ? 'dot-online' : anyBusy || anyOnline ? 'dot-warning' : 'dot-offline'

        const btn = element('button', '', 'org-item')
        btn.type = 'button'
        const isCurrent = String(org.id) === activeId
        btn.setAttribute('aria-current', String(isCurrent))
        btn.setAttribute('aria-label', `切换至组织 ${org.name}（${idle}/${org.devices.length} 空闲）`)

        const left = element('span', '', 'org-item-left')
        left.append(element('span', '', 'dot ' + dotClass), element('span', org.name, 'org-item-name'))
        const count = element('span', `${idle}/${org.devices.length}`, 'org-count mono')
        btn.append(left, count)
        btn.onclick = () => {
            $('org').value = String(org.id)
            show(team)
        }
        return btn
    }))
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
        $('org-list').replaceChildren()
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
    renderOrgRail()
    const org = currentOrg()
    if (!org) return
    $('account-role').textContent = org.role === 'owner' ? '组织所有者' : '组织成员'
    ;(team ? showMembers : showDevices)(org)
}

function management(text, label, handler, className = 'btn btn-ghost btn-sm') {
    const button = element('button', text, className)
    button.type = 'button'
    button.setAttribute('aria-label', label)
    button.onclick = handler
    return button
}

function syncSelection(devices) {
    if (!devices.length) {
        selectedDeviceId = null
        return
    }
    if (devices.some(d => d.id === selectedDeviceId)) return
    const firstAvailable = devices.find(d => d.online && !d.busy)
    selectedDeviceId = (firstAvailable || devices[0]).id
}

function showDevices(org) {
    const owner = org.role === 'owner'
    $('pair').hidden = !owner
    $('fleet-org-badge').textContent = `${org.name} · ${owner ? '所有者' : '成员'}`

    const idleCount = org.devices.filter(d => d.online && !d.busy).length
    const busyCount = org.devices.filter(d => d.online && d.busy).length
    const offlineCount = org.devices.filter(d => !d.online).length
    $('stat-online').textContent = String(idleCount)
    $('stat-busy').textContent = String(busyCount)
    $('stat-offline').textContent = String(offlineCount)

    $('empty').hidden = org.devices.length !== 0
    $('empty-title').textContent = owner ? '当前组织尚无被控机' : '当前组织尚无已登记的被控机'
    $('empty-note').textContent = owner
        ? '点击右上角「添加设备」签发一次性配对码，在被控机上完成登记。'
        : '请联系组织所有者添加被控机，登记上线后即可在此发起控制会话。'

    syncSelection(org.devices)

    $('devices').replaceChildren(...org.devices.map(device => {
        const st = deviceStatus(device)
        const item = element('article', '', 'machine' + (device.online ? ' online' : ''))
        item.setAttribute('role', 'listitem')
        item.dataset.status = st.key
        item.dataset.deviceId = String(device.id)
        item.dataset.selected = String(device.id === selectedDeviceId)
        item.onclick = event => {
            if (event.target.closest('button')) return
            selectedDeviceId = device.id
            for (const row of $('devices').children) {
                row.dataset.selected = String(row.dataset.deviceId === String(device.id))
            }
        }

        const identity = element('div', '', 'device-identity')
        const glyph = element('div', '', 'device-glyph')
        glyph.append(icon('monitor', 'icon-lg'))
        const wrap = element('div', '', 'device-name-wrap')
        const headingLine = element('div', '', 'device-heading-line')
        headingLine.append(element('h2', device.name))
        const metaLine = element('div', '', 'device-meta-line')
        metaLine.append(element('span', '#' + device.id, 'device-id mono'))
        wrap.append(headingLine, metaLine)
        identity.append(glyph, wrap)

        const telemetry = element('div', '', 'device-telemetry')
        const statusBadge = element('p', '', 'badge ' + st.badge)
        statusBadge.append(element('span', '', 'dot ' + st.dot), document.createTextNode(st.label))
        telemetry.append(statusBadge)

        const controls = element('div', '', 'device-controls')
        if (owner) {
            const path = 'devices/' + device.id
            controls.append(
                management('重命名', '重命名 ' + device.name, () => edit({
                    title: '重命名设备',
                    label: '设备名称',
                    value: device.name,
                    submit: '保存',
                    apply: name => api(path, {name}),
                })),
                management('忘记设备', '忘记 ' + device.name, () => edit({
                    title: '忘记设备',
                    submit: '忘记设备',
                    danger: true,
                    note: `忘记「${device.name}」将立即终止其活动控制会话，原配对凭据即刻失效。再次添加需重新签发配对码。`,
                    apply: () => api(path, null, 'DELETE'),
                }), 'btn btn-ghost btn-sm btn-forget')
            )
        }

        const connectBtn = element('button', '连接', 'btn btn-primary')
        connectBtn.type = 'button'
        connectBtn.disabled = !device.online || Boolean(device.busy)
        connectBtn.onclick = () => startSession(device)
        controls.append(connectBtn)

        item.append(identity, telemetry, controls)
        return item
    }))
}

function showMembers(org) {
    const owner = org.role === 'owner'
    $('team-title').textContent = org.name
    $('team-role-badge').textContent = owner ? '所有者' : '成员'
    $('invite').hidden = !owner
    $('members-card').hidden = !owner

    if (owner) {
        $('member-title').textContent = `组织成员 · ${org.members.length}`
        $('membership-heading').textContent = '所有者权限与实时撤权机制'
        $('membership').textContent = '成员可查看并请求连接本组织内的在线被控机。移除成员或忘记设备将在约 1 秒内终止其活动控制会话。'
        $('people').replaceChildren(...org.members.map(person => {
            const item = element('li')
            const userBox = element('div', '', 'member-user')
            userBox.append(
                element('span', person.name.slice(0, 1).toUpperCase(), 'avatar'),
                element('b', person.name)
            )
            if (person.id === profile.id) {
                userBox.append(element('span', '当前账号', 'badge badge-accent'))
            }

            const right = element('div', '', 'member-actions')
            right.append(element(
                'span',
                person.role === 'owner' ? '所有者' : '成员',
                'badge ' + (person.role === 'owner' ? 'badge-accent' : 'badge-offline')
            ))
            if (person.role === 'member') {
                right.append(management('移除', '移除 ' + person.name, () => edit({
                    title: '移除成员',
                    submit: '移除成员',
                    danger: true,
                    note: `移除「${person.name}」后，此账号将立即失去本组织全部被控机的访问权限，正在进行的控制会话也会在约 1 秒内断开。`,
                    apply: () => api('orgs/' + org.id + '/members/' + person.id, null, 'DELETE'),
                }), 'btn btn-danger-soft btn-sm'))
            }
            item.append(userBox, right)
            return item
        }))
    } else {
        $('people').replaceChildren()
        $('membership-heading').textContent = '组织成员访问权限说明'
        $('membership').textContent = `您是「${org.name}」的成员。您可以查看并请求连接本组织内的全部在线被控机；成员名单管理与配对码签发仅限组织所有者操作。`
    }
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
    } else if (password) {
        $('current-password').focus()
    } else {
        $('edit-cancel').focus()
    }
}

$('edit-cancel').onclick = () => $('edit').close()
$('edit').onclose = () => {
    $('edit-form').reset()
    $('edit-form').onsubmit = null
    $('edit-error').textContent = ''
}

$('org').onchange = () => show(team)
$('devices-tab').onclick = () => show(false)
$('org-tab').onclick = () => show(true)

function openPasswordModal() {
    edit({
        title: '修改密码',
        password: true,
        submit: '保存并退出',
        note: '保存后，此账号的所有主控端将退出登录，正在进行的控制会话会断开；已登记的被控机将保留。',
        async apply() {
            const currentPassword = $('current-password').value
            const newPassword = $('new-password').value
            if (newPassword !== $('confirm-password').value) throw new Error('两次输入的新密码不一致')
            await api('password', {currentPassword, newPassword})
            $('username').value = profile.name
            notice('密码已修改，请重新登录')
        },
    })
}

function openCreateOrgModal() {
    edit({
        title: '创建组织',
        label: '组织名称',
        submit: '创建',
        apply: name => api('orgs', {name}),
    })
}

function openJoinOrgModal() {
    edit({
        title: '加入组织',
        label: '邀请码',
        submit: '加入',
        note: '请输入组织所有者签发给你的一次性邀请码。',
        apply: code => api('join', {code}),
    })
}

$('change-password').onclick = openPasswordModal
$('create-org').onclick = openCreateOrgModal
$('join-org').onclick = openJoinOrgModal

async function issue(pair) {
    const org = currentOrg()
    if (!org) return
    const {code} = await api('orgs/' + org.id + (pair ? '/pairings' : '/invites'), {})
    const label = pair ? '配对码' : '邀请码'
    $('code-title').textContent = pair ? '添加设备' : '邀请成员'
    $('code-note').textContent = pair
        ? `在被控机上打开 Raydesk「本机共享」，填入下方一次性配对码完成登记。`
        : `对方加入「${org.name}」后可查看并请求连接组织内的在线被控机，请仅邀请受信任的成员。`
    $('code-org').textContent = org.name
    $('pair-code').value = code
    $('code-label').textContent = label
    $('copy-code').textContent = '复制' + label
    $('cli-hint').hidden = !pair
    $('cli-command').textContent = `raydesk-host pair --server ${location.origin} --name Studio-Host`
    $('pairing').showModal()
}

action('pair', () => issue(true))
action('invite', () => issue(false))
$('pairing').onclose = () => {
    $('pair-code').value = ''
    $('code-label').textContent = ''
}
action('copy-code', async () => {
    $('pair-code').select()
    try {
        await navigator.clipboard.writeText($('pair-code').value)
        $('copy-code').textContent = '已复制'
    } catch {
        $('copy-code').textContent = '请按 Ctrl+C 复制'
    }
})

// Ctrl/Cmd + K Floating Command Palette
let paletteItems = []
let paletteActive = 0

function fuzzyMatch(query, ...fields) {
    if (!query) return true
    const needle = query.toLowerCase()
    const hay = fields.join(' ').toLowerCase()
    if (hay.includes(needle)) return true
    let qi = 0
    for (let i = 0; i < hay.length && qi < needle.length; i++) {
        if (hay[i] === needle[qi]) qi++
    }
    return qi === needle.length
}

function renderPalette() {
    if (!profile) return
    const query = $('palette-input').value.trim()
    const list = $('palette-list')
    list.replaceChildren()
    paletteItems = []

    const deviceRows = []
    for (const org of profile.orgs) {
        for (const device of org.devices) {
            const st = deviceStatus(device)
            if (!fuzzyMatch(query, device.name, '#' + device.id, org.name, st.label)) continue
            const btn = element('button', '', 'palette-item')
            btn.type = 'button'
            const actionable = device.online && !device.busy
            btn.disabled = !actionable
            const left = element('div', '', 'palette-item-left')
            left.append(element('span', '', 'dot ' + st.dot))
            const info = element('div')
            info.append(
                element('div', device.name, 'palette-item-title'),
                element('div', `${org.name} · #${device.id}`, 'palette-item-sub mono')
            )
            left.append(info)
            const right = actionable
                ? element('span', 'Enter 直连', 'badge badge-online mono')
                : element('span', st.label, 'badge ' + st.badge)
            btn.append(left, right)
            if (actionable) {
                const run = () => {
                    $('palette').close()
                    startSession(device, org.id)
                }
                btn.onclick = run
                paletteItems.push({btn, run})
            }
            deviceRows.push(btn)
        }
    }

    if (deviceRows.length) {
        list.append(element('div', '跨组织被控机直连', 'palette-group-title'), ...deviceRows)
    }

    const org = currentOrg()
    const commands = []
    if (org?.role === 'owner') {
        commands.push({
            title: '添加设备 — 签发一次性配对码',
            sub: `向「${org.name}」登记新被控机（10 分钟内有效）`,
            iconName: 'plus',
            run: () => issue(true),
        })
        commands.push({
            title: '邀请成员 — 签发一次性邀请码',
            sub: `邀请新成员加入「${org.name}」`,
            iconName: 'users',
            run: () => issue(false),
        })
    }
    commands.push(
        {
            title: '创建新组织',
            sub: '为独立团队或被控机范围新建组织',
            iconName: 'org',
            run: openCreateOrgModal,
        },
        {
            title: '凭邀请码加入组织',
            sub: '使用组织所有者签发的一次性邀请码加入',
            iconName: 'plus',
            run: openJoinOrgModal,
        },
        {
            title: team ? '切换至我的设备' : '切换至组织管理',
            sub: team ? '查看并发起被控机控制会话' : '查看组织角色、成员与权限边界',
            iconName: team ? 'monitor' : 'users',
            run: () => show(!team),
        },
        {
            title: '修改账号密码',
            sub: '更新登录密码并吊销旧会话',
            iconName: 'key',
            run: openPasswordModal,
        }
    )

    const matchedCommands = commands.filter(cmd => fuzzyMatch(query, cmd.title, cmd.sub))
    if (matchedCommands.length) {
        list.append(element('div', '组织与账号快捷操作', 'palette-group-title'))
        for (const cmd of matchedCommands) {
            const btn = element('button', '', 'palette-item')
            btn.type = 'button'
            const left = element('div', '', 'palette-item-left')
            left.append(icon(cmd.iconName))
            const info = element('div')
            info.append(
                element('div', cmd.title, 'palette-item-title'),
                element('div', cmd.sub, 'palette-item-sub')
            )
            left.append(info)
            btn.append(left)
            const run = () => {
                $('palette').close()
                cmd.run()
            }
            btn.onclick = run
            paletteItems.push({btn, run})
            list.append(btn)
        }
    }

    if (!deviceRows.length && !matchedCommands.length) {
        list.append(element('div', '未找到匹配的被控机或命令', 'palette-empty'))
    }

    paletteActive = 0
    syncPaletteHighlight()
}

function syncPaletteHighlight() {
    paletteItems.forEach((entry, idx) => {
        const active = idx === paletteActive
        entry.btn.dataset.active = String(active)
        entry.btn.setAttribute('aria-selected', String(active))
        if (active) entry.btn.scrollIntoView({block: 'nearest'})
    })
}

function openPalette() {
    if (!profile || !$('session').hidden) return
    document.querySelectorAll('dialog[open]').forEach(d => {
        if (d.id !== 'palette') d.close()
    })
    const dialog = $('palette')
    if (dialog.open) {
        dialog.close()
        return
    }
    $('palette-input').value = ''
    renderPalette()
    dialog.showModal()
    $('palette-input').focus()
}

$('open-palette').onclick = openPalette
$('palette-close').onclick = () => $('palette').close()
$('palette-input').addEventListener('input', renderPalette)
$('palette').addEventListener('click', event => {
    if (event.target === $('palette')) $('palette').close()
})
$('palette').addEventListener('keydown', event => {
    if (!paletteItems.length) return
    if (event.key === 'ArrowDown') {
        event.preventDefault()
        paletteActive = (paletteActive + 1) % paletteItems.length
        syncPaletteHighlight()
    } else if (event.key === 'ArrowUp') {
        event.preventDefault()
        paletteActive = (paletteActive - 1 + paletteItems.length) % paletteItems.length
        syncPaletteHighlight()
    } else if (event.key === 'Enter') {
        event.preventDefault()
        paletteItems[paletteActive]?.run()
    }
})

// Global Hub Keyboard Navigation (Ctrl/Cmd+K, Up/Down device row selection, Enter quick connect)
document.addEventListener('keydown', event => {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
        if (profile && $('session').hidden) {
            event.preventDefault()
            openPalette()
        }
        return
    }
    if (!profile || !$('session').hidden || $('desk').hidden || team) return
    if (document.querySelector('dialog[open]')) return
    const target = event.target
    if (
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement ||
        target instanceof HTMLSelectElement ||
        target instanceof HTMLButtonElement
    ) {
        return
    }
    const org = currentOrg()
    if (!org || !org.devices.length) return

    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault()
        const idx = org.devices.findIndex(d => d.id === selectedDeviceId)
        const delta = event.key === 'ArrowDown' ? 1 : -1
        const nextIdx = idx < 0 ? 0 : (idx + delta + org.devices.length) % org.devices.length
        selectedDeviceId = org.devices[nextIdx].id
        for (const row of $('devices').children) {
            const active = row.dataset.deviceId === String(selectedDeviceId)
            row.dataset.selected = String(active)
            if (active) row.scrollIntoView({block: 'nearest'})
        }
    } else if (event.key === 'Enter') {
        const chosen =
            org.devices.find(d => d.id === selectedDeviceId && d.online && !d.busy) ||
            org.devices.find(d => d.online && !d.busy)
        if (chosen) {
            event.preventDefault()
            startSession(chosen)
        }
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
