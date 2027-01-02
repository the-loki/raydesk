import {computerState, createWorkbench, meant} from '../web/workbench.js'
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
                    {id: 101, name: 'Archive', online: false, busy: false, own: true},
                    {id: 102, name: 'Build-Server-03', online: true, busy: false, own: true},
                    {id: 103, name: 'Encode-Rig-04', online: true, busy: true, own: false},
                ],
            },
        ],
    }
}

test('workbench lists the computers of all organizations, those that are online first', () => {
    const wb = createWorkbench()
    const profile = sampleProfile()
    profile.orgs[0].devices.push(
        {id: 1, name: 'Laptop', online: false, busy: false, own: true},
        {id: 2, name: 'Studio', online: true, busy: false, own: true}
    )
    profile.orgs[1].role = 'member'
    wb.setProfile(profile)

    const {computers} = wb.snapshot()
    // A computer that somebody starts to use keeps its place, so nobody clicks on the wrong one.
    assert.deepEqual(
        computers.map(computer => computer.device.id),
        [2, 102, 103, 1, 101]
    )
    assert.deepEqual(
        computers.map(computer => computer.state),
        ['available', 'available', 'busy', 'offline', 'offline']
    )
    assert.deepEqual(
        computers.map(computer => computer.owner),
        [true, false, false, true, false]
    )
    assert.equal(computers[0].organization, '默认组织')
    assert.equal(computers[2].organization, '渲染集群')
    assert.equal(wb.computer(103).name, 'Encode-Rig-04')
    assert.equal(wb.computer(999), undefined)

    profile.orgs.pop()
    wb.setProfile(profile)
    assert.equal(wb.snapshot().computers[0].organization, '', 'A single organization needs no name')
    assert.equal(computerState({online: false, busy: true}), 'offline')
})

test('a name that fits several computers means the one with exactly that name', () => {
    const computer = (id, name, state) => ({device: {id, name}, state})
    const all = [
        computer(11, 'PC-Office', 'available'),
        computer(12, 'PC', 'busy'),
        computer(14, 'Studio 1', 'busy'),
        computer(15, 'Studio 2', 'available'),
        computer(13, 'Studio old', 'offline'),
    ]
    const number = part => meant(all, part)?.id
    assert.equal(number('pc'), 12)
    assert.equal(number('PC-'), 11)
    assert.equal(number('studio'), 15)
    assert.equal(number('studio 1'), 14)
    assert.equal(number('dio 1'), 14)
    assert.equal(number('studio old'), 13)
    assert.equal(number('old'), undefined)
})

test('workbench keeps the page through a refresh and after the account has gone', () => {
    const wb = createWorkbench()
    assert.equal(wb.snapshot().view, 'computers')
    wb.setView('settings')
    wb.setProfile(sampleProfile())
    assert.equal(wb.snapshot().view, 'settings')
    wb.setProfile(null)
    assert.equal(wb.snapshot().view, 'settings')
    assert.deepEqual(wb.snapshot().computers, [])
})

test('workbench issues codes for the organization that was asked for', async () => {
    const calls = []
    const wb = createWorkbench({
        async request(path) {
            calls.push(path)
            return {code: 'A-CODE'}
        },
    })
    wb.setProfile(sampleProfile(), 20)
    assert.equal(await wb.issuePairing(10), 'A-CODE')
    assert.equal(await wb.issueInvite(), 'A-CODE')
    assert.deepEqual(calls, ['orgs/10/pairings', 'orgs/20/invites'])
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
    assert.equal(wb.snapshot().organization.id, 10)
    assert.equal(server.waiting(), 1, 'Expected one shared follow-up request')

    await server.answer(profileWithNewOrg())
    await Promise.all([afterCreate, nextPoll])
    assert.equal(wb.snapshot().organization.id, 30)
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
    assert.equal(wb.snapshot().organization.id, 30)

    const abandoned = wb.refresh(10)
    wb.selectOrganization(20)
    await server.answer(profileWithNewOrg())
    await abandoned
    assert.equal(wb.snapshot().organization.id, 20)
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
            wb.snapshot().computers.some(computer => computer.device.name === name),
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
    assert.equal(wb.snapshot().organization.owner, false)

    await assert.rejects(
        () => wb.changePassword({currentPassword: 'old', newPassword: 'a', confirmPassword: 'b'}),
        /两次输入的新密码不一致/
    )
    assert.equal(sent.length, 0)
    await wb.changePassword({currentPassword: 'old', newPassword: 'same', confirmPassword: 'same'})
    assert.equal(wb.snapshot().account, null, 'A new password ends every login')
    wb.setProfile(sampleProfile())
    assert.equal((await wb.createOrg('  新团队 ')).id, 99)
    assert.equal(sent.at(-1).data.name, '新团队')
})
