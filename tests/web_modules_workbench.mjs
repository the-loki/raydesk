import {
    createWorkbench,
    deviceArtKey,
    deviceMonogram,
    deviceStatus,
    fuzzyMatch,
} from '../web/workbench.js'
import {assert, test} from './web_modules_support.mjs'

function sampleProfile() {
    return {
        id: 7,
        name: 'alice',
        orgs: [
            {
                id: 10,
                name: '默认组织',
                role: 'owner',
                members: [{id: 7, name: 'alice', role: 'owner'}],
                devices: [],
            },
            {
                id: 20,
                name: '渲染集群',
                role: 'owner',
                members: [
                    {id: 7, name: 'alice', role: 'owner'},
                    {id: 8, name: 'bobby', role: 'member'},
                ],
                devices: [
                    {id: 101, name: 'Studio-Node', online: true, busy: false},
                    {id: 102, name: 'Render-Node-02', online: false, busy: false},
                    {id: 103, name: 'Build-Server-03', online: true, busy: false},
                    {id: 104, name: 'Encode-Rig-04', online: true, busy: true},
                ],
            },
        ],
    }
}

test('workbench converges selection, arrow navigation, quick connect, and concise status labels', () => {
    const wb = createWorkbench()
    wb.setProfile(sampleProfile(), 20)

    let snap = wb.snapshot()
    assert.equal(snap.activeOrg.id, 20)
    assert.deepEqual(snap.stats, {all: 4, online: 2, busy: 1, offline: 1})
    assert.deepEqual(
        snap.devices.map(d => d.device.id),
        [101, 103, 104, 102],
        'Expected idle machines sorted before busy and offline machines'
    )
    assert.deepEqual(snap.activeOrg.summary, {memberCount: 2, deviceCount: 4, onlineCount: 2})
    assert.equal(snap.selectedDeviceId, 101)

    // Filtering by search query hides Studio-Node (101) and converges onto Build-Server-03 (103).
    wb.setFilterQuery('Build-Server')
    snap = wb.snapshot()
    assert.deepEqual(
        snap.visibleDevices.map(d => d.device.id),
        [103]
    )
    assert.equal(snap.selectedDeviceId, 103)
    assert.equal(wb.quickConnectTarget()?.id, 103)

    // Filtering to offline devices only converges onto Render-Node-02 (102); Enter must never hit hidden online machines.
    wb.resetFilters()
    wb.setStatusFilter('offline')
    snap = wb.snapshot()
    assert.deepEqual(
        snap.visibleDevices.map(d => d.device.id),
        [102]
    )
    assert.equal(snap.selectedDeviceId, 102)
    assert.equal(wb.quickConnectTarget(), null)

    // Arrow navigation wraps exclusively within visible filtered devices.
    wb.setStatusFilter('idle')
    snap = wb.snapshot()
    assert.equal(snap.statusFilter, 'online')
    assert.deepEqual(
        snap.visibleDevices.map(d => d.device.id),
        [101, 103]
    )
    assert.equal(snap.selectedDeviceId, 101)
    assert.equal(wb.moveSelection(1), 103)
    assert.equal(wb.quickConnectTarget()?.id, 103)
    assert.equal(wb.moveSelection(1), 101)
    assert.equal(wb.moveSelection(-1), 103)

    // Zero-match filter clears selectedDeviceId cleanly.
    wb.setFilterQuery('no-such-host')
    snap = wb.snapshot()
    assert.equal(snap.visibleDevices.length, 0)
    assert.equal(snap.selectedDeviceId, null)
    assert.equal(snap.showFilterEmpty, true)
    assert.equal(wb.moveSelection(1), null)
    assert.equal(wb.quickConnectTarget(), null)
})

