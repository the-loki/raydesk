export const $ = id => document.getElementById(id)

const SVG_NS = 'http://www.w3.org/2000/svg'

let toastTimer
export function notice(message) {
    const toast = $('toast')
    toast.textContent = message
    toast.hidden = false
    clearTimeout(toastTimer)
    toastTimer = setTimeout(() => {
        toast.hidden = true
    }, 5000)
}

export function icon(name) {
    const svg = document.createElementNS(SVG_NS, 'svg')
    svg.setAttribute('class', 'icon')
    svg.setAttribute('aria-hidden', 'true')
    const use = document.createElementNS(SVG_NS, 'use')
    use.setAttribute('href', '#i-' + name)
    svg.append(use)
    return svg
}

export function element(tag, text, className) {
    const node = document.createElement(tag)
    if (text) node.textContent = text
    if (className) node.className = className
    return node
}

export function button(text, className, onClick) {
    const node = element('button', text, className)
    node.type = 'button'
    node.onclick = onClick
    return node
}

/** Runs what a button stands for, once at a time, and shows why it failed. */
export function action(id, fn) {
    $(id).addEventListener('click', async () => {
        $(id).disabled = true
        try {
            await fn()
        } catch (e) {
            notice(e.message)
        } finally {
            $(id).disabled = false
        }
    })
}
