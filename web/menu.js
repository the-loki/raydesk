import {button, element, icon} from './dom.js'

let close = () => {}

document.addEventListener('pointerdown', event => {
    if (!event.target.closest('.more')) close()
})
document.addEventListener('keydown', event => {
    if (event.key === 'Escape') close()
})

/** A button with three dots and the menu it opens. Only one menu is open at a time. */
export function moreButton(label, items) {
    const wrap = element('div', '', 'more')
    const trigger = button('', 'more-button', () => {
        const open = !wrap.querySelector('.menu')
        close()
        if (!open) return
        const menu = element('div', '', 'floating menu')
        menu.setAttribute('role', 'menu')
        for (const {text, run, danger} of items) {
            const row = button(text, danger ? 'menu-row menu-row-danger' : 'menu-row', () => {
                close()
                run()
            })
            row.setAttribute('role', 'menuitem')
            menu.append(row)
        }
        wrap.append(menu)
        trigger.setAttribute('aria-expanded', 'true')
        close = () => {
            menu.remove()
            trigger.setAttribute('aria-expanded', 'false')
            close = () => {}
        }
        menu.firstChild.focus()
    })
    trigger.setAttribute('aria-label', label)
    trigger.setAttribute('aria-haspopup', 'menu')
    trigger.setAttribute('aria-expanded', 'false')
    trigger.append(icon('more'))
    wrap.append(trigger)
    return wrap
}
