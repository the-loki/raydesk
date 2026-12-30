import {$, element, icon, notice} from './dom.js'
import {switchLanguage, t} from './i18n.js'
import {setOrgPopoverOpen} from './org_view.js'

export function mountPalette({workbench, startSession, switchOrg, showView, dialogs}) {
    let paletteButtons = []

    function executePaletteEntry(entry) {
        if (!entry) return
        $('palette').close()
        if (entry.kind === 'device') {
            startSession(entry.device, entry.orgId)
            return
        }
        switch (entry.action) {
            case 'switch-org':
                switchOrg(entry.orgId)
                break
            case 'pair-device':
                dialogs.issue(true).catch(e => notice(e.message))
                break
            case 'invite-member':
                dialogs.issue(false).catch(e => notice(e.message))
                break
            case 'create-org':
                dialogs.openCreateOrgModal()
                break
            case 'join-org':
                dialogs.openJoinOrgModal()
                break
            case 'toggle-view':
                showView(workbench.snapshot().activeView === 'team' ? 'devices' : 'team')
                break
            case 'change-password':
                dialogs.openPasswordModal()
                break
            case 'switch-language':
                switchLanguage(entry.locale)
                break
        }
    }

    function syncPaletteHighlight() {
        const activeIdx = workbench.snapshot().palette.activeActionIndex
        paletteButtons.forEach((btn, idx) => {
            const active = idx === activeIdx
            btn.classList.toggle('is-active', active)
            btn.dataset.active = String(active)
            btn.setAttribute('aria-selected', String(active))
            if (active) btn.scrollIntoView({block: 'nearest'})
        })
    }

    function renderPalette() {
        const {palette} = workbench.snapshot()
        const list = $('palette-list')
        list.replaceChildren()
        paletteButtons = []

        if (palette.deviceItems.length) {
            list.append(element('div', t('palette.devices'), 'palette-group'))
            for (const entry of palette.deviceItems) {
                const btn = element('button', '', 'palette-row')
                btn.type = 'button'
                btn.disabled = !entry.actionable
                const left = element('span', '', 'palette-row-left')
                left.append(
                    element('span', '', 'status-dot ' + entry.status.dot),
                    element('span', entry.device.name),
                    element('span', entry.subtitle, 'palette-hint-muted mono')
                )
                const right = element('span', '', 'palette-row-right')
                right.append(
                    entry.actionable
                        ? element('span', t('palette.connect'), 'palette-hint-primary mono')
                        : element('span', entry.status.label, 'palette-hint-muted')
                )
                btn.append(left, right)
                if (entry.actionable) {
                    btn.onclick = () => executePaletteEntry(entry)
                    paletteButtons.push(btn)
                }
                list.append(btn)
            }
        }

        if (palette.commandItems.length) {
            list.append(element('div', t('palette.workspace_commands'), 'palette-group'))
            for (const cmd of palette.commandItems) {
                const btn = element('button', '', 'palette-row')
                btn.type = 'button'
                const left = element('span', '', 'palette-row-left')
                left.append(icon(cmd.iconName, 'icon-sm'), element('span', cmd.title))
                const right = element('span', '', 'palette-row-right')
                if (cmd.meta) right.append(element('span', cmd.meta, 'palette-hint-muted'))
                btn.append(left, right)
                btn.onclick = () => executePaletteEntry(cmd)
                paletteButtons.push(btn)
                list.append(btn)
            }
        }

        if (palette.isEmpty) {
            list.append(element('div', t('palette.no_results'), 'palette-empty'))
        }

        syncPaletteHighlight()
    }

    function openPalette() {
        if (!$('session').hidden) return
        setOrgPopoverOpen(false)
        const dialog = $('palette')
        if (dialog.open) {
            dialog.close()
            return
        }
        if (!workbench.openPalette()) return
        document.querySelectorAll('dialog[open]').forEach(d => {
            if (d.id !== 'palette') d.close()
        })
        $('palette-input').value = ''
        renderPalette()
        dialog.showModal()
        $('palette-input').focus()
    }

    $('open-palette').onclick = openPalette
    $('palette-input').addEventListener('input', () => {
        workbench.setPaletteQuery($('palette-input').value)
        renderPalette()
    })
    $('palette').onclose = () => {
        workbench.closePalette()
        $('palette-input').value = ''
        $('palette-list').replaceChildren()
        paletteButtons = []
    }
    $('palette').addEventListener('click', event => {
        if (event.target === $('palette')) $('palette').close()
    })
    $('palette').addEventListener('keydown', event => {
        if (!paletteButtons.length) return
        if (event.key === 'ArrowDown') {
            event.preventDefault()
            workbench.movePalette(1)
            syncPaletteHighlight()
        } else if (event.key === 'ArrowUp') {
            event.preventDefault()
            workbench.movePalette(-1)
            syncPaletteHighlight()
        } else if (event.key === 'Enter') {
            const entry = workbench.activePaletteItem()
            if (entry) {
                event.preventDefault()
                executePaletteEntry(entry)
            }
        }
    })

    return {open: openPalette}
}
