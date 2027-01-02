import assert from 'node:assert/strict'
import {test} from 'node:test'

// Comes first, as the modules look for the page as soon as they are loaded.
import './web_modules_support.mjs'
import {lookUp} from '../web/address.js'
import {mountForm} from '../web/forms.js'
import {parseInvitation} from '../web/invitation.js'
import {createRecent} from '../web/recent.js'
import {mountServer} from '../web/server_page.js'

const LINK = 'https://desk.example.com/#384272776.29468559'

test('an invitation gives its number, password and server, alone or inside the text around it', () => {
    const whole = {number: 384272776, password: '29468559', server: 'desk.example.com'}
    assert.deepEqual(parseInvitation(LINK), whole)
    // A single line field drops the line breaks of the text that is pasted into it.
    assert.deepEqual(
        parseInvitation(`设备号 384 272 776密码 2946 8559在浏览器打开 ${LINK} ，或把这段内容粘贴到 Raydesk。`),
        whole
    )
    assert.deepEqual(parseInvitation(`Open ${LINK}. Thanks`), whole)
    assert.deepEqual(parseInvitation('http://127.0.0.1:9120/#7.00000001'), {
        number: 7,
        password: '00000001',
        server: '127.0.0.1:9120',
    })
    assert.deepEqual(parseInvitation('#384272776.29468559'), {...whole, server: null})
})

test('text without a complete invitation is left alone', () => {
    for (const text of [
        '',
        '384 272 776',
        '#384272776',
        '#384272776.2946855',
        '#384272776.294685591',
        '#1000000000000000000000.29468559',
        'https://desk.example.com/#computers',
    ]) {
        assert.equal(parseInvitation(text), null, `Expected no invitation in "${text}"`)
    }
})

function createStorage(items = {}) {
    return {
        getItem: key => items[key] ?? null,
        setItem(key, value) {
            items[key] = value
        },
    }
}

test('recent computers survive a reload, latest first, each once and only the last few', () => {
    const storage = createStorage()
    const recent = createRecent(storage)
    assert.deepEqual(recent.list(), [])
    recent.add(1)
    recent.add(2)
    recent.add(1)
    assert.deepEqual(createRecent(storage).list(), [1, 2])

    recent.remove(1)
    assert.deepEqual(createRecent(storage).list(), [2])
    for (let number = 10; number < 30; number++) recent.add(number)
    assert.equal(recent.list().length, 8)
    assert.equal(recent.list()[0], 29)
})

test('recent computers start empty when the browser kept something else', () => {
    for (const kept of ['no json', '{"a":1}', '[1,"x",-4,2.5]']) {
        const list = createRecent(createStorage({'raydesk-recent-computers': kept})).list()
        assert.deepEqual(list, kept.startsWith('[') ? [1] : [])
    }
})

const computer = (id, name, state) => ({device: {id, name}, state})
const ids = list => list.map(({device}) => device.id)

test('the address bar takes a number however it is written, and lists every computer meanwhile', () => {
    const known = {
        computers: [computer(384272776, 'Studio', 'available'), computer(12, 'Archive', 'offline')],
        recent: [384272776, 670573637],
    }
    for (const text of ['384272776', ' 384 272 776', '384-272-776']) {
        const {shown, device} = lookUp(text, known)
        assert.deepEqual(device, {id: 384272776, name: 'Studio'})
        // What was called by its number comes before what cannot be called now.
        assert.deepEqual(ids(shown), [384272776, 670573637, 12])
    }
    assert.deepEqual(lookUp('1234567', known).device, {id: 1234567, name: '1 234 567'})
    assert.deepEqual(lookUp('670573637', known).device, {id: 670573637, name: '670 573 637'})
    assert.deepEqual(lookUp('0', known).device, {id: 0, name: '0'})
    for (const text of ['', '  ', '-']) assert.equal(lookUp(text, known).device, undefined)
})

test('a name that fits several computers means the one with exactly that name', () => {
    const known = {
        computers: [
            computer(11, 'PC-Office', 'available'),
            computer(12, 'PC', 'busy'),
            computer(14, 'Studio 1', 'busy'),
            computer(15, 'Studio 2', 'available'),
            computer(13, 'Studio old', 'offline'),
        ],
        recent: [],
    }
    const number = part => lookUp(part, known).device?.id
    assert.equal(number('pc'), 12)
    assert.equal(number('PC-'), 11)
    assert.equal(number('studio'), 15)
    assert.equal(number('studio 1'), 14)
    assert.equal(number('dio 1'), 14)
    assert.equal(number('studio old'), 13)
    assert.equal(number('old'), undefined)
    const {computers, shown} = lookUp(' old', known)
    assert.deepEqual(ids(shown), [13])
    assert.equal(computers.length, 5)
})

