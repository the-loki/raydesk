import {$, button, element} from './dom.js'
import {t} from './i18n.js'

export function mountOrganization({workbench, edit, render}) {
    $('org-choice').onchange = event => {
        workbench.selectOrganization(Number(event.target.value))
        render()
    }

    const remove = (person, organization) =>
        edit({
            title: t('members.remove_title'),
            note: t('members.remove_question', {name: person.name}),
            submit: t('members.remove'),
            danger: true,
            apply: () => workbench.removeMember(organization.id, person.id),
        })

    function member(person, organization, account) {
        const row = element('li', '', 'row')
        const name = element('span', person.name, 'row-name')
        if (person.id === account.id) name.append(' ', element('small', t('members.you')))
        const side = element('span', '', 'row-actions')
        side.append(
            element('span', t(person.role === 'owner' ? 'members.owner' : 'members.member'), 'note')
        )
        if (person.role === 'member') {
            const start = button(t('members.remove'), 'button button-small', () =>
                remove(person, organization)
            )
            start.setAttribute('aria-label', t('members.remove_named', {name: person.name}))
            side.append(start)
        }
        row.append(name, side)
        return row
    }

    return {
        render({account, organizations, organization}) {
            if (!organization) return
            const several = organizations.length > 1
            $('org-name').textContent = organization.name
            $('org-name').classList.toggle('sr-only', several)
            $('org-choice-wrap').hidden = !several
            $('org-choice').replaceChildren(
                ...organizations.map(({id, name}) => new Option(name, id, false, id === organization.id))
            )
            for (const id of ['invite', 'people']) {
                $(id).hidden = !organization.owner
            }
            $('membership').hidden = organization.owner
            $('people').replaceChildren(
                ...organization.members.map(person => member(person, organization, account))
            )
        },
    }
}
