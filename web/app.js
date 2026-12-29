import {connect} from './session.js'

export const $ = id => document.getElementById(id)

const SVG_NS = 'http://www.w3.org/2000/svg'
const THEME_KEY = 'raydesk-theme'

function readSavedTheme() {
    try {
        const saved = localStorage.getItem(THEME_KEY)
        if (saved === 'dark' || saved === 'light') return saved
    } catch {}
    return 'light'
}

function applyTheme(theme, persist = false) {
    document.documentElement.dataset.theme = theme
    if (persist) {
        try {
            localStorage.setItem(THEME_KEY, theme)
        } catch {}
    }
}

function toggleTheme() {
    const next = document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark'
    applyTheme(next, true)
    if (!$('session').hidden) {
        $('screen').focus({preventScroll: true})
    }
}

applyTheme(readSavedTheme())
for (const btn of document.querySelectorAll('.theme-toggle')) {
    btn.addEventListener('click', toggleTheme)
}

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

function screenScene() {
    const svg = document.createElementNS(SVG_NS, 'svg')
    svg.setAttribute('class', 'screen-scene-svg')
    svg.setAttribute('aria-hidden', 'true')
    const use = document.createElementNS(SVG_NS, 'use')
    use.setAttribute('href', '#i-screen-scene')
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
    $('auth-title').textContent = signup ? '创建账号' : '登录 Raydesk'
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
let userSelectedDevice = false
let activeFilter = 'all'
let filterQuery = ''
let viewMode = 'grid'

function currentOrg() {
    return profile?.orgs.find(org => String(org.id) === $('org').value)
}

function deviceStatus(device) {
    if (!device.online) {
        return {
            key: 'offline',
            label: '离线',
            proto: '待机离线',
            dot: 'dot-offline',
            badge: 'badge-offline',
        }
    }
    if (device.busy) {
        return {
            key: 'busy',
            label: '控制会话占用中',
            proto: '控制会话锁定',
            dot: 'dot-warning',
            badge: 'badge-warning',
        }
    }
    return {
        key: 'online',
        label: '在线 · 空闲',
        proto: 'WebRTC · P2P',
        dot: 'dot-online',
        badge: 'badge-online',
    }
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

function renderOrgSidebarList() {
    const list = $('org-list')
    if (!profile) {
        list.replaceChildren()
        return
    }
    const activeId = $('org').value
    list.replaceChildren(...profile.orgs.map(org => {
        const idle = org.devices.filter(d => d.online && !d.busy).length
        const total = org.devices.length
        const active = String(org.id) === activeId
        const row = element('button', '', 'org-nav-row')
        row.type = 'button'
        row.setAttribute('aria-label', '切换组织 ' + org.name)
        row.setAttribute('aria-pressed', String(active))
        row.dataset.active = String(active)

        const main = element('span', '', 'org-nav-row-main')
        const dotClass = idle > 0 ? 'dot-online' : 'dot-offline'
        main.append(
            element('span', '', 'dot ' + dotClass),
            element('span', org.name, 'org-nav-row-name')
        )
        const pill = element('span', `${idle}/${total}`, 'org-nav-pill mono')
        row.append(main, pill)
        row.onclick = () => {
            if ($('org').value !== String(org.id)) {
                $('org').value = String(org.id)
                resetFilters()
                show(team)
            }
        }
        return row
    }))
}

function resetFilters() {
    activeFilter = 'all'
    filterQuery = ''
    userSelectedDevice = false
    $('device-filter').value = ''
    syncFilterTabButtons()
}

function syncFilterTabButtons() {
    for (const tab of document.querySelectorAll('.filter-tab')) {
        const active = tab.dataset.filter === activeFilter
        tab.classList.toggle('active', active)
        tab.setAttribute('aria-pressed', String(active))
    }
}

function setViewMode(mode) {
    viewMode = mode === 'list' ? 'list' : 'grid'
    $('devices').dataset.view = viewMode
    for (const [id, active] of [['view-grid', viewMode === 'grid'], ['view-list', viewMode === 'list']]) {
        $(id).classList.toggle('active', active)
        $(id).setAttribute('aria-pressed', String(active))
    }
    const org = currentOrg()
    if (org) syncListHeaderAndEnrollTile(org)
}

for (const tab of document.querySelectorAll('.filter-tab')) {
    tab.addEventListener('click', () => {
        activeFilter = tab.dataset.filter || 'all'
        syncFilterTabButtons()
        applyDeviceFilters()
    })
}

$('device-filter').addEventListener('input', () => {
    filterQuery = $('device-filter').value.trim().toLowerCase()
    applyDeviceFilters()
})

$('reset-filter').addEventListener('click', () => {
    resetFilters()
    applyDeviceFilters()
})

$('view-grid').addEventListener('click', () => setViewMode('grid'))
$('view-list').addEventListener('click', () => setViewMode('list'))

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
        $('org-list').replaceChildren()
        $('people').replaceChildren()
        $('palette-list').replaceChildren()
        clearDeviceInspector()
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

function updateStatusBar(org) {
    const idleCount = org.devices.filter(d => d.online && !d.busy).length
    $('status-org-name').textContent = org.name
    $('status-fleet-summary').textContent = `${idleCount} 空闲 / 共 ${org.devices.length} 台`
    $('nav-device-count').textContent = String(org.devices.length)
}

function clearDeviceInspector() {
    $('insp-name').textContent = ''
    $('insp-sub').textContent = ''
    $('insp-screen-id').textContent = ''
    $('insp-status-badge').replaceChildren()
    $('insp-spec-status').textContent = ''
    $('insp-spec-org').textContent = ''
    $('insp-spec-id').textContent = ''
    $('insp-connect').disabled = true
    $('insp-connect').onclick = null
}

function renderInspector(org) {
    const owner = org.role === 'owner'
    const roleLabel = owner ? '所有者' : '成员'
    const idleCount = org.devices.filter(d => d.online && !d.busy).length

    if (team) {
        clearDeviceInspector()
        $('inspector-heading').textContent = '组织检查器'
        $('inspector-chip').textContent = roleLabel
        $('inspector-device').hidden = true
        $('inspector-empty').hidden = true
        $('inspector-org').hidden = false
        $('insp-org-name').textContent = org.name
        $('insp-org-role').textContent = roleLabel
        $('insp-org-members').textContent = owner ? `${org.members.length} 人` : '已加入'
        $('insp-org-devices').textContent = `${org.devices.length} 台`
        $('insp-org-online').textContent = `${idleCount} 台`
        return
    }

    $('inspector-org').hidden = true
    const selected = org.devices.find(d => d.id === selectedDeviceId) || org.devices[0]
    if (!selected) {
        clearDeviceInspector()
        $('inspector-heading').textContent = '接入向导'
        $('inspector-chip').textContent = '0 台'
        $('inspector-device').hidden = true
        $('inspector-empty').hidden = false
        $('insp-empty-org').textContent = org.name
        $('insp-empty-role').textContent = roleLabel
        return
    }

    const st = deviceStatus(selected)
    $('inspector-heading').textContent = '设备检查器'
    $('inspector-chip').textContent = '#' + selected.id
    $('inspector-empty').hidden = true
    $('inspector-device').hidden = false

    $('insp-screen').dataset.status = st.key
    $('insp-screen-id').textContent = '#' + selected.id
    const badge = $('insp-status-badge')
    badge.className = 'badge ' + st.badge
    badge.replaceChildren(element('span', '', 'dot ' + st.dot), document.createTextNode(st.label))

    $('insp-name').textContent = selected.name
    $('insp-sub').textContent = '#' + selected.id
    $('insp-spec-status').textContent = st.label
    $('insp-spec-org').textContent = org.name
    $('insp-spec-id').textContent = '#' + selected.id

    const connectBtn = $('insp-connect')
    connectBtn.disabled = !selected.online || Boolean(selected.busy)
    connectBtn.onclick = () => startSession(selected)
}

function show(manage) {
    team = manage
    $('fleet').hidden = team
    $('team').hidden = !team
    $('fleet-title').hidden = team
    $('team-title').hidden = !team
    $('fleet-stats').hidden = team
    $('fleet-search-wrap').hidden = team
    $('team-role-badge').hidden = !team
    $('fleet-actions').hidden = team
    $('team-actions').hidden = !team
    for (const [id, selected] of [['devices-tab', !team], ['org-tab', team]]) {
        $(id).classList.toggle('selected', selected)
        $(id).setAttribute('aria-pressed', String(selected))
    }
    renderOrgSidebarList()
    const org = currentOrg()
    if (!org) return
    const roleLabel = org.role === 'owner' ? '所有者' : '成员'
    $('account-role').textContent = roleLabel
    $('avatar-badge').title = `${profile.name} · ${roleLabel}`
    updateStatusBar(org)
    ;(team ? showMembers : showDevices)(org)
    renderInspector(org)
}

function management(text, label, handler, className = 'btn btn-ghost btn-row-action') {
    const button = element('button', text, className)
    button.type = 'button'
    button.setAttribute('aria-label', label)
    button.onclick = handler
    return button
}

function syncSelection(devices) {
    if (!devices.length) {
        selectedDeviceId = null
        userSelectedDevice = false
        return
    }
    const current = devices.find(d => d.id === selectedDeviceId)
    const firstAvailable = devices.find(d => d.online && !d.busy)
    if (current && (userSelectedDevice || (current.online && !current.busy) || !firstAvailable)) {
        return
    }
    selectedDeviceId = (firstAvailable || devices[0]).id
}

function selectDevice(deviceId) {
    selectedDeviceId = deviceId
    userSelectedDevice = true
    for (const card of $('devices').querySelectorAll('article.machine')) {
        card.dataset.selected = String(card.dataset.deviceId === String(deviceId))
    }
    const org = currentOrg()
    if (org) renderInspector(org)
}

function syncListHeaderAndEnrollTile(org) {
    const cards = [...$('devices').querySelectorAll('article.machine')]
    const visibleCount = cards.filter(c => !c.hidden).length
    $('list-head').hidden = !(viewMode === 'list' && visibleCount > 0)
    $('filter-empty').hidden = !(org.devices.length > 0 && visibleCount === 0)
    const enrollTile = $('devices').querySelector('.enroll-tile')
    if (enrollTile) {
        enrollTile.hidden = !(
            viewMode === 'grid' &&
            org.role === 'owner' &&
            org.devices.length > 0 &&
            activeFilter === 'all' &&
            !filterQuery
        )
    }
}

function applyDeviceFilters() {
    const org = currentOrg()
    if (!org) return
    for (const card of $('devices').querySelectorAll('article.machine')) {
        const statusOk = activeFilter === 'all' || card.dataset.status === activeFilter
        const queryOk =
            !filterQuery ||
            (card.dataset.searchText || '').includes(filterQuery)
        card.hidden = !(statusOk && queryOk)
    }
    syncListHeaderAndEnrollTile(org)
}

function showDevices(org) {
    const owner = org.role === 'owner'
    $('pair').hidden = !owner
    $('empty-issue-code').hidden = !owner

    const idleCount = org.devices.filter(d => d.online && !d.busy).length
    const busyCount = org.devices.filter(d => d.online && d.busy).length
    const offlineCount = org.devices.filter(d => !d.online).length
    $('stat-all').textContent = String(org.devices.length)
    $('stat-online').textContent = String(idleCount)
    $('stat-busy').textContent = String(busyCount)
    $('stat-offline').textContent = String(offlineCount)

    $('empty').hidden = org.devices.length !== 0
    $('empty-title').textContent = '暂无已登记被控机'

    syncSelection(org.devices)

    const nodes = org.devices.map(device => {
        const st = deviceStatus(device)
        const item = element('article', '', 'machine' + (device.online ? ' online' : ''))
        item.setAttribute('role', 'listitem')
        item.dataset.status = st.key
        item.dataset.deviceId = String(device.id)
        item.dataset.selected = String(device.id === selectedDeviceId)
        item.dataset.searchText = `${device.name} #${device.id} ${st.label}`.toLowerCase()
        item.onclick = event => {
            if (event.target.closest('button')) return
            selectDevice(device.id)
        }
        item.ondblclick = event => {
            if (event.target.closest('button')) return
            if (device.online && !device.busy) startSession(device)
        }

        // Top 96px Miniature 16:10 Screen Viewport Preview (grid mode)
        const screen = element('div', '', 'machine-screen')
        const overlayTop = element('div', '', 'screen-overlay-top')
        const idChip = element('span', '#' + device.id, 'device-id screen-id-chip mono')
        const statusBadge = element('p', '', 'badge ' + st.badge)
        statusBadge.append(element('span', '', 'dot ' + st.dot), document.createTextNode(st.label))
        overlayTop.append(idChip, statusBadge)
        const protoTag = element('span', st.proto, 'screen-proto-tag mono')
        screen.append(overlayTop, screenScene(), protoTag)

        // Bottom 38px Compact Control Bar (grid mode) / 40px Data Row (list mode)
        const bar = element('div', '', 'machine-bar')
        const identity = element('div', '', 'device-identity')
        const listGlyph = element('span', '', 'list-only-glyph')
        listGlyph.append(icon('monitor'))
        identity.append(listGlyph, element('h2', device.name))

        const listId = element('span', '#' + device.id, 'list-only-id mono')
        const listStatus = element('span', '', 'list-only-status badge ' + st.badge)
        listStatus.append(element('span', '', 'dot ' + st.dot), document.createTextNode(st.label))
        const listChannel = element('span', st.proto, 'list-only-channel mono')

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
                management('忘记', '忘记 ' + device.name, () => edit({
                    title: '忘记设备',
                    submit: '忘记设备',
                    danger: true,
                    note: device.name,
                    apply: () => api(path, null, 'DELETE'),
                }), 'btn btn-ghost btn-row-action btn-forget')
            )
        }

        const connectBtn = element('button', '连接', 'btn btn-primary btn-connect')
        connectBtn.type = 'button'
        connectBtn.disabled = !device.online || Boolean(device.busy)
        connectBtn.onclick = () => startSession(device)
        controls.append(connectBtn)

        bar.append(identity, listId, listStatus, listChannel, controls)
        item.append(screen, bar)
        return item
    })

    if (owner && org.devices.length > 0) {
        const enrollTile = element('div', '', 'enroll-tile')
        enrollTile.setAttribute('role', 'listitem')
        const title = element('span', '登记新被控机', 'enroll-tile-title')
        const enrollBtn = element('button', '', 'btn btn-secondary btn-xs')
        enrollBtn.type = 'button'
        enrollBtn.setAttribute('aria-label', '签发配对码')
        enrollBtn.append(icon('plus', 'icon-sm'), element('span', '签发配对码'))
        enrollBtn.onclick = async () => {
            enrollBtn.disabled = true
            try {
                await issue(true)
            } catch (e) {
                notice(e.message)
            } finally {
                enrollBtn.disabled = false
            }
        }
        enrollTile.append(title, enrollBtn)
        nodes.push(enrollTile)
    }

    $('devices').dataset.view = viewMode
    $('devices').replaceChildren(...nodes)
    applyDeviceFilters()
}

