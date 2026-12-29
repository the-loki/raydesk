export function deviceStatus(device) {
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
    let refreshNumber = 0
    let paletteOpen = false
    let paletteQuery = ''
    let paletteCursor = 0

    function currentOrg() {
        if (!profile?.orgs?.length) return null
        return profile.orgs.find(org => String(org.id) === String(activeOrgId)) || profile.orgs[0]
    }

    function evaluateDevices(org) {
        if (!org) return {all: [], visible: []}
        const all = org.devices.map(device => {
            const status = deviceStatus(device)
            const searchText = `${device.name} #${device.id} ${status.label}`.toLowerCase()
            const statusOk = statusFilter === 'all' || status.key === statusFilter
            const queryOk = !filterQuery || searchText.includes(filterQuery)
            const visible = statusOk && queryOk
            const connectable = Boolean(device.online && !device.busy)
            return {device, status, searchText, visible, connectable}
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

    function buildPalette({theme = 'light'} = {}) {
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
            for (const device of itemOrg.devices) {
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
                    iconName: 'org',
                })
            }
        }
        if (org?.role === 'owner') {
            rawCommands.push(
                {action: 'pair-device', title: '添加设备', keywords: '添加设备 配对码', iconName: 'plus'},
                {action: 'invite-member', title: '邀请成员', keywords: '邀请成员 邀请码', iconName: 'users'}
            )
        }
        const inTeam = activeView === 'team'
        rawCommands.push(
            {
                action: 'toggle-theme',
                title: '切换浅色 / 深色主题',
                keywords: '切换浅色 / 深色主题 theme',
                iconName: theme === 'dark' ? 'sun' : 'moon',
            },
            {action: 'create-org', title: '创建组织', keywords: '创建组织', iconName: 'org'},
            {action: 'join-org', title: '加入组织', keywords: '加入组织', iconName: 'plus'},
            {
                action: 'toggle-view',
                title: inTeam ? '我的设备' : '组织管理',
                keywords: inTeam ? '我的设备' : '组织管理',
                iconName: inTeam ? 'monitor' : 'users',
            },
            {action: 'change-password', title: '修改密码', keywords: '修改密码', iconName: 'key'}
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

    function snapshot({theme = 'light'} = {}) {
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
                showEnrollTile: false,
                inspector: {mode: 'none'},
                palette: buildPalette({theme}),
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
                showEnrollTile: false,
                inspector: {mode: 'none'},
                palette: buildPalette({theme}),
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

        const {all, visible} = evaluateDevices(org)
        const devices = all.map(entry => ({
            ...entry,
            selected: entry.visible && entry.device.id === selectedDeviceId,
        }))
        const visibleDevices = devices.filter(entry => entry.visible)
        const selectedEntry = visibleDevices.find(entry => entry.device.id === selectedDeviceId) || null

        let inspector
        if (activeView === 'team') {
            inspector = {
                mode: 'org',
                heading: '组织检查器',
                chip: roleLabel,
                orgName: org.name,
                roleLabel,
                membersLabel: isOwner ? `${org.members.length} 人` : '已加入',
                devicesLabel: `${stats.all} 台`,
                onlineLabel: `${stats.online} 台`,
            }
        } else if (selectedEntry) {
            inspector = {
                mode: 'device',
                heading: '设备检查器',
                chip: '#' + selectedEntry.device.id,
                device: selectedEntry.device,
                status: selectedEntry.status,
                orgName: org.name,
                connectable: selectedEntry.connectable,
            }
        } else {
            inspector = {
                mode: 'empty',
                heading: stats.all === 0 ? '接入向导' : '设备检查器',
                chip: '0 台',
                orgName: org.name,
                roleLabel,
            }
        }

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
            showEnrollTile:
                viewMode === 'grid' &&
                isOwner &&
                stats.all > 0 &&
                statusFilter === 'all' &&
                !filterQuery,
            inspector,
            palette: buildPalette({theme}),
        }
    }

    function setProfile(nextProfile, preferredOrgId) {
        profile = nextProfile || null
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
        movePalette(delta, options) {
            const pal = buildPalette(options)
            if (!pal.actionableCount) {
                paletteCursor = 0
                return 0
            }
            paletteCursor =
                (((pal.activeActionIndex + delta) % pal.actionableCount) + pal.actionableCount) %
                pal.actionableCount
            return paletteCursor
        },
        activePaletteItem(options) {
            const pal = buildPalette(options)
            return pal.actionableItems[pal.activeActionIndex] || null
        },
        async refresh(preferredOrgId, {sessionOpen = false} = {}) {
            const req = ++refreshNumber
            const next = (await request('session')) || null
            if (req !== refreshNumber || sessionOpen) {
                return {changed: false, snapshot: snapshot()}
            }
            const hasPreferred = preferredOrgId !== undefined && preferredOrgId !== null
            if (
                !hasPreferred &&
                profile !== undefined &&
                JSON.stringify(next) === JSON.stringify(profile)
            ) {
                return {changed: false, snapshot: snapshot()}
            }
            setProfile(next, preferredOrgId)
            return {changed: true, snapshot: snapshot()}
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
            }
        },
    }
}
