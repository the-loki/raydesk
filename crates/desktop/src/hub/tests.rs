use super::{
    AccountClient, Action, DesktopHub, HubTab, Overlay, PaletteCommand, PaletteItem, SubmitEffect,
    fuzzy_match,
};
use anyhow::{Result, bail};
use raydesk_shared::{CreatedEntity, Device, IssuedCode, Member, Org, Profile, Role};
use std::sync::{Arc, Mutex};

fn dev(id: i64, name: &str, online: bool, busy: bool) -> Device {
    Device {
        id,
        name: name.into(),
        online,
        busy,
        own: true,
    }
}

fn sample_profile() -> Profile {
    Profile {
        id: 10,
        name: "alice".into(),
        orgs: vec![
            Org {
                id: 1,
                name: "研发组".into(),
                role: Role::Member,
                devices: vec![dev(11, "Studio Linux", true, false)],
                members: vec![],
            },
            Org {
                id: 2,
                name: "渲染集群".into(),
                role: Role::Owner,
                devices: vec![
                    dev(21, "Archive Server", false, false),
                    dev(22, "Render Node", true, true),
                ],
                members: vec![
                    Member {
                        id: 10,
                        name: "alice".into(),
                        role: Role::Owner,
                    },
                    Member {
                        id: 20,
                        name: "bobby".into(),
                        role: Role::Member,
                    },
                ],
            },
        ],
    }
}

#[derive(Clone)]
struct MemoryAccountClient {
    state: Arc<Mutex<MemoryState>>,
}

struct MemoryState {
    profile: Option<Profile>,
    password: String,
    next_id: i64,
    logged_out: bool,
}

impl MemoryAccountClient {
    fn new(profile: Profile, password: &str) -> Self {
        Self {
            state: Arc::new(Mutex::new(MemoryState {
                profile: Some(profile),
                password: password.into(),
                next_id: 100,
                logged_out: false,
            })),
        }
    }
}

impl AccountClient for MemoryAccountClient {
    async fn profile(&self) -> Result<Profile> {
        self.state
            .lock()
            .unwrap()
            .profile
            .clone()
            .ok_or_else(|| anyhow::anyhow!("请重新登录"))
    }

    async fn current_profile(&self) -> Result<Option<Profile>> {
        Ok(self.state.lock().unwrap().profile.clone())
    }

    async fn change_password(&self, current: &str, new: &str) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if s.password != current {
            bail!("当前密码错误");
        }
        s.password = new.into();
        Ok(())
    }

    async fn create_org(&self, name: &str) -> Result<CreatedEntity> {
        let mut s = self.state.lock().unwrap();
        let id = s.next_id;
        s.next_id += 1;
        if let Some(p) = &mut s.profile {
            p.orgs.push(Org {
                id,
                name: name.into(),
                role: Role::Owner,
                devices: vec![],
                members: vec![],
            });
        }
        Ok(CreatedEntity { id })
    }

    async fn issue_invite(&self, org: i64) -> Result<IssuedCode> {
        Ok(IssuedCode {
            code: format!("INVITE-{org}"),
            expires: 600,
        })
    }

    async fn join_org(&self, code: &str) -> Result<CreatedEntity> {
        let mut s = self.state.lock().unwrap();
        let id = s.next_id;
        s.next_id += 1;
        if let Some(p) = &mut s.profile {
            p.orgs.push(Org {
                id,
                name: format!("Joined-{code}"),
                role: Role::Member,
                devices: vec![],
                members: vec![],
            });
        }
        Ok(CreatedEntity { id })
    }

    async fn remove_member(&self, org: i64, member: i64) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if let Some(p) = &mut s.profile
            && let Some(o) = p.orgs.iter_mut().find(|o| o.id == org)
        {
            o.members.retain(|m| m.id != member);
        }
        Ok(())
    }

    async fn issue_pairing(&self, org: i64) -> Result<IssuedCode> {
        Ok(IssuedCode {
            code: format!("PAIR-{org}"),
            expires: 600,
        })
    }

    async fn rename_device(&self, device: i64, name: &str) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if let Some(p) = &mut s.profile {
            for o in &mut p.orgs {
                for d in &mut o.devices {
                    if d.id == device {
                        d.name = name.into();
                    }
                }
            }
        }
        Ok(())
    }

    async fn forget_device(&self, device: i64) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if let Some(p) = &mut s.profile {
            for o in &mut p.orgs {
                o.devices.retain(|d| d.id != device);
            }
        }
        Ok(())
    }

    async fn logout(&self) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        s.logged_out = true;
        s.profile = None;
        Ok(())
    }
}

