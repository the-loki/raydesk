import {parseInvitation} from '../web/invitation.js'
import {createRecent} from '../web/recent.js'
import {assert, test} from './web_modules_support.mjs'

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