function showMembers(org) {
    const owner = org.role === 'owner'
    $('team-title').textContent = org.name
    $('team-role-badge').textContent = owner ? '所有者' : '成员'
    $('invite').hidden = !owner
    $('members-card').hidden = !owner
    $('membership-card').hidden = owner

    if (owner) {
        $('member-title').textContent = `组织成员 · ${org.members.length}`
        $('membership').textContent = ''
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

            const perms = element('div', '', 'member-perms')
            if (person.role === 'owner') {
                perms.append(
                    element('span', '管理成员', 'badge badge-offline'),
                    element('span', '签发配对码', 'badge badge-offline'),
                    element('span', '控制会话', 'badge badge-online')
                )
            } else {
                perms.append(
                    element('span', '控制会话', 'badge badge-online'),
                    element('span', '文件收件箱', 'badge badge-offline')
                )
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
                    note: person.name,
                    apply: () => api('orgs/' + org.id + '/members/' + person.id, null, 'DELETE'),
                }), 'btn btn-danger-soft btn-xs'))
            }
            item.append(userBox, perms, right)
            return item
        }))
    } else {
        $('people').replaceChildren()
        $('membership').textContent = `${org.name} · 普通成员 · 可连接本组织在线被控机`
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
    $('edit-note').textContent = ''
    $('edit-note').hidden = true
}

