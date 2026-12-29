import {connect} from './session.js'
import {createWorkbench} from './workbench.js'

export const $ = id => document.getElementById(id)

const SVG_NS = 'http://www.w3.org/2000/svg'
const THEME_KEY = 'raydesk-theme'

function currentTheme() {
    return document.documentElement.dataset.theme === 'dark' ? 'dark' : 'light'
}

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
    const next = currentTheme() === 'dark' ? 'light' : 'dark'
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
    toastTimer = setTimeout(() => {
        toast.hidden = true
    }, 4000)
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

const workbench = createWorkbench({request: api})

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

function startSession(device, orgId) {
    if (!device?.online || device.busy) return
    if (orgId !== undefined) {
        const switched = workbench.selectOrg(orgId)
        if (switched || workbench.snapshot().activeView === 'team') {
            if (switched) $('device-filter').value = ''
            workbench.setView('devices')
            renderWorkbench()
        }
    }
    $('desk').hidden = true
    connect(
        device,
        () => {
            $('desk').hidden = false
            refresh().catch(e => notice(e.message))
        },
        notice
    )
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

function renderInspector(inspector) {
    if (inspector.mode === 'org') {
        clearDeviceInspector()
        $('inspector-heading').textContent = inspector.heading
        $('inspector-chip').textContent = inspector.chip
        $('inspector-device').hidden = true
        $('inspector-empty').hidden = true
        $('inspector-org').hidden = false
        $('insp-org-name').textContent = inspector.orgName
        $('insp-org-role').textContent = inspector.roleLabel
        $('insp-org-members').textContent = inspector.membersLabel
        $('insp-org-devices').textContent = inspector.devicesLabel
        $('insp-org-online').textContent = inspector.onlineLabel
        return
    }

    $('inspector-org').hidden = true
    if (inspector.mode !== 'device') {
        clearDeviceInspector()
        if (inspector.mode === 'empty') {
            $('inspector-heading').textContent = inspector.heading
            $('inspector-chip').textContent = inspector.chip
            $('inspector-device').hidden = true
            $('inspector-empty').hidden = false
            $('insp-empty-org').textContent = inspector.orgName
            $('insp-empty-role').textContent = inspector.roleLabel
        }
        return
    }

    const {device, status} = inspector
    $('inspector-heading').textContent = inspector.heading
    $('inspector-chip').textContent = inspector.chip
    $('inspector-empty').hidden = true
    $('inspector-device').hidden = false

    $('insp-screen').dataset.status = status.key
    $('insp-screen-id').textContent = '#' + device.id
    const badge = $('insp-status-badge')
    badge.className = 'badge ' + status.badge
    badge.replaceChildren(
        element('span', '', 'dot ' + status.dot),
        document.createTextNode(status.label)
    )

    $('insp-name').textContent = device.name
    $('insp-sub').textContent = '#' + device.id
    $('insp-spec-status').textContent = status.label
    $('insp-spec-org').textContent = inspector.orgName
    $('insp-spec-id').textContent = '#' + device.id

    const connectBtn = $('insp-connect')
    connectBtn.disabled = !inspector.connectable
    connectBtn.onclick = () => startSession(device)
}

function syncToolbarControls(snap) {
    for (const tab of document.querySelectorAll('.filter-tab')) {
        const active = tab.dataset.filter === snap.statusFilter
        tab.classList.toggle('active', active)
        tab.setAttribute('aria-pressed', String(active))
    }
    $('devices').dataset.view = snap.viewMode
    for (const [id, active] of [
        ['view-grid', snap.viewMode === 'grid'],
        ['view-list', snap.viewMode === 'list'],
    ]) {
        $(id).classList.toggle('active', active)
        $(id).setAttribute('aria-pressed', String(active))
    }
}

function syncDevicePresentation() {
    const snap = workbench.snapshot({theme: currentTheme()})
    if (!snap.authenticated || !snap.activeOrg) return
    syncToolbarControls(snap)
    const byId = new Map(snap.devices.map(entry => [String(entry.device.id), entry]))
    for (const card of $('devices').querySelectorAll('article.machine')) {
        const entry = byId.get(card.dataset.deviceId)
        if (!entry) continue
        card.hidden = !entry.visible
        card.dataset.selected = String(entry.selected)
    }
    $('list-head').hidden = !snap.showListHeader
    $('filter-empty').hidden = !snap.showFilterEmpty
    const enrollTile = $('devices').querySelector('.enroll-tile')
    if (enrollTile) enrollTile.hidden = !snap.showEnrollTile
    renderInspector(snap.inspector)
}

function renderOrgSidebarList(orgs) {
    const list = $('org-list')
    list.replaceChildren(
        ...orgs.map(org => {
            const row = element('button', '', 'org-nav-row')
            row.type = 'button'
            row.setAttribute('aria-label', '切换组织 ' + org.name)
            row.setAttribute('aria-pressed', String(org.active))
            row.dataset.active = String(org.active)

            const main = element('span', '', 'org-nav-row-main')
            const dotClass = org.idleCount > 0 ? 'dot-online' : 'dot-offline'
            main.append(
                element('span', '', 'dot ' + dotClass),
                element('span', org.name, 'org-nav-row-name')
            )
            const pill = element('span', `${org.idleCount}/${org.totalCount}`, 'org-nav-pill mono')
            row.append(main, pill)
            row.onclick = () => {
                if (workbench.selectOrg(org.id)) {
                    $('device-filter').value = ''
                    renderWorkbench()
                }
            }
            return row
        })
    )
}

function management(text, label, handler, className = 'btn btn-ghost btn-row-action') {
    const button = element('button', text, className)
    button.type = 'button'
    button.setAttribute('aria-label', label)
    button.onclick = handler
    return button
}

function renderDevices(snap) {
    const org = snap.activeOrg
    const owner = org.isOwner
    $('pair').hidden = !owner
    $('empty-issue-code').hidden = !owner

    $('stat-all').textContent = String(snap.stats.all)
    $('stat-online').textContent = String(snap.stats.online)
    $('stat-busy').textContent = String(snap.stats.busy)
    $('stat-offline').textContent = String(snap.stats.offline)

    $('empty').hidden = !snap.showEmptyFleet
    $('empty-title').textContent = '暂无已登记被控机'

    const nodes = snap.devices.map(entry => {
        const {device, status: st, visible, selected, connectable, searchText} = entry
        const item = element('article', '', 'machine' + (device.online ? ' online' : ''))
        item.setAttribute('role', 'listitem')
        item.hidden = !visible
        item.dataset.status = st.key
        item.dataset.deviceId = String(device.id)
        item.dataset.selected = String(selected)
        item.dataset.searchText = searchText
        item.onclick = event => {
            if (event.target.closest('button')) return
            if (workbench.selectDevice(device.id)) syncDevicePresentation()
        }
        item.ondblclick = event => {
            if (event.target.closest('button')) return
            if (connectable) startSession(device)
        }

        // Top 96px Miniature 16:10 Screen Viewport Preview (grid mode)
        const screen = element('div', '', 'machine-screen')
        const overlayTop = element('div', '', 'screen-overlay-top')
        const idChip = element('span', '#' + device.id, 'device-id screen-id-chip mono')
        const statusBadge = element('p', '', 'badge ' + st.badge)
        statusBadge.append(
            element('span', '', 'dot ' + st.dot),
            document.createTextNode(st.label)
        )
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
        listStatus.append(
            element('span', '', 'dot ' + st.dot),
            document.createTextNode(st.label)
        )
        const listChannel = element('span', st.proto, 'list-only-channel mono')

        const controls = element('div', '', 'device-controls')
        if (owner) {
            controls.append(
                management('重命名', '重命名 ' + device.name, () =>
                    edit({
                        title: '重命名设备',
                        label: '设备名称',
                        value: device.name,
                        submit: '保存',
                        apply: name => workbench.renameDevice(device.id, name),
                    })
                ),
                management(
                    '忘记',
                    '忘记 ' + device.name,
                    () =>
                        edit({
                            title: '忘记设备',
                            submit: '忘记设备',
                            danger: true,
                            note: device.name,
                            apply: () => workbench.forgetDevice(device.id),
                        }),
                    'btn btn-ghost btn-row-action btn-forget'
                )
            )
        }

        const connectBtn = element('button', '连接', 'btn btn-primary btn-connect')
        connectBtn.type = 'button'
        connectBtn.disabled = !connectable
        connectBtn.onclick = () => startSession(device)
        controls.append(connectBtn)

        bar.append(identity, listId, listStatus, listChannel, controls)
        item.append(screen, bar)
        return item
    })

    if (owner && snap.stats.all > 0) {
        const enrollTile = element('div', '', 'enroll-tile')
        enrollTile.setAttribute('role', 'listitem')
        enrollTile.hidden = !snap.showEnrollTile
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

    syncToolbarControls(snap)
    $('list-head').hidden = !snap.showListHeader
    $('filter-empty').hidden = !snap.showFilterEmpty
    $('devices').replaceChildren(...nodes)
}

function renderMembers(snap) {
    const org = snap.activeOrg
    const owner = org.isOwner
    $('team-title').textContent = org.name
    $('team-role-badge').textContent = org.roleLabel
    $('invite').hidden = !owner
    $('members-card').hidden = !owner
    $('membership-card').hidden = owner

    if (owner) {
        $('member-title').textContent = `组织成员 · ${org.members.length}`
        $('membership').textContent = ''
        $('people').replaceChildren(
            ...org.members.map(person => {
                const item = element('li')
                const userBox = element('div', '', 'member-user')
                userBox.append(
                    element('span', person.name.slice(0, 1).toUpperCase(), 'avatar'),
                    element('b', person.name)
                )
                if (person.id === snap.account.id) {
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
                right.append(
                    element(
                        'span',
                        person.role === 'owner' ? '所有者' : '成员',
                        'badge ' + (person.role === 'owner' ? 'badge-accent' : 'badge-offline')
                    )
                )
                if (person.role === 'member') {
                    right.append(
                        management(
                            '移除',
                            '移除 ' + person.name,
                            () =>
                                edit({
                                    title: '移除成员',
                                    submit: '移除成员',
                                    danger: true,
                                    note: person.name,
                                    apply: () => workbench.removeMember(org.id, person.id),
                                }),
                            'btn btn-danger-soft btn-xs'
                        )
                    )
                }
                item.append(userBox, perms, right)
                return item
            })
        )
    } else {
        $('people').replaceChildren()
        $('membership').textContent = `${org.name} · 普通成员 · 可连接本组织在线被控机`
    }
}

function renderWorkbench() {
    const snap = workbench.snapshot({theme: currentTheme()})
    $('entry').hidden = snap.authenticated
    $('desk').hidden = !snap.authenticated
    if (!snap.authenticated) {
        document.querySelectorAll('dialog[open]').forEach(dialog => dialog.close())
        $('devices').replaceChildren()
        $('org-list').replaceChildren()
        $('people').replaceChildren()
        $('palette-list').replaceChildren()
        clearDeviceInspector()
        return
    }

    $('account').textContent = snap.account.name
    $('avatar').textContent = snap.account.initial
    $('org').replaceChildren(...snap.orgs.map(org => new Option(org.name, org.id)))
    if (snap.activeOrg) $('org').value = String(snap.activeOrg.id)

    const inTeam = snap.activeView === 'team'
    $('fleet').hidden = inTeam
    $('team').hidden = !inTeam
    $('fleet-title').hidden = inTeam
    $('team-title').hidden = !inTeam
    $('fleet-stats').hidden = inTeam
    $('fleet-search-wrap').hidden = inTeam
    $('team-role-badge').hidden = !inTeam
    $('fleet-actions').hidden = inTeam
    $('team-actions').hidden = !inTeam
    for (const [id, selected] of [
        ['devices-tab', !inTeam],
        ['org-tab', inTeam],
    ]) {
        $(id).classList.toggle('selected', selected)
        $(id).setAttribute('aria-pressed', String(selected))
    }

    renderOrgSidebarList(snap.orgs)
    if (!snap.activeOrg) return

    $('account-role').textContent = snap.activeOrg.roleLabel
    $('avatar-badge').title = `${snap.account.name} · ${snap.activeOrg.roleLabel}`
    $('status-org-name').textContent = snap.activeOrg.name
    $('status-fleet-summary').textContent = `${snap.stats.online} 空闲 / 共 ${snap.stats.all} 台`
    $('nav-device-count').textContent = String(snap.stats.all)

    if (inTeam) renderMembers(snap)
    else renderDevices(snap)
    renderInspector(snap.inspector)
}

async function refresh(select) {
    const {changed} = await workbench.refresh(select, {
        sessionOpen: !$('session').hidden,
    })
    if (!changed || !$('session').hidden) return
    renderWorkbench()
}

for (const tab of document.querySelectorAll('.filter-tab')) {
    tab.addEventListener('click', () => {
        workbench.setStatusFilter(tab.dataset.filter || 'all')
        syncDevicePresentation()
    })
}

$('device-filter').addEventListener('input', () => {
    workbench.setFilterQuery($('device-filter').value)
    syncDevicePresentation()
})

$('reset-filter').addEventListener('click', () => {
    $('device-filter').value = ''
    workbench.resetFilters()
    syncDevicePresentation()
})

$('view-grid').addEventListener('click', () => {
    workbench.setViewMode('grid')
    syncDevicePresentation()
})
$('view-list').addEventListener('click', () => {
    workbench.setViewMode('list')
    syncDevicePresentation()
})

$('org').onchange = () => {
    if (workbench.selectOrg($('org').value)) {
        $('device-filter').value = ''
        renderWorkbench()
    }
}
$('devices-tab').onclick = () => {
    workbench.setView('devices')
    renderWorkbench()
}
$('org-tab').onclick = () => {
    workbench.setView('team')
    renderWorkbench()
}

function edit({title, label, submit, value, note, apply, danger, password}) {
    const dialog = $('edit')
    const input = $('edit-value')
    const accountName = workbench.snapshot().account?.name || ''
    $('edit-title').textContent = title
    $('edit-note').textContent = note || ''
    $('edit-note').hidden = !note
    $('edit-error').textContent = ''
    $('edit-field').hidden = !label
    $('password-fields').hidden = $('password-fields').disabled = !password
    if (password) $('edit-user').value = accountName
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

function openPasswordModal() {
    const accountName = workbench.snapshot().account?.name || ''
    edit({
        title: '修改密码',
        password: true,
        submit: '保存并退出',
        async apply() {
            await workbench.changePassword({
                currentPassword: $('current-password').value,
                newPassword: $('new-password').value,
                confirmPassword: $('confirm-password').value,
            })
            $('username').value = accountName
            notice('密码已修改，请重新登录')
        },
    })
}

function openCreateOrgModal() {
    edit({
        title: '创建组织',
        label: '组织名称',
        submit: '创建',
        apply: name => workbench.createOrg(name),
    })
}

function openJoinOrgModal() {
    edit({
        title: '加入组织',
        label: '邀请码',
        submit: '加入',
        apply: code => workbench.joinOrg(code),
    })
}

$('change-password').onclick = openPasswordModal
$('create-org').onclick = openCreateOrgModal
$('join-org').onclick = openJoinOrgModal

async function issue(pair) {
    const issued = await workbench.issueCode(pair)
    if (!issued) return
    $('code-title').textContent = issued.title
    $('code-org').textContent = issued.orgName
    $('pair-code').value = issued.code
    $('code-label').textContent = issued.label
    $('copy-code').textContent = '复制' + issued.label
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

let paletteButtons = []

function executePaletteEntry(entry) {
    if (!entry) return
    $('palette').close()
    if (entry.kind === 'device') {
        startSession(entry.device, entry.orgId)
        return
    }
    switch (entry.action) {
        case 'switch-org':
            if (workbench.selectOrg(entry.orgId)) {
                $('device-filter').value = ''
                renderWorkbench()
            }
            break
        case 'pair-device':
            issue(true).catch(e => notice(e.message))
            break
        case 'invite-member':
            issue(false).catch(e => notice(e.message))
            break
        case 'toggle-theme':
            toggleTheme()
            break
        case 'create-org':
            openCreateOrgModal()
            break
        case 'join-org':
            openJoinOrgModal()
            break
        case 'toggle-view':
            workbench.setView(workbench.snapshot().activeView === 'team' ? 'devices' : 'team')
            renderWorkbench()
            break
        case 'change-password':
            openPasswordModal()
            break
    }
}

function syncPaletteHighlight() {
    const activeIdx = workbench.snapshot({theme: currentTheme()}).palette.activeActionIndex
    paletteButtons.forEach((btn, idx) => {
        const active = idx === activeIdx
        btn.dataset.active = String(active)
        btn.setAttribute('aria-selected', String(active))
        if (active) btn.scrollIntoView({block: 'nearest'})
    })
}

function renderPalette() {
    const {palette} = workbench.snapshot({theme: currentTheme()})
    const list = $('palette-list')
    list.replaceChildren()
    paletteButtons = []

    if (palette.deviceItems.length) {
        list.append(element('div', '被控机', 'palette-group-title'))
        for (const entry of palette.deviceItems) {
            const btn = element('button', '', 'palette-item')
            btn.type = 'button'
            btn.disabled = !entry.actionable
            const left = element('div', '', 'palette-item-left')
            left.append(element('span', '', 'dot ' + entry.status.dot))
            const inline = element('div', '', 'palette-item-inline')
            inline.append(
                element('span', entry.device.name, 'palette-item-title'),
                element('span', entry.subtitle, 'palette-item-sub mono')
            )
            left.append(inline)
            const right = entry.actionable
                ? element('span', '直连', 'badge badge-online mono')
                : element('span', entry.status.label, 'badge ' + entry.status.badge)
            btn.append(left, right)
            if (entry.actionable) {
                btn.onclick = () => executePaletteEntry(entry)
                paletteButtons.push(btn)
            }
            list.append(btn)
        }
    }

    if (palette.commandItems.length) {
        list.append(element('div', '命令', 'palette-group-title'))
        for (const cmd of palette.commandItems) {
            const btn = element('button', '', 'palette-item')
            btn.type = 'button'
            const left = element('div', '', 'palette-item-left')
            left.append(icon(cmd.iconName), element('span', cmd.title, 'palette-item-title'))
            btn.append(left)
            btn.onclick = () => executePaletteEntry(cmd)
            paletteButtons.push(btn)
            list.append(btn)
        }
    }

    if (palette.isEmpty) {
        list.append(element('div', '无匹配结果', 'palette-empty'))
    }

    syncPaletteHighlight()
}

function openPalette() {
    if (!$('session').hidden) return
    const dialog = $('palette')
    if (dialog.open) {
        dialog.close()
        return
    }
    if (!workbench.openPalette()) return
    document.querySelectorAll('dialog[open]').forEach(d => {
        if (d.id !== 'palette') d.close()
    })
    $('palette-input').value = ''
    renderPalette()
    dialog.showModal()
    $('palette-input').focus()
}

$('open-palette').onclick = openPalette
$('palette-input').addEventListener('input', () => {
    workbench.setPaletteQuery($('palette-input').value)
    renderPalette()
})
$('palette').onclose = () => {
    workbench.closePalette()
    $('palette-input').value = ''
    $('palette-list').replaceChildren()
    paletteButtons = []
}
$('palette').addEventListener('click', event => {
    if (event.target === $('palette')) $('palette').close()
})
$('palette').addEventListener('keydown', event => {
    if (!paletteButtons.length) return
    if (event.key === 'ArrowDown') {
        event.preventDefault()
        workbench.movePalette(1, {theme: currentTheme()})
        syncPaletteHighlight()
    } else if (event.key === 'ArrowUp') {
        event.preventDefault()
        workbench.movePalette(-1, {theme: currentTheme()})
        syncPaletteHighlight()
    } else if (event.key === 'Enter') {
        const entry = workbench.activePaletteItem({theme: currentTheme()})
        if (entry) {
            event.preventDefault()
            executePaletteEntry(entry)
        }
    }
})

document.addEventListener('keydown', event => {
    const snap = workbench.snapshot()
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
        if (snap.authenticated && $('session').hidden) {
            event.preventDefault()
            openPalette()
        }
        return
    }
    if (
        !snap.authenticated ||
        !$('session').hidden ||
        $('desk').hidden ||
        snap.activeView === 'team'
    ) {
        return
    }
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

    if (
        event.key === 'ArrowDown' ||
        event.key === 'ArrowUp' ||
        event.key === 'ArrowRight' ||
        event.key === 'ArrowLeft'
    ) {
        const delta = event.key === 'ArrowDown' || event.key === 'ArrowRight' ? 1 : -1
        const nextId = workbench.moveSelection(delta)
        if (nextId !== null) {
            event.preventDefault()
            syncDevicePresentation()
            const activeCard = $('devices').querySelector(
                `article.machine[data-device-id="${nextId}"]`
            )
            activeCard?.scrollIntoView({block: 'nearest'})
        }
    } else if (event.key === 'Enter') {
        const chosen = workbench.quickConnectTarget()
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
    if (
        workbench.snapshot().authenticated &&
        $('session').hidden &&
        !document.hidden &&
        !document.querySelector('dialog[open]')
    ) {
        refresh().catch(e => notice(e.message))
    }
}, 2000)
