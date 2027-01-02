import {groupDigits, isCallable} from './address.js'
import {$, button, element, icon} from './dom.js'
import {t} from './i18n.js'
import {moreButton} from './menu.js'

const remove = run => ({text: t('devices.forget'), run, danger: true})

/** The list of computers: those of the account and those that were reached by their number. */
export function mountComputers({workbench, recent, pictures, edit, start, redraw}) {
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
                redraw()
            }),
        ]
    }

    function row(computer) {
        const {device, state, organization} = computer
        const item = element('article', '', 'machine')
        item.dataset.deviceId = device.id
        item.dataset.state = state
        const calls = isCallable(computer)
        if (calls) {
            const connect = button('', 'connect', () => start(device))
            connect.setAttribute('aria-label', t('devices.connect_named', {name: device.name}))
            item.append(connect)
        }
        const last = element('div', '', 'last-picture')
        last.append(pictures.get(device.id) || icon('monitor'))
        const about = element('div', '', 'about')
        about.append(element('h3', device.name))
        // A computer without a name is called by its number.
        const number = groupDigits(device.id)
        const detail = [number === device.name ? '' : number, organization].filter(Boolean).join(' · ')
        if (detail) about.append(element('small', detail))
        item.append(last, about)
        if (calls) {
            const hint = element('span', t('devices.connect'), 'button button-action hint')
            hint.setAttribute('aria-hidden', 'true')
            item.append(hint)
        } else {
            item.append(element('small', t('devices.' + state), 'state'))
        }
        const menu = menuOf(computer)
        if (menu.length) item.append(moreButton(t('devices.more', {name: device.name}), menu))
        return item
    }

    return {
        draw({computers, shown}) {
            const {account, organizations} = workbench.snapshot()
            const adds = organizations.some(org => org.owner)
            const isEmpty = computers.length === 0
            $('devices').replaceChildren(...shown.map(row))
            $('list-head').hidden = isEmpty
            $('add').hidden = !adds
            $('empty').hidden = !isEmpty
            $('empty-note').textContent = account ? t('home.empty_signed_in') : t('home.empty_note')
            $('empty-sign-in').hidden = Boolean(account)
            $('empty-add').hidden = !adds
        },
    }
}
