import {$, action, notice} from './dom.js'
import {t} from './i18n.js'
import {setOrgPopoverOpen} from './org_view.js'

export function mountDialogs({workbench, refresh}) {
    function edit({title, label, submit, value, note, apply, danger, password, secret}) {
        setOrgPopoverOpen(false)
        const dialog = $('edit')
        const input = $('edit-value')
        const accountName = workbench.snapshot().account?.name || ''
        $('edit-title').textContent = title
        $('edit-note').textContent = note || ''
        $('edit-note').hidden = !note
        $('edit-error').textContent = ''
        $('edit-field').hidden = !label
        $('password-fields').hidden = $('password-fields').disabled = !password
        if (password) $('edit-user').value = accountName
        $('edit-label').textContent = label || ''
        input.type = secret ? 'password' : 'text'
        input.required = !!label
        input.value = value || ''
        $('edit-go').textContent = submit
        $('edit-go').className = 'btn ' + (danger ? 'btn-danger' : 'btn-primary')
        $('edit-form').onsubmit = async event => {
            event.preventDefault()
            if ($('edit-go').disabled) return
            $('edit-go').disabled = true
            try {
                const result = await apply(input.value.trim())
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
        if (label) {
            input.focus()
            input.select()
        } else if (password) {
            $('current-password').focus()
        } else {
            $('edit-cancel').focus()
        }
    }

    $('edit-cancel').onclick = () => $('edit').close()
    $('edit').onclose = () => {
        $('edit-form').reset()
        $('edit-form').onsubmit = null
        $('edit-error').textContent = ''
        $('edit-note').textContent = ''
        $('edit-note').hidden = true
    }

    function openPasswordModal() {
        const accountName = workbench.snapshot().account?.name || ''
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
                $('username').value = accountName
                notice(t('account.password_changed'))
            },
        })
    }

    function openCreateOrgModal() {
        edit({
            title: t('org.create'),
            label: t('org.name'),
            submit: t('org.create_submit'),
            apply: name => workbench.createOrg(name),
        })
    }

    function openJoinOrgModal() {
        edit({
            title: t('org.join'),
            label: t('code.invite'),
            submit: t('org.join_submit'),
            apply: code => workbench.joinOrg(code),
        })
    }

    $('change-password').onclick = openPasswordModal
    $('create-org').onclick = openCreateOrgModal
    $('join-org').onclick = openJoinOrgModal
    $('org-pop-create').onclick = openCreateOrgModal
    $('org-pop-join').onclick = openJoinOrgModal

    let copyResetTimer
    async function issue(pair) {
        setOrgPopoverOpen(false)
        const issued = await workbench.issueCode(pair)
        if (!issued) return
        clearTimeout(copyResetTimer)
        $('copy-code').classList.remove('btn-copied')
        $('code-title').textContent = issued.title
        $('code-org').textContent = issued.orgName
        $('code-desc').textContent = issued.description
        $('pair-code').value = issued.code
        $('code-label').textContent = issued.label
        $('copy-code-label').textContent = issued.copyLabel
        $('pairing').showModal()
    }

    action('pair', () => issue(true))
    action('empty-issue-code', () => issue(true))
    action('org-pair-btn', () => issue(true))
    action('invite', () => issue(false))
    $('pairing').onclose = () => {
        clearTimeout(copyResetTimer)
        $('copy-code').classList.remove('btn-copied')
        $('pair-code').value = ''
        $('code-label').textContent = ''
    }
    action('copy-code', async () => {
        $('pair-code').select()
        const defaultText = $('copy-code-label').textContent
        try {
            await navigator.clipboard.writeText($('pair-code').value)
            $('copy-code').classList.add('btn-copied')
            $('copy-code-label').textContent = t('code.copied')
            clearTimeout(copyResetTimer)
            copyResetTimer = setTimeout(() => {
                $('copy-code').classList.remove('btn-copied')
                $('copy-code-label').textContent = defaultText
            }, 1800)
        } catch {
            $('copy-code-label').textContent = t('code.copy_by_hand')
        }
    })

    return {edit, issue, openPasswordModal, openCreateOrgModal, openJoinOrgModal}
}
