import {$} from './dom.js'
import {t} from './i18n.js'
import {placePicture} from './session_layout.js'
import {originalArea} from './session_picture.js'

const size = ([width, height]) => `${width}×${height}`

const FITS = {
    contain: 'session.fit_contain',
    stretch: 'session.fit_stretch',
    original: 'session.fit_original',
}

const LABELS = {
    lines: lines => (lines ? `${lines}p` : t('session.sent_whole')),
    fit: fit => t(FITS[fit]),
    fps: String,
    mbps: String,
}

// Draws the picture settings beside the menu, and shows the picture in the chosen way.
export function mountPicture({view, video, on, picture}) {
    const stage = $('stage')
    const screens = $('their-screen')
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
    }

    function segment(name, value, chosen) {
        const button = document.createElement('button')
        button.type = 'button'
        button.className = 'segment'
        button.textContent = LABELS[name](value)
        button.setAttribute('aria-pressed', String(value === chosen))
        button.onclick = () => choose(name, value)
        return button
    }

    function draw() {
        const choices = picture.choices()
        const now = JSON.stringify(choices)
        if (now === drawn) return
        drawn = now
        $('picture-old').hidden = Boolean(choices.fps)
        for (const line of view.querySelectorAll('[data-setting]')) {
            const name = line.dataset.setting
            const [values, chosen, original] = choices[name] || [[]]
            line.hidden = values.length === 0
            if (line.hidden) continue
            if (name !== 'screen') {
                const buttons = values.map(value => segment(name, value, chosen))
                const focused = [...line.lastElementChild.children].indexOf(document.activeElement)
                line.lastElementChild.replaceChildren(...buttons)
                buttons[focused]?.focus()
                continue
            }
            const unchanged = new Option(t('session.screen_unchanged', {size: size(original)}), '')
            screens.replaceChildren(unchanged, ...values.map(value => new Option(size(value))))
            screens.value = chosen ? size(chosen) : ''
        }
    }

    on(screens, 'change', () =>
        choose('screen', screens.value ? screens.value.split('×').map(Number) : null)
    )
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