test('workbench preserves manual selection across refreshes and resets filters on organization switch', async () => {
    let current = sampleProfile()
    const calls = []
    const wb = createWorkbench({
        async request(path, data, method) {
            calls.push({path, data, method})
            if (path === 'session') return structuredClone(current)
            if (path === 'orgs/20/pairings') return {code: 'PAIR-CODE-123456789012345678901234'}
            return {}
        },
    })

    await wb.refresh(20)
    wb.selectDevice(102)
    assert.equal(wb.snapshot().selectedDeviceId, 102)

    // Subsequent poll with new busy flag on another machine keeps user's manual selection 102.
    current.orgs[1].devices[2].busy = true
    await wb.refresh()
    assert.equal(wb.snapshot().selectedDeviceId, 102)

    const issued = await wb.issueCode(true)
    assert.equal(issued.label, '配对码')
    assert.equal(issued.orgName, '渲染集群')

    // Switching organization resets active filters and converges selection in the destination organization.
    wb.setFilterQuery('Render')
    wb.selectOrg(10)
    const emptyOrgSnap = wb.snapshot()
    assert.equal(emptyOrgSnap.activeOrg.id, 10)
    assert.equal(emptyOrgSnap.statusFilter, 'all')
    assert.equal(emptyOrgSnap.filterQuery, '')
    assert.equal(emptyOrgSnap.selectedDeviceId, null)
    assert.equal(emptyOrgSnap.showEmptyFleet, true)
})

test('workbench formats unified device status, monograms, art keys, and cross-org command palette', () => {
    const wb = createWorkbench()
    wb.setProfile(sampleProfile(), 10)
    wb.openPalette()

    let pal = wb.snapshot().palette
    assert.equal(pal.open, true)
    assert.equal(pal.deviceItems.length, 4)
    assert.ok(
        pal.commandItems.some(cmd => cmd.action === 'switch-org' && cmd.orgId === 20 && cmd.title.includes('渲染集群')),
        'Expected cross-organization switch command for inactive organization'
    )
    assert.ok(
        !pal.commandItems.some(cmd => cmd.action === 'switch-org' && cmd.orgId === 10),
        'Active organization should not appear as a switch target'
    )

    wb.movePalette(3)
    assert.equal(wb.snapshot().palette.activeActionIndex, 3)

    wb.setPaletteQuery('Studio-Node')
    pal = wb.snapshot().palette
    assert.equal(pal.activeActionIndex, 0)
    const active = wb.activePaletteItem()
    assert.equal(active.kind, 'device')
    assert.equal(active.device.name, 'Studio-Node')
    assert.equal(active.orgId, 20)

    wb.setPaletteQuery('切换组织 渲染集群')
    const switchCmd = wb.activePaletteItem()
    assert.equal(switchCmd.kind, 'command')
    assert.equal(switchCmd.action, 'switch-org')
    assert.equal(switchCmd.orgId, 20)

    assert.equal(deviceStatus({online: false, busy: false}).label, '离线')
    assert.equal(deviceStatus({online: true, busy: true}).label, '占用中')
    assert.equal(deviceStatus({online: true, busy: false}).label, '空闲')
    assert.equal(deviceMonogram('Studio Linux 工作站'), 'SL')
    assert.equal(deviceMonogram('RTX 渲染节点'), 'RT')
    assert.equal(deviceMonogram('Render-Node-02'), 'RN')
    assert.equal(deviceMonogram('Library'), 'LI')
    assert.equal(deviceMonogram('测试工作站'), '测试')
    assert.equal(deviceMonogram('机房 Linux'), '机L')
    assert.equal(deviceMonogram(' '), 'RD')
    assert.equal(deviceArtKey({id: 2, online: true, busy: true}), 'build')
    assert.ok(['archive', 'shader'].includes(deviceArtKey({id: 9, online: false, busy: false})))
    assert.ok(['workstation', 'render', 'creative'].includes(deviceArtKey({id: 4, online: true, busy: false})))
    assert.equal(fuzzyMatch('sn', 'Studio-Node'), true)
    assert.equal(fuzzyMatch('zzz', 'Studio-Node'), false)
})

// A server whose session responses are answered by hand, so tests decide how requests overlap.
function createSlowServer() {
    const pending = []
    return {
        sessionRequests: 0,
        request(path) {
            if (path !== 'session') return Promise.resolve({})
            this.sessionRequests++
            return new Promise((resolve, reject) => pending.push({resolve, reject}))
        },
        waiting: () => pending.length,
        async answer(profile) {
            pending.shift().resolve(structuredClone(profile))
            await settle()
        },
        async fail(message) {
            pending.shift().reject(new Error(message))
            await settle()
        },
    }
}

async function settle() {
    for (let i = 0; i < 20; i++) await Promise.resolve()
}

