import {$, button, element, icon} from './dom.js'
import {t} from './i18n.js'
import {placePicture} from './session_layout.js'
import {originalArea} from './session_picture.js'

const size = ([width, height]) => `${width}×${height}`

const FITS = {
    contain: 'session.fit_contain',
    stretch: 'session.fit_stretch',
    original: 'session.fit_original',
}

const MOUSE = {
    auto: 'session.mouse_auto',
    captured: 'session.mouse_captured',
    free: 'session.mouse_free',
}

const LABELS = {
    screen: size,
    lines: lines => (lines ? `${lines}p` : t('session.sent_whole')),
    fps: fps => `${fps} FPS`,
    mbps: mbps => `${mbps} Mbps`,
    fit: fit => t(FITS[fit]),
    sound: on => t(on ? 'session.sound_on' : 'session.sound_off'),
    mouse: mouse => t(MOUSE[mouse]),
}

// Draws what holds for the picture into the menu and its choices into a list beside it, and shows the
// picture in the chosen way.
export function mountPicture({view, video, on, picture, onChosen}) {
    const stage = $('stage')
    const list = $('popover-choices')
    let open = 'none'
    let pointer = {x: 0, y: 0}
    let drawn

    function place() {
        view.dataset.fit = picture.fit()
        if (picture.fit() !== 'original' || !video.videoWidth) return
        const room = {width: stage.clientWidth, height: stage.clientHeight}
        const source = {width: video.videoWidth, height: video.videoHeight}
        placePicture(originalArea(source, devicePixelRatio, room, pointer))
    }

    function choose(name, value) {
        picture.set(name, value)
        draw()
        place()
        onChosen()
    }

    function choice(name, value, label, holds) {
        const row = button('', 'menu-row', () => choose(name, value))
        row.setAttribute('role', 'radio')
        row.setAttribute('aria-checked', String(holds))
        const mark = icon('check')
        mark.classList.add('menu-check')
        row.append(element('span', label), mark)
        return row
    }

    function drawList(choices) {
        const [values, chosen, original] = choices[open] || [[]]
        const rows = values.map(value =>
            choice(open, value, LABELS[open](value), String(value) === String(chosen))
        )
        // The other screen can also keep the resolution that it had at first.
        if (original) {
            const unchanged = t('session.screen_unchanged', {size: size(original)})
            rows.unshift(choice(open, null, unchanged, chosen === null))
        }
        const focused = [...list.children].indexOf(document.activeElement)
        list.replaceChildren(...rows)
        rows[focused]?.focus()
        if (rows.length) list.setAttribute('aria-label', $('menu-' + open).innerText.split('\n')[0])
    }

    function draw() {
        const choices = picture.choices()
        const now = JSON.stringify([open, choices])
        if (now === drawn) return
        drawn = now
        for (const name of Object.keys(LABELS)) {
            const [values, chosen, original] = choices[name] || [[]]
            const row = $('menu-' + name)
            row.hidden = values.length === 0
            if (!row.hidden) {
                row.querySelector('small').textContent = LABELS[name](chosen ?? original)
            }
        }
        drawList(choices)
    }

    on(video, 'pointermove', e => {
        const area = stage.getBoundingClientRect()
        pointer = {x: e.clientX - area.x, y: e.clientY - area.y}
        if (picture.fit() === 'original') place()
    })
    on(video, 'resize', place)
    on(window, 'resize', place)
    draw()
    place()

    return {
        draw,
        show(popover) {
            open = popover
            draw()
        },
        // The area of the picture and a size of the same shape, for the places that events report.
        area() {
            const area = video.getBoundingClientRect()
            const stretched = picture.fit() === 'stretch' && video.videoWidth
            return stretched
                ? [area, area.width, area.height]
                : [area, video.videoWidth, video.videoHeight]
        },
    }
}
