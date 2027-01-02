import {$, action, notice} from './dom.js'
import {mountForm} from './forms.js'
import {t} from './i18n.js'

export function mountDialogs({workbench, refresh, showView}) {
    const question = mountForm({
        form: 'edit-form',
        submit: 'edit-go',
        error: 'edit-error',
        dialog: 'edit',
    })

    function edit({title, label, submit, value, note, apply, danger, password}) {
        const dialog = $('edit')
        const input = $('edit-value')
        $('edit-title').textContent = title
        $('edit-note').textContent = note || ''
        $('edit-note').hidden = !note
        $('edit-field').hidden = !label
        $('edit-label').textContent = label || ''
        $('password-fields').hidden = $('password-fields').disabled = !password
        input.required = Boolean(label)
        input.value = value || ''
        $('edit-go').textContent = submit
        $('edit-go').className = 'button ' + (danger ? 'button-danger' : 'button-action')
        question.ask(async isAsked => {
            const result = await apply(input.value)
            if (isAsked()) dialog.close()
            await refresh(result?.id)
        })
        if (label) input.select()
        else if (password) $('current-password').focus()
        else $('edit-cancel').focus()
    }

    $('edit-cancel').onclick = () => $('edit').close()
    // The event comes late enough for the next question to be open by then.
    $('edit').onclose = () => {
        if (!$('edit').open) $('edit-form').reset()
    }

    $('change-password').onclick = () => {
        const {name} = workbench.snapshot().account
        $('edit-user').value = name
        edit({
            title: t('account.change_password'),
            password: true,
            submit: t('account.save_and_sign_out'),
            async apply() {
                await workbench.changePassword({
                    currentPassword: $('current-password').value,
                    newPassword: $('new-password').value,
                    confirmPassword: $('confirm-password').value,
                })
                $('username').value = name
                showView('account')
                notice(t('account.password_changed'))
            },
        })
    }
    $('create-org').onclick = () =>
        edit({
            title: t('org.create'),
            label: t('org.name'),
            submit: t('org.create_submit'),
            apply: name => workbench.createOrg(name),
        })
    $('join-org').onclick = () =>
        edit({
            title: t('org.join'),
            label: t('code.invite'),
            submit: t('org.join_submit'),
            apply: code => workbench.joinOrg(code),
        })

    let copyLabel
    function showCode({title, help, label, copy, code}) {
        $('code-title').textContent = title
        $('code-help').textContent = help
        $('code-value').setAttribute('aria-label', label)
        $('code-value').value = code
        copyLabel = copy
        $('copy-code').textContent = copy
        $('copy-code').disabled = false
        if (!$('code').open) $('code').showModal()
        $('copy-code').focus()
    }

    let asked
    /** Shows a new code, unless another one was asked for or whoever asked went on meanwhile. */
    async function offerCode(words, issue) {
        const question = (asked = {})
        try {
            const code = await issue()
            if (asked === question && !$('app').hidden) showCode({...words, code})
        } catch (e) {
            if (asked === question) $('code').close()
            notice(e.message)
        }
    }

    const offerPairing = organizationId =>
        offerCode(
            {
                title: t('home.add'),
                help: t('code.pairing_help'),
                label: t('code.pairing'),
                copy: t('code.copy_pairing'),
            },
            () => workbench.issuePairing(organizationId)
        )

    function addComputer() {
        const {organizations, organization} = workbench.snapshot()
        const owned = organizations.filter(org => org.owner)
        const chosen = owned.find(org => org.id === organization.id) || owned[0]
        $('code-org-field').hidden = owned.length < 2
        $('code-org').replaceChildren(
            ...owned.map(({id, name}) => new Option(name, id, false, id === chosen.id))
        )
        offerPairing(chosen.id)
    }
    $('add').onclick = $('empty-add').onclick = addComputer
    $('code-org').onchange = event => {
        // The code of the other organization would take the computer there.
        $('code-value').value = ''
        $('copy-code').disabled = true
        offerPairing(Number(event.target.value))
    }
    action('invite', () => {
        $('code-org-field').hidden = true
        return offerCode(
            {
                title: t('members.invite'),
                help: t('code.invite_help'),
                label: t('code.invite'),
                copy: t('code.copy_invite'),
            },
            () => workbench.issueInvite()
        )
    })
    $('code').onclose = () => {
        // The event comes late enough for the next code to be asked for by then.
        if ($('code').open) return
        $('code-value').value = ''
        asked = null
    }
    $('copy-code').onclick = async () => {
        $('code-value').select()
        try {
            await navigator.clipboard.writeText($('code-value').value)
            $('copy-code').textContent = t('code.copied')
            setTimeout(() => {
                $('copy-code').textContent = copyLabel
            }, 2000)
        } catch {
            $('copy-code').textContent = t('code.copy_by_hand')
        }
    }

    return {edit}
}
