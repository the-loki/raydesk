import {DEFAULT_FAB_POS, computeOverlayLayout} from './session_layout.js'

/** The lists that open beside a line of the menu. */
export const LIST_NAMES = ['screen', 'lines', 'fps', 'mbps', 'fit', 'files', 'clipboard', 'keys']
const DRAG_THRESHOLD = 4

// What the floating logo, its menu and popovers show during a control session, and which keys they
// take from the remote desktop. The page draws snapshot() and layout() after every change.
export function createSessionOverlay() {
    let menuOpen
    let popover
    let perfVisible
    let fab
    let drag
    // Keys whose press was a shortcut; the remote desktop must not see their release either.
    const suppressed = new Set()

    function reset() {
        menuOpen = false
        popover = 'none'
        perfVisible = false
        fab = DEFAULT_FAB_POS
        drag = null
        suppressed.clear()
    }

    function closeMenu() {
        menuOpen = false
        popover = 'none'
    }

    function toggleMenu() {
        if (menuOpen) closeMenu()
        else menuOpen = true
    }

    function togglePopover(name) {
        popover = popover === name ? 'none' : name
    }

    function togglePerf() {
        perfVisible = !perfVisible
    }

    function shortcutFor({code, ctrlKey, shiftKey, altKey}) {
        if (ctrlKey && shiftKey && !altKey && code === 'KeyM') return togglePerf
        if (ctrlKey && shiftKey && !altKey && code === 'KeyO') return toggleMenu
        if (code !== 'Escape') return null
        if (ctrlKey && altKey && !shiftKey) return 'end'
        if (popover !== 'none') return () => togglePopover(popover)
        return menuOpen ? closeMenu : null
    }

    function dragTo(point) {
        fab = {x: drag.fab.x + point.x - drag.from.x, y: drag.fab.y + point.y - drag.from.y}
    }

    reset()

    return {
        snapshot: () => ({menuOpen, popover, perfVisible}),
        reset,
        closeMenu,
        toggleMenu,
        togglePopover,
        togglePerf,
        // A clipboard that the browser keeps closed is replaced by a field for its text.
        showClipboardText() {
            menuOpen = true
            popover = 'text'
        },
        // Also keeps the logo inside the viewport, so a later drag starts from where it is seen.
        layout(viewport, menuSize, popoverSize, row) {
            const layout = computeOverlayLayout(fab, viewport, menuSize, popoverSize, row)
            fab = layout.fab
            return layout
        },
        dragStart(point) {
            drag = {from: point, fab, moved: false}
        },
        // Whether the logo follows the pointer; small movements still count as a click.
        dragMove(point) {
            if (!drag) return false
            if (!drag.moved) {
                if (Math.hypot(point.x - drag.from.x, point.y - drag.from.y) <= DRAG_THRESHOLD) return false
                drag.moved = true
                closeMenu()
            }
            dragTo(point)
            return true
        },
        // Whether this was a drag. A click toggles the menu instead.
        dragEnd(point) {
            if (!drag) return false
            const {moved} = drag
            if (moved) dragTo(point)
            else toggleMenu()
            drag = null
            return moved
        },
        dragCancel() {
            drag = null
        },
        // A shortcut acts once per press, however long the key is held.
        keydown(event) {
            if (event.repeat && suppressed.has(event.code)) return {handled: true, end: false}
            suppressed.delete(event.code)
            const shortcut = shortcutFor(event)
            if (!shortcut) return {handled: false, end: false}
            suppressed.add(event.code)
            if (shortcut !== 'end') shortcut()
            return {handled: true, end: shortcut === 'end'}
        },
        // Whether the release belongs to a shortcut and must not reach the remote desktop.
        keyup: code => suppressed.delete(code),
    }
}