#[test]
fn algebraic_overlay_prevents_overlapping_org_menu_palette_and_dialogs() {
    let client = MemoryAccountClient::new(sample_profile(), "secret-pass-12");
    let mut hub = DesktopHub::new();
    hub.sign_in(client, sample_profile());

    assert_eq!(hub.overlay(), &Overlay::None);
    hub.toggle_org_menu();
    assert_eq!(hub.overlay(), &Overlay::OrgMenu);

    hub.open_palette();
    assert!(matches!(hub.overlay(), Overlay::Palette(_)));

    hub.open_dialog(Action::Create);
    assert!(matches!(
        hub.overlay(),
        Overlay::Dialog(d) if d.action == Action::Create
    ));
}

#[test]
fn editing_command_palette_query_resets_cursor_and_clamps_shortened_results() {
    let client = MemoryAccountClient::new(sample_profile(), "secret-pass-12");
    let mut hub = DesktopHub::new();
    hub.sign_in(client, sample_profile());

    hub.open_palette();
    hub.move_palette(1);
    hub.move_palette(1);
    let (_, selected_before) = hub.palette_view().unwrap();
    assert_eq!(selected_before, 2);

    assert!(hub.set_palette_query("Render"));
    assert!(!hub.set_palette_query("Render"));
    let (filtered, selected_after_edit) = hub.palette_view().unwrap();
    assert_eq!(selected_after_edit, 0);
    assert!(matches!(
        filtered.first(),
        Some(PaletteItem::Connect { device, .. }) if device.name == "Render Node"
    ));

    hub.set_palette_query("");
    let (all_items, _) = hub.palette_view().unwrap();
    for _ in 0..all_items.len() - 1 {
        hub.move_palette(1);
    }
    let mut smaller = sample_profile();
    smaller.orgs.truncate(1);
    smaller.orgs[0].devices.clear();
    hub.update_profile(smaller, None);
    let (shrunk_items, clamped) = hub.palette_view().unwrap();
    assert!(clamped < shrunk_items.len());
}

