import {mountAuth} from './auth.js'
import {mountDevices} from './devices_view.js'
import {mountDialogs} from './dialogs.js'
import {$, element, notice} from './dom.js'
import {locale, otherLanguages, switchLanguage, t, translatePage} from './i18n.js'
import {mountOrgs, setOrgPopoverOpen} from './org_view.js'
import {mountPalette} from './palette_view.js'
import {connect} from './session.js'
import {createWorkbench} from './workbench.js'

async function api(path, data, method = data ? 'POST' : 'GET') {
    const response = await fetch('/api/' + path, {
        method,
        headers: {'Content-Type': 'application/json', 'Accept-Language': locale},
        body: data ? JSON.stringify(data) : undefined,
        // Refreshes wait for one another, so one that the network swallowed has to end.
        signal: path === 'session' ? AbortSignal.timeout(15000) : undefined,
    }).catch(error => {
        throw error.name === 'TimeoutError' ? new Error(t('error.server.no_response')) : error
    })
    if (response.status === 204) return
    const result = await response.json().catch(error => {
        // Only an error page may lack JSON; half an answer must not pass for an empty profile.
        if (response.ok) throw error
        return {}
    })
    if (!response.ok) {
        const error = new Error(
            response.status === 401 && path === 'login'
                ? t('error.account.credentials')
                : result.error || t('error.server.retry')
        )
        error.status = response.status
        throw error
    }
    return result
}

translatePage()
for (const language of otherLanguages) {
    const link = element('button', language.name, 'text-link')
    link.type = 'button'
    link.lang = language.locale
    link.onclick = () => switchLanguage(language.locale)
    $('languages').append(link)
}
const workbench = createWorkbench({request: api})
const dialogs = mountDialogs({workbench, refresh})
const orgs = mountOrgs({workbench, switchOrg, edit: dialogs.edit})
const devices = mountDevices({workbench, startSession, edit: dialogs.edit})
const palette = mountPalette({workbench, startSession, switchOrg, showView, dialogs})
mountAuth({workbench, refresh})

function switchOrg(orgId) {
    if (!workbench.selectOrg(orgId)) return
    $('device-filter').value = ''
    renderWorkbench()
}

function startSession(device, orgId) {
    if (!device?.online || device.busy) return
    setOrgPopoverOpen(false)
    if (orgId !== undefined) {
        switchOrg(orgId)
        if (workbench.snapshot().activeView === 'team') showView('devices')
    }
    if (device.own) return openSession(device)
    dialogs.edit({
        title: t('devices.connect_named', {name: device.name}),
        note: t('access.secret_help'),
        label: t('access.secret'),
        secret: true,
        submit: t('devices.connect'),
        apply(secret) {
            // Closing moves the focus, so it comes before the session takes it.
            $('edit').close()
            openSession(device, secret)
        },
    })
}

function openSession(device, secret) {
    $('desk').hidden = true
    connect(
        device,
        secret,
        () => {
            $('desk').hidden = false
            renderPending()
            refresh().catch(e => notice(e.message))
        },
        notice
    )
}

function renderWorkbench() {
    const snap = workbench.snapshot()
    workbench.markRendered()
    $('entry').hidden = snap.authenticated
    $('desk').hidden = !snap.authenticated
    if (!snap.authenticated) {
        setOrgPopoverOpen(false)
        document.querySelectorAll('dialog[open]').forEach(dialog => dialog.close())
        $('devices').replaceChildren()
        $('org-options').replaceChildren()
        $('people').replaceChildren()
        $('palette-list').replaceChildren()
        return
    }

    $('account').textContent = snap.account.name
    $('avatar').textContent = snap.account.initial

    const inTeam = snap.activeView === 'team'
    $('fleet').hidden = inTeam
    $('team').hidden = !inTeam
    $('fleet-title').hidden = inTeam
    $('team-title').hidden = !inTeam
    $('fleet-controls').hidden = inTeam
    $('team-role-badge').hidden = !inTeam
    $('fleet-actions').hidden = inTeam
    $('team-actions').hidden = !inTeam
    for (const [id, selected] of [
        ['devices-tab', !inTeam],
        ['org-tab', inTeam],
    ]) {
        $(id).classList.toggle('is-active', selected)
        $(id).setAttribute('aria-pressed', String(selected))
    }

    if (!snap.activeOrg) return
    $('account-role').textContent = snap.activeOrg.roleLabel
    $('avatar-badge').title = `${snap.account.name} · ${snap.activeOrg.roleLabel}`

    orgs.renderPopover(snap)
    if (inTeam) orgs.renderMembers(snap)
    else devices.render(snap)
}

// A profile that arrives during a control session is drawn when the session ends.
function renderPending() {
    if (workbench.needsRender() && $('session').hidden) renderWorkbench()
}

async function refresh(select) {
    await workbench.refresh(select)
    renderPending()
}

function showView(view) {
    setOrgPopoverOpen(false)
    workbench.setView(view)
    renderWorkbench()
}

$('devices-tab').onclick = () => showView('devices')
$('org-tab').onclick = () => showView('team')

document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && $('org-picker').dataset.open === 'true') {
        setOrgPopoverOpen(false)
        return
    }
    const snap = workbench.snapshot()
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
        if (snap.authenticated && $('session').hidden) {
            event.preventDefault()
            palette.open()
        }
        return
    }
    if (
        !snap.authenticated ||
        !$('session').hidden ||
        $('desk').hidden ||
        snap.activeView === 'team'
    ) {
        return
    }
    if (document.querySelector('dialog[open]')) return
    const target = event.target
    if (
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement ||
        target instanceof HTMLSelectElement ||
        target instanceof HTMLButtonElement
    ) {
        return
    }
    devices.onKey(event)
})

for (const button of document.querySelectorAll('dialog .dismiss')) {
    button.addEventListener('click', () => button.closest('dialog').close())
}

refresh().catch(error => {
    $('entry').hidden = false
    notice(error.message)
})

setInterval(() => {
    if (
        workbench.snapshot().authenticated &&
        $('session').hidden &&
        !document.hidden &&
        !document.querySelector('dialog[open]')
    ) {
        refresh().catch(e => notice(e.message))
    }
}, 2000)
