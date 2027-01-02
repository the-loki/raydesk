import {$, notice} from './dom.js'
import {t} from './i18n.js'
import {applyLayoutVars} from './session_layout.js'
import {LIST_NAMES, createSessionOverlay} from './session_overlay.js'

const measured = el => ({width: el?.offsetWidth || 0, height: el?.offsetHeight || 0})

function showFullscreenState(view, isFullscreen) {
    view.dataset.fullscreen = String(isFullscreen)
    $('fullscreen-label').textContent = isFullscreen
        ? t('session.exit_full_screen')
        : t('session.full_screen')
    $('fullscreen')
        .querySelector('use')
        .setAttribute('href', isFullscreen ? '#i-minimize' : '#i-maximize')
}

// Draws the session overlay and feeds it clicks, drags and shortcuts.
export function mountOverlay({view, video, on, showChoices, onMenu, onOpened, onCombo, onEnd}) {
    const overlay = createSessionOverlay()
    const fab = $('session-fab')
    const menu = $('session-menu')
    // The settings of the picture share one list.
    const popoverOf = name => $('popover-' + name) || $('popover-choices')
    const rows = Object.fromEntries(LIST_NAMES.map(name => [name, $('menu-' + name)]))
    // The line beside which a list opens.
    const rowOf = name => rows[name === 'text' ? 'clipboard' : name]
    let drawn = overlay.snapshot()

    const focusVideo = () => video.focus({preventScroll: true})

    function relayout() {
        const {popover} = overlay.snapshot()
        const layout = overlay.layout(
            {width: view.clientWidth || innerWidth, height: view.clientHeight || innerHeight},
            measured(menu),
            popover === 'none' ? undefined : measured(popoverOf(popover)),
            rowOf(popover) && {
                top: rowOf(popover).offsetTop - menu.scrollTop,
                height: rowOf(popover).offsetHeight,
            }
        )
        const popovers = view.querySelectorAll('.session-popover')
        applyLayoutVars(layout, {fab, menu, popovers})
        view.dataset.toastSide = layout.toastSide
    }

    function draw() {
        const {menuOpen, popover, perfVisible} = overlay.snapshot()
        view.dataset.menu = menuOpen ? 'open' : 'closed'
        view.dataset.popover = popover
        view.dataset.perf = perfVisible ? 'visible' : 'hidden'
        fab.setAttribute('aria-expanded', String(menuOpen))
        $('perf-switch').setAttribute('aria-checked', String(perfVisible))
        for (const name of LIST_NAMES) {
            rows[name].setAttribute('aria-expanded', String(name === popover))
        }
        showChoices(popover)
        relayout()
    }

    // Draws a change the user made, together with what follows from it.
    function update() {
        const before = drawn
        drawn = overlay.snapshot()
        draw()
        if (before.menuOpen && !drawn.menuOpen) focusVideo()
        if (before.menuOpen !== drawn.menuOpen) onMenu()
        const opened = name => !before[name] && drawn[name]
        if (opened('menuOpen') || opened('perfVisible')) onOpened(drawn)
    }

    function act(change) {
        change()
        update()
    }

    // Small movements still count as a click on the logo, larger ones drag it anywhere.
    const point = e => ({x: e.clientX, y: e.clientY})
    on(fab, 'pointerdown', e => {
        if (e.button !== 0) return
        e.preventDefault()
        overlay.dragStart(point(e))
        fab.setPointerCapture(e.pointerId)
    })
    on(fab, 'pointermove', e => {
        if (!overlay.dragMove(point(e))) return
        if (drawn.menuOpen) update()
        else relayout()
    })
    on(fab, 'pointerup', e => {
        const dragged = overlay.dragEnd(point(e))
        update()
        if (dragged) focusVideo()
    })
    on(fab, 'pointercancel', () => overlay.dragCancel())
    on(fab, 'keydown', e => {
        if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault()
            act(overlay.toggleMenu)
        }
    })

    // Clicks go through the performance bar, so it does not notice the pointer itself.
    const bar = $('perf-bar')
    on(view, 'pointermove', e => {
        const {left, right, bottom} = bar.getBoundingClientRect()
        const over = e.clientX >= left && e.clientX <= right && e.clientY <= bottom
        bar.toggleAttribute('data-hovered', over)
    })
    on(view, 'pointerleave', () => bar.removeAttribute('data-hovered'))

    on($('perf-switch'), 'click', () => act(overlay.togglePerf))
    for (const name of LIST_NAMES) {
        on(rows[name], 'click', () => act(() => overlay.togglePopover(name)))
    }
    for (const button of view.querySelectorAll('[data-combo]')) {
        on(button, 'click', () => {
            act(overlay.closeMenu)
            onCombo(button.dataset.combo.split(','))
        })
    }

    on(document, 'fullscreenchange', () => {
        showFullscreenState(view, document.fullscreenElement === view)
        act(overlay.closeMenu)
        focusVideo()
    })
    on($('fullscreen'), 'click', () => {
        if (document.fullscreenElement) document.exitFullscreen()
        else view.requestFullscreen().catch(() => notice(t('error.session.full_screen')))
        act(overlay.closeMenu)
    })
    on(window, 'resize', relayout)

    // Whether the key press was a shortcut and is dealt with.
    function shortcut(e) {
        const {handled, end} = overlay.keydown(e)
        if (!handled) return false
        e.preventDefault()
        if (end) onEnd()
        else update()
        return true
    }
    on(document, 'keydown', e => {
        if (e.target !== video) shortcut(e)
    })
    // The release may land on whichever element has focus by then.
    on(document, 'keyup', e => overlay.keyup(e.code))

    // Nothing of the last session is left.
    bar.removeAttribute('data-hovered')
    showFullscreenState(view, false)
    draw()

    return {
        relayout,
        focusVideo,
        shortcut,
        released: e => overlay.keyup(e.code),
        closeMenu() {
            if (drawn.menuOpen) act(overlay.closeMenu)
        },
        showClipboardText: () => act(overlay.showClipboardText),
    }
}