#[test]
fn quick_enter_device_row_and_command_palette_share_unified_connection_gating() {
    let solo_cached_offline = Profile {
        id: 1,
        name: "alice".into(),
        orgs: vec![Org {
            id: 1,
            name: "个人".into(),
            role: Role::Owner,
            devices: vec![dev(5, "Offline Solo", false, false)],
            members: vec![],
        }],
    };
    let client = MemoryAccountClient::new(solo_cached_offline.clone(), "secret-pass-12");
    let mut hub = DesktopHub::new();
    hub.sign_in(client, solo_cached_offline.clone());

    assert_eq!(hub.request_quick_connect().map(|d| d.id), Some(5));
    assert_eq!(
        hub.request_connect(&solo_cached_offline.orgs[0].devices[0])
            .map(|d| d.id),
        Some(5)
    );

    let rich = Profile {
        id: 10,
        name: "alice".into(),
        orgs: vec![
            Org {
                id: 1,
                name: "研发组".into(),
                role: Role::Member,
                devices: vec![
                    dev(10, "Cached Offline", false, false),
                    dev(11, "Studio Linux", true, false),
                ],
                members: vec![],
            },
            Org {
                id: 2,
                name: "渲染集群".into(),
                role: Role::Owner,
                devices: vec![dev(22, "Render Node", true, true)],
                members: vec![],
            },
        ],
    };
    let client2 = MemoryAccountClient::new(rich.clone(), "secret-pass-12");
    hub.sign_in(client2, rich.clone());

    assert_eq!(hub.request_quick_connect().map(|d| d.id), Some(11));

    // Keyboard card selection connects the focused card directly.
    hub.move_device_selection(1);
    assert_eq!(hub.selected_device_index(), Some(0));
    assert_eq!(hub.request_quick_connect().map(|d| d.id), Some(10));
    hub.move_device_selection(1);
    assert_eq!(hub.selected_device_index(), Some(1));
    assert_eq!(hub.request_quick_connect().map(|d| d.id), Some(11));

    hub.select_org(1);
    assert!(hub.request_quick_connect().is_none());
    assert_eq!(hub.status(), "This device is in use");

    hub.clear_status();
    assert!(hub.request_connect(&rich.orgs[1].devices[0]).is_none());
    assert_eq!(hub.status(), "This device is in use");

    hub.clear_status();
    hub.open_palette();
    hub.set_palette_query("Render Node");
    assert!(hub.execute_palette_selection().is_none());
    assert_eq!(hub.status(), "This device is in use");

    hub.open_palette();
    hub.set_palette_query("Cached Offline");
    let retry_cmd = hub.execute_palette_selection();
    assert!(matches!(retry_cmd, Some(PaletteCommand::Connect(d)) if d.id == 10));
    assert_eq!(hub.active_org_index(), 0);
    assert_eq!(hub.tab(), HubTab::Devices);
    assert_eq!(hub.status(), "");
}

#[test]
fn the_selected_device_stays_selected_when_the_list_changes_around_it() {
    let listing = |ids: &[i64]| {
        let mut profile = sample_profile();
        profile.orgs[0].devices = ids.iter().map(|&id| dev(id, "Node", true, false)).collect();
        profile
    };
    let client = MemoryAccountClient::new(sample_profile(), "secret-pass-12");
    let mut hub = DesktopHub::new();
    hub.sign_in(client, listing(&[11, 12, 13]));
    hub.move_device_selection(1);
    hub.move_device_selection(1);
    assert_eq!(hub.request_quick_connect().map(|d| d.id), Some(12));

    hub.update_profile(listing(&[12, 13]), None);
    assert_eq!(hub.selected_device_index(), Some(0));
    assert_eq!(hub.request_quick_connect().map(|d| d.id), Some(12));

    hub.update_profile(listing(&[13]), None);
    assert_eq!(hub.selected_device_index(), None);
}

#[test]
fn connecting_from_the_palette_leaves_no_selection_behind_in_the_other_organization() {
    let mut profile = sample_profile();
    profile.orgs[1].devices[1].busy = false;
    let client = MemoryAccountClient::new(profile.clone(), "secret-pass-12");
    let mut hub = DesktopHub::new();
    hub.sign_in(client, profile);
    hub.move_device_selection(1);
    assert_eq!(hub.selected_device_index(), Some(0));

    hub.open_palette();
    hub.set_palette_query("Render Node");
    assert!(matches!(
        hub.execute_palette_selection(),
        Some(PaletteCommand::Connect(d)) if d.id == 22
    ));
    assert_eq!(hub.active_org_index(), 1);
    assert_eq!(hub.selected_device_index(), None);
}

