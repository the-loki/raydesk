/** A number with a space between its thousands, as it is read out. */
export const groupDigits = number => String(number).replace(/\B(?=(\d{3})+$)/g, ' ')

export const isCallable = ({state}) => state === 'available' || state === 'recent'

const isOffline = ({state}) => state === 'offline'

/** The computers of the account and the numbers that were called before. Those that are offline come last. */
function listed(computers, recent) {
    const known = new Set(computers.map(({device}) => device.id))
    const others = recent
        .filter(number => !known.has(number))
        .map(number => ({device: {id: number, name: groupDigits(number)}, state: 'recent'}))
    return [
        ...computers.filter(computer => !isOffline(computer)),
        ...others,
        ...computers.filter(isOffline),
    ]
}

/**
 * What the text in the address bar stands for, which is a number or a part of a name. Of the
 * `computers`, which are all that this browser knows, `shown` are the ones to list. `device` is the
 * one to connect to: the one with this number or exactly this name, or else the first that answers.
 */
export function lookUp(text, {computers: own, recent}) {
    const computers = listed(own, recent)
    const wanted = text.trim().toLowerCase()
    if (/^[\d\s-]*$/.test(wanted)) {
        const digits = wanted.replace(/[\s-]/g, '')
        if (!digits) return {computers, shown: computers}
        const number = Number(digits)
        const known = computers.find(({device}) => device.id === number)
        const device = known?.device || {id: number, name: groupDigits(number)}
        return {computers, shown: computers, device}
    }
    const nameOf = ({device}) => device.name.toLowerCase()
    const shown = computers.filter(computer => nameOf(computer).includes(wanted))
    const exact = shown.filter(computer => nameOf(computer) === wanted)
    const online = shown.filter(computer => !isOffline(computer))
    const meant = exact.find(isCallable) || exact[0] || online.find(isCallable) || online[0]
    return {computers, shown, device: meant?.device}
}
