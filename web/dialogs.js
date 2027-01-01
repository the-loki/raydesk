import {$, action, notice} from './dom.js'
import {t} from './i18n.js'

export function mountDialogs({workbench, refresh, showView}) {
    function edit({title, label, submit, value, note, apply, danger, password}) {
        const dialog = $('edit')
        const input = $('edit-value')
        $('edit-title').textContent = title
        $('edit-note').textContent = note || ''
        $('edit-note').hidden = !note
        $('edit-error').textContent = ''
        $('edit-field').hidden = !label
        $('edit-label').textContent = label || ''
        $('password-fields').hidden = $('password-fields').disabled = !password
        input.required = Boolean(label)
        input.value = value || ''
        $('edit-go').textContent = submit
        $('edit-go').className = 'button ' + (danger ? 'button-danger' : 'button-action')
        $('edit-form').onsubmit = async event => {
            event.preventDefault()
            if ($('edit-go').disabled) return
            $('edit-go').disabled = true
            try {
                const result = await apply(input.value)
                dialog.close()
                await refresh(result?.id)
            } catch (err) {
                if (dialog.open) $('edit-error').textContent = err.message
                else notice(err.message)
            } finally {
                $('edit-go').disabled = false
            }
        }
        dialog.showModal()
        if (label) input.select()
        else if (password) $('current-password').focus()
        else $('edit-cancel').focus()
    }

    $('edit-cancel').onclick = () => $('edit').close()
    $('edit-form').oninput = () => {
        $('edit-error').textContent = ''
    }
    $('edit').onclose = () => {
        $('edit-form').reset()
        $('edit-form').onsubmit = null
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
                showView('settings')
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
        if (!$('code').open) $('code').showModal()
        $('copy-code').focus()
    }

    async function issuePairing(organizationId) {
        showCode({
            title: t('home.add'),
            help: t('code.pairing_help'),
            label: t('code.pairing'),
            copy: t('code.copy_pairing'),
            code: await workbench.issuePairing(organizationId),
        })
    }

    async function addComputer() {
        const {organizations, organization} = workbench.snapshot()
        const owned = organizations.filter(org => org.owner)
        const chosen = owned.find(org => org.id === organization.id) || owned[0]
        $('code-org-field').hidden = owned.length < 2
        $('code-org').replaceChildren(
            ...owned.map(({id, name}) => new Option(name, id, false, id === chosen.id))
        )
        await issuePairing(chosen.id).catch(e => notice(e.message))
    }
    $('code-org').onchange = event =>
        issuePairing(Number(event.target.value)).catch(e => notice(e.message))
    action('invite', async () => {
        $('code-org-field').hidden = true
        showCode({
            title: t('members.invite'),
            help: t('code.invite_help'),
            label: t('code.invite'),
            copy: t('code.copy_invite'),
            code: await workbench.issueInvite(),
        })
    })
    $('code').onclose = () => {
        $('code-value').value = ''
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

    return {edit, addComputer}
}
