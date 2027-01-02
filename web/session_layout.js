export const FAB_SIZE = 30
export const EDGE_MARGIN = 8
const MENU_GAP = 8
const POPOVER_GAP = 8
export const DEFAULT_FAB_POS = {x: 12, y: 12}

const clamp = (value, low, high) => Math.min(Math.max(value, low), Math.max(low, high))

export function clampFabPos(x, y, vw, vh) {
    return {
        x: Math.round(clamp(x, EDGE_MARGIN, vw - FAB_SIZE - EDGE_MARGIN)),
        y: Math.round(clamp(y, EDGE_MARGIN, vh - FAB_SIZE - EDGE_MARGIN)),
    }
}

/** Places the menu beside the logo, tops aligned, and a popover beside the row that opened it. */
export function computeOverlayLayout(
    rawFab,
    {width: vw, height: vh},
    menuSize = {width: 0, height: 0},
    popSize = {width: 0, height: 0},
    row = {top: 0, height: 0}
) {
    const fab = clampFabPos(rawFab.x, rawFab.y, vw, vh)
    const inside = (x, y, size) => ({
        x: Math.round(clamp(x, EDGE_MARGIN, vw - size.width - EDGE_MARGIN)),
        y: Math.round(clamp(y, EDGE_MARGIN, vh - size.height - EDGE_MARGIN)),
    })
    const fits = (x, size) => x >= EDGE_MARGIN && x + size.width + EDGE_MARGIN <= vw

    const menuRight = fab.x + FAB_SIZE + MENU_GAP
    const menuLeft = fab.x - MENU_GAP - menuSize.width
    let menu
    if (fits(menuRight, menuSize)) menu = inside(menuRight, fab.y, menuSize)
    else if (fits(menuLeft, menuSize)) menu = inside(menuLeft, fab.y, menuSize)
    else menu = inside(fab.x, fab.y + FAB_SIZE + MENU_GAP, menuSize)

    const popRight = menu.x + menuSize.width + POPOVER_GAP
    const popLeft = menu.x - POPOVER_GAP - popSize.width
    let popover
    if (fits(popRight, popSize)) popover = inside(popRight, menu.y + row.top, popSize)
    else if (fits(popLeft, popSize)) popover = inside(popLeft, menu.y + row.top, popSize)
    else popover = inside(menu.x, menu.y + row.top + row.height, popSize)

    return {
        fab,
        menu,
        popover,
        toastSide: fab.x > vw - 280 && fab.y > vh - 120 ? 'left' : 'right',
    }
}

// Constructed CSSStyleSheet updates :root custom properties without touching inline [style] attributes.
let layoutVars = null
const waapiEffects = new WeakMap()

function ensureLayoutVars() {
    if (layoutVars) return layoutVars
    if (typeof CSSStyleSheet !== 'undefined' && 'adoptedStyleSheets' in document) {
        const sheet = new CSSStyleSheet()
        sheet.replaceSync(
            ':root { --fab-x: 12px; --fab-y: 12px; --menu-x: 50px; --menu-y: 12px; --sub-x: 270px; --sub-y: 12px; }'
        )
        document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet]
        layoutVars = sheet.cssRules[0].style
        return layoutVars
    }
    return null
}

/** Divides the line of the delay among its parts. */
export function divideDelay(shares) {
    const vars = ensureLayoutVars()
    for (const [part, share] of Object.entries(shares)) vars?.setProperty('--share-' + part, share)
}

/** Where the picture shows in its original size. */
export function placePicture(area) {
    const vars = ensureLayoutVars()
    for (const [name, value] of Object.entries(area)) vars?.setProperty('--picture-' + name, `${value}px`)
}

function setWaapiTranslate(el, pos) {
    if (!el || typeof KeyframeEffect === 'undefined' || typeof Animation === 'undefined') return
    const frames = [{transform: `translate3d(${pos.x}px, ${pos.y}px, 0)`}]
    let effect = waapiEffects.get(el)
    if (!effect) {
        effect = new KeyframeEffect(el, frames, {duration: 0, fill: 'forwards'})
        const anim = new Animation(effect, document.timeline)
        anim.play()
        waapiEffects.set(el, effect)
    } else {
        effect.setKeyframes(frames)
    }
}

export function applyLayoutVars(layout, elements) {
    const vars = ensureLayoutVars()
    if (vars) {
        vars.setProperty('--fab-x', `${layout.fab.x}px`)
        vars.setProperty('--fab-y', `${layout.fab.y}px`)
        vars.setProperty('--menu-x', `${layout.menu.x}px`)
        vars.setProperty('--menu-y', `${layout.menu.y}px`)
        vars.setProperty('--sub-x', `${layout.popover.x}px`)
        vars.setProperty('--sub-y', `${layout.popover.y}px`)
        return
    }
    setWaapiTranslate(elements.fab, layout.fab)
    setWaapiTranslate(elements.menu, layout.menu)
    for (const pop of elements.popovers) setWaapiTranslate(pop, layout.popover)
}
