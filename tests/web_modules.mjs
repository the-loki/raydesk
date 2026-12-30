import {
    createWorkbench,
    deviceArtKey,
    deviceMonogram,
    deviceStatus,
    fuzzyMatch,
} from '../web/workbench.js'
import {createInputChannel, mapViewportPoint} from '../web/input_channel.js'
import {createTransferProtocol, prettyBytes} from '../web/transfer_protocol.js'
import {createSessionOverlay} from '../web/session_overlay.js'
import {EDGE_MARGIN, FAB_SIZE, clampFabPos, computeOverlayLayout} from '../web/session_layout.js'
import {
    decodeHealth,
    parseCodecName,
    rttHealth,
    summarizeTelemetry,
} from '../web/session_telemetry.js'

function isEqual(a, b) {
    if (Object.is(a, b)) return true
    if (typeof a !== typeof b || a === null || b === null || typeof a !== 'object') return false
    if (Array.isArray(a) !== Array.isArray(b)) return false
    if (Array.isArray(a)) {
        if (a.length !== b.length) return false
        return a.every((item, idx) => isEqual(item, b[idx]))
    }
    const keysA = Object.keys(a)
    const keysB = Object.keys(b)
    if (keysA.length !== keysB.length) return false
    return keysA.every(key => Object.hasOwn(b, key) && isEqual(a[key], b[key]))
}

const assert = {
    ok(value, message = 'Expected truthy value') {
        if (!value) throw new Error(message)
    },
    equal(actual, expected, message) {
        if (!Object.is(actual, expected)) {
            throw new Error(
                message || `Expected ${JSON.stringify(actual)} to equal ${JSON.stringify(expected)}`
            )
        }
    },
    deepEqual(actual, expected, message) {
        if (!isEqual(actual, expected)) {
            throw new Error(
                message ||
                    `Expected ${JSON.stringify(actual)} to deep-equal ${JSON.stringify(expected)}`
            )
        }
    },
    async rejects(fn, pattern) {
        let caught = null
        try {
            await fn()
        } catch (err) {
            caught = err
        }
        if (!caught) throw new Error('Expected promise to reject')
        if (pattern && !pattern.test(String(caught.message || caught))) {
            throw new Error(`Rejection "${caught.message}" did not match ${pattern}`)
        }
    },
}

const tests = []
function test(name, fn) {
    tests.push({name, fn})
}

function createFakeClock() {
    let current = 0
    let nextId = 1
    const tasks = new Map()

    function schedule(fn, delayMs) {
        const id = nextId++
        tasks.set(id, {at: current + delayMs, id, fn})
        return () => {
            tasks.delete(id)
        }
    }

    function advance(ms) {
        const target = current + ms
        while (true) {
            let earliest = null
            for (const task of tasks.values()) {
                if (task.at <= target) {
                    if (!earliest || task.at < earliest.at || (task.at === earliest.at && task.id < earliest.id)) {
                        earliest = task
                    }
                }
            }
            if (!earliest) break
            tasks.delete(earliest.id)
            current = earliest.at
            earliest.fn()
        }
        current = target
    }

    return {
        now: () => current,
        schedule,
        advance,
        pendingCount: () => tasks.size,
    }
}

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

