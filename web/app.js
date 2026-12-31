import {mountAccount} from './account.js'
import {api} from './api.js'
import {mountComputers} from './computers_view.js'
import {mountConnectForm} from './connect_form.js'
import {mountDialogs} from './dialogs.js'
import {$, notice} from './dom.js'
import {t, translatePage} from './i18n.js'
import {opened, takeInvitation} from './opened.js'
import {mountOrganization} from './organization_view.js'
import {createRecent} from './recent.js'
import {connect} from './session.js'
import {createWorkbench} from './workbench.js'

translatePage()
const workbench = createWorkbench({request: api})
const recent = createRecent(localStorage)
// How the desktops looked at the end of their last session. Nothing of them is stored.
const pictures = new Map()
let signedIn = false

const {edit} = mountDialogs({workbench, refresh, showView})
const form = mountConnectForm({workbench, request: api, call: startSession})
const computers = mountComputers({
    workbench,
    recent,
    pictures,
    edit,
    connect: device => (device.own ? startSession(device) : form.askPassword(device)),
})
const organization = mountOrganization({workbench, edit, render})
const account = mountAccount({workbench, refresh, showView})

function startSession(device, secret) {
    $('app').hidden = true
    connect(device, secret, notice, ({message, wrongPassword, picture}) => {
        $('app').hidden = false
        if (picture) {
            pictures.set(device.id, picture)
            if (!workbench.computer(device.id)) recent.add(device.id)
            form.clear()
        }
        render()
        if (message && !picture && !device.own) form.fail(device, message, wrongPassword)
        else if (message) notice(message)
        refresh().catch(e => notice(e.message))
    })
}

function render() {
    workbench.markRendered()
    const snap = workbench.snapshot()
    if (signedIn && !snap.account) {
        document.querySelectorAll('dialog[open]').forEach(dialog => dialog.close())
        pictures.clear()
    }
    signedIn = Boolean(snap.account)

    for (const item of document.querySelectorAll('.rail-item[data-view]')) {
        const {view} = item.dataset
        item.hidden = (view === 'organization' && !signedIn) || (view === 'sign-in' && signedIn)
        if (view === snap.view) item.setAttribute('aria-current', 'page')
        else item.removeAttribute('aria-current')
        $(view).hidden = view !== snap.view
    }
    $('account').hidden = !signedIn
    $('account-name').textContent = snap.account?.name || ''
    computers.render(snap)
    organization.render(snap)
    account.render(snap)
}

// A profile that arrives during a control session is drawn when the session ends.
function renderPending() {
    if (!workbench.needsRender() || !$('session').hidden) return
    const expired = signedIn && !workbench.snapshot().account
    render()
    if (expired) notice(t('auth.expired'))
}

async function refresh(select) {
    await workbench.refresh(select)
    renderPending()
}

function showView(view) {
    workbench.setView(view)
    render()
    if (view === 'sign-in') $($('username').value ? 'password' : 'username').focus()
}

for (const item of document.querySelectorAll('.rail-item[data-view]')) {
    item.onclick = () => showView(item.dataset.view)
}
$('account').onclick = () => showView('settings')

// The link of an invitation fills in the number and password.
function openInvitation(invitation) {
    if (!invitation) return
    showView('computers')
    form.accept(invitation)
}

await refresh().catch(error => {
    render()
    notice(error.message)
})
$('app').hidden = false
// On a phone the focus would open the keyboard over the page.
if (matchMedia('(pointer: fine)').matches) form.focus()
openInvitation(opened)
window.addEventListener('hashchange', () => openInvitation(takeInvitation()))

setInterval(() => {
    if (
        signedIn &&
        $('session').hidden &&
        !document.hidden &&
        !document.querySelector('dialog[open]')
    ) {
        refresh().catch(e => notice(e.message))
    }
}, 2000)
