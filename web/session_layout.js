export const FAB_SIZE = 36
export const EDGE_MARGIN = 8
const OVERLAY_GAP = 8
export const DEFAULT_FAB_POS = {x: 12, y: 12}

export const DEFAULT_MENU_SIZE = {width: 188, height: 244}
export const POPOVER_FALLBACK_SIZES = {
    keys: {width: 216, height: 106},
    clipboard: {width: 232, height: 88},
    files: {width: 256, height: 168},
}

export function clampFabPos(x, y, vw, vh) {
    const maxX = Math.max(EDGE_MARGIN, vw - FAB_SIZE - EDGE_MARGIN)
    const maxY = Math.max(EDGE_MARGIN, vh - FAB_SIZE - EDGE_MARGIN)
    return {
        x: Math.round(Math.min(Math.max(x, EDGE_MARGIN), maxX)),
        y: Math.round(Math.min(Math.max(y, EDGE_MARGIN), maxY)),
    }
}

export function computeOverlayLayout(rawFab, viewport, menuSize = DEFAULT_MENU_SIZE, popSize = {width: 0, height: 0}) {
    const {width: vw, height: vh} = viewport
    const clamp = (v, lo, hi) => Math.min(Math.max(v, lo), Math.max(lo, hi))
    const fab = clampFabPos(rawFab.x, rawFab.y, vw, vh)

    const menuRawX =
        fab.x + menuSize.width + EDGE_MARGIN <= vw ? fab.x : fab.x + FAB_SIZE - menuSize.width
    const menuX = Math.round(clamp(menuRawX, EDGE_MARGIN, vw - menuSize.width - EDGE_MARGIN))

    const menuRawY =
        fab.y + FAB_SIZE + OVERLAY_GAP + menuSize.height + EDGE_MARGIN <= vh
            ? fab.y + FAB_SIZE + OVERLAY_GAP
            : fab.y - OVERLAY_GAP - menuSize.height
    const menuY = Math.round(clamp(menuRawY, EDGE_MARGIN, vh - menuSize.height - EDGE_MARGIN))

    let popRawX
    let popRawY = menuY
    if (menuX + menuSize.width + OVERLAY_GAP + popSize.width + EDGE_MARGIN <= vw) {
        popRawX = menuX + menuSize.width + OVERLAY_GAP
    } else if (menuX - OVERLAY_GAP - popSize.width >= EDGE_MARGIN) {
        popRawX = menuX - OVERLAY_GAP - popSize.width
    } else {
        popRawX = clamp(fab.x, EDGE_MARGIN, vw - popSize.width - EDGE_MARGIN)
        popRawY =
            fab.y + FAB_SIZE + OVERLAY_GAP + popSize.height + EDGE_MARGIN <= vh
                ? fab.y + FAB_SIZE + OVERLAY_GAP
                : fab.y - OVERLAY_GAP - popSize.height
    }
    const popX = Math.round(clamp(popRawX, EDGE_MARGIN, vw - popSize.width - EDGE_MARGIN))
    const popY = Math.round(clamp(popRawY, EDGE_MARGIN, vh - popSize.height - EDGE_MARGIN))

    return {
        fab,
        menu: {x: menuX, y: menuY},
        popover: {x: popX, y: popY},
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
            ':root { --fab-x: 12px; --fab-y: 12px; --menu-x: 12px; --menu-y: 56px; --sub-x: 208px; --sub-y: 56px; }'
        )
        document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet]
        layoutVars = sheet.cssRules[0].style
        return layoutVars
    }
    return null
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