#[tokio::test]
async fn account_client_seam_drives_org_device_code_and_password_workflows_in_memory() {
    let profile = sample_profile();
    let client = MemoryAccountClient::new(profile.clone(), "secret-pass-12");
    let mut hub = DesktopHub::new();
    hub.sign_in(client.clone(), profile);

    hub.open_dialog(Action::Create);
    let mutation = hub.prepare_submit(&["  新工作室  ".into()]).unwrap();
    let outcome = mutation.run().await;
    assert_eq!(hub.finish_submit(outcome), SubmitEffect::Completed);
    assert_eq!(hub.overlay(), &Overlay::None);
    assert_eq!(hub.active_org().unwrap().name, "新工作室");

    let org_id = hub.active_org().unwrap().id;
    hub.open_dialog(Action::Pair(org_id));
    let outcome = hub.prepare_submit(&[]).unwrap().run().await;
    assert_eq!(hub.finish_submit(outcome), SubmitEffect::CodeIssued);
    assert_eq!(hub.dialog_code(), Some(format!("PAIR-{org_id}").as_str()));
    assert!(hub.dismiss_dialog());

    hub.select_org(0);
    let studio = hub.active_org().unwrap().devices[0].clone();
    hub.open_dialog(Action::Rename(studio));
    let outcome = hub
        .prepare_submit(&["  Main Workstation ".into()])
        .unwrap()
        .run()
        .await;
    assert_eq!(hub.finish_submit(outcome), SubmitEffect::Completed);
    assert_eq!(
        hub.active_org().unwrap().devices[0].name,
        "Main Workstation"
    );

    hub.open_dialog(Action::Password);
    assert!(
        hub.prepare_submit(&["secret-pass-12".into(), "a".into(), "b".into()])
            .is_none()
    );
    assert_eq!(hub.status(), "The new passwords do not match");
    let spaced = " new passphrase with spaces ";
    let outcome = hub
        .prepare_submit(&["secret-pass-12".into(), spaced.into(), spaced.into()])
        .unwrap()
        .run()
        .await;
    assert_eq!(hub.finish_submit(outcome), SubmitEffect::SignedOut);
    assert!(!hub.is_authenticated());
    assert_eq!(hub.status(), "Password changed. Sign in again");
    assert_eq!(client.state.lock().unwrap().password, spaced);

    let refreshed = client.profile().await.unwrap();
    hub.sign_in(client.clone(), refreshed);
    let (poll_client, rev) = hub.begin_profile_poll(false).unwrap();
    let polled = DesktopHub::fetch_current_profile(poll_client)
        .await
        .unwrap();
    assert!(!hub.apply_polled_profile(rev, polled, false));

    let logout_client = hub.take_client_for_logout().unwrap();
    DesktopHub::revoke_session(logout_client).await;
    hub.sign_out("");
    assert!(client.state.lock().unwrap().logged_out);
    assert!(!hub.is_authenticated());
}

#[test]
fn command_palette_matches_machines_org_switches_and_owner_actions_without_theme_toggle() {
    let profile = sample_profile();
    let client = MemoryAccountClient::new(profile.clone(), "secret-pass-12");
    let mut hub = DesktopHub::new();
    hub.sign_in(client, profile);

    hub.open_palette();
    let (member_all, _) = hub.palette_view().unwrap();
    assert!(
        !member_all
            .iter()
            .any(|i| matches!(i, PaletteItem::PairCurrentOrg))
    );
    assert!(
        !member_all
            .iter()
            .any(|i| matches!(i, PaletteItem::InviteCurrentOrg))
    );
    assert!(
        member_all
            .iter()
            .any(|i| matches!(i, PaletteItem::SwitchOrg { org_index: 1, .. }))
    );

    hub.set_palette_query("theme");
    let (theme_hits, _) = hub.palette_view().unwrap();
    assert!(theme_hits.is_empty());

    hub.select_org(1);
    hub.open_palette();
    let (owner_all, _) = hub.palette_view().unwrap();
    assert!(
        owner_all
            .iter()
            .any(|i| matches!(i, PaletteItem::PairCurrentOrg))
    );
    assert!(
        owner_all
            .iter()
            .any(|i| matches!(i, PaletteItem::InviteCurrentOrg))
    );

    hub.set_palette_query("studio");
    let (cross_org, _) = hub.palette_view().unwrap();
    assert!(cross_org.iter().any(
        |item| matches!(item, PaletteItem::Connect { org_index: 0, device, .. } if device.id == 11)
    ));
}

#[test]
fn the_palette_finds_a_name_from_a_few_of_its_characters_in_order() {
    assert!(fuzzy_match("", "Studio Linux"));
    assert!(fuzzy_match("stlnx", "Studio Linux"));
    assert!(fuzzy_match("渲染", "4K 渲染工作站"));
    assert!(!fuzzy_match("mac", "Studio Linux"));
}