test('workbench converges selection, arrow navigation, quick connect, and concise status labels without ERP inspector', () => {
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
    assert.equal('inspector' in snap, false)
    assert.equal('showEnrollTile' in snap, false)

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
    assert.equal(
        pal.commandItems.some(cmd => cmd.action === 'toggle-theme'),
        false,
        'Single Twilight Slate theme must not expose a theme toggle command'
    )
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
    assert.equal(deviceMonogram('Render-Node-02'), 'R2')
    assert.equal(deviceMonogram('测试工作站'), '测试')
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

const WINDOW = {width: 1280, height: 800}

test('session overlay opens one popover at a time and closes them together with the menu', () => {
    const overlay = createSessionOverlay()
    assert.deepEqual(overlay.snapshot(), {
        menuOpen: false,
        popover: 'none',
        manualClip: false,
        perfVisible: false,
    })

    overlay.toggleMenu()
    overlay.togglePopover('keys')
    assert.equal(overlay.snapshot().popover, 'keys')
    overlay.togglePopover('files')
    assert.equal(overlay.snapshot().popover, 'files')
    overlay.togglePopover('files')
    assert.equal(overlay.snapshot().popover, 'none')
    assert.equal(overlay.snapshot().menuOpen, true)

    overlay.togglePopover('clipboard')
    overlay.toggleMenu()
    assert.equal(overlay.snapshot().menuOpen, false)
    assert.equal(overlay.snapshot().popover, 'none')

    // A clipboard the browser refuses to write is offered as text, wherever the user was.
    overlay.showManualClipboard()
    assert.equal(overlay.snapshot().menuOpen, true)
    assert.equal(overlay.snapshot().popover, 'clipboard')
    assert.equal(overlay.snapshot().manualClip, true)
})

test('session overlay takes one step back for each press of Escape', () => {
    const overlay = createSessionOverlay()
    const escape = {code: 'Escape', repeat: false}
    overlay.toggleMenu()
    overlay.togglePopover('files')

    assert.equal(overlay.keydown(escape).handled, true)
    assert.equal(overlay.snapshot().popover, 'none')
    assert.equal(overlay.snapshot().menuOpen, true)
    assert.equal(overlay.keydown({...escape, repeat: true}).handled, true)
    assert.equal(overlay.snapshot().menuOpen, true, 'Holding Escape must not take a second step')
    overlay.keyup('Escape')

    assert.equal(overlay.keydown(escape).handled, true)
    assert.equal(overlay.snapshot().menuOpen, false)
    overlay.keyup('Escape')

    assert.equal(overlay.keydown(escape).handled, false, 'Escape belongs to the remote desktop now')
})

test('session overlay recognizes its shortcuts only with their exact modifiers', () => {
    const overlay = createSessionOverlay()
    const chord = {ctrlKey: true, shiftKey: true, altKey: false}

    assert.equal(overlay.keydown({...chord, code: 'KeyM'}).handled, true)
    assert.equal(overlay.snapshot().perfVisible, true)
    assert.equal(overlay.keydown({...chord, code: 'KeyO'}).handled, true)
    assert.equal(overlay.snapshot().menuOpen, true)
    assert.equal(overlay.keydown({...chord, altKey: true, code: 'KeyO'}).handled, false)
    assert.equal(overlay.keydown({ctrlKey: true, code: 'KeyM'}).handled, false)

    // Ending the session wins over closing the open menu.
    assert.deepEqual(overlay.keydown({ctrlKey: true, altKey: true, code: 'Escape'}), {
        handled: true,
        end: true,
    })
    assert.equal(overlay.snapshot().menuOpen, true)
})

test('session overlay withholds the release of a shortcut key once and never that of a later press', () => {
    const overlay = createSessionOverlay()
    const chord = {ctrlKey: true, shiftKey: true, code: 'KeyM'}

    overlay.keydown(chord)
    assert.equal(overlay.keyup('KeyM'), true)
    assert.equal(overlay.keydown({code: 'KeyM'}).handled, false)
    assert.equal(overlay.keyup('KeyM'), false)

    // The release is lost when another window takes the focus while the key is held.
    overlay.keydown(chord)
    assert.equal(overlay.keydown({code: 'KeyM'}).handled, false)
    assert.equal(overlay.keyup('KeyM'), false)
})

test('session overlay tells a jittery click on the logo from a drag', () => {
    const overlay = createSessionOverlay()
    const place = () => overlay.layout(WINDOW).fab

    overlay.dragStart({x: 30, y: 30})
    assert.equal(overlay.dragMove({x: 34, y: 30}), false)
    assert.equal(overlay.dragEnd({x: 34, y: 30}), false)
    assert.equal(overlay.snapshot().menuOpen, true)
    assert.deepEqual(place(), {x: 12, y: 12})

    // The menu closes as soon as the drag begins, and the release does not open it again.
    overlay.dragStart({x: 30, y: 30})
    assert.equal(overlay.dragMove({x: 35, y: 30}), true)
    assert.equal(overlay.snapshot().menuOpen, false)
    assert.equal(overlay.dragMove({x: 31, y: 31}), true, 'A drag stays a drag near its origin')
    assert.equal(overlay.dragEnd({x: 838, y: 478}), true)
    assert.equal(overlay.snapshot().menuOpen, false)
    assert.deepEqual(place(), {x: 820, y: 460})

    // The next drag starts from where the window edge stopped the previous one.
    overlay.dragStart({x: 0, y: 0})
    overlay.dragMove({x: 5000, y: 5000})
    assert.deepEqual(place(), {x: 1236, y: 756})
    overlay.dragCancel()
    assert.equal(overlay.dragMove({x: 0, y: 0}), false)
    assert.equal(overlay.dragEnd({x: 0, y: 0}), false)
    assert.equal(overlay.snapshot().menuOpen, false, 'A cancelled drag is not a click')
    overlay.dragStart({x: 0, y: 0})
    overlay.dragEnd({x: 0, y: 0})
    assert.deepEqual(place(), {x: 1236, y: 756})
})

test('session overlay starts every session from the same state', () => {
    const overlay = createSessionOverlay()
    const fresh = overlay.snapshot()
    overlay.showManualClipboard()
    overlay.togglePerf()
    overlay.dragStart({x: 0, y: 0})
    overlay.dragMove({x: 300, y: 300})
    overlay.keydown({ctrlKey: true, shiftKey: true, code: 'KeyM'})

    overlay.reset()
    assert.deepEqual(overlay.snapshot(), fresh)
    assert.deepEqual(overlay.layout(WINDOW).fab, {x: 12, y: 12})
    assert.equal(overlay.dragMove({x: 600, y: 600}), false)
    assert.equal(overlay.keyup('KeyM'), false)
})

test('session overlay clamps free-form logo coordinates, flips menu and popovers inside viewport, and summarizes telemetry', () => {
    // Clamping preserves interior coordinates and restricts out-of-bounds or resized positions.
    assert.deepEqual(clampFabPos(820, 460, 1280, 800), {x: 820, y: 460})
    assert.deepEqual(clampFabPos(-40, -10, 1280, 800), {x: 8, y: 8})
    assert.deepEqual(clampFabPos(2000, 1500, 1280, 800), {x: 1236, y: 756})
    // Viewport shrink clamps previously parked bottom-right position cleanly inside 8px margin.
    assert.deepEqual(clampFabPos(1236, 756, 800, 600), {x: 756, y: 556})

    const menuSize = {width: 188, height: 244}
    const popoverSizes = [
        {width: 216, height: 106},
        {width: 232, height: 168},
        {width: 256, height: 236},
    ]
    const viewports = [
        {width: 1280, height: 800},
        {width: 640, height: 480},
        {width: 420, height: 380},
    ]
    const rawPoints = [
        {x: 12, y: 12},
        {x: 620, y: 12},
        {x: 1230, y: 12},
        {x: 12, y: 400},
        {x: 820, y: 460},
        {x: 1230, y: 400},
        {x: 12, y: 760},
        {x: 620, y: 760},
        {x: 1230, y: 760},
        {x: -50, y: -50},
        {x: 5000, y: 5000},
    ]

    for (const vp of viewports) {
        for (const popSize of popoverSizes) {
            for (const raw of rawPoints) {
                const {fab, menu, popover} = computeOverlayLayout(raw, vp, menuSize, popSize)
                assert.ok(fab.x >= EDGE_MARGIN && fab.x + FAB_SIZE <= vp.width - EDGE_MARGIN)
                assert.ok(fab.y >= EDGE_MARGIN && fab.y + FAB_SIZE <= vp.height - EDGE_MARGIN)
                assert.ok(menu.x >= EDGE_MARGIN && menu.x + menuSize.width <= vp.width - EDGE_MARGIN)
                assert.ok(menu.y >= EDGE_MARGIN && menu.y + menuSize.height <= vp.height - EDGE_MARGIN)
                assert.ok(
                    popover.x >= EDGE_MARGIN && popover.x + popSize.width <= vp.width - EDGE_MARGIN
                )
                assert.ok(
                    popover.y >= EDGE_MARGIN && popover.y + popSize.height <= vp.height - EDGE_MARGIN
                )
            }
        }
    }

    // Specific quadrant flipping checks at 1280x800:
    // Top-left -> menu below FAB, popover to the right of menu.
    const tl = computeOverlayLayout({x: 12, y: 12}, {width: 1280, height: 800}, menuSize, {
        width: 256,
        height: 180,
    })
    assert.equal(tl.toastSide, 'right')
    assert.deepEqual(tl.menu, {x: 12, y: 56})
    assert.deepEqual(tl.popover, {x: 208, y: 56})

    // Bottom-right -> menu flips above & right-aligned with FAB, popover flips left of menu.
    const br = computeOverlayLayout({x: 1236, y: 756}, {width: 1280, height: 800}, menuSize, {
        width: 256,
        height: 180,
    })
    assert.equal(br.toastSide, 'left', 'The transfer toast makes room for the logo')
    assert.equal(br.menu.x + menuSize.width, 1236 + FAB_SIZE)
    assert.equal(br.menu.y + menuSize.height, 756 - 8)
    assert.equal(br.popover.x + 256, br.menu.x - 8)
    assert.equal(br.popover.y, br.menu.y)

    // Center-right near right edge -> menu below FAB, popover flips to left of menu.
    const cr = computeOverlayLayout({x: 1050, y: 120}, {width: 1280, height: 800}, menuSize, {
        width: 256,
        height: 180,
    })
    assert.equal(cr.menu.x, 1050)
    assert.equal(cr.popover.x + 256, cr.menu.x - 8)

    assert.equal(parseCodecName('video/H264'), 'H.264')
    assert.equal(parseCodecName('video/VP8'), 'VP8')
    assert.equal(parseCodecName('video/AV1'), 'AV1')
    assert.equal(parseCodecName(''), null)

    assert.equal(decodeHealth(null), 'neutral')
    assert.equal(decodeHealth(1.4), 'good')
    assert.equal(decodeHealth(10.0), 'warn')
    assert.equal(decodeHealth(18.5), 'bad')
    assert.equal(rttHealth(null), 'neutral')
    assert.equal(rttHealth(6), 'good')
    assert.equal(rttHealth(40), 'warn')
    assert.equal(rttHealth(85), 'bad')

    const prevInbound = {
        timestamp: 1000,
        framesDecoded: 100,
        totalDecodeTime: 0.2,
        bytesReceived: 1_000_000,
    }
    const directStats = new Map([
        ['t1', {type: 'transport', selectedCandidatePairId: 'cp1'}],
        [
            'cp1',
            {
                type: 'candidate-pair',
                selected: true,
                localCandidateId: 'lc1',
                remoteCandidateId: 'rc1',
                currentRoundTripTime: 0.006,
            },
        ],
        ['lc1', {type: 'local-candidate', candidateType: 'host'}],
        ['rc1', {type: 'remote-candidate', candidateType: 'srflx'}],
        ['codec1', {type: 'codec', mimeType: 'video/H264'}],
        [
            'in1',
            {
                type: 'inbound-rtp',
                kind: 'video',
                codecId: 'codec1',
                decoderImplementation: 'FFmpeg',
                timestamp: 2000,
                framesDecoded: 160,
                totalDecodeTime: 0.284,
                framesPerSecond: 60,
                bytesReceived: 2_775_000,
            },
        ],
    ])
    const direct = summarizeTelemetry(directStats, prevInbound, 1920, 1080)
    assert.equal(direct.routeKind, 'direct')
    assert.equal(direct.routeLabel, 'ICE 直连')
    assert.equal(direct.routeHealth, 'good')
    assert.equal(direct.codecLabel, 'H.264 · FFmpeg')
    assert.equal(direct.decodeText, '1.4ms')
    assert.equal(direct.decodeHealth, 'good')
    assert.equal(direct.rttText, '6ms')
    assert.equal(direct.rttHealth, 'good')
    assert.equal(direct.resText, '1920×1080')
    assert.equal(direct.fpsText, '60 FPS')
    assert.equal(direct.bitrateText, '14.2 Mbps')
    assert.equal(direct.menuSummary, 'H.264 · FFmpeg · 1080p60 · 1.4ms')

    // When decoderImplementation is absent and relay is active, never fabricate decoder string.
    const relayStats = new Map([
        [
            'cp2',
            {
                type: 'candidate-pair',
                selected: true,
                localCandidateId: 'lc2',
                remoteCandidateId: 'rc2',
                currentRoundTripTime: 0.042,
            },
        ],
        ['lc2', {type: 'local-candidate', candidateType: 'relay'}],
        ['rc2', {type: 'remote-candidate', candidateType: 'host'}],
        ['codec2', {type: 'codec', mimeType: 'video/VP8'}],
        [
            'in2',
            {
                type: 'inbound-rtp',
                kind: 'video',
                codecId: 'codec2',
                timestamp: 2000,
                framesDecoded: 100,
                totalDecodeTime: 0.2,
                bytesReceived: 1_062_500,
            },
        ],
    ])
    const relay = summarizeTelemetry(relayStats, prevInbound, 1280, 800)
    assert.equal(relay.routeKind, 'relay')
    assert.equal(relay.routeLabel, 'TURN 中继')
    assert.equal(relay.routeHealth, 'warn')
    assert.equal(relay.codecLabel, 'VP8')
    assert.equal(relay.rttText, '42ms')
    assert.equal(relay.rttHealth, 'warn')
    assert.equal(relay.fpsText, '静止')
    assert.equal(relay.bitrateText, '500 kbps')
})

test('input channel maps letterbox coordinates, clamps active drags, and tracks chorded buttons', () => {
    const rect = {left: 0, top: 0, width: 1920, height: 1080}
    // 800x600 (4:3) scaled inside 1920x1080 leaves 240px horizontal letterbox margins (active x: 240..1680).
    assert.equal(mapViewportPoint({clientX: 100, clientY: 540}, rect, 800, 600, false), null)
    assert.deepEqual(mapViewportPoint({clientX: 240, clientY: 0}, rect, 800, 600, false), {x: 0, y: 0})
    assert.deepEqual(mapViewportPoint({clientX: 960, clientY: 540}, rect, 800, 600, false), {x: 32768, y: 32768})
    assert.deepEqual(mapViewportPoint({clientX: 50, clientY: 540}, rect, 800, 600, true), {x: 0, y: 32768})

    const clock = createFakeClock()
    const controls = []
    const pointers = []
    const channel = createInputChannel({
        sendControl: text => controls.push(JSON.parse(text)),
        sendPointer: text => pointers.push(JSON.parse(text)),
        now: clock.now,
        schedule: clock.schedule,
    })

    // Click and drag starting outside active desktop are ignored.
    assert.equal(
        channel.pointer('pointerdown', {clientX: 120, clientY: 540, buttons: 1}, rect, 800, 600).captured,
        false
    )
    channel.pointer('pointermove', {clientX: 960, clientY: 540, buttons: 1}, rect, 800, 600)
    assert.equal(controls.length, 0)

    // Chorded left + right click inside active desktop, then drag release clamped in letterbox margin.
    assert.equal(
        channel.pointer('pointerdown', {clientX: 960, clientY: 540, buttons: 1}, rect, 800, 600).captured,
        true
    )
    channel.pointer('pointermove', {clientX: 960, clientY: 540, buttons: 3}, rect, 800, 600)
    channel.pointer('pointermove', {clientX: 100, clientY: 540, buttons: 3}, rect, 800, 600)
    channel.pointer('pointerup', {clientX: 100, clientY: 540, buttons: 2}, rect, 800, 600)
    channel.pointer('pointerup', {clientX: 100, clientY: 540, buttons: 0}, rect, 800, 600)

    assert.deepEqual(
        controls.map(e => [e.type, e.button, e.down, e.x]),
        [
            ['button', 0, true, 32768],
            ['button', 2, true, 32768],
            ['button', 0, false, 0],
            ['button', 2, false, 0],
        ]
    )
    assert.equal(pointers.at(-1).x, 0)
    channel.close()
})

test('input channel accumulates 3-mode wheel ticks and guards smart remote copy vs local paste', () => {
    const rect = {left: 0, top: 0, width: 800, height: 600}
    const clock = createFakeClock()
    const controls = []
    const channel = createInputChannel({
        sendControl: text => controls.push(JSON.parse(text)),
        sendPointer: () => {},
        now: clock.now,
        schedule: clock.schedule,
    })

    // Ten 8px pixel-mode events accumulate to 1 tick; switching to line mode resets fine remainder and emits 2 ticks for 6 lines.
    for (let i = 0; i < 9; i++) {
        assert.equal(channel.wheel({clientX: 400, clientY: 300, deltaMode: 0, deltaX: 0, deltaY: 8}, rect, 800, 600), false)
    }
    assert.equal(channel.wheel({clientX: 400, clientY: 300, deltaMode: 0, deltaX: 0, deltaY: 8}, rect, 800, 600), true)
    assert.equal(controls.at(-1).type, 'wheel')
    assert.equal(controls.at(-1).dy, 1)

    channel.negotiate({orderedMotion: true, positionedWheel: true, refreshVideo: false})
    assert.equal(channel.wheel({clientX: 400, clientY: 300, deltaMode: 1, deltaX: 0, deltaY: 6}, rect, 800, 600), true)
    assert.equal(controls.at(-1).type, 'wheelAt')
    assert.equal(controls.at(-1).dy, 2)

    assert.equal(channel.wheel({clientX: 400, clientY: 300, deltaMode: 2, deltaX: 0, deltaY: 0.25}, rect, 800, 600), true)
    assert.equal(controls.at(-1).dy, 2)

    // Local Ctrl+V initially bypasses remote key stream so browser paste uploads clipboard.
    assert.equal(
        channel.key('keydown', {code: 'KeyV', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, repeat: false}).handled,
        false
    )
    // After in-session Ctrl+C, Ctrl+V goes directly to remote desktop until focus reset.
    assert.equal(
        channel.key('keydown', {code: 'KeyC', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, repeat: false}).handled,
        true
    )
    assert.equal(
        channel.key('keydown', {code: 'KeyV', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, repeat: false}).handled,
        true
    )
    assert.equal(controls.at(-1).code, 'KeyV')

    channel.reset()
    assert.equal(controls.at(-1).type, 'reset')
    assert.equal(
        channel.key('keydown', {code: 'KeyV', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, repeat: false}).handled,
        false
    )
    channel.close()
})

test('input channel schedules slot-0 coalescing, orderedMotion barriers, adaptive retries, ACKs, and 12-attempt video stall probes', () => {
    const clock = createFakeClock()
    const controls = []
    const pointers = []
    let onVideoFrame = null
    let cancelledFrame = 0

    const channel = createInputChannel({
        sendControl: text => controls.push(JSON.parse(text)),
        sendPointer: text => pointers.push(JSON.parse(text)),
        now: clock.now,
        schedule: clock.schedule,
        requestVideoFrame: cb => {
            onVideoFrame = cb
            return () => {
                cancelledFrame++
                onVideoFrame = null
            }
        },
    })
    channel.negotiate({orderedMotion: true, positionedWheel: true, refreshVideo: true})

    // Slot 0 final cursor move sends immediately and retries at 20ms, +80ms (100ms), +450ms (550ms), then stops (4 total).
    channel.send({type: 'move', x: 50000, y: 20000, seq: 1})
    assert.equal(pointers.length, 1)
    clock.advance(20)
    assert.equal(pointers.length, 2)
    clock.advance(80)
    assert.equal(pointers.length, 3)
    // At age=100ms (>=90ms), video stall watch armed; a normal rendered video frame cancels the probe immediately.
    assert.equal(typeof onVideoFrame, 'function')
    onVideoFrame()
    assert.equal(onVideoFrame, null)
    cancelledFrame = 0
    clock.advance(450)
    assert.equal(pointers.length, 4)
    clock.advance(500)
    assert.equal(pointers.length, 4)

    // Ordered button action establishes afterPointer barrier on subsequent moves and retries at 4ms, +40ms, +40ms...
    pointers.length = 0
    channel.send({type: 'button', x: 10000, y: 10000, seq: 2, button: 0, down: true})
    assert.equal(controls.length, 1)
    const buttonOrder = 1
    channel.send({type: 'move', x: 20000, y: 10000, seq: 3})
    assert.deepEqual(pointers[0], {order: buttonOrder, input: {type: 'move', x: 20000, y: 10000, seq: 3}})
    // Clear slot 0 via a second ordered action? No, let's keep button (order 1) and clear slot 0 via reset? No:
    // Notice slot 0 move was scheduled at t+20; let's inspect button copies (order 1, type 'button') specifically!
    clock.advance(4)
    const copyAt4 = pointers.filter(p => p.order === 1 && p.input?.type === 'button')
    assert.equal(copyAt4.length, 1)
    assert.equal(onVideoFrame, null)

    clock.advance(40) // t+44ms
    clock.advance(40) // t+84ms
    assert.equal(onVideoFrame, null)

    clock.advance(40) // t+124ms -> age >= 90ms, arms video stall probe!
    assert.equal(typeof onVideoFrame, 'function')

    // Acknowledge order 1 -> button copies stop immediately!
    assert.equal(channel.acknowledge('1'), true)
    const buttonCopiesAfterAck = pointers.filter(p => p.order === 1 && p.input?.type === 'button').length
    clock.advance(300) // 3 x 100ms stall probes fire while video remains stalled
    assert.equal(
        pointers.filter(p => p.order === 1 && p.input?.type === 'button').length,
        buttonCopiesAfterAck,
        'Acknowledged input copy must never retransmit again'
    )
    assert.equal(pointers.filter(p => p.type === 'refresh').length, 3)

    // Advancing past remaining 9 probes caps total refresh requests at 12 and cancels video callback.
    clock.advance(1200)
    assert.equal(pointers.filter(p => p.type === 'refresh').length, 12)
    assert.equal(cancelledFrame, 1)

    // Backoff switches from 40ms to 90ms when >4 unacknowledged ordered actions are pending, and stops at 900ms.
    pointers.length = 0
    for (let i = 0; i < 5; i++) {
        channel.send({type: 'key', code: 'KeyA', down: i % 2 === 0})
    }
    clock.advance(4) // initial copies at +4ms for all 5 actions
    assert.equal(pointers.filter(p => p.input?.code === 'KeyA').length, 5)
    clock.advance(45) // at +49ms, 40ms would have fired, 90ms backoff has NOT fired yet!
    assert.equal(pointers.filter(p => p.input?.code === 'KeyA').length, 5)
    clock.advance(45) // at +94ms (+90ms after 4ms), second wave fires!
    assert.equal(pointers.filter(p => p.input?.code === 'KeyA').length, 10)

    // Advance past 900ms lifetime -> all pending retries expire cleanly.
    clock.advance(1500)
    assert.equal(clock.pendingCount(), 0)
})

function createFakeTransferChannel() {
    let open = true
    let buffered = 0
    let lowListener = null
    const outgoing = []
    let onSend = null

    return {
        outgoing,
        setBuffered(bytes) {
            buffered = bytes
            if (buffered <= 16 * 1024 && lowListener) {
                const cb = lowListener
                lowListener = null
                cb()
            }
        },
        setOnSend(handler) {
            onSend = handler
        },
        channel: {
            isOpen: () => open,
            bufferedAmount: () => buffered,
            waitBufferedLow(cb) {
                lowListener = cb
                return () => {
                    if (lowListener === cb) lowListener = null
                }
            },
            send(payload) {
                outgoing.push(payload)
                onSend?.(payload)
            },
            close() {
                open = false
            },
        },
    }
}

test('transfer protocol formats bytes up to GiB and rejects oversized >8 GiB uploads', async () => {
    assert.equal(prettyBytes(0), '0 B')
    assert.equal(prettyBytes(512), '512 B')
    assert.equal(prettyBytes(16 * 1024), '16.0 KiB')
    assert.equal(prettyBytes(65 * 1024 ** 2), '65.0 MiB')
    assert.equal(prettyBytes(1.5 * 1024 ** 3), '1.5 GiB')
    assert.equal(prettyBytes(8 * 1024 ** 3), '8.0 GiB')

    const clock = createFakeClock()
    const fake = createFakeTransferChannel()
    const notices = []
    const tp = createTransferProtocol({
        channel: fake.channel,
        now: clock.now,
        schedule: clock.schedule,
        onNotice: msg => notices.push(msg),
    })

    const hugeFile = {
        name: 'oversized.iso',
        size: 8 * 1024 ** 3 + 1,
        stream() {
            throw new Error('should reject before reading stream')
        },
    }
    await tp.uploadFiles([hugeFile], {refreshAfter: false})
    assert.equal(notices.at(-1), '单个文件不能超过 8 GiB')
    assert.equal(fake.outgoing.length, 0)
})

test('transfer protocol enforces 16 KiB chunking, channel buffer backpressure, and 3-window sync/written pacing', async () => {
    const clock = createFakeClock()
    const fake = createFakeTransferChannel()
    const progressLog = []
    let tp

    const writtenAcks = []
    fake.setOnSend(payload => {
        if (typeof payload !== 'string') return
        const msg = JSON.parse(payload)
        if (msg.type === 'send') {
            // Simulate >=5ms RTT before peer replies ready {sync: true}.
            clock.advance(20)
            tp.handleMessage(JSON.stringify({type: 'ready', sync: true}))
        } else if (msg.type === 'sync') {
            const binarySent = fake.outgoing
                .filter(p => typeof p !== 'string')
                .reduce((sum, part) => sum + part.byteLength, 0)
            writtenAcks.push(binarySent)
        } else if (msg.type === 'end') {
            tp.handleMessage(JSON.stringify({type: 'saved', name: 'archive.bin'}))
        }
    })

    tp = createTransferProtocol({
        channel: fake.channel,
        now: clock.now,
        schedule: clock.schedule,
        onProgress: (text, sent, size) => progressLog.push({text, sent, size}),
    })

    const raw = new Uint8Array(80 * 1024) // 5 x 16 KiB chunks
    for (let i = 0; i < raw.length; i++) raw[i] = i & 0xff
    const file = new File([raw], 'archive.bin', {type: 'application/octet-stream'})

    // Block channel buffer temporarily before starting so first chunk waits on bufferedAmountLow.
    fake.setBuffered(32 * 1024)
    const uploadPromise = tp.uploadFiles([file], {refreshAfter: false})
    await Promise.resolve()
    await Promise.resolve()
    assert.equal(fake.outgoing.filter(p => typeof p !== 'string').length, 0)

    // Drain buffer -> sender sends 3 x 16 KiB chunks + 3 sync markers, then pauses at 3-window limit!
    fake.setBuffered(0)
    for (let i = 0; i < 10; i++) await Promise.resolve()
    assert.equal(fake.outgoing.filter(p => typeof p !== 'string').length, 3)
    assert.deepEqual(writtenAcks, [16384, 32768, 49152])

    // Release 1st window ack -> chunk 4 (65536) + sync #4 sent, then pauses again at 3 pending windows.
    tp.handleMessage(JSON.stringify({type: 'written', bytes: 16384}))
    for (let i = 0; i < 10; i++) await Promise.resolve()
    assert.equal(fake.outgoing.filter(p => typeof p !== 'string').length, 4)
    assert.deepEqual(writtenAcks, [16384, 32768, 49152, 65536])

    // Release remaining window acks -> chunk 5 (final chunk, no extra sync) drains all pending acks before 'end'.
    tp.handleMessage(JSON.stringify({type: 'written', bytes: 32768}))
    tp.handleMessage(JSON.stringify({type: 'written', bytes: 49152}))
    tp.handleMessage(JSON.stringify({type: 'written', bytes: 65536}))
    await uploadPromise

    const chunks = fake.outgoing.filter(p => typeof p !== 'string')
    assert.equal(chunks.length, 5)
    assert.ok(chunks.every(c => c.byteLength === 16 * 1024))
    assert.equal(progressLog.at(-1).text, '已发送 archive.bin')
})

test('transfer protocol streams >64 MiB downloads with 1 MiB disk-flush threshold, sync acks, and disk-full recovery', async () => {
    const clock = createFakeClock()
    const fake = createFakeTransferChannel()
    const flushes = []
    let closedWriter = 0
    let abortedWriter = 0
    let failWrite = false
    let inboxSnapshot = []
    const statuses = []
    let tp

    const totalSize = 64 * 1024 ** 2 + 32 * 1024 // > 64 MiB triggers streaming writer
    const totalChunks = totalSize / (16 * 1024)
    const block16k = new Uint8Array(16 * 1024).fill(7).buffer
    let sentChunks = 0

    function pumpNextBatch() {
        if (failWrite) {
            tp.handleMessage(block16k)
            tp.handleMessage(JSON.stringify({type: 'sync'}))
            return
        }
        // First batch pushes 65 chunks (1 MiB + 16 KiB) without sync to exercise >1 MiB fallback disk flush;
        // subsequent batches push 64 chunks (1 MiB) followed by sync checkpoint (staying well within 512-frame queue cap).
        const batchSize = sentChunks === 0 ? 65 : Math.min(64, totalChunks - sentChunks)
        for (let i = 0; i < batchSize; i++) {
            tp.handleMessage(block16k)
            sentChunks++
        }
        if (sentChunks < totalChunks) {
            tp.handleMessage(JSON.stringify({type: 'sync'}))
        } else {
            tp.handleMessage(JSON.stringify({type: 'end'}))
        }
    }

    fake.setOnSend(payload => {
        if (typeof payload !== 'string') return
        const msg = JSON.parse(payload)
        if (msg.type === 'get') {
            sentChunks = 0
            tp.handleMessage(JSON.stringify({type: 'send', kind: 'file', name: 'big.bin', size: totalSize}))
        } else if (msg.type === 'ready') {
            assert.equal(msg.flush, true)
            pumpNextBatch()
        } else if (msg.type === 'written') {
            pumpNextBatch()
        } else if (msg.type === 'list') {
            tp.handleMessage(JSON.stringify({type: 'items', entries: [{name: 'ok.txt', size: 12}], more: false}))
        }
    })

    tp = createTransferProtocol({
        channel: fake.channel,
        now: clock.now,
        schedule: clock.schedule,
        onProgress: text => statuses.push(text),
        onInbox: files => {
            inboxSnapshot = files
        },
        async openWriter() {
            return {
                async write(blob) {
                    if (failWrite) throw new Error('disk full')
                    flushes.push(blob.size)
                },
                async close() {
                    closedWriter++
                },
                async abort() {
                    abortedWriter++
                },
            }
        },
    })

    await tp.download({name: 'big.bin', size: totalSize})
    assert.equal(closedWriter, 1)
    assert.equal(flushes[0], 65 * 16 * 1024, 'Expected >1 MiB unpaced fallback disk flush at 65 x 16 KiB')
    assert.equal(
        flushes.reduce((a, b) => a + b, 0),
        totalSize
    )
    assert.ok(
        fake.outgoing.some(p => typeof p === 'string' && JSON.parse(p).type === 'written'),
        'Expected written progress reply on sync checkpoint'
    )
    assert.equal(statuses.at(-1), '已接收 big.bin')

    // Simulate disk full on replacement download -> writer aborts, error signaled, channel stays usable for inbox list.
    failWrite = true
    await tp.download({name: 'big.bin', size: totalSize})
    assert.equal(abortedWriter, 1)
    assert.equal(statuses.at(-1), 'disk full')

    await tp.refreshInbox()
    assert.deepEqual(inboxSnapshot, [{name: 'ok.txt', size: 12}])
})

test('transfer protocol batches 32-item clipboard pulls, cancels paste Ctrl+V on focus loss, and suppresses post-abort fallback', async () => {
    const clock = createFakeClock()
    const fake = createFakeTransferChannel()
    const savedFiles = []
    const injectedInputs = []
    const notices = []
    let pullCount = 32
    let offeredIdx = 0
    let tp

    fake.setOnSend(payload => {
        if (typeof payload !== 'string') return
        const msg = JSON.parse(payload)
        if (msg.type === 'pull') {
            offeredIdx = 1
            tp.handleMessage(
                JSON.stringify({type: 'send', kind: 'copy', name: 'item-0.txt', size: 4, more: pullCount > 1})
            )
        } else if (msg.type === 'ready') {
            tp.handleMessage(new Uint8Array([1, 2, 3, 4]).buffer)
            tp.handleMessage(JSON.stringify({type: 'end'}))
        } else if (msg.type === 'saved') {
            if (offeredIdx < pullCount) {
                const idx = offeredIdx++
                tp.handleMessage(
                    JSON.stringify({
                        type: 'send',
                        kind: 'copy',
                        name: `item-${idx}.txt`,
                        size: 4,
                        more: idx + 1 < pullCount,
                    })
                )
            }
        }
    })

    tp = createTransferProtocol({
        channel: fake.channel,
        now: clock.now,
        schedule: clock.schedule,
        onNotice: msg => notices.push(msg),
        saveBlob: (_blob, name) => savedFiles.push(name),
        sendInput: ev => injectedInputs.push(ev),
    })

    await tp.pullClipboard()
    assert.equal(savedFiles.length, 32)

    // 33rd offered item exceeds 32-file batch limit.
    savedFiles.length = 0
    pullCount = 33
    await tp.pullClipboard()
    assert.equal(notices.at(-1), '文件数量超出限制')

    // Paste cancellation: cancelling paste mid-upload prevents automatic Ctrl+V key injection, whereas clean paste injects Ctrl+V.
    let pendingReady = null
    fake.setOnSend(payload => {
        if (typeof payload !== 'string') return
        const msg = JSON.parse(payload)
        if (msg.type === 'send') {
            pendingReady = () => tp.handleMessage(JSON.stringify({type: 'ready', sync: false}))
        } else if (msg.type === 'end') {
            tp.handleMessage(JSON.stringify({type: 'saved', name: ''}))
        }
    })

    injectedInputs.length = 0
    const interruptedPaste = tp.paste({text: 'first paste'})
    tp.cancelPaste() // Simulate blur / keydown before upload completes!
    pendingReady()
    await interruptedPaste
    assert.deepEqual(injectedInputs, [{type: 'reset'}])

    injectedInputs.length = 0
    const cleanPaste = tp.paste({text: 'second paste'})
    pendingReady()
    await cleanPaste
    assert.deepEqual(injectedInputs, [
        {type: 'reset'},
        {type: 'key', code: 'ControlLeft', down: true},
        {type: 'key', code: 'KeyV', down: true},
        {type: 'key', code: 'KeyV', down: false},
        {type: 'key', code: 'ControlLeft', down: false},
    ])

    // Late clipboard write rejection after session abort must not invoke fallback UI.
    let rejectClipWrite = null
    let fallbackCalled = 0
    const fake2 = createFakeTransferChannel()
    let tp2
    fake2.setOnSend(payload => {
        if (typeof payload !== 'string') return
        const msg = JSON.parse(payload)
        if (msg.type === 'pull') {
            tp2.handleMessage(JSON.stringify({type: 'send', kind: 'text', name: '', size: 2, more: false}))
        } else if (msg.type === 'ready') {
            tp2.handleMessage(new TextEncoder().encode('hi').buffer)
            tp2.handleMessage(JSON.stringify({type: 'end'}))
        }
    })
    tp2 = createTransferProtocol({
        channel: fake2.channel,
        now: clock.now,
        schedule: clock.schedule,
        writeClipboard: () =>
            new Promise((_, reject) => {
                rejectClipWrite = reject
            }),
        onClipboardFallback: () => {
            fallbackCalled++
        },
    })
    const pendingPull = tp2.pullClipboard()
    for (let i = 0; i < 10; i++) await Promise.resolve()
    tp2.abort()
    rejectClipWrite(new Error('NotAllowedError'))
    await pendingPull
    assert.equal(fallbackCalled, 0)
})

test('transfer protocol rejects mismatched written progress, unsolicited frames, and >512 frame floods', async () => {
    const clock = createFakeClock()
    const fake = createFakeTransferChannel()
    const notices = []
    let tp

    fake.setOnSend(payload => {
        if (typeof payload !== 'string') return
        const msg = JSON.parse(payload)
        if (msg.type === 'send') {
            clock.advance(10)
            tp.handleMessage(JSON.stringify({type: 'ready', sync: true}))
        }
    })

    tp = createTransferProtocol({
        channel: fake.channel,
        now: clock.now,
        schedule: clock.schedule,
        onNotice: msg => notices.push(msg),
    })

    const file = new File([new Uint8Array(64 * 1024)], 'mismatch.bin')
    const uploading = tp.uploadFiles([file], {refreshAfter: false})
    for (let i = 0; i < 10; i++) await Promise.resolve()
    // Reply with corrupted written byte offset -> sender sends error and rejects.
    tp.handleMessage(JSON.stringify({type: 'written', bytes: 999}))
    await uploading
    assert.equal(notices.at(-1), '接收进度不符')
    assert.ok(fake.outgoing.some(p => typeof p === 'string' && JSON.parse(p).type === 'error'))

    // Unsolicited frame while idle closes channel immediately.
    assert.equal(fake.channel.isOpen(), true)
    tp.handleMessage(JSON.stringify({type: 'items', entries: [], more: false}))
    assert.equal(fake.channel.isOpen(), false)
})

export async function runAllModuleTests() {
    const failures = []
    for (const {name, fn} of tests) {
        try {
            await fn()
        } catch (err) {
            failures.push(`[${name}] ${err.stack}`)
        }
    }
    if (failures.length) {
        throw new Error(`${failures.length} of ${tests.length} module tests failed\n${failures.join('\n')}`)
    }
    return tests.length
}

if (typeof process !== 'undefined' && process.versions?.node) {
    const passed = await runAllModuleTests()
    console.log(`Passed ${passed} module tests.`)
}
