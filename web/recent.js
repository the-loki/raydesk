const KEY = 'raydesk-recent-computers'
const LIMIT = 8

/** Remembers the numbers of computers that no organization lists, never their passwords. */
export function createRecent(storage) {
    let numbers = []
    try {
        numbers = JSON.parse(storage.getItem(KEY) || '[]').filter(
            number => Number.isInteger(number) && number > 0
        )
    } catch {
        // Whatever else is kept under this name is no list of numbers.
    }

    function keep(next) {
        numbers = next.slice(0, LIMIT)
        storage.setItem(KEY, JSON.stringify(numbers))
    }

    return {
        list: () => numbers,
        add: number => keep([number, ...numbers.filter(other => other !== number)]),
        remove: number => keep(numbers.filter(other => other !== number)),
    }
}
