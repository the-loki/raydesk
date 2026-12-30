import {connect} from './session.js'
import {createWorkbench} from './workbench.js'

export const $ = id => document.getElementById(id)

const SVG_NS = 'http://www.w3.org/2000/svg'
const THEME_KEY = 'raydesk-theme'

function currentTheme() {
    return document.documentElement.dataset.theme === 'light' ? 'light' : 'dark'
}

function readSavedTheme() {
    try {
        const saved = localStorage.getItem(THEME_KEY)
        if (saved === 'dark' || saved === 'light') return saved
    } catch {}
    return 'dark'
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

function svgEl(tag, attrs = {}, children = []) {
    const node = document.createElementNS(SVG_NS, tag)
    for (const [k, v] of Object.entries(attrs)) {
        node.setAttribute(k, String(v))
    }
    if (children.length) node.append(...children)
    return node
}

function icon(name, sizeClass = '') {
    const svg = svgEl('svg', {class: ('icon ' + sizeClass).trim(), 'aria-hidden': 'true'})
    svg.append(svgEl('use', {href: '#i-' + name}))
    return svg
}

function buildStageArt(artKey, uid) {
    const gId = 'stage-grad-' + uid
    const stops = {
        workstation: [
            ['0%', '#172744'],
            ['55%', '#0f182c'],
            ['100%', '#09121f'],
        ],
        render: [
            ['0%', '#192144'],
            ['60%', '#0e1427'],
            ['100%', '#0a0e1a'],
        ],
        creative: [
            ['0%', '#12273c'],
            ['55%', '#0d1727'],
            ['100%', '#09101c'],
        ],
        build: [
            ['0%', '#291e12'],
            ['58%', '#15141c'],
            ['100%', '#0d1018'],
        ],
        shader: [
            ['0%', '#191c2a'],
            ['100%', '#0c0f18'],
        ],
        archive: [
            ['0%', '#171d29'],
            ['100%', '#0c1018'],
        ],
    }[artKey] || [
        ['0%', '#171d29'],
        ['100%', '#0c1018'],
    ]

    const grad = svgEl(
        'linearGradient',
        {id: gId, x1: 0, y1: 0, x2: 1, y2: 1},
        stops.map(([offset, color]) => svgEl('stop', {offset, 'stop-color': color}))
    )
    const root = svgEl(
        'svg',
        {
            class: 'stage-art',
            viewBox: '0 0 360 206',
            preserveAspectRatio: 'xMidYMid slice',
            'aria-hidden': 'true',
        },
        [svgEl('defs', {}, [grad]), svgEl('rect', {width: 360, height: 206, fill: `url(#${gId})`})]
    )

    if (artKey === 'workstation') {
        root.append(
            svgEl('circle', {cx: 290, cy: 40, r: 88, fill: '#4361ee', opacity: 0.14}),
            svgEl('circle', {cx: 62, cy: 172, r: 76, fill: '#34d399', opacity: 0.1}),
            svgEl('rect', {
                x: 26,
                y: 42,
                width: 194,
                height: 132,
                rx: 8,
                fill: '#0b101b',
                opacity: 0.72,
                stroke: '#ffffff',
                'stroke-opacity': 0.1,
            }),
            svgEl('rect', {x: 26, y: 42, width: 44, height: 132, rx: 8, fill: '#0f1626', opacity: 0.78}),
            svgEl('g', {fill: '#64748b', opacity: 0.45}, [
                svgEl('rect', {x: 36, y: 60, width: 24, height: 4, rx: 2}),
                svgEl('rect', {x: 36, y: 72, width: 18, height: 4, rx: 2}),
                svgEl('rect', {x: 36, y: 84, width: 22, height: 4, rx: 2, fill: '#8fa8ff', opacity: 0.78}),
                svgEl('rect', {x: 36, y: 96, width: 16, height: 4, rx: 2}),
            ]),
            svgEl('g', {opacity: 0.72}, [
                svgEl('rect', {x: 84, y: 60, width: 68, height: 4.5, rx: 2, fill: '#8fa8ff'}),
                svgEl('rect', {x: 84, y: 73, width: 96, height: 4.5, rx: 2, fill: '#34d399', opacity: 0.7}),
                svgEl('rect', {x: 96, y: 86, width: 76, height: 4.5, rx: 2, fill: '#94a3b8', opacity: 0.55}),
                svgEl('rect', {x: 96, y: 99, width: 54, height: 4.5, rx: 2, fill: '#67e8f9', opacity: 0.6}),
                svgEl('rect', {x: 84, y: 112, width: 84, height: 4.5, rx: 2, fill: '#94a3b8', opacity: 0.45}),
                svgEl('rect', {x: 84, y: 125, width: 62, height: 4.5, rx: 2, fill: '#8fa8ff', opacity: 0.62}),
            ]),
            svgEl('rect', {
                x: 232,
                y: 66,
                width: 104,
                height: 92,
                rx: 8,
                fill: '#0b101b',
                opacity: 0.68,
                stroke: '#ffffff',
                'stroke-opacity': 0.09,
            }),
            svgEl('polyline', {
                points: '244,136 262,126 280,130 298,112 316,116 326,102',
                fill: 'none',
                stroke: '#34d399',
                'stroke-width': 2,
                opacity: 0.75,
            }),
            svgEl('rect', {x: 244, y: 82, width: 52, height: 4, rx: 2, fill: '#94a3b8', opacity: 0.45}),
            svgEl('rect', {x: 244, y: 92, width: 38, height: 4, rx: 2, fill: '#8fa8ff', opacity: 0.55})
        )
    } else if (artKey === 'render') {
        root.append(
            svgEl('circle', {cx: 180, cy: 108, r: 78, fill: '#5975ff', opacity: 0.14}),
            svgEl('g', {stroke: '#8fa8ff', 'stroke-opacity': 0.22, fill: 'none'}, [
                svgEl('ellipse', {cx: 180, cy: 108, rx: 74, ry: 24}),
                svgEl('ellipse', {cx: 180, cy: 108, rx: 46, ry: 54}),
                svgEl('circle', {cx: 180, cy: 108, r: 54}),
                svgEl('line', {x1: 76, y1: 156, x2: 284, y2: 156, 'stroke-opacity': 0.18}),
                svgEl('line', {x1: 106, y1: 170, x2: 254, y2: 170, 'stroke-opacity': 0.12}),
            ]),
            svgEl('rect', {
                x: 26,
                y: 148,
                width: 84,
                height: 28,
                rx: 6,
                fill: '#0b101b',
                opacity: 0.65,
                stroke: '#ffffff',
                'stroke-opacity': 0.08,
            }),
            svgEl('rect', {x: 36, y: 160, width: 52, height: 5, rx: 2.5, fill: '#4361ee', opacity: 0.72})
        )
    } else if (artKey === 'creative') {
        root.append(
            svgEl('circle', {cx: 96, cy: 54, r: 82, fill: '#38bdf8', opacity: 0.13}),
            svgEl('rect', {
                x: 28,
                y: 46,
                width: 304,
                height: 82,
                rx: 8,
                fill: '#0a101b',
                opacity: 0.62,
                stroke: '#ffffff',
                'stroke-opacity': 0.09,
            }),
            svgEl('path', {
                d: 'M44,102 Q88,62 132,90 T220,82 T316,96',
                fill: 'none',
                stroke: '#38bdf8',
                'stroke-width': 2,
                opacity: 0.68,
            }),
            svgEl('path', {
                d: 'M44,112 Q96,86 148,104 T252,96 T316,108',
                fill: 'none',
                stroke: '#8fa8ff',
                'stroke-width': 1.6,
                opacity: 0.55,
            }),
            svgEl('rect', {
                x: 28,
                y: 138,
                width: 304,
                height: 40,
                rx: 7,
                fill: '#0a101b',
                opacity: 0.74,
                stroke: '#ffffff',
                'stroke-opacity': 0.08,
            }),
            svgEl('rect', {x: 40, y: 148, width: 96, height: 7, rx: 3.5, fill: '#4361ee', opacity: 0.75}),
            svgEl('rect', {x: 142, y: 148, width: 76, height: 7, rx: 3.5, fill: '#34d399', opacity: 0.68}),
            svgEl('rect', {x: 224, y: 148, width: 64, height: 7, rx: 3.5, fill: '#38bdf8', opacity: 0.62}),
            svgEl('rect', {x: 40, y: 161, width: 144, height: 6, rx: 3, fill: '#64748b', opacity: 0.42}),
            svgEl('rect', {x: 190, y: 161, width: 110, height: 6, rx: 3, fill: '#8fa8ff', opacity: 0.42})
        )
    } else if (artKey === 'build') {
        root.append(
            svgEl('circle', {cx: 272, cy: 54, r: 88, fill: '#fbbf24', opacity: 0.14}),
            svgEl('g', {fill: '#fbbf24', opacity: 0.34}, [
                svgEl('rect', {x: 38, y: 122, width: 18, height: 46, rx: 4}),
                svgEl('rect', {x: 66, y: 102, width: 18, height: 66, rx: 4, opacity: 0.48}),
                svgEl('rect', {x: 94, y: 84, width: 18, height: 84, rx: 4, opacity: 0.62}),
                svgEl('rect', {x: 122, y: 110, width: 18, height: 58, rx: 4}),
                svgEl('rect', {x: 150, y: 92, width: 18, height: 76, rx: 4, opacity: 0.54}),
            ]),
            svgEl('rect', {
                x: 194,
                y: 54,
                width: 134,
                height: 114,
                rx: 8,
                fill: '#0f121b',
                opacity: 0.72,
                stroke: '#fbbf24',
                'stroke-opacity': 0.22,
            }),
            svgEl('rect', {x: 208, y: 72, width: 84, height: 5, rx: 2.5, fill: '#fbbf24', opacity: 0.72}),
            svgEl('rect', {x: 208, y: 86, width: 102, height: 4.5, rx: 2, fill: '#94a3b8', opacity: 0.42}),
            svgEl('rect', {x: 208, y: 99, width: 76, height: 4.5, rx: 2, fill: '#94a3b8', opacity: 0.36}),
            svgEl('rect', {x: 208, y: 124, width: 104, height: 8, rx: 4, fill: '#291d0b'}),
            svgEl('rect', {x: 208, y: 124, width: 74, height: 8, rx: 4, fill: '#fbbf24', opacity: 0.75})
        )
    } else if (artKey === 'shader') {
        root.append(
            svgEl('g', {stroke: '#94a3b8', 'stroke-opacity': 0.22, fill: 'none', 'stroke-width': 1.4}, [
                svgEl('path', {d: 'M114,76 C142,76 142,108 170,108'}),
                svgEl('path', {d: 'M114,138 C142,138 142,108 170,108'}),
                svgEl('path', {d: 'M234,108 L266,108'}),
            ]),
            svgEl('g', {stroke: '#94a3b8', 'stroke-opacity': 0.22, fill: '#0f1420', 'fill-opacity': 0.78}, [
                svgEl('rect', {x: 44, y: 58, width: 70, height: 36, rx: 6}),
                svgEl('rect', {x: 44, y: 120, width: 70, height: 36, rx: 6}),
                svgEl('rect', {x: 170, y: 88, width: 64, height: 40, rx: 6}),
                svgEl('rect', {x: 266, y: 84, width: 52, height: 48, rx: 6}),
            ])
        )
    } else {
        root.append(
            svgEl('g', {stroke: '#94a3b8', 'stroke-opacity': 0.18, fill: '#0f1420', 'fill-opacity': 0.7}, [
                svgEl('rect', {x: 44, y: 54, width: 272, height: 28, rx: 6}),
                svgEl('rect', {x: 44, y: 92, width: 272, height: 28, rx: 6}),
                svgEl('rect', {x: 44, y: 130, width: 272, height: 28, rx: 6}),
            ]),
            svgEl('g', {fill: '#64748b', opacity: 0.55}, [
                svgEl('circle', {cx: 62, cy: 68, r: 3.5}),
                svgEl('circle', {cx: 62, cy: 106, r: 3.5}),
                svgEl('circle', {cx: 62, cy: 144, r: 3.5}),
                svgEl('rect', {x: 78, y: 65, width: 96, height: 5, rx: 2.5}),
                svgEl('rect', {x: 78, y: 103, width: 124, height: 5, rx: 2.5}),
                svgEl('rect', {x: 78, y: 141, width: 78, height: 5, rx: 2.5}),
            ])
        )
    }
    return root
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

function setOrgPopoverOpen(open) {
    $('org-picker').dataset.open = String(open)
    $('org-trigger').setAttribute('aria-expanded', String(open))
}

$('org-trigger').addEventListener('click', event => {
    event.stopPropagation()
    const next = $('org-picker').dataset.open !== 'true'
    setOrgPopoverOpen(next)
})

document.addEventListener('click', event => {
    if ($('org-picker').dataset.open === 'true' && !event.target.closest('#org-picker')) {
        setOrgPopoverOpen(false)
    }
})

function startSession(device, orgId) {
    if (!device?.online || device.busy) return
    setOrgPopoverOpen(false)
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

function syncToolbarControls(snap) {
    for (const chip of document.querySelectorAll('.filter-chip')) {
        const active = chip.dataset.filter === snap.statusFilter
        chip.classList.toggle('is-active', active)
        chip.setAttribute('aria-pressed', String(active))
    }
    $('devices').dataset.view = snap.viewMode
    for (const [id, active] of [
        ['view-grid', snap.viewMode === 'grid'],
        ['view-list', snap.viewMode === 'list'],
    ]) {
        $(id).classList.toggle('is-active', active)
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
    $('filter-empty').hidden = !snap.showFilterEmpty
}

function renderOrgPopover(snap) {
    const active = snap.activeOrg
    $('org-current-name').textContent = active.name
    $('org-current-ratio').textContent = `${snap.stats.online}/${snap.stats.all}`
    $('org-current-ratio').hidden = snap.activeView === 'team'

    $('org-options').replaceChildren(
        ...snap.orgs.map(org => {
            const btn = element('button', '', 'org-option' + (org.active ? ' is-selected' : ''))
            btn.type = 'button'
            btn.setAttribute('role', 'menuitemradio')
            btn.setAttribute('aria-checked', String(org.active))
            btn.setAttribute('aria-label', '切换组织 ' + org.name)

            const main = element('span', '', 'org-option-main')
            main.append(icon(org.active ? 'check' : 'building', 'icon-xs'), element('span', org.name))
            const meta = element(
                'span',
                `${org.idleCount}/${org.totalCount} · ${org.roleLabel}`,
                'org-option-meta mono'
            )
            btn.append(main, meta)
            btn.onclick = () => {
                setOrgPopoverOpen(false)
                if (workbench.selectOrg(org.id)) {
                    $('device-filter').value = ''
                    renderWorkbench()
                }
            }
            return btn
        })
    )
}

function microAction(iconName, label, title, handler, danger = false) {
    const btn = element('button', '', 'micro-action' + (danger ? ' micro-action-danger' : ''))
    btn.type = 'button'
    btn.setAttribute('aria-label', label)
    btn.title = title
    btn.append(icon(iconName, 'icon-xs'))
    btn.onclick = event => {
        event.stopPropagation()
        handler()
    }
    return btn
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
        const {device, status: st, monogram, art, visible, selected, connectable} = entry
        const item = element('article', '', 'machine machine-card')
        item.setAttribute('role', 'listitem')
        item.hidden = !visible
        item.dataset.state = st.state
        item.dataset.status = st.key
        item.dataset.deviceId = String(device.id)
        item.dataset.selected = String(selected)
        item.onclick = event => {
            if (event.target.closest('button')) return
            if (connectable) {
                startSession(device)
            } else if (workbench.selectDevice(device.id)) {
                syncDevicePresentation()
            }
        }

        const stage = element('div', '', 'card-stage')
        stage.append(buildStageArt(art, device.id))

        const stageTop = element('div', '', 'stage-top')
        const badge = element('span', '', 'stage-badge ' + st.badge)
        badge.append(element('span', '', 'status-dot ' + st.dot), element('span', st.label))
        const idChip = element('span', '#' + device.id, 'stage-id mono')
        stageTop.append(badge, idChip)

        const monoBadge = element('div', monogram, 'stage-monogram mono')
        monoBadge.setAttribute('aria-hidden', 'true')
        stage.append(stageTop, monoBadge)

        const footer = element('div', '', 'card-footer')
        const meta = element('div', '', 'card-meta')
        const heading = element('h2', device.name, 'card-name')
        heading.title = device.name
        meta.append(heading)

        const actions = element('div', '', 'card-actions')
        if (owner) {
            actions.append(
                microAction('edit', '重命名 ' + device.name, '重命名', () =>
                    edit({
                        title: '重命名设备',
                        label: '设备名称',
                        value: device.name,
                        submit: '保存',
                        apply: name => workbench.renameDevice(device.id, name),
                    })
                ),
                microAction(
                    'trash',
                    '忘记 ' + device.name,
                    '忘记被控机',
                    () =>
                        edit({
                            title: '忘记设备',
                            submit: '忘记设备',
                            danger: true,
                            note: `确定从当前组织移除被控机「${device.name}」？后续需重新签发配对码登记。`,
                            apply: () => workbench.forgetDevice(device.id),
                        }),
                    true
                )
            )
        }

        let cta
        if (connectable) {
            cta = element('button', '连接', 'btn btn-primary connect-cta')
            cta.type = 'button'
            cta.onclick = event => {
                event.stopPropagation()
                startSession(device)
            }
        } else {
            cta = element('button', st.label, 'btn btn-disabled connect-cta')
            cta.type = 'button'
            cta.disabled = true
        }
        actions.append(cta)
        footer.append(meta, actions)
        item.append(stage, footer)
        return item
    })

    syncToolbarControls(snap)
    $('filter-empty').hidden = !snap.showFilterEmpty
    $('devices').replaceChildren(...nodes)
}

function setMetricValue(el, count, unit) {
    el.replaceChildren(
        document.createTextNode(String(count) + ' '),
        element('span', unit, 'metric-unit')
    )
}

function renderMembers(snap) {
    const org = snap.activeOrg
    const owner = org.isOwner
    const roleBadge = $('team-role-badge')
    roleBadge.textContent = org.roleLabel
    roleBadge.className = 'role-pill ' + (owner ? 'role-owner' : 'role-member')
    $('invite').hidden = !owner
    $('members-card').hidden = !owner
    $('org-hint-bar').hidden = !owner
    $('membership-card').hidden = owner

    if (org.summary.memberCount !== null) {
        setMetricValue($('org-metric-members'), org.summary.memberCount, '人')
    } else {
        $('org-metric-members').textContent = '已加入'
    }
    setMetricValue($('org-metric-devices'), org.summary.deviceCount, '台')
    setMetricValue($('org-metric-online'), org.summary.onlineCount, '台')
    $('org-metric-online').classList.toggle('metric-value-online', org.summary.onlineCount > 0)

    if (owner) {
        $('member-title').textContent = '成员与权限'
        $('membership').textContent = ''
        $('people').replaceChildren(
            ...org.members.map(person => {
                const row = element('li', '', 'member-row')
                const info = element('div', '', 'member-info')
                const av = element(
                    'div',
                    person.name.slice(0, 1).toUpperCase(),
                    'avatar avatar-md' + (person.role === 'owner' ? '' : ' avatar-muted')
                )
                av.setAttribute('aria-hidden', 'true')
                const nameWrap = element('div')
                nameWrap.append(element('span', person.name, 'member-name'))
                if (person.id === snap.account.id) {
                    nameWrap.append(element('span', '当前账号', 'member-self'))
                }
                info.append(av, nameWrap)

                const right = element('div', '', 'member-right')
                right.append(
                    element(
                        'span',
                        person.role === 'owner' ? '所有者' : '成员',
                        'role-pill ' + (person.role === 'owner' ? 'role-owner' : 'role-member')
                    )
                )
                if (person.role === 'member') {
                    const rm = element('button', '移除', 'member-remove')
                    rm.type = 'button'
                    rm.setAttribute('aria-label', '移除 ' + person.name)
                    rm.onclick = () =>
                        edit({
                            title: '移除成员',
                            submit: '移除成员',
                            danger: true,
                            note: `确定将成员「${person.name}」移出「${org.name}」？其当前控制会话也将立即终止。`,
                            apply: () => workbench.removeMember(org.id, person.id),
                        })
                    right.append(rm)
                }
                row.append(info, right)
                return row
            })
        )
    } else {
        $('people').replaceChildren()
        $('membership').textContent = `当前为「${org.name}」普通成员，可向本组织在线被控机发起控制会话与收件箱传输。`
    }
}

function renderWorkbench() {
    const snap = workbench.snapshot({theme: currentTheme()})
    $('entry').hidden = snap.authenticated
    $('desk').hidden = !snap.authenticated
    if (!snap.authenticated) {
        setOrgPopoverOpen(false)
        document.querySelectorAll('dialog[open]').forEach(dialog => dialog.close())
        $('devices').replaceChildren()
        $('org-options').replaceChildren()
        $('people').replaceChildren()
        $('palette-list').replaceChildren()
        return
    }

    $('account').textContent = snap.account.name
    $('avatar').textContent = snap.account.initial

    const inTeam = snap.activeView === 'team'
    $('fleet').hidden = inTeam
    $('team').hidden = !inTeam
    $('fleet-title').hidden = inTeam
    $('team-title').hidden = !inTeam
    $('fleet-controls').hidden = inTeam
    $('team-role-badge').hidden = !inTeam
    $('fleet-actions').hidden = inTeam
    $('team-actions').hidden = !inTeam
    for (const [id, selected] of [
        ['devices-tab', !inTeam],
        ['org-tab', inTeam],
    ]) {
        $(id).classList.toggle('is-active', selected)
        $(id).setAttribute('aria-pressed', String(selected))
    }

    if (!snap.activeOrg) return
    $('account-role').textContent = snap.activeOrg.roleLabel
    $('avatar-badge').title = `${snap.account.name} · ${snap.activeOrg.roleLabel}`

    renderOrgPopover(snap)
    if (inTeam) renderMembers(snap)
    else renderDevices(snap)
}

async function refresh(select) {
    const {changed} = await workbench.refresh(select, {
        sessionOpen: !$('session').hidden,
    })
    if (!changed || !$('session').hidden) return
    renderWorkbench()
}

for (const chip of document.querySelectorAll('.filter-chip')) {
    chip.addEventListener('click', () => {
        workbench.setStatusFilter(chip.dataset.filter || 'all')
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

$('devices-tab').onclick = () => {
    setOrgPopoverOpen(false)
    workbench.setView('devices')
    renderWorkbench()
}
$('org-tab').onclick = () => {
    setOrgPopoverOpen(false)
    workbench.setView('team')
    renderWorkbench()
}

function edit({title, label, submit, value, note, apply, danger, password}) {
    setOrgPopoverOpen(false)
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
    $('edit-go').className = 'btn ' + (danger ? 'btn-danger' : 'btn-primary')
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
$('org-pop-create').onclick = openCreateOrgModal
$('org-pop-join').onclick = openJoinOrgModal

let copyResetTimer
async function issue(pair) {
    setOrgPopoverOpen(false)
    const issued = await workbench.issueCode(pair)
    if (!issued) return
    clearTimeout(copyResetTimer)
    $('copy-code').classList.remove('btn-copied')
    $('code-title').textContent = issued.title
    $('code-org').textContent = issued.orgName
    $('code-desc').textContent = issued.description
    $('pair-code').value = issued.code
    $('code-label').textContent = issued.label
    $('copy-code-label').textContent = '复制' + issued.label
    $('pairing').showModal()
}

action('pair', () => issue(true))
action('empty-issue-code', () => issue(true))
action('org-pair-btn', () => issue(true))
action('invite', () => issue(false))
$('pairing').onclose = () => {
    clearTimeout(copyResetTimer)
    $('copy-code').classList.remove('btn-copied')
    $('pair-code').value = ''
    $('code-label').textContent = ''
}
action('copy-code', async () => {
    $('pair-code').select()
    const defaultText = '复制' + ($('code-label').textContent || '代码')
    try {
        await navigator.clipboard.writeText($('pair-code').value)
        $('copy-code').classList.add('btn-copied')
        $('copy-code-label').textContent = '已复制至剪贴板'
        clearTimeout(copyResetTimer)
        copyResetTimer = setTimeout(() => {
            $('copy-code').classList.remove('btn-copied')
            $('copy-code-label').textContent = defaultText
        }, 1800)
    } catch {
        $('copy-code-label').textContent = '请按 Ctrl+C 复制'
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
        btn.classList.toggle('is-active', active)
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
        list.append(element('div', '被控机', 'palette-group'))
        for (const entry of palette.deviceItems) {
            const btn = element('button', '', 'palette-row')
            btn.type = 'button'
            btn.disabled = !entry.actionable
            const left = element('span', '', 'palette-row-left')
            left.append(
                element('span', '', 'status-dot ' + entry.status.dot),
                element('span', entry.device.name),
                element('span', entry.subtitle, 'palette-hint-muted mono')
            )
            const right = element('span', '', 'palette-row-right')
            right.append(
                entry.actionable
                    ? element('span', '直连 ↵', 'palette-hint-primary mono')
                    : element('span', entry.status.label, 'palette-hint-muted')
            )
            btn.append(left, right)
            if (entry.actionable) {
                btn.onclick = () => executePaletteEntry(entry)
                paletteButtons.push(btn)
            }
            list.append(btn)
        }
    }

    if (palette.commandItems.length) {
        list.append(element('div', '工作空间命令', 'palette-group'))
        for (const cmd of palette.commandItems) {
            const btn = element('button', '', 'palette-row')
            btn.type = 'button'
            const left = element('span', '', 'palette-row-left')
            left.append(icon(cmd.iconName, 'icon-sm'), element('span', cmd.title))
            const right = element('span', '', 'palette-row-right')
            if (cmd.meta) right.append(element('span', cmd.meta, 'palette-hint-muted'))
            btn.append(left, right)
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
    setOrgPopoverOpen(false)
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
    if (event.key === 'Escape' && $('org-picker').dataset.open === 'true') {
        setOrgPopoverOpen(false)
        return
    }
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
