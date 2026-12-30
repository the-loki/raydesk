import {$, element, icon} from './dom.js'

export function setOrgPopoverOpen(open) {
    $('org-picker').dataset.open = String(open)
    $('org-trigger').setAttribute('aria-expanded', String(open))
}

function setMetricValue(el, count, unit) {
    el.replaceChildren(
        document.createTextNode(String(count) + ' '),
        element('span', unit, 'metric-unit')
    )
}

export function mountOrgs({workbench, switchOrg, edit}) {
    $('org-trigger').addEventListener('click', event => {
        event.stopPropagation()
        const next = $('org-picker').dataset.open !== 'true'
        setOrgPopoverOpen(next)
    })

    document.addEventListener('click', event => {
        if ($('org-picker').dataset.open === 'true' && !event.target.closest('#org-picker')) {
            setOrgPopoverOpen(false)
        }
    })

    function renderOrgPopover(snap) {
        const active = snap.activeOrg
        $('org-current-name').textContent = active.name
        $('org-current-ratio').textContent = `${snap.stats.online}/${snap.stats.all}`
        $('org-current-ratio').hidden = snap.activeView === 'team'

        $('org-options').replaceChildren(
            ...snap.orgs.map(org => {
                const btn = element('button', '', 'org-option' + (org.active ? ' is-selected' : ''))
                btn.type = 'button'
                btn.setAttribute('role', 'menuitemradio')
                btn.setAttribute('aria-checked', String(org.active))
                btn.setAttribute('aria-label', '切换组织 ' + org.name)

                const main = element('span', '', 'org-option-main')
                main.append(icon(org.active ? 'check' : 'building', 'icon-xs'), element('span', org.name))
                const meta = element(
                    'span',
                    `${org.idleCount}/${org.totalCount} · ${org.roleLabel}`,
                    'org-option-meta mono'
                )
                btn.append(main, meta)
                btn.onclick = () => {
                    setOrgPopoverOpen(false)
                    switchOrg(org.id)
                }
                return btn
            })
        )
    }

    function renderMembers(snap) {
        const org = snap.activeOrg
        const owner = org.isOwner
        const roleBadge = $('team-role-badge')
        roleBadge.textContent = org.roleLabel
        roleBadge.className = 'role-pill ' + (owner ? 'role-owner' : 'role-member')
        $('invite').hidden = !owner
        $('members-card').hidden = !owner
        $('org-hint-bar').hidden = !owner
        $('membership-card').hidden = owner

        if (org.summary.memberCount !== null) {
            setMetricValue($('org-metric-members'), org.summary.memberCount, '人')
        } else {
            $('org-metric-members').textContent = '已加入'
        }
        setMetricValue($('org-metric-devices'), org.summary.deviceCount, '台')
        setMetricValue($('org-metric-online'), org.summary.onlineCount, '台')
        $('org-metric-online').classList.toggle('metric-value-online', org.summary.onlineCount > 0)

        if (owner) {
            $('member-title').textContent = '成员与权限'
            $('membership').textContent = ''
            $('people').replaceChildren(
                ...org.members.map(person => {
                    const row = element('li', '', 'member-row')
                    const info = element('div', '', 'member-info')
                    const av = element(
                        'div',
                        person.name.slice(0, 1).toUpperCase(),
                        'avatar avatar-md' + (person.role === 'owner' ? '' : ' avatar-muted')
                    )
                    av.setAttribute('aria-hidden', 'true')
                    const nameWrap = element('div')
                    nameWrap.append(element('span', person.name, 'member-name'))
                    if (person.id === snap.account.id) {
                        nameWrap.append(element('span', '当前账号', 'member-self'))
                    }
                    info.append(av, nameWrap)

                    const right = element('div', '', 'member-right')
                    right.append(
                        element(
                            'span',
                            person.role === 'owner' ? '所有者' : '成员',
                            'role-pill ' + (person.role === 'owner' ? 'role-owner' : 'role-member')
                        )
                    )
                    if (person.role === 'member') {
                        const rm = element('button', '移除', 'member-remove')
                        rm.type = 'button'
                        rm.setAttribute('aria-label', '移除 ' + person.name)
                        rm.onclick = () =>
                            edit({
                                title: '移除成员',
                                submit: '移除成员',
                                danger: true,
                                note: `确定将成员「${person.name}」移出「${org.name}」？其当前控制会话也将立即终止。`,
                                apply: () => workbench.removeMember(org.id, person.id),
                            })
                        right.append(rm)
                    }
                    row.append(info, right)
                    return row
                })
            )
        } else {
            $('people').replaceChildren()
            $('membership').textContent = `当前为「${org.name}」普通成员，可向本组织在线被控机发起控制会话与收件箱传输。`
        }
    }

    return {renderPopover: renderOrgPopover, renderMembers}
}
