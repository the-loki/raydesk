// What the page has around its modules, for tests that run without one.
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