function profileWithNewOrg() {
    const profile = sampleProfile()
    profile.orgs.push({id: 30, name: '新组织', role: 'owner', members: [], devices: []})
    return profile
}

test('workbench switches to a new organization even when a poll was already under way', async () => {
    const server = createSlowServer()
    const wb = createWorkbench({request: path => server.request(path)})
    wb.setProfile(sampleProfile(), 10)

    const poll = wb.refresh()
    const afterCreate = wb.refresh(30)
    const nextPoll = wb.refresh()
    assert.equal(server.waiting(), 1, 'Expected a single session request at a time')

    // The poll was answered before the organization existed; its answer must not end the switch.
    await server.answer(sampleProfile())
    await poll
    assert.equal(wb.snapshot().activeOrg.id, 10)
    assert.equal(server.waiting(), 1, 'Expected one shared follow-up request')

    await server.answer(profileWithNewOrg())
    await Promise.all([afterCreate, nextPoll])
    assert.equal(wb.snapshot().activeOrg.id, 30)
    assert.equal(server.sessionRequests, 2)
})

test('workbench retries the switch to a new organization after a failed refresh, unless another one is chosen', async () => {
    const server = createSlowServer()
    const wb = createWorkbench({request: path => server.request(path)})
    wb.setProfile(sampleProfile(), 10)

    const failed = wb.refresh(30)
    await server.fail('网络中断')
    await assert.rejects(() => failed, /网络中断/)
    const retried = wb.refresh()
    await server.answer(profileWithNewOrg())
    await retried
    assert.equal(wb.snapshot().activeOrg.id, 30)

    const abandoned = wb.refresh(10)
    wb.selectOrg(20)
    await server.answer(profileWithNewOrg())
    await abandoned
    assert.equal(wb.snapshot().activeOrg.id, 20)
})

test('workbench applies every response when the server is slower than the polling interval', async () => {
    const server = createSlowServer()
    const wb = createWorkbench({request: path => server.request(path)})
    wb.setProfile(sampleProfile(), 20)

    for (const name of ['第一次', '第二次', '第三次']) {
        // Two polls start before the answer to the current request arrives.
        const polls = [wb.refresh(), wb.refresh()]
        const profile = sampleProfile()
        profile.orgs[1].devices[0].name = name
        await server.answer(profile)
        assert.equal(
            wb.snapshot().devices.some(entry => entry.device.name === name),
            true,
            `Expected the answer "${name}" to be applied`
        )
        assert.ok(server.waiting() <= 1)
        polls.forEach(poll => poll.catch(() => {}))
    }
})

test('workbench keeps reporting an unrendered profile until the page has drawn it', async () => {
    let current = sampleProfile()
    const wb = createWorkbench({request: async () => structuredClone(current)})

    await wb.refresh()
    assert.equal(wb.needsRender(), true)
    wb.markRendered()
    await wb.refresh()
    assert.equal(wb.needsRender(), false, 'An identical profile needs no redraw')

    // The page leaves this change undrawn because a control session covers it.
    current.orgs[0].name = '改名后的组织'
    await wb.refresh()
    await wb.refresh()
    assert.equal(wb.needsRender(), true)
    wb.markRendered()
    assert.equal(wb.needsRender(), false)
})

test('workbench hides owner data from members and validates account forms before sending', async () => {
    const sent = []
    const wb = createWorkbench({
        async request(path, data) {
            sent.push({path, data})
            return path === 'orgs' ? {id: 99} : undefined
        },
    })
    wb.setProfile({
        id: 8,
        name: 'bobby',
        orgs: [{id: 20, name: '渲染集群', role: 'member', members: [], devices: []}],
    })
    assert.equal(wb.snapshot().activeOrg.isOwner, false)
    assert.equal(wb.snapshot().activeOrg.summary.memberCount, null)

    await assert.rejects(
        () => wb.changePassword({currentPassword: 'old', newPassword: 'a', confirmPassword: 'b'}),
        /两次输入的新密码不一致/
    )
    assert.equal(sent.length, 0)
    await wb.changePassword({currentPassword: 'old', newPassword: 'same', confirmPassword: 'same'})
    assert.equal((await wb.createOrg('  新团队 ')).id, 99)
    assert.equal(sent.at(-1).data.name, '新团队')
})
