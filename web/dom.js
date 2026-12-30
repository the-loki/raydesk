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
    }, 4000)
}

export function svgEl(tag, attrs = {}, children = []) {
    const node = document.createElementNS(SVG_NS, tag)
    for (const [k, v] of Object.entries(attrs)) {
        node.setAttribute(k, String(v))
    }
    if (children.length) node.append(...children)
    return node
}

export function icon(name, sizeClass = '') {
    const svg = svgEl('svg', {class: ('icon ' + sizeClass).trim(), 'aria-hidden': 'true'})
    svg.append(svgEl('use', {href: '#i-' + name}))
    return svg
}

export function element(tag, text, className) {
    const node = document.createElement(tag)
    if (text) node.textContent = text
    if (className) node.className = className
    return node
}

export function action(id, fn) {
    $(id).addEventListener('click', async event => {
        const button = event.currentTarget
        button.disabled = true
        try {
            await fn()
        } catch (e) {
            notice(e.message)
        } finally {
            button.disabled = false
        }
    })
}
