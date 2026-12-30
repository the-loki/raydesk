import {readFileSync} from 'node:fs'

const messages = {}
function flatten(tree, path = '') {
    for (const [key, value] of Object.entries(tree)) {
        if (typeof value === 'string') messages[path + key] = value
        else flatten(value, path + key + '.')
    }
}
flatten(JSON.parse(readFileSync(new URL('../locales/zh.json', import.meta.url))))
const languages = [
    {locale: 'en', name: 'English', switch: 'Switch to English'},
    {locale: 'zh', name: '中文', switch: '切换到中文'},
]
// The page gets its texts from the server, which these tests do without. They expect the Chinese ones.
globalThis.fetch = async () => ({json: async () => ({locale: 'zh', languages, messages})})
Object.defineProperty(globalThis, 'localStorage', {value: {getItem: () => null}, configurable: true})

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

export const assert = {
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

export const tests = []
export function test(name, fn) {
    tests.push({name, fn})
}

export function createFakeClock() {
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
