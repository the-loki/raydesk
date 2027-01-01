use super::{AccountClient, Action, DesktopHub, Overlay, SubmitEffect};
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
fn a_dialog_takes_the_place_of_an_open_menu() {
    let client = MemoryAccountClient::new(sample_profile(), "secret-pass-12");
    let mut hub = DesktopHub::new();
    hub.sign_in(client, sample_profile());
    assert_eq!(hub.overlay(), &Overlay::None);

    hub.open_menu(Overlay::Computer(11));
    hub.open_menu(Overlay::Computer(7));
    assert_eq!(hub.overlay(), &Overlay::Computer(7));

    hub.open_dialog(Action::Create);
    assert!(matches!(
        hub.overlay(),
        Overlay::Dialog(d) if d.action == Action::Create
    ));
    assert!(hub.begin_profile_poll(false).is_none());

    // The login of an earlier run may come through while someone types already.
    let client = MemoryAccountClient::new(sample_profile(), "secret-pass-12");
    hub.sign_in(client, sample_profile());
    assert!(matches!(hub.overlay(), Overlay::Dialog(_)));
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