/** A page with nothing but these elements. */
function createPage(...names) {
    const elements = {}
    for (const name of names) {
        elements[name] = Object.assign(new EventTarget(), {
            dataset: {},
            textContent: '',
            value: '',
            hidden: true,
            open: false,
            showModal() {
                this.open = true
            },
            close() {
                this.open = false
            },
            focus() {
                elements.focused = name
            },
        })
    }
    globalThis.document = {getElementById: id => elements[id]}
    return elements
}

/** Something that is sent, and answered whenever the test wants. */
function createQuestion() {
    const question = {}
    question.send = isAsked => {
        question.isAsked = isAsked
        return new Promise((resolve, reject) => Object.assign(question, {resolve, reject}))
    }
    return question
}

const submit = form => form.dispatchEvent(new Event('submit', {cancelable: true}))
const settle = () => new Promise(resolve => setTimeout(resolve))

test('what comes back for a question that was left changes nothing in the next one', async () => {
    const page = createPage('form', 'go', 'error', 'dialog', 'toast')
    const form = mountForm({form: 'form', submit: 'go', error: 'error', dialog: 'dialog'})
    const [first, second] = [createQuestion(), createQuestion()]
    form.ask(first.send)
    assert.equal(page.dialog.open, true)
    submit(page.form)
    assert.equal(page.go.disabled, true)
    assert.equal(first.isAsked(), true)

    page.dialog.close()
    assert.equal(first.isAsked(), false)
    form.ask(second.send)
    assert.equal(first.isAsked(), false)
    assert.equal(page.go.disabled, false)
    submit(page.form)
    first.reject(Object.assign(new Error('The first one failed'), {field: 'go'}))
    await settle()
    assert.equal(page.focused, undefined)
    assert.equal(page.error.textContent, '')
    assert.equal(page.toast.textContent, 'The first one failed')
    assert.equal(page.go.disabled, true)

    second.reject(Object.assign(new Error('The second one failed'), {field: 'go'}))
    await settle()
    assert.equal(page.focused, 'go')
    assert.equal(page.error.textContent, 'The second one failed')
    assert.equal(page.go.disabled, false)
    page.form.dispatchEvent(new Event('input'))
    assert.equal(page.error.textContent, '')
})

test('every form takes the key of the server, and a refused one locks the page again', async () => {
    const fields = ['own-key', 'call-key', 'server-key']
    const page = createPage(
        ...fields,
        ...fields.map(id => id + '-field'),
        ...['app', 'server-entry', 'server-host', 'server-state'],
        ...['server-form', 'server-save', 'server-error']
    )
    const kept = {'raydesk-server-key': 'old key'}
    Object.defineProperty(globalThis, 'localStorage', {value: createStorage(kept), configurable: true})
    globalThis.location = {host: 'desk.example.com'}
    let wanted = 'old key'
    const server = mountServer({
        async request(path, {serverKey}) {
            assert.equal(path, 'guest')
            if (serverKey !== wanted) throw Object.assign(new Error('refused'), {status: 403})
        },
    })
    assert.deepEqual(fields.map(id => page[id].value), ['old key', 'old key', 'old key'])
    await server.check()
    assert.equal(page.app.dataset.server, 'known')
    assert.equal(page['call-key-field'].hidden, true)

    wanted = 'new key'
    const refused = await server.admit('call-key').catch(error => error)
    assert.equal(refused.field, 'call-key')
    assert.equal(page.app.dataset.server, 'locked')
    assert.deepEqual(fields.map(id => page[id + '-field'].hidden), [false, false, false])
    assert.equal(kept['raydesk-server-key'], 'old key')

    // Signing in sends the key along instead of asking for it alone.
    page['server-key'].value = ' new key '
    let sent
    await server.admit('server-key', async key => {
        sent = key
    })
    assert.equal(sent, 'new key')
    assert.equal(kept['raydesk-server-key'], 'new key')
    assert.equal(page.app.dataset.server, 'known')
    assert.equal(page['own-key'].value, 'new key')
    wanted = 'another key'
    await server.check()
    assert.equal(page.app.dataset.server, 'locked')
})
