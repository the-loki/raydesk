import {groupDigits} from './connect_form.js'
import {$, button, element, icon} from './dom.js'
import {t} from './i18n.js'
import {moreButton} from './menu.js'

function picture(last) {
    const frame = element('div', '', 'tile-picture')
    frame.append(last || icon('computer-large'))
    return frame
}

const ACTIONS = {
    available: 'devices.connect',
    recent: 'devices.connect',
    busy: 'devices.busy',
    offline: 'devices.offline',
}

const remove = run => ({text: t('devices.forget'), run, danger: true})

/** The computers of the account and those that were reached by their number. */
export function mountComputers({workbench, recent, pictures, edit, connect}) {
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

    function tile({device, state, organization, menu}) {
        const item = element('article', '', 'tile machine')
        item.dataset.deviceId = device.id
        item.dataset.state = state
        const name = element('h3', device.name)
        name.id = 'computer-' + device.id
        const start = button(t(ACTIONS[state]), 'button button-small', () => connect(device))
        start.disabled = state === 'busy' || state === 'offline'
        start.setAttribute('aria-describedby', name.id)
        const label = element('div', '', 'tile-label')
        label.append(name)
        const number = groupDigits(device.id)
        // A computer without a name is called by its number.
        if (organization || number !== device.name) {
            label.append(element('p', organization || number, 'tile-detail'))
        }
        const foot = element('div', '', 'tile-foot')
        foot.append(label, start)
        item.append(picture(pictures.get(device.id)), foot)
        if (menu.length) item.append(moreButton(t('devices.more', {name: device.name}), menu))
        return item
    }

    function render({account, computers}) {
        const known = new Set(computers.map(({device}) => device.id))
        const tiles = [
            ...computers.map(computer =>
                tile({
                    ...computer,
                    menu: computer.owner
                        ? [
                              {text: t('devices.rename'), run: () => rename(computer.device)},
                              remove(() => forget(computer.device)),
                          ]
                        : [],
                })
            ),
            ...recent
                .list()
                .filter(number => !known.has(number))
                .map(number =>
                    tile({
                        device: {id: number, name: groupDigits(number)},
                        state: 'recent',
                        menu: [
                            remove(() => {
                                recent.remove(number)
                                pictures.delete(number)
                                render(workbench.snapshot())
                            }),
                        ],
                    })
                ),
        ]
        $('devices').replaceChildren(...tiles)
        $('empty').hidden = tiles.length > 0
        $('empty-note').textContent = account ? t('home.empty_signed_in') : t('home.empty_note')
        $('empty-sign-in').hidden = Boolean(account)
        $('add-computer').hidden = !workbench.snapshot().organizations.some(org => org.owner)
    }

    return {render}
}
