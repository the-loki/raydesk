export function deviceStatus(device) {
    if (!device.online) {
        return {
            key: 'offline',
            state: 'offline',
            label: '离线',
            dot: 'dot-offline',
            badge: 'stage-badge-offline',
        }
    }
    if (device.busy) {
        return {
            key: 'busy',
            state: 'busy',
            label: '占用中',
            dot: 'dot-warn',
            badge: 'stage-badge-busy',
        }
    }
    return {
        key: 'online',
        state: 'idle',
        label: '空闲',
        dot: 'dot-online',
        badge: 'stage-badge-idle',
    }
}

export function deviceMonogram(name) {
    const clean = String(name || '').trim()
    if (!clean) return 'RD'
    const asciiParts = clean.match(/[A-Za-z0-9]+/g)
    if (asciiParts && asciiParts.length >= 2) {
        const first = asciiParts[0][0]
        const last = asciiParts[asciiParts.length - 1]
        if (/^\d+$/.test(last)) {
            return (first + last.slice(-1)).toUpperCase()
        }
        return (first + asciiParts[1][0]).toUpperCase()
    }
    if (asciiParts && asciiParts.length === 1 && asciiParts[0].length >= 2) {
        return asciiParts[0].slice(0, 2).toUpperCase()
    }
    return [...clean].slice(0, 2).join('').toUpperCase()
}

export function deviceArtKey(device) {
    if (device.online && device.busy) return 'build'
    const id = Math.abs(Number(device.id) || 0)
    if (!device.online) return id % 2 === 0 ? 'shader' : 'archive'
    return ['workstation', 'render', 'creative'][id % 3]
}

