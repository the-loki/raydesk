import {$, element, icon} from './dom.js'
import {buildStageArt} from './stage_art.js'

function syncToolbarControls(snap) {
    for (const chip of document.querySelectorAll('.filter-chip')) {
        const active = chip.dataset.filter === snap.statusFilter
        chip.classList.toggle('is-active', active)
        chip.setAttribute('aria-pressed', String(active))
    }
    $('devices').dataset.view = snap.viewMode
    for (const [id, active] of [
        ['view-grid', snap.viewMode === 'grid'],
        ['view-list', snap.viewMode === 'list'],
    ]) {
        $(id).classList.toggle('is-active', active)
        $(id).setAttribute('aria-pressed', String(active))
    }
}

function microAction(iconName, label, title, handler, danger = false) {
    const btn = element('button', '', 'micro-action' + (danger ? ' micro-action-danger' : ''))
    btn.type = 'button'
    btn.setAttribute('aria-label', label)
    btn.title = title
    btn.append(icon(iconName, 'icon-xs'))
    btn.onclick = event => {
        event.stopPropagation()
        handler()
    }
    return btn
}

export function mountDevices({workbench, startSession, edit}) {
    function syncDevicePresentation() {
        const snap = workbench.snapshot()
        if (!snap.authenticated || !snap.activeOrg) return
        syncToolbarControls(snap)
        const byId = new Map(snap.devices.map(entry => [String(entry.device.id), entry]))
        for (const card of $('devices').querySelectorAll('article.machine')) {
            const entry = byId.get(card.dataset.deviceId)
            if (!entry) continue
            card.hidden = !entry.visible
            card.dataset.selected = String(entry.selected)
        }
        $('filter-empty').hidden = !snap.showFilterEmpty
    }

    function renderDevices(snap) {
        const org = snap.activeOrg
        const owner = org.isOwner
        $('pair').hidden = !owner
        $('empty-issue-code').hidden = !owner

        $('stat-all').textContent = String(snap.stats.all)
        $('stat-online').textContent = String(snap.stats.online)
        $('stat-busy').textContent = String(snap.stats.busy)
        $('stat-offline').textContent = String(snap.stats.offline)

        $('empty').hidden = !snap.showEmptyFleet
        $('empty-title').textContent = '暂无已登记被控机'

        const nodes = snap.devices.map(entry => {
            const {device, status: st, monogram, art, visible, selected, connectable} = entry
            const item = element('article', '', 'machine machine-card')
            item.setAttribute('role', 'listitem')
            item.hidden = !visible
            item.dataset.state = st.state
            item.dataset.status = st.key
            item.dataset.deviceId = String(device.id)
            item.dataset.selected = String(selected)
            item.onclick = event => {
                if (event.target.closest('button')) return
                if (connectable) {
                    startSession(device)
                } else if (workbench.selectDevice(device.id)) {
                    syncDevicePresentation()
                }
            }

            const stage = element('div', '', 'card-stage')
            stage.append(buildStageArt(art, device.id))

            const stageTop = element('div', '', 'stage-top')
            const badge = element('span', '', 'stage-badge ' + st.badge)
            badge.append(element('span', '', 'status-dot ' + st.dot), element('span', st.label))
            const idChip = element('span', '#' + device.id, 'stage-id mono')
            stageTop.append(badge, idChip)

            const monoBadge = element('div', monogram, 'stage-monogram mono')
            monoBadge.setAttribute('aria-hidden', 'true')
            stage.append(stageTop, monoBadge)

            const footer = element('div', '', 'card-footer')
            const meta = element('div', '', 'card-meta')
            const heading = element('h2', device.name, 'card-name')
            heading.title = device.name
            meta.append(heading)

            const actions = element('div', '', 'card-actions')
            if (owner) {
                actions.append(
                    microAction('edit', '重命名 ' + device.name, '重命名', () =>
                        edit({
                            title: '重命名设备',
                            label: '设备名称',
                            value: device.name,
                            submit: '保存',
                            apply: name => workbench.renameDevice(device.id, name),
                        })
                    ),
                    microAction(
                        'trash',
                        '忘记 ' + device.name,
                        '忘记被控机',
                        () =>
                            edit({
                                title: '忘记设备',
                                submit: '忘记设备',
                                danger: true,
                                note: `确定从当前组织移除被控机「${device.name}」？后续需重新签发配对码登记。`,
                                apply: () => workbench.forgetDevice(device.id),
                            }),
                        true
                    )
                )
            }

            let cta
            if (connectable) {
                cta = element('button', '连接', 'btn btn-primary connect-cta')
                cta.type = 'button'
                cta.onclick = event => {
                    event.stopPropagation()
                    startSession(device)
                }
            } else {
                cta = element('button', st.label, 'btn btn-disabled connect-cta')
                cta.type = 'button'
                cta.disabled = true
            }
            actions.append(cta)
            footer.append(meta, actions)
            item.append(stage, footer)
            return item
        })

        syncToolbarControls(snap)
        $('filter-empty').hidden = !snap.showFilterEmpty
        $('devices').replaceChildren(...nodes)
    }

    for (const chip of document.querySelectorAll('.filter-chip')) {
        chip.addEventListener('click', () => {
            workbench.setStatusFilter(chip.dataset.filter || 'all')
            syncDevicePresentation()
        })
    }

    $('device-filter').addEventListener('input', () => {
        workbench.setFilterQuery($('device-filter').value)
        syncDevicePresentation()
    })

    $('reset-filter').addEventListener('click', () => {
        $('device-filter').value = ''
        workbench.resetFilters()
        syncDevicePresentation()
    })

    $('view-grid').addEventListener('click', () => {
        workbench.setViewMode('grid')
        syncDevicePresentation()
    })
    $('view-list').addEventListener('click', () => {
        workbench.setViewMode('list')
        syncDevicePresentation()
    })

    // Arrow keys move the selection, Enter connects to it.
    function onKey(event) {
        if (
            event.key === 'ArrowDown' ||
            event.key === 'ArrowUp' ||
            event.key === 'ArrowRight' ||
            event.key === 'ArrowLeft'
        ) {
            const delta = event.key === 'ArrowDown' || event.key === 'ArrowRight' ? 1 : -1
            const nextId = workbench.moveSelection(delta)
            if (nextId !== null) {
                event.preventDefault()
                syncDevicePresentation()
                const activeCard = $('devices').querySelector(
                    `article.machine[data-device-id="${nextId}"]`
                )
                activeCard?.scrollIntoView({block: 'nearest'})
            }
        } else if (event.key === 'Enter') {
            const chosen = workbench.quickConnectTarget()
            if (chosen) {
                event.preventDefault()
                startSession(chosen)
            }
        }
    }

    return {render: renderDevices, onKey}
}
