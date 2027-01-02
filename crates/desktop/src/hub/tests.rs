use super::{AccountClient, Action, DesktopHub, Overlay, Page, SubmitEffect};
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
}

impl MemoryAccountClient {
    fn new(profile: Profile, password: &str) -> Self {
        Self {
            state: Arc::new(Mutex::new(MemoryState {
                profile: Some(profile),
                password: password.into(),
                next_id: 100,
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
}

#[test]
fn a_dialog_takes_the_place_of_an_open_menu() {
    let client = MemoryAccountClient::new(sample_profile(), "secret-pass-12");
    let mut hub = DesktopHub::new(Page::Home);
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

fn signed_in() -> DesktopHub<MemoryAccountClient> {
    let client = MemoryAccountClient::new(sample_profile(), "secret-pass-12");
    let mut hub = DesktopHub::new(Page::Home);
    hub.sign_in(client, sample_profile());
    hub
}

#[test]
fn a_page_opens_without_anything_from_the_last_one() {
    let mut hub = signed_in();
    hub.set_status("not saved");
    hub.refuse("offline");
    hub.open_menu(Overlay::Computer(11));
    hub.open_page(Page::Account);
    assert_eq!(hub.page(), Page::Account);
    assert_eq!((hub.overlay(), hub.notice()), (&Overlay::None, None));
    hub.open_page(Page::Home);
    assert_eq!(hub.notice(), None);
}

#[test]
fn a_problem_lies_over_the_page_unless_a_form_or_a_dialog_says_it() {
    let mut hub = signed_in();
    hub.set_status("not saved");
    assert_eq!(hub.notice(), Some("not saved"));
    hub.refuse("offline");
    assert_eq!(hub.notice(), Some("offline"));
    hub.clear_notice();
    assert_eq!(hub.notice(), None);

    hub.open_dialog(Action::Create);
    hub.set_status("no name");
    assert_eq!(hub.notice(), None);
    for (page, shown) in [(Page::Server, None), (Page::Account, Some("not saved"))] {
        hub.open_page(page);
        hub.set_status("not saved");
        assert_eq!(hub.notice(), shown, "{page:?}");
    }
    hub.sign_out();
    hub.set_status("wrong password");
    assert_eq!(hub.notice(), None);
}

#[test]
fn whoever_has_to_sign_in_again_reads_why() {
    let mut hub = signed_in();
    let (_, revision) = hub.begin_profile_poll(false).unwrap();
    hub.refuse("offline");
    assert!(hub.apply_polled_profile(revision, None, false));
    assert!(!hub.is_authenticated());
    assert_eq!(hub.page(), Page::Account);
    assert_eq!(hub.status(), "Your session has ended. Sign in again");
    assert_eq!(hub.notice(), None);
}

#[tokio::test]
async fn a_code_counts_as_copied_in_its_own_dialog_only() {
    let mut hub = signed_in();
    let copied = |hub: &DesktopHub<_>| matches!(hub.overlay(), Overlay::Dialog(d) if d.copied);
    hub.open_dialog(Action::Invite(2));
    assert_eq!(hub.copy_code(), None);
    let outcome = hub.prepare_submit(&[]).unwrap().run().await;
    hub.finish_submit(&Action::Invite(2), outcome);
    assert!(!copied(&hub));
    assert_eq!(hub.copy_code().as_deref(), Some("INVITE-2"));
    assert!(copied(&hub));
    hub.open_dialog(Action::Create);
    assert!(!copied(&hub));
}

#[tokio::test]
async fn an_answer_leaves_a_dialog_alone_that_did_not_ask() {
    let mut hub = signed_in();
    hub.open_dialog(Action::Forget(dev(21, "Archive Server", false, false)));
    let outcome = hub.prepare_submit(&[]).unwrap().run().await;
    // The window was closed and opened again meanwhile.
    hub.open_page(Page::Home);
    hub.open_dialog(Action::Create);
    let asked = Action::Forget(dev(21, "Archive Server", false, false));
    assert_eq!(
        hub.finish_submit(&asked, outcome),
        SubmitEffect::Completed {
            forgotten: Some(21)
        }
    );
    assert!(matches!(hub.overlay(), Overlay::Dialog(d) if d.action == Action::Create));
    assert_eq!(hub.profile().unwrap().orgs[1].devices.len(), 1);
}

#[test]
fn a_failure_is_not_told_in_a_dialog_that_did_not_ask() {
    let mut hub = signed_in();
    let asked = Action::Rename(dev(22, "Render Node", true, true));
    hub.open_dialog(asked.clone());
    assert!(hub.begin_request());
    hub.open_page(Page::Home);
    hub.open_dialog(Action::Create);
    hub.end_request();
    let failure = Err(anyhow::anyhow!("offline"));
    assert_eq!(hub.finish_submit(&asked, failure), SubmitEffect::Failed);
    assert_eq!((hub.status(), hub.notice()), ("", Some("offline")));
}

#[test]
fn only_a_dialog_that_asked_waits_for_the_answer() {
    let mut hub = signed_in();
    hub.open_dialog(Action::Create);
    assert!(hub.begin_request());
    assert!(!hub.dismiss_dialog());
    hub.open_page(Page::Home);
    hub.open_dialog(Action::Invite(2));
    assert!(hub.dismiss_dialog());

    // A code is asked for as soon as that is possible, and only once.
    hub.open_dialog(Action::Invite(2));
    hub.end_request();
    assert_eq!(hub.wanted_code(), Some(&Action::Invite(2)));
    assert!(hub.begin_request());
    hub.end_request();
    assert_eq!(hub.wanted_code(), None);
}

#[test]
fn a_request_runs_alone() {
    let mut hub = signed_in();
    hub.set_status("not saved");
    assert!(hub.begin_request());
    assert_eq!(hub.status(), "");
    assert!(!hub.begin_request());
    hub.open_dialog(Action::Invite(2));
    assert!(hub.prepare_submit(&[]).is_none());
    hub.end_request();
    assert!(hub.prepare_submit(&[]).is_some());
}

#[tokio::test]
async fn account_client_seam_drives_org_device_code_and_password_workflows_in_memory() {
    let profile = sample_profile();
    let client = MemoryAccountClient::new(profile.clone(), "secret-pass-12");
    let mut hub = DesktopHub::new(Page::Home);
    hub.sign_in(client.clone(), profile);

    hub.open_dialog(Action::Create);
    let mutation = hub.prepare_submit(&["  新工作室  ".into()]).unwrap();
    let outcome = mutation.run().await;
    let done = SubmitEffect::Completed { forgotten: None };
    assert_eq!(hub.finish_submit(&Action::Create, outcome), done);
    assert_eq!(hub.overlay(), &Overlay::None);
    assert_eq!(hub.active_org().unwrap().name, "新工作室");

    let org_id = hub.active_org().unwrap().id;
    hub.open_dialog(Action::Pair(org_id));
    let outcome = hub.prepare_submit(&[]).unwrap().run().await;
    let effect = hub.finish_submit(&Action::Pair(org_id), outcome);
    assert_eq!(effect, SubmitEffect::CodeIssued);
    assert_eq!(hub.copy_code(), Some(format!("PAIR-{org_id}")));
    assert!(hub.dismiss_dialog());

    hub.select_org(0);
    let studio = hub.active_org().unwrap().devices[0].clone();
    hub.open_dialog(Action::Rename(studio.clone()));
    let outcome = hub
        .prepare_submit(&["  Main Workstation ".into()])
        .unwrap()
        .run()
        .await;
    assert_eq!(hub.finish_submit(&Action::Rename(studio), outcome), done);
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
    let password = spaced.to_owned();
    assert_eq!(
        hub.finish_submit(&Action::Password, outcome),
        SubmitEffect::SignedOut { password }
    );
    assert!(!hub.is_authenticated());
    assert_eq!(hub.status(), "Password changed. Sign in again");
    assert_eq!(client.state.lock().unwrap().password, spaced);

    let refreshed = client.profile().await.unwrap();
    hub.sign_in(client.clone(), refreshed);
    let (poll_client, rev) = hub.begin_profile_poll(false).unwrap();
    let polled = poll_client.profile().await.unwrap();
    assert!(!hub.apply_polled_profile(rev, Some(polled), false));

    assert!(hub.take_client_for_logout().is_some());
    hub.sign_out();
    assert!(!hub.is_authenticated());
}
