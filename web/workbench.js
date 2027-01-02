import {t} from './i18n.js'

export function computerState({online, busy}) {
    if (!online) return 'offline'
    return busy ? 'busy' : 'available'
}

export const isCallable = ({state}) => state === 'available' || state === 'recent'

/**
 * The computer that someone means who typed this much of its name: the one with exactly this name,
 * or else the first that can be connected to.
 */
export function meant(computers, part) {
    const wanted = part.toLowerCase()
    const named = computers.filter(({device}) => device.name.toLowerCase().includes(wanted))
    const exact = named.filter(({device}) => device.name.toLowerCase() === wanted)
    const online = named.filter(({state}) => state !== 'offline')
    return (exact.find(isCallable) || exact[0] || online.find(isCallable) || online[0])?.device
}

/** What the server says about the account, the page that is open, and every request behind them. */
export function createWorkbench({request} = {}) {
    let profile
    let organizationId = null
    let wantedOrgId = null
    let view = 'computers'
    let refreshing = null
    let nextRefresh = null
    let rendered = false

    const currentOrg = () =>
        profile?.orgs.find(org => org.id === organizationId) || profile?.orgs[0] || null

    function computers() {
        const several = profile.orgs.length > 1
        const list = profile.orgs.flatMap(org =>
            org.devices.map(device => ({
                device,
                state: computerState(device),
                organization: several ? org.name : '',
                owner: org.role === 'owner',
            }))
        )
        // The server lists devices by name, which stays the order among equals.
        return list.sort((a, b) => Number(b.device.online) - Number(a.device.online))
    }

    function snapshot() {
        const organizations = (profile?.orgs || []).map(org => ({
            id: org.id,
            name: org.name,
            owner: org.role === 'owner',
            members: org.members,
        }))
        return {
            account: profile ? {id: profile.id, name: profile.name} : null,
            view,
            organizations,
            organization: organizations.find(org => org.id === currentOrg()?.id) || null,
            computers: profile ? computers() : [],
        }
    }

    function setProfile(next, preferredOrgId = organizationId) {
        profile = next || null
        rendered = false
        organizationId = preferredOrgId
        organizationId = currentOrg()?.id ?? null
    }

    async function loadProfile() {
        const asked = wantedOrgId
        const next = (await request('session')) || null
        const preferred = asked === wantedOrgId ? asked : null
        if (preferred !== null) wantedOrgId = null
        else if (profile !== undefined && JSON.stringify(next) === JSON.stringify(profile)) return
        setProfile(next, preferred ?? undefined)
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

    const issue = async (org, kind) => (await request('orgs/' + org + '/' + kind, {})).code

    return {
        setProfile,
        snapshot,
        setView(next) {
            view = next
        },
        refresh,
        computer: id => profile?.orgs.flatMap(org => org.devices).find(device => device.id === id),
        selectOrganization(id) {
            wantedOrgId = null
            organizationId = id
        },
        // Whether the profile changed since the page last drew it.
        needsRender: () => !rendered,
        markRendered() {
            rendered = true
        },
        authenticate: ({signup, name, password, serverKey, remember}) =>
            request(signup ? 'register' : 'login', {
                name: name.trim(),
                password,
                serverKey: serverKey || undefined,
                remember,
            }),
        logout: () => request('logout', {}),
        async changePassword({currentPassword, newPassword, confirmPassword}) {
            if (newPassword !== confirmPassword) {
                throw new Error(t('account.password_mismatch'))
            }
            await request('password', {currentPassword, newPassword})
            setProfile(null)
        },
        createOrg: name => request('orgs', {name: name.trim()}),
        joinOrg: code => request('join', {code: code.trim()}),
        renameDevice: (id, name) => request('devices/' + id, {name: name.trim()}),
        forgetDevice: id => request('devices/' + id, null, 'DELETE'),
        removeMember: (orgId, memberId) =>
            request('orgs/' + orgId + '/members/' + memberId, null, 'DELETE'),
        issuePairing: orgId => issue(orgId, 'pairings'),
        issueInvite: () => issue(currentOrg().id, 'invites'),
    }
}