export function fuzzyMatch(query, ...fields) {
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

function deviceRank(device) {
    if (device.online && !device.busy) return 0
    if (device.online && device.busy) return 1
    return 2
}

function sortedDevices(devices) {
    return [...devices].sort((a, b) => deviceRank(a) - deviceRank(b) || a.id - b.id)
}

function normalizeStatusFilter(filter) {
    if (filter === 'idle' || filter === 'online') return 'online'
    if (filter === 'busy' || filter === 'offline') return filter
    return 'all'
}

export function createWorkbench({request} = {}) {
    let profile
    let activeOrgId = null
    let activeView = 'devices'
    let viewMode = 'grid'
    let statusFilter = 'all'
    let filterQuery = ''
    let selectedDeviceId = null
    let userSelectedDevice = false
    let refreshing = null
    let nextRefresh = null
    let wantedOrgId = null
    let rendered = false
    let paletteOpen = false
    let paletteQuery = ''
    let paletteCursor = 0

    function currentOrg() {
        if (!profile?.orgs?.length) return null
        return profile.orgs.find(org => String(org.id) === String(activeOrgId)) || profile.orgs[0]
    }

    function evaluateDevices(org) {
        if (!org) return {all: [], visible: []}
        const all = sortedDevices(org.devices).map(device => {
            const status = deviceStatus(device)
            const searchText = `${device.name} #${device.id} ${status.label}`.toLowerCase()
            const statusOk = statusFilter === 'all' || status.key === statusFilter
            const queryOk = !filterQuery || searchText.includes(filterQuery)
            const visible = statusOk && queryOk
            const connectable = Boolean(device.online && !device.busy)
            return {
                device,
                status,
                monogram: deviceMonogram(device.name),
                art: deviceArtKey(device),
                searchText,
                visible,
                connectable,
            }
        })
        return {all, visible: all.filter(entry => entry.visible)}
    }

    function convergeSelection() {
        const org = currentOrg()
        const {visible} = evaluateDevices(org)
        if (!visible.length) {
            selectedDeviceId = null
            userSelectedDevice = false
            return
        }
        const current = visible.find(entry => entry.device.id === selectedDeviceId)?.device
        const firstIdle = visible.find(entry => entry.connectable)?.device
        if (!current) {
            userSelectedDevice = false
            selectedDeviceId = (firstIdle || visible[0].device).id
            return
        }
        if (userSelectedDevice || (current.online && !current.busy) || !firstIdle) return
        selectedDeviceId = firstIdle.id
    }

    function buildPalette() {
        if (!profile) {
            return {
                open: false,
                query: '',
                deviceItems: [],
                commandItems: [],
                actionableItems: [],
                actionableCount: 0,
                activeActionIndex: 0,
                isEmpty: true,
            }
        }
        const org = currentOrg()
        const actionableItems = []
        const deviceItems = []

        for (const itemOrg of profile.orgs) {
            for (const device of sortedDevices(itemOrg.devices)) {
                const status = deviceStatus(device)
                if (!fuzzyMatch(paletteQuery, device.name, '#' + device.id, itemOrg.name, status.label)) {
                    continue
                }
                const actionable = Boolean(device.online && !device.busy)
                const entry = {
                    kind: 'device',
                    device,
                    orgId: itemOrg.id,
                    orgName: itemOrg.name,
                    subtitle: `${itemOrg.name} · #${device.id}`,
                    status,
                    actionable,
                    actionIndex: actionable ? actionableItems.length : -1,
                }
                if (actionable) actionableItems.push(entry)
                deviceItems.push(entry)
            }
        }

        const rawCommands = []
        if (profile.orgs.length > 1) {
            for (const targetOrg of profile.orgs) {
                if (org && targetOrg.id === org.id) continue
                rawCommands.push({
                    action: 'switch-org',
                    orgId: targetOrg.id,
                    orgName: targetOrg.name,
                    title: `切换组织 ${targetOrg.name}`,
                    keywords: `切换组织 ${targetOrg.name} org`,
                    iconName: 'building',
                    meta: '组织',
                })
            }
        }
        if (org?.role === 'owner') {
            rawCommands.push(
                {
                    action: 'pair-device',
                    title: '添加设备（签发配对码）',
                    keywords: '添加设备 配对码 pair',
                    iconName: 'plus',
                    meta: '所有者',
                },
                {
                    action: 'invite-member',
                    title: '邀请成员（签发邀请码）',
                    keywords: '邀请成员 邀请码 invite',
                    iconName: 'users',
                    meta: '所有者',
                }
            )
        }
        const inTeam = activeView === 'team'
        rawCommands.push(
            {
                action: 'create-org',
                title: '创建组织',
                keywords: '创建组织 org',
                iconName: 'building',
                meta: '工作空间',
            },
            {
                action: 'join-org',
                title: '加入组织',
                keywords: '加入组织 邀请码 join',
                iconName: 'plus',
                meta: '工作空间',
            },
            {
                action: 'toggle-view',
                title: inTeam ? '切换到我的设备' : '切换到组织管理',
                keywords: inTeam ? '我的设备' : '组织管理',
                iconName: inTeam ? 'monitor' : 'users',
                meta: '导航',
            },
            {
                action: 'change-password',
                title: '修改密码',
                keywords: '修改密码 password',
                iconName: 'key',
                meta: '账号',
            }
        )

        const commandItems = []
        for (const cmd of rawCommands) {
            if (!fuzzyMatch(paletteQuery, cmd.title, cmd.keywords || '')) continue
            const entry = {
                kind: 'command',
                ...cmd,
                actionable: true,
                actionIndex: actionableItems.length,
            }
            actionableItems.push(entry)
            commandItems.push(entry)
        }

        const actionableCount = actionableItems.length
        const activeActionIndex = actionableCount
            ? ((paletteCursor % actionableCount) + actionableCount) % actionableCount
            : 0
        paletteCursor = activeActionIndex

        return {
            open: paletteOpen,
            query: paletteQuery,
            deviceItems,
            commandItems,
            actionableItems,
            actionableCount,
            activeActionIndex,
            isEmpty: !deviceItems.length && !commandItems.length,
        }
    }

    function snapshot() {
        if (!profile) {
            return {
                authenticated: false,
                account: null,
                orgs: [],
                activeOrg: null,
                activeView: 'devices',
                viewMode,
                statusFilter,
                filterQuery,
                stats: {all: 0, online: 0, busy: 0, offline: 0},
                devices: [],
                visibleDevices: [],
                selectedDeviceId: null,
                showEmptyFleet: false,
                showFilterEmpty: false,
                showListHeader: false,
                palette: buildPalette(),
            }
        }

        const org = currentOrg()
        const orgs = profile.orgs.map(item => {
            const idleCount = item.devices.filter(d => d.online && !d.busy).length
            return {
                id: item.id,
                name: item.name,
                role: item.role,
                isOwner: item.role === 'owner',
                roleLabel: item.role === 'owner' ? '所有者' : '成员',
                idleCount,
                totalCount: item.devices.length,
                active: Boolean(org && item.id === org.id),
            }
        })

        if (!org) {
            return {
                authenticated: true,
                account: {
                    id: profile.id,
                    name: profile.name,
                    initial: profile.name.slice(0, 1).toUpperCase(),
                },
                orgs,
                activeOrg: null,
                activeView,
                viewMode,
                statusFilter,
                filterQuery,
                stats: {all: 0, online: 0, busy: 0, offline: 0},
                devices: [],
                visibleDevices: [],
                selectedDeviceId: null,
                showEmptyFleet: true,
                showFilterEmpty: false,
                showListHeader: false,
                palette: buildPalette(),
            }
        }

        const isOwner = org.role === 'owner'
        const roleLabel = isOwner ? '所有者' : '成员'
        const stats = {
            all: org.devices.length,
            online: org.devices.filter(d => d.online && !d.busy).length,
            busy: org.devices.filter(d => d.online && d.busy).length,
            offline: org.devices.filter(d => !d.online).length,
        }

        const {all} = evaluateDevices(org)
        const devices = all.map(entry => ({
            ...entry,
            selected: entry.visible && entry.device.id === selectedDeviceId,
        }))
        const visibleDevices = devices.filter(entry => entry.visible)

        return {
            authenticated: true,
            account: {
                id: profile.id,
                name: profile.name,
                initial: profile.name.slice(0, 1).toUpperCase(),
            },
            orgs,
            activeOrg: {
                id: org.id,
                name: org.name,
                role: org.role,
                isOwner,
                roleLabel,
                members: org.members,
                devices: org.devices,
                summary: {
                    memberCount: isOwner ? org.members.length : null,
                    deviceCount: stats.all,
                    onlineCount: stats.online,
                },
            },
            activeView,
            viewMode,
            statusFilter,
            filterQuery,
            stats,
            devices,
            visibleDevices,
            selectedDeviceId,
            showEmptyFleet: stats.all === 0,
            showFilterEmpty: stats.all > 0 && visibleDevices.length === 0,
            showListHeader: viewMode === 'list' && visibleDevices.length > 0,
            palette: buildPalette(),
        }
    }

    function setProfile(nextProfile, preferredOrgId) {
        profile = nextProfile || null
        rendered = false
        if (!profile) {
            activeOrgId = null
            activeView = 'devices'
            selectedDeviceId = null
            userSelectedDevice = false
            paletteOpen = false
            paletteQuery = ''
            paletteCursor = 0
            return
        }
        const target =
            preferredOrgId !== undefined && preferredOrgId !== null ? preferredOrgId : activeOrgId
        const matched =
            profile.orgs.find(org => String(org.id) === String(target)) || profile.orgs[0] || null
        if (activeOrgId !== null && matched?.id !== activeOrgId) {
            userSelectedDevice = false
        }
        activeOrgId = matched ? matched.id : null
        convergeSelection()
    }

    async function loadProfile() {
        const asked = wantedOrgId
        const next = (await request('session')) || null
        const preferred = asked === wantedOrgId ? asked : null
        if (preferred !== null) wantedOrgId = null
        else if (profile !== undefined && JSON.stringify(next) === JSON.stringify(profile)) return
        setProfile(next, preferred)
    }

    // Resolves once the profile is at least as new as this call. Only one request runs at a time:
    // calls made meanwhile share a single follow-up, because the running one may predate them.
    function refresh(preferredOrgId) {
        if (preferredOrgId !== undefined && preferredOrgId !== null) wantedOrgId = preferredOrgId
        if (!refreshing) {
            refreshing = loadProfile().finally(() => {
                refreshing = null
            })
            return refreshing
        }
        nextRefresh ??= refreshing
            .catch(() => {})
            .then(() => {
                nextRefresh = null
                return refresh()
            })
        return nextRefresh
    }

    function resetFilters() {
        statusFilter = 'all'
        filterQuery = ''
        userSelectedDevice = false
        convergeSelection()
    }

    return {
        setProfile,
        snapshot,
        selectOrg(orgId) {
            if (!profile) return false
            const next = profile.orgs.find(org => String(org.id) === String(orgId))
            wantedOrgId = null
            if (!next || next.id === activeOrgId) return false
            activeOrgId = next.id
            resetFilters()
            return true
        },
        setView(view) {
            activeView = view === 'team' ? 'team' : 'devices'
        },
        setViewMode(mode) {
            viewMode = mode === 'list' ? 'list' : 'grid'
        },
        setStatusFilter(filter) {
            statusFilter = normalizeStatusFilter(filter)
            convergeSelection()
        },
        setFilterQuery(query) {
            filterQuery = String(query || '').trim().toLowerCase()
            convergeSelection()
        },
        resetFilters,
        selectDevice(deviceId) {
            const org = currentOrg()
            const {visible} = evaluateDevices(org)
            const entry = visible.find(item => String(item.device.id) === String(deviceId))
            if (!entry) return false
            selectedDeviceId = entry.device.id
            userSelectedDevice = true
            return true
        },
        moveSelection(delta) {
            const org = currentOrg()
            const {visible} = evaluateDevices(org)
            if (!visible.length) {
                selectedDeviceId = null
                userSelectedDevice = false
                return null
            }
            const idx = visible.findIndex(item => item.device.id === selectedDeviceId)
            const nextIdx =
                idx < 0 ? 0 : (((idx + delta) % visible.length) + visible.length) % visible.length
            selectedDeviceId = visible[nextIdx].device.id
            userSelectedDevice = true
            return selectedDeviceId
        },
        quickConnectTarget() {
            const org = currentOrg()
            const {visible} = evaluateDevices(org)
            if (!visible.length) return null
            const selected = visible.find(
                item => item.device.id === selectedDeviceId && item.connectable
            )
            if (selected) return selected.device
            return visible.find(item => item.connectable)?.device || null
        },
        openPalette() {
            if (!profile) return false
            paletteOpen = true
            paletteQuery = ''
            paletteCursor = 0
            return true
        },
        closePalette() {
            paletteOpen = false
            paletteQuery = ''
            paletteCursor = 0
        },
        setPaletteQuery(query) {
            paletteQuery = String(query || '').trim()
            paletteCursor = 0
        },
        movePalette(delta) {
            const pal = buildPalette()
            if (!pal.actionableCount) {
                paletteCursor = 0
                return 0
            }
            paletteCursor =
                (((pal.activeActionIndex + delta) % pal.actionableCount) + pal.actionableCount) %
                pal.actionableCount
            return paletteCursor
        },
        activePaletteItem() {
            const pal = buildPalette()
            return pal.actionableItems[pal.activeActionIndex] || null
        },
        refresh,
        // Whether the profile changed since the page last drew it.
        needsRender: () => !rendered,
        markRendered() {
            rendered = true
        },
        async authenticate({signup, name, password, signupKey}) {
            await request(signup ? 'register' : 'login', {
                name: String(name || '').trim(),
                password,
                signupKey: signup ? signupKey : undefined,
            })
        },
        async logout() {
            await request('logout', {})
            setProfile(null)
        },
        async changePassword({currentPassword, newPassword, confirmPassword}) {
            if (newPassword !== confirmPassword) {
                throw new Error('两次输入的新密码不一致')
            }
            await request('password', {currentPassword, newPassword})
        },
        createOrg(name) {
            return request('orgs', {name: String(name || '').trim()})
        },
        joinOrg(code) {
            return request('join', {code: String(code || '').trim()})
        },
        renameDevice(deviceId, name) {
            return request('devices/' + deviceId, {name: String(name || '').trim()})
        },
        forgetDevice(deviceId) {
            return request('devices/' + deviceId, null, 'DELETE')
        },
        removeMember(orgId, memberId) {
            return request('orgs/' + orgId + '/members/' + memberId, null, 'DELETE')
        },
        async issueCode(pair) {
            const org = currentOrg()
            if (!org) return null
            const {code} = await request('orgs/' + org.id + (pair ? '/pairings' : '/invites'), {})
            const label = pair ? '配对码' : '邀请码'
            return {
                code,
                orgName: org.name,
                label,
                title: pair ? '添加设备' : '邀请成员',
                description: pair
                    ? '在被控机「本机共享 → 登记本机」输入此一次性配对码。'
                    : '对方在「加入组织」输入此一次性邀请码即可接入本组织。',
            }
        },
    }
}
