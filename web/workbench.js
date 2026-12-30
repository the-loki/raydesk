import {otherLanguages, t} from './i18n.js'

export function deviceStatus(device) {
    if (!device.online) {
        return {
            key: 'offline',
            state: 'offline',
            label: t('devices.offline'),
            dot: 'dot-offline',
            badge: 'stage-badge-offline',
        }
    }
    if (device.busy) {
        return {
            key: 'busy',
            state: 'busy',
            label: t('devices.busy'),
            dot: 'dot-warn',
            badge: 'stage-badge-busy',
        }
    }
    return {
        key: 'online',
        state: 'idle',
        label: t('devices.available'),
        dot: 'dot-online',
        badge: 'stage-badge-idle',
    }
}

// Same rule as the desktop app, so a machine carries the same letters everywhere.
export function deviceMonogram(name) {
    const text = String(name || '')
    const [first, second] = (text.match(/[\p{Alphabetic}\p{N}]+/gu) || []).map(word => [...word])
    let letters = [...text.replace(/\s/g, '')].slice(0, 2)
    if (second) {
        const latinThenOther = /[A-Za-z0-9]/.test(first[0]) && second[0] > '\x7f'
        letters = latinThenOther && first.length > 1 ? first.slice(0, 2) : [first[0], second[0]]
    }
    return letters.join('').toUpperCase() || 'RD'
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
                if (
                    !fuzzyMatch(
                        paletteQuery,
                        device.name,
                        '#' + device.id,
                        itemOrg.name,
                        status.label
                    )
                ) {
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
                    title: t('palette.switch_org', {name: targetOrg.name}),
                    keywords: t('palette.keywords.switch_org', {name: targetOrg.name}),
                    iconName: 'building',
                    meta: t('palette.organization'),
                })
            }
        }
        if (org?.role === 'owner') {
            rawCommands.push(
                {
                    action: 'pair-device',
                    title: t('palette.add_device'),
                    keywords: t('palette.keywords.add_device'),
                    iconName: 'plus',
                    meta: t('members.owner'),
                },
                {
                    action: 'invite-member',
                    title: t('palette.invite_member'),
                    keywords: t('palette.keywords.invite'),
                    iconName: 'users',
                    meta: t('members.owner'),
                }
            )
        }
        const inTeam = activeView === 'team'
        rawCommands.push(
            {
                action: 'create-org',
                title: t('org.create'),
                keywords: t('palette.keywords.create_org'),
                iconName: 'building',
                meta: t('palette.workspace'),
            },
            {
                action: 'join-org',
                title: t('org.join'),
                keywords: t('palette.keywords.join_org'),
                iconName: 'plus',
                meta: t('palette.workspace'),
            },
            {
                action: 'toggle-view',
                title: inTeam ? t('palette.go_devices') : t('palette.go_org'),
                keywords: inTeam ? t('devices.title') : t('org.title'),
                iconName: inTeam ? 'monitor' : 'users',
                meta: t('palette.navigation'),
            },
            {
                action: 'change-password',
                title: t('account.change_password'),
                keywords: t('palette.keywords.password'),
                iconName: 'key',
                meta: t('palette.account'),
            },
            ...otherLanguages.map(language => ({
                action: 'switch-language',
                locale: language.locale,
                title: language.switch,
                keywords: t('palette.keywords.language'),
                iconName: 'edit',
                meta: language.name,
            }))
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
                roleLabel: item.role === 'owner' ? t('members.owner') : t('members.member'),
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
                palette: buildPalette(),
            }
        }

        const isOwner = org.role === 'owner'
        const roleLabel = isOwner ? t('members.owner') : t('members.member')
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
            filterQuery = String(query || '')
                .trim()
                .toLowerCase()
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
        async authenticate({signup, name, password, serverKey}) {
            await request(signup ? 'register' : 'login', {
                name: String(name || '').trim(),
                password,
                serverKey: String(serverKey || '').trim() || undefined,
            })
        },
        async logout() {
            await request('logout', {})
            setProfile(null)
        },
        async changePassword({currentPassword, newPassword, confirmPassword}) {
            if (newPassword !== confirmPassword) {
                throw new Error(t('account.password_mismatch'))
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
            const label = pair ? t('code.pairing') : t('code.invite')
            return {
                code,
                orgName: org.name,
                label,
                copyLabel: pair ? t('code.copy_pairing') : t('code.copy_invite'),
                title: pair ? t('devices.add') : t('members.invite'),
                description: pair ? t('code.pairing_help') : t('code.invite_help'),
            }
        },
    }
}
