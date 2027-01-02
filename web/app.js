import {mountAccount} from './account.js'
import {lookUp} from './address.js'
import {api} from './api.js'
import {mountComputers} from './computers_view.js'
import {mountConnectForm} from './connect_form.js'
import {mountDialogs} from './dialogs.js'
import {$, notice} from './dom.js'
import {t, translatePage} from './i18n.js'
import {opened, takeInvitation} from './opened.js'
import {mountOrganization} from './organization_view.js'
import {createRecent} from './recent.js'
import {mountServer} from './server_page.js'
import {connect} from './session.js'
import {createWorkbench} from './workbench.js'

translatePage()
const workbench = createWorkbench({request: api})
const recent = createRecent(localStorage)
/** The pages and the entries that lead to them. */
const VIEWS = {computers: 'computers', account: 'account', server: 'server-page'}
// How the desktops looked at the end of their last session. Nothing of them is stored.
const pictures = new Map()
let signedIn = false

const {edit} = mountDialogs({workbench, refresh, showView})
const computers = mountComputers({
    workbench,
    recent,
    pictures,
    edit,
    start: device => form.start(device),
    redraw: drawComputers,
})
const server = mountServer({request: api})
const form = mountConnectForm({
    workbench,
    server,
    lookUp: find,
    call: startSession,
    onTyped: drawComputers,
})
const organization = mountOrganization({workbench, edit, render})
const account = mountAccount({workbench, server, refresh, showView})

function find(text) {
    return lookUp(text, {computers: workbench.snapshot().computers, recent: recent.list()})
}

function drawComputers() {
    computers.draw(find(form.typed()))
}

function startSession(device, secret) {
    $('app').hidden = true
    connect(device, secret, ({message, wrongPassword, picture}) => {
        $('app').hidden = false
        if (picture) {
            pictures.set(device.id, picture)
            if (!workbench.computer(device.id)) recent.add(device.id)
            form.clear()
        }
        render()
        if (wrongPassword) form.refused(device, message)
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
    for (const [view, page] of Object.entries(VIEWS)) {
        $(page).hidden = view !== snap.view
        $('open-' + view).setAttribute('aria-current', view === snap.view ? 'page' : 'false')
    }
    drawComputers()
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
    // The keyboard goes on in the field that most people want there.
    if (view === 'computers') focusAddress()
    else if (view === 'server') $('own-key').focus()
    else if (!signedIn) $($('username').value ? 'password' : 'username').focus()
}

// On a phone the focus would open the keyboard over the page.
function focusAddress() {
    if (matchMedia('(pointer: fine)').matches) form.focus()
}

for (const view of Object.keys(VIEWS)) $('open-' + view).onclick = () => showView(view)
$('empty-sign-in').onclick = () => showView('account')
document.addEventListener('keydown', event => {
    const isCovered = !$('session').hidden || document.querySelector('dialog[open]')
    if (event.key === 'Escape' && $('computers').hidden && !isCovered) showView('computers')
})

// The link of an invitation fills in the number and password, unless a session is running.
function openInvitation(invitation) {
    if (!invitation || !$('session').hidden) return
    showView('computers')
    form.accept(invitation)
}

await refresh()
    // Whoever is signed in has given the key already.
    .then(() => signedIn || server.check())
    .catch(error => {
        render()
        notice(error.message)
    })
$('app').hidden = false
focusAddress()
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
