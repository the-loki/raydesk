import {groupDigits} from './connect_form.js'
import {$, button, element, icon} from './dom.js'
import {t} from './i18n.js'
import {moreButton} from './menu.js'

const remove = run => ({text: t('devices.forget'), run, danger: true})
const isCallable = ({state}) => state === 'available' || state === 'recent'

/** The wall of computers: those of the account and those that were reached by their number. */
export function mountComputers({workbench, recent, pictures, edit, addComputer, start}) {
    const rename = device =>
        edit({
            title: t('devices.rename_title'),
            label: t('devices.name'),
            value: device.name,
            submit: t('dialog.save'),
            apply: name => workbench.renameDevice(device.id, name),
        })

    const forget = device =>
        edit({
            title: t('devices.forget_title'),
            note: t('devices.forget_question', {name: device.name}),
            submit: t('devices.forget'),
            danger: true,
            apply: () => workbench.forgetDevice(device.id),
        })

    // Those that are offline come last.
    function listed() {
        const {computers} = workbench.snapshot()
        const known = new Set(computers.map(({device}) => device.id))
        const others = recent
            .list()
            .filter(number => !known.has(number))
            .map(number => ({device: {id: number, name: groupDigits(number)}, state: 'recent'}))
        const isOffline = ({state}) => state === 'offline'
        return [
            ...computers.filter(computer => !isOffline(computer)),
            ...others,
            ...computers.filter(isOffline),
        ]
    }

    function named(part) {
        const wanted = part.toLowerCase()
        return listed().filter(({device}) => device.name.toLowerCase().includes(wanted))
    }

    // Until a computer was seen, a drawn one stands for it, whose screen is dark while it is offline.
    function picture(device, state) {
        const last = pictures.get(device.id)
        if (last) return last
        const drawn = element('img', '', 'drawn')
        drawn.src = state === 'offline' ? '/computer-off.svg' : '/computer-on.svg'
        drawn.alt = ''
        drawn.draggable = false
        return drawn
    }

    function menuOf({device, state, owner}) {
        if (owner) {
            return [
                {text: t('devices.rename'), run: () => rename(device)},
                remove(() => forget(device)),
            ]
        }
        if (state !== 'recent') return []
        return [
            remove(() => {
                recent.remove(device.id)
                pictures.delete(device.id)
                draw('')
            }),
        ]
    }

    function tile(computer) {
        const {device, state, organization} = computer
        const item = element('article', '', 'tile machine')
        item.dataset.deviceId = device.id
        item.dataset.state = state
        let frame
        if (isCallable(computer)) {
            frame = button('', 'tile-picture', () => start(device))
            frame.setAttribute('aria-label', t('devices.connect_named', {name: device.name}))
            const hint = element('span', t('devices.connect'), 'button button-action')
            hint.setAttribute('aria-hidden', 'true')
            frame.append(picture(device, state), hint)
        } else {
            frame = element('div', '', 'tile-picture')
            frame.append(picture(device, state))
        }
        const caption = element('div', '', 'caption')
        caption.append(element('h3', device.name))
        const number = groupDigits(device.id)
        const detail =
            state === 'busy' || state === 'offline' ? t('devices.' + state) : organization || number
        // A computer without a name is called by its number.
        if (detail !== device.name) caption.append(element('small', detail))
        item.append(frame, caption)
        const menu = menuOf(computer)
        if (menu.length) item.append(moreButton(t('devices.more', {name: device.name}), menu))
        return item
    }

    function addTile() {
        const item = element('div', '', 'tile tile-add')
        const frame = button('', 'tile-picture', addComputer)
        frame.setAttribute('aria-label', t('home.add'))
        frame.append(icon('plus'))
        const caption = element('div', '', 'caption')
        caption.append(element('span', t('home.add')))
        item.append(frame, caption)
        return item
    }

    /** Shows all of them, or those with a part of the name. */
    function draw(part) {
        const {account, organizations} = workbench.snapshot()
        const adds = organizations.some(org => org.owner)
        const isEmpty = listed().length === 0
        const tiles = (part ? named(part) : listed()).map(tile)
        if (adds) tiles.push(addTile())
        $('devices').replaceChildren(...tiles)
        $('devices').hidden = isEmpty
        $('empty').hidden = !isEmpty
        $('empty-note').textContent = account ? t('home.empty_signed_in') : t('home.empty_note')
        $('empty-sign-in').hidden = Boolean(account)
        $('empty-add').hidden = !adds
    }

    $('empty-add').onclick = addComputer

    return {
        draw,
        /** The first one with this part of a name that can be connected to. */
        find: part => named(part).find(isCallable)?.device,
    }
}