$('org').onchange = () => {
    resetFilters()
    show(team)
}
$('devices-tab').onclick = () => show(false)
$('org-tab').onclick = () => show(true)

function openPasswordModal() {
    edit({
        title: '修改密码',
        password: true,
        submit: '保存并退出',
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
    $('code-org').textContent = org.name
    $('pair-code').value = code
    $('code-label').textContent = label
    $('copy-code').textContent = '复制' + label
    $('pairing').showModal()
}

action('pair', () => issue(true))
action('empty-issue-code', () => issue(true))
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

// Ctrl/Cmd + K Petite Floating Command Palette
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
            const inline = element('div', '', 'palette-item-inline')
            inline.append(
                element('span', device.name, 'palette-item-title'),
                element('span', `${org.name} · #${device.id}`, 'palette-item-sub mono')
            )
            left.append(inline)
            const right = actionable
                ? element('span', '直连', 'badge badge-online mono')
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
        list.append(element('div', '被控机', 'palette-group-title'), ...deviceRows)
    }

    const org = currentOrg()
    const isDark = document.documentElement.dataset.theme === 'dark'
    const commands = []
    if (org?.role === 'owner') {
        commands.push({
            title: '添加设备',
            iconName: 'plus',
            run: () => issue(true),
        })
        commands.push({
            title: '邀请成员',
            iconName: 'users',
            run: () => issue(false),
        })
    }
    commands.push(
        {
            title: '切换浅色 / 深色主题',
            iconName: isDark ? 'sun' : 'moon',
            run: toggleTheme,
        },
        {
            title: '创建组织',
            iconName: 'org',
            run: openCreateOrgModal,
        },
        {
            title: '加入组织',
            iconName: 'plus',
            run: openJoinOrgModal,
        },
        {
            title: team ? '我的设备' : '组织管理',
            iconName: team ? 'monitor' : 'users',
            run: () => show(!team),
        },
        {
            title: '修改密码',
            iconName: 'key',
            run: openPasswordModal,
        }
    )

    const matchedCommands = commands.filter(cmd => fuzzyMatch(query, cmd.title))
    if (matchedCommands.length) {
        list.append(element('div', '命令', 'palette-group-title'))
        for (const cmd of matchedCommands) {
            const btn = element('button', '', 'palette-item')
            btn.type = 'button'
            const left = element('div', '', 'palette-item-left')
            left.append(icon(cmd.iconName), element('span', cmd.title, 'palette-item-title'))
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
        list.append(element('div', '无匹配结果', 'palette-empty'))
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
$('palette-input').addEventListener('input', renderPalette)
$('palette').onclose = () => {
    $('palette-input').value = ''
    $('palette-list').replaceChildren()
    paletteItems = []
}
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

// Global Workbench Keyboard Navigation (Ctrl/Cmd+K, Arrow selection, Enter quick connect)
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

    if (
        event.key === 'ArrowDown' ||
        event.key === 'ArrowUp' ||
        event.key === 'ArrowRight' ||
        event.key === 'ArrowLeft'
    ) {
        event.preventDefault()
        const idx = org.devices.findIndex(d => d.id === selectedDeviceId)
        const delta = event.key === 'ArrowDown' || event.key === 'ArrowRight' ? 1 : -1
        const nextIdx = idx < 0 ? 0 : (idx + delta + org.devices.length) % org.devices.length
        selectDevice(org.devices[nextIdx].id)
        const activeCard = $('devices').querySelector(`article.machine[data-device-id="${selectedDeviceId}"]`)
        activeCard?.scrollIntoView({block: 'nearest'})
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
