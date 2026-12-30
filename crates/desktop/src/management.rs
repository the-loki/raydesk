use super::*;
use raydesk_client::api::User;
use raydesk_shared::{CreatedEntity, Device, IssuedCode, Org, Profile, Role as OrgRole};
use std::future::Future;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RailSection {
    Devices,
    Organization,
    Sharing,
}

pub(crate) fn device_status_for(
    pal: &Palette,
    online: bool,
    busy: bool,
) -> (&'static str, u32, u32, u32) {
    if !online {
        (
            "离线",
            pal.status_offline_fg,
            pal.status_offline_bg,
            pal.status_offline_border,
        )
    } else if busy {
        (
            "占用中",
            pal.status_warn_fg,
            pal.status_warn_bg,
            pal.status_warn_border,
        )
    } else {
        (
            "空闲",
            pal.status_online_fg,
            pal.status_online_bg,
            pal.status_online_border,
        )
    }
}

pub(crate) fn host_monogram(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    if words.len() >= 2 {
        let a = words[0].chars().next().unwrap_or('R');
        let b = words[1].chars().next().unwrap_or('D');
        if a.is_ascii_alphanumeric() && !b.is_ascii() {
            let prefix: Vec<char> = words[0].chars().take(2).collect();
            if prefix.len() == 2 {
                return prefix.into_iter().flat_map(char::to_uppercase).collect();
            }
        }
        return format!("{}{}", a.to_uppercase(), b.to_uppercase());
    }
    let chars: Vec<char> = name
        .chars()
        .filter(|c| !c.is_whitespace())
        .take(2)
        .collect();
    if chars.is_empty() {
        "RD".into()
    } else {
        chars.into_iter().flat_map(char::to_uppercase).collect()
    }
}

pub(crate) fn fuzzy_match(query: &str, candidate: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return true;
    }
    let mut chars = candidate.chars().flat_map(char::to_lowercase);
    for target in q.chars().flat_map(char::to_lowercase) {
        if !chars.any(|c| c == target) {
            return false;
        }
    }
    true
}

pub(crate) trait AccountClient: Clone + Send + Sync + 'static {
    fn profile(&self) -> impl Future<Output = anyhow::Result<Profile>> + Send;
    fn current_profile(&self) -> impl Future<Output = anyhow::Result<Option<Profile>>> + Send;
    fn change_password(
        &self,
        current_password: &str,
        new_password: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn create_org(&self, name: &str) -> impl Future<Output = anyhow::Result<CreatedEntity>> + Send;
    fn issue_invite(&self, org: i64) -> impl Future<Output = anyhow::Result<IssuedCode>> + Send;
    fn join_org(&self, code: &str) -> impl Future<Output = anyhow::Result<CreatedEntity>> + Send;
    fn remove_member(
        &self,
        org: i64,
        member: i64,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn issue_pairing(&self, org: i64) -> impl Future<Output = anyhow::Result<IssuedCode>> + Send;
    fn rename_device(
        &self,
        device: i64,
        name: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn forget_device(&self, device: i64) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn logout(&self) -> impl Future<Output = anyhow::Result<()>> + Send;
}

impl AccountClient for User {
    fn profile(&self) -> impl Future<Output = anyhow::Result<Profile>> + Send {
        User::profile(self)
    }

    fn current_profile(&self) -> impl Future<Output = anyhow::Result<Option<Profile>>> + Send {
        User::current_profile(self)
    }

    fn change_password(
        &self,
        current_password: &str,
        new_password: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send {
        User::change_password(self, current_password, new_password)
    }

    fn create_org(&self, name: &str) -> impl Future<Output = anyhow::Result<CreatedEntity>> + Send {
        User::create_org(self, name)
    }

    fn issue_invite(&self, org: i64) -> impl Future<Output = anyhow::Result<IssuedCode>> + Send {
        User::issue_invite(self, org)
    }

    fn join_org(&self, code: &str) -> impl Future<Output = anyhow::Result<CreatedEntity>> + Send {
        User::join_org(self, code)
    }

    fn remove_member(
        &self,
        org: i64,
        member: i64,
    ) -> impl Future<Output = anyhow::Result<()>> + Send {
        User::remove_member(self, org, member)
    }

    fn issue_pairing(&self, org: i64) -> impl Future<Output = anyhow::Result<IssuedCode>> + Send {
        User::issue_pairing(self, org)
    }

    fn rename_device(
        &self,
        device: i64,
        name: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send {
        User::rename_device(self, device, name)
    }

    fn forget_device(&self, device: i64) -> impl Future<Output = anyhow::Result<()>> + Send {
        User::forget_device(self, device)
    }

    fn logout(&self) -> impl Future<Output = anyhow::Result<()>> + Send {
        User::logout(self)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum HubTab {
    #[default]
    Devices,
    Organization,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Password,
    Create,
    Join,
    Invite(i64),
    Pair(i64),
    Rename(Device),
    Forget(Device),
    Remove { org: i64, id: i64, name: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DialogState {
    pub action: Action,
    pub code: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PaletteState {
    pub query: String,
    pub selected: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Overlay {
    #[default]
    None,
    OrgMenu,
    Dialog(DialogState),
    Palette(PaletteState),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PaletteItem {
    Connect {
        org_index: usize,
        org_name: String,
        device: Device,
    },
    SwitchOrg {
        org_index: usize,
        org_name: String,
        role: OrgRole,
    },
    PairCurrentOrg,
    InviteCurrentOrg,
    CreateOrg,
    JoinOrg,
    OpenSharing,
    ChangePassword,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PaletteCommand {
    Connect(Device),
    OpenDialog(Action),
    OpenSharing,
}

pub(crate) enum MutationOutcome {
    PasswordChanged,
    IssuedCode(String),
    Updated {
        selected_org: Option<i64>,
        profile: Option<Profile>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SubmitEffect {
    SignedOut,
    CodeIssued,
    Completed,
    Failed,
}

pub(crate) struct DialogMutation<C> {
    client: C,
    action: Action,
    value: String,
    new_password: Option<String>,
}

impl<C: AccountClient> DialogMutation<C> {
    pub(crate) async fn run(self) -> anyhow::Result<MutationOutcome> {
        let Self {
            client,
            action,
            value,
            new_password,
        } = self;
        if matches!(action, Action::Password) {
            client
                .change_password(&value, new_password.as_deref().unwrap_or_default())
                .await?;
            return Ok(MutationOutcome::PasswordChanged);
        }
        let (code, selected_org) = match action {
            Action::Password => unreachable!(),
            Action::Create => (None, Some(client.create_org(&value).await?.id)),
            Action::Join => (None, Some(client.join_org(&value).await?.id)),
            Action::Rename(device) => {
                client.rename_device(device.id, &value).await?;
                (None, None)
            }
            Action::Invite(id) => (Some(client.issue_invite(id).await?.code), None),
            Action::Pair(id) => (Some(client.issue_pairing(id).await?.code), None),
            Action::Forget(device) => {
                client.forget_device(device.id).await?;
                (None, None)
            }
            Action::Remove { org, id, .. } => {
                client.remove_member(org, id).await?;
                (None, None)
            }
        };
        if let Some(code) = code {
            return Ok(MutationOutcome::IssuedCode(code));
        }
        // A successful mutation must not be retried if only the refresh failed.
        let profile = client.profile().await.ok();
        Ok(MutationOutcome::Updated {
            selected_org,
            profile,
        })
    }
}

pub(crate) struct DesktopHub<C = User> {
    account: Option<(C, Profile)>,
    active_org: usize,
    selected_device: Option<i64>,
    tab: HubTab,
    overlay: Overlay,
    registering: bool,
    busy: bool,
    status: String,
    revision: u64,
}

impl<C: AccountClient> DesktopHub<C> {
    pub(crate) fn new() -> Self {
        Self {
            account: None,
            active_org: 0,
            selected_device: None,
            tab: HubTab::Devices,
            overlay: Overlay::None,
            registering: false,
            busy: false,
            status: String::new(),
            revision: 0,
        }
    }

    pub(crate) fn is_authenticated(&self) -> bool {
        self.account.is_some()
    }

    pub(crate) fn client(&self) -> Option<&C> {
        self.account.as_ref().map(|(c, _)| c)
    }

    pub(crate) fn profile(&self) -> Option<&Profile> {
        self.account.as_ref().map(|(_, p)| p)
    }

    pub(crate) fn active_org_index(&self) -> usize {
        self.active_org
    }

    pub(crate) fn active_org(&self) -> Option<&Org> {
        self.profile()?.orgs.get(self.active_org)
    }

    pub(crate) fn tab(&self) -> HubTab {
        self.tab
    }

    pub(crate) fn set_tab(&mut self, tab: HubTab) {
        self.overlay = Overlay::None;
        self.tab = tab;
        self.status.clear();
    }

    pub(crate) fn overlay(&self) -> &Overlay {
        &self.overlay
    }

    pub(crate) fn close_overlay(&mut self) {
        self.overlay = Overlay::None;
    }

    pub(crate) fn is_registering(&self) -> bool {
        self.registering
    }

    pub(crate) fn toggle_registering(&mut self) {
        if !self.busy {
            self.registering = !self.registering;
            self.status.clear();
        }
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.busy
    }

    pub(crate) fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
    }

    pub(crate) fn status(&self) -> &str {
        &self.status
    }

    pub(crate) fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
    }

    pub(crate) fn clear_status(&mut self) {
        self.status.clear();
    }

    pub(crate) fn begin_auth(&mut self) -> bool {
        if self.busy {
            return false;
        }
        self.busy = true;
        self.status.clear();
        true
    }

    pub(crate) fn sign_in(&mut self, client: C, profile: Profile) {
        self.busy = false;
        self.account = Some((client, profile));
        self.active_org = 0;
        self.selected_device = None;
        self.tab = HubTab::Devices;
        self.overlay = Overlay::None;
        self.status.clear();
        self.revision += 1;
    }

    pub(crate) fn fail_auth(&mut self, message: String) {
        self.busy = false;
        self.status = message;
    }

    pub(crate) fn take_client_for_logout(&mut self) -> Option<C> {
        self.account.take().map(|(c, _)| c)
    }

    pub(crate) fn sign_out(&mut self, message: &str) {
        self.account = None;
        self.status = message.into();
        self.active_org = 0;
        self.selected_device = None;
        self.tab = HubTab::Devices;
        self.overlay = Overlay::None;
        self.revision += 1;
        self.registering = false;
    }

    pub(crate) fn begin_profile_poll(&self, remote_active: bool) -> Option<(C, u64)> {
        if self.busy || remote_active || self.overlay != Overlay::None {
            return None;
        }
        self.account
            .as_ref()
            .map(|(client, _)| (client.clone(), self.revision))
    }

    pub(crate) async fn fetch_current_profile(client: C) -> anyhow::Result<Option<Profile>> {
        client.current_profile().await
    }

    pub(crate) async fn revoke_session(client: C) {
        let _ = client.logout().await;
    }

    pub(crate) fn apply_polled_profile(
        &mut self,
        revision: u64,
        polled: Option<Profile>,
        sharing_or_remote_active: bool,
    ) -> bool {
        if self.revision != revision {
            return false;
        }
        if let Some(next) = polled {
            self.update_profile(next, None);
            false
        } else if !self.busy && !sharing_or_remote_active {
            self.sign_out("登录已失效，请重新登录");
            true
        } else {
            false
        }
    }

    pub(crate) fn update_profile(&mut self, next: Profile, select: Option<i64>) {
        if let Some((_, current)) = &mut self.account
            && current.id == next.id
        {
            let id = select.or_else(|| current.orgs.get(self.active_org).map(|org| org.id));
            self.active_org = next
                .orgs
                .iter()
                .position(|org| Some(org.id) == id)
                .unwrap_or(0);
            *current = next;
        }
    }

    pub(crate) fn select_org(&mut self, org_index: usize) {
        if self.profile().is_some_and(|p| org_index < p.orgs.len()) {
            self.active_org = org_index;
            self.selected_device = None;
            if self.overlay == Overlay::OrgMenu {
                self.overlay = Overlay::None;
            }
            self.status.clear();
        }
    }

    pub(crate) fn selected_device_index(&self) -> Option<usize> {
        let id = self.selected_device?;
        let devices = &self.active_org()?.devices;
        devices.iter().position(|d| d.id == id)
    }

    pub(crate) fn move_device_selection(&mut self, delta: isize) {
        let current = self.selected_device_index();
        let devices = self.active_org().map_or(&[][..], |o| &o.devices);
        let next = match current {
            Some(i) => (i as isize + delta).rem_euclid(devices.len() as isize) as usize,
            None if delta < 0 => devices.len().saturating_sub(1),
            None => 0,
        };
        self.selected_device = devices.get(next).map(|d| d.id);
    }

    pub(crate) fn toggle_org_menu(&mut self) {
        self.overlay = if self.overlay == Overlay::OrgMenu {
            Overlay::None
        } else {
            Overlay::OrgMenu
        };
    }

    pub(crate) fn open_palette(&mut self) {
        if self.is_authenticated() {
            self.overlay = Overlay::Palette(PaletteState::default());
        }
    }

    pub(crate) fn set_palette_query(&mut self, query: impl Into<String>) -> bool {
        let next = query.into();
        if let Overlay::Palette(pal) = &mut self.overlay
            && pal.query != next
        {
            pal.query = next;
            pal.selected = 0;
            return true;
        }
        false
    }

    pub(crate) fn palette_view(&self) -> Option<(Vec<PaletteItem>, usize)> {
        let Overlay::Palette(pal) = &self.overlay else {
            return None;
        };
        let profile = self.profile()?;
        let entries = palette_entries(profile, self.active_org, &pal.query);
        let selected = pal.selected.min(entries.len().saturating_sub(1));
        Some((entries, selected))
    }

    pub(crate) fn move_palette(&mut self, delta: isize) {
        let Some((entries, current)) = self.palette_view() else {
            return;
        };
        if let Overlay::Palette(pal) = &mut self.overlay {
            if entries.is_empty() {
                pal.selected = 0;
            } else {
                let len = entries.len() as isize;
                pal.selected = (current as isize + delta).rem_euclid(len) as usize;
            }
        }
    }

    pub(crate) fn execute_palette_selection(&mut self) -> Option<PaletteCommand> {
        let (entries, selected) = self.palette_view()?;
        let choice = entries.get(selected)?.clone();
        self.execute_palette_item(choice)
    }

    pub(crate) fn execute_palette_item(&mut self, item: PaletteItem) -> Option<PaletteCommand> {
        self.overlay = Overlay::None;
        let active_org_id = self.active_org().map(|o| o.id);
        match item {
            PaletteItem::Connect {
                org_index, device, ..
            } => {
                self.select_org(org_index);
                self.tab = HubTab::Devices;
                self.gate_device_connection(&device)
                    .map(PaletteCommand::Connect)
            }
            PaletteItem::SwitchOrg { org_index, .. } => {
                self.select_org(org_index);
                None
            }
            PaletteItem::PairCurrentOrg => active_org_id.map(|id| {
                let action = Action::Pair(id);
                self.open_dialog(action.clone());
                PaletteCommand::OpenDialog(action)
            }),
            PaletteItem::InviteCurrentOrg => active_org_id.map(|id| {
                let action = Action::Invite(id);
                self.open_dialog(action.clone());
                PaletteCommand::OpenDialog(action)
            }),
            PaletteItem::CreateOrg => {
                self.open_dialog(Action::Create);
                Some(PaletteCommand::OpenDialog(Action::Create))
            }
            PaletteItem::JoinOrg => {
                self.open_dialog(Action::Join);
                Some(PaletteCommand::OpenDialog(Action::Join))
            }
            PaletteItem::OpenSharing => Some(PaletteCommand::OpenSharing),
            PaletteItem::ChangePassword => {
                self.open_dialog(Action::Password);
                Some(PaletteCommand::OpenDialog(Action::Password))
            }
        }
    }

    fn gate_device_connection(&mut self, device: &Device) -> Option<Device> {
        if device.busy {
            self.status = "该被控机占用中".into();
            None
        } else {
            self.overlay = Overlay::None;
            self.status.clear();
            Some(device.clone())
        }
    }

    pub(crate) fn request_connect(&mut self, device: &Device) -> Option<Device> {
        let latest = self
            .active_org()
            .and_then(|o| o.devices.iter().find(|d| d.id == device.id))
            .cloned()
            .unwrap_or_else(|| device.clone());
        self.gate_device_connection(&latest)
    }

    pub(crate) fn request_quick_connect(&mut self) -> Option<Device> {
        if self.tab != HubTab::Devices || self.overlay != Overlay::None {
            return None;
        }
        let candidate = {
            let org = self.active_org()?;
            if let Some(sel) = self.selected_device_index().map(|i| &org.devices[i]) {
                sel.clone()
            } else {
                org.devices
                    .iter()
                    .find(|d| d.online && !d.busy)
                    .or_else(|| org.devices.iter().find(|d| !d.busy))
                    .or_else(|| org.devices.first())
                    .cloned()?
            }
        };
        self.gate_device_connection(&candidate)
    }

    pub(crate) fn open_dialog(&mut self, action: Action) {
        self.status.clear();
        self.revision += 1;
        self.overlay = Overlay::Dialog(DialogState { action, code: None });
    }

    pub(crate) fn dismiss_dialog(&mut self) -> bool {
        if self.busy {
            return false;
        }
        if matches!(self.overlay, Overlay::Dialog(_)) {
            self.overlay = Overlay::None;
            self.status.clear();
            true
        } else {
            false
        }
    }

    pub(crate) fn dialog_code(&self) -> Option<&str> {
        match &self.overlay {
            Overlay::Dialog(d) => d.code.as_deref(),
            _ => None,
        }
    }

    pub(crate) fn prepare_submit(&mut self, inputs: &[String]) -> Option<DialogMutation<C>> {
        if self.busy {
            return None;
        }
        let client = self.client()?.clone();
        let Overlay::Dialog(dialog) = &self.overlay else {
            return None;
        };
        let action = dialog.action.clone();
        let expects_input = matches!(
            action,
            Action::Password | Action::Create | Action::Join | Action::Rename(_)
        );
        let is_password = matches!(action, Action::Password);
        let mut first = inputs.first().map(String::as_str).unwrap_or_default();
        if !is_password {
            first = first.trim();
        }
        if expects_input && first.is_empty() {
            self.status = "请填写完整信息".into();
            return None;
        }
        let new_password = if is_password {
            let new_pw = inputs.get(1).map(String::as_str).unwrap_or_default();
            let confirm_pw = inputs.get(2).map(String::as_str).unwrap_or_default();
            if new_pw.is_empty() {
                self.status = "请填写完整信息".into();
                return None;
            }
            if new_pw != confirm_pw {
                self.status = "两次输入的新密码不一致".into();
                return None;
            }
            Some(new_pw.to_owned())
        } else {
            None
        };
        self.busy = true;
        self.status.clear();
        Some(DialogMutation {
            client,
            action,
            value: first.to_owned(),
            new_password,
        })
    }

    pub(crate) fn finish_submit(
        &mut self,
        result: anyhow::Result<MutationOutcome>,
    ) -> SubmitEffect {
        self.busy = false;
        match result {
            Ok(MutationOutcome::PasswordChanged) => {
                self.sign_out("密码已修改，请重新登录");
                SubmitEffect::SignedOut
            }
            Ok(MutationOutcome::IssuedCode(code)) => {
                if let Overlay::Dialog(dialog) = &mut self.overlay {
                    dialog.code = Some(code);
                    SubmitEffect::CodeIssued
                } else {
                    SubmitEffect::Completed
                }
            }
            Ok(MutationOutcome::Updated {
                selected_org,
                profile,
            }) => {
                self.overlay = Overlay::None;
                self.status.clear();
                if let Some(profile) = profile {
                    self.update_profile(profile, selected_org);
                } else {
                    self.status = "操作已完成".into();
                }
                SubmitEffect::Completed
            }
            Err(e) => {
                self.status = e.to_string();
                SubmitEffect::Failed
            }
        }
    }
}

pub(super) fn palette_entries(
    profile: &Profile,
    active_org: usize,
    query: &str,
) -> Vec<PaletteItem> {
    let mut items = Vec::new();
    for (org_index, org) in profile.orgs.iter().enumerate() {
        for device in &org.devices {
            let haystack = format!("{} {} #{}", device.name, org.name, device.id);
            if fuzzy_match(query, &haystack) {
                items.push(PaletteItem::Connect {
                    org_index,
                    org_name: org.name.clone(),
                    device: device.clone(),
                });
            }
        }
    }
    if profile.orgs.len() > 1 {
        for (org_index, org) in profile.orgs.iter().enumerate() {
            if org_index == active_org {
                continue;
            }
            let haystack = format!("切换组织 {} org", org.name);
            if fuzzy_match(query, &haystack) {
                items.push(PaletteItem::SwitchOrg {
                    org_index,
                    org_name: org.name.clone(),
                    role: org.role,
                });
            }
        }
    }
    let is_owner = profile
        .orgs
        .get(active_org)
        .is_some_and(|o| o.role.is_owner());
    let actions: &[(&str, PaletteItem, bool)] = &[
        (
            "添加设备 配对码 pair",
            PaletteItem::PairCurrentOrg,
            is_owner,
        ),
        (
            "邀请成员 邀请码 invite",
            PaletteItem::InviteCurrentOrg,
            is_owner,
        ),
        ("创建组织 新建 create org", PaletteItem::CreateOrg, true),
        ("加入组织 邀请码 join org", PaletteItem::JoinOrg, true),
        ("本机共享 被控机 host share", PaletteItem::OpenSharing, true),
        ("修改密码 账号 password", PaletteItem::ChangePassword, true),
    ];
    for (keywords, item, allowed) in actions {
        if *allowed && fuzzy_match(query, keywords) {
            items.push(item.clone());
        }
    }
    items
}

fn mini_desktop_art(device: &Device) -> Div {
    let variant = (device.id.unsigned_abs() % 4) as usize;
    let dim = !device.online;
    let primary_line = if device.online && !device.busy {
        0x5eead466
    } else if device.busy {
        0xfcd34d66
    } else {
        0xc2cedf38
    };
    let secondary_line = if device.online && !device.busy {
        0x6394ff59
    } else if device.busy {
        0xfcd34d47
    } else {
        0xc2cedf29
    };

    let stage = div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .when(dim, |el| el.opacity(0.62));

    match variant {
        0 => stage
            .child(
                div()
                    .absolute()
                    .top(px(14.))
                    .left(px(16.))
                    .w(px(168.))
                    .h(px(78.))
                    .rounded(px(7.))
                    .bg(rgba(0x253048cc))
                    .border_1()
                    .border_color(rgba(0xffffff1f))
                    .p(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .w(px(62.))
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgba(secondary_line)),
                    )
                    .child(
                        div()
                            .w(px(108.))
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgba(primary_line)),
                    )
                    .child(
                        div()
                            .w(px(84.))
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgba(0xffffff24)),
                    )
                    .child(
                        div()
                            .w(px(124.))
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgba(0xffffff1a)),
                    )
                    .child(
                        div()
                            .w(px(52.))
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgba(secondary_line)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .top(px(26.))
                    .right(px(16.))
                    .w(px(106.))
                    .h(px(62.))
                    .rounded(px(7.))
                    .bg(rgba(0x253048d6))
                    .border_1()
                    .border_color(rgba(0xffffff21))
                    .p(px(8.))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .child(
                        div()
                            .w(px(48.))
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgba(0xffffff26)),
                    )
                    .child(
                        row()
                            .items_end()
                            .gap(px(5.))
                            .child(
                                div()
                                    .w(px(12.))
                                    .h(px(14.))
                                    .rounded(px(2.))
                                    .bg(rgba(primary_line)),
                            )
                            .child(
                                div()
                                    .w(px(12.))
                                    .h(px(22.))
                                    .rounded(px(2.))
                                    .bg(rgba(secondary_line)),
                            )
                            .child(
                                div()
                                    .w(px(12.))
                                    .h(px(18.))
                                    .rounded(px(2.))
                                    .bg(rgba(primary_line)),
                            )
                            .child(
                                div()
                                    .w(px(12.))
                                    .h(px(28.))
                                    .rounded(px(2.))
                                    .bg(rgba(primary_line)),
                            ),
                    ),
            ),
        1 => stage.flex().items_center().justify_center().child(
            div()
                .size(px(108.))
                .rounded_full()
                .border_1()
                .border_color(rgba(secondary_line))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .size(px(74.))
                        .rounded_full()
                        .bg(rgba(0x526fe429))
                        .border_1()
                        .border_color(rgba(primary_line)),
                ),
        ),
        2 => stage
            .child(
                div()
                    .absolute()
                    .bottom(px(12.))
                    .left(px(20.))
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(
                        div()
                            .w(px(14.))
                            .h(px(24.))
                            .rounded(px(3.))
                            .bg(rgba(secondary_line)),
                    )
                    .child(
                        div()
                            .w(px(14.))
                            .h(px(42.))
                            .rounded(px(3.))
                            .bg(rgba(primary_line)),
                    )
                    .child(
                        div()
                            .w(px(14.))
                            .h(px(34.))
                            .rounded(px(3.))
                            .bg(rgba(secondary_line)),
                    )
                    .child(
                        div()
                            .w(px(14.))
                            .h(px(56.))
                            .rounded(px(3.))
                            .bg(rgba(primary_line)),
                    )
                    .child(
                        div()
                            .w(px(14.))
                            .h(px(46.))
                            .rounded(px(3.))
                            .bg(rgba(secondary_line)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .top(px(20.))
                    .right(px(18.))
                    .w(px(126.))
                    .h(px(64.))
                    .rounded(px(7.))
                    .bg(rgba(0x253048d6))
                    .border_1()
                    .border_color(rgba(0xffffff21))
                    .p(px(9.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .w(px(76.))
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgba(primary_line)),
                    )
                    .child(
                        div()
                            .w(px(98.))
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgba(0xffffff24)),
                    )
                    .child(
                        div()
                            .w(px(64.))
                            .h(px(6.))
                            .rounded_full()
                            .bg(rgba(primary_line)),
                    ),
            ),
        _ => stage
            .p(px(16.))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(7.))
            .child(
                div()
                    .w_full()
                    .h(px(20.))
                    .rounded(px(5.))
                    .bg(rgba(0x253048b8))
                    .border_1()
                    .border_color(rgba(0xffffff1a))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().size(px(4.)).rounded_full().bg(rgba(primary_line)))
                    .child(
                        div()
                            .w(px(88.))
                            .h(px(3.5))
                            .rounded_full()
                            .bg(rgba(0xffffff24)),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(20.))
                    .rounded(px(5.))
                    .bg(rgba(0x253048b8))
                    .border_1()
                    .border_color(rgba(0xffffff1a))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().size(px(4.)).rounded_full().bg(rgba(secondary_line)))
                    .child(
                        div()
                            .w(px(116.))
                            .h(px(3.5))
                            .rounded_full()
                            .bg(rgba(0xffffff1f)),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(20.))
                    .rounded(px(5.))
                    .bg(rgba(0x253048b8))
                    .border_1()
                    .border_color(rgba(0xffffff1a))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().size(px(4.)).rounded_full().bg(rgba(0xffffff2e)))
                    .child(
                        div()
                            .w(px(64.))
                            .h(px(3.5))
                            .rounded_full()
                            .bg(rgba(0xffffff1c)),
                    ),
            ),
    }
}

impl Desk {
    pub(crate) fn open_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.hub.is_authenticated() {
            return;
        }
        self.dialog_fields.clear();
        let query = Field::new_styled(
            "命令搜索",
            "搜索被控机、组织或命令…",
            String::new(),
            false,
            false,
            true,
            cx,
        );
        cx.observe(&query, |desk, field, cx| {
            let next = field.read(cx).value.clone();
            if desk.hub.set_palette_query(next) {
                cx.notify();
            }
        })
        .detach();
        query.read(cx).focus_handle().focus(w, cx);
        self.palette_query = Some(query);
        self.hub.open_palette();
    }

    pub(crate) fn close_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.palette_query = None;
        if matches!(self.hub.overlay(), Overlay::Palette(_)) {
            self.hub.close_overlay();
        }
        self.focus.focus(w, cx);
    }

    fn sync_palette_field(&mut self, cx: &App) {
        if let Some(field) = &self.palette_query {
            let val = field.read(cx).value.clone();
            self.hub.set_palette_query(val);
        }
    }

    pub(super) fn palette_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        self.sync_palette_field(cx);
        match k.key.as_str() {
            "escape" => self.close_palette(w, cx),
            "k" if k.modifiers.control || k.modifiers.platform => self.close_palette(w, cx),
            "up" => {
                self.hub.move_palette(-1);
                w.prevent_default();
            }
            "down" | "tab" => {
                self.hub.move_palette(1);
                w.prevent_default();
            }
            "enter" => {
                let cmd = self.hub.execute_palette_selection();
                self.palette_query = None;
                self.focus.focus(w, cx);
                if let Some(cmd) = cmd {
                    self.apply_palette_command(cmd, w, cx);
                }
            }
            _ => return,
        }
        cx.notify();
    }

    fn apply_palette_command(
        &mut self,
        cmd: PaletteCommand,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match cmd {
            PaletteCommand::Connect(device) => self.connect(device, w, cx),
            PaletteCommand::OpenDialog(action) => self.setup_dialog_fields(action, w, cx),
            PaletteCommand::OpenSharing => self.open_sharing(w, cx),
        }
    }

    pub(crate) fn render_org_menu(&self, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette();
        let Some(profile) = self.hub.profile() else {
            return div().id("org-menu-empty");
        };
        let active_org = self.hub.active_org_index();
        let mut menu = col()
            .id("org-menu-card")
            .role(Role::Menu)
            .aria_label("切换组织")
            .occlude()
            .absolute()
            .top(px(46.))
            .left(px(142.))
            .w(px(236.))
            .p(px(6.))
            .gap(px(2.))
            .rounded(px(11.))
            .bg(rgb(pal.bg_hud_solid))
            .border_1()
            .border_color(rgba(pal.border_strong))
            .shadow(hud_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        for (i, org) in profile.orgs.iter().enumerate() {
            let active = i == active_org;
            let available = org.devices.iter().filter(|d| d.online && !d.busy).count();
            let total = org.devices.len();
            let hover_bg = if active {
                pal.bg_surface_3
            } else {
                pal.bg_surface_2
            };
            menu = menu.child(
                div()
                    .id(("org-opt", i))
                    .role(Role::MenuItem)
                    .aria_label(org.name.clone())
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .cursor_pointer()
                    .bg(rgb(if active {
                        pal.bg_surface_3
                    } else {
                        pal.bg_hud_solid
                    }))
                    .hover(move |s| s.bg(rgb(hover_bg)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.hub.select_org(i);
                        cx.notify();
                    }))
                    .child(
                        row()
                            .min_w_0()
                            .flex_1()
                            .gap(px(7.))
                            .child(icon(
                                if active {
                                    "icon/check.svg"
                                } else {
                                    "icon/org.svg"
                                },
                                12.5,
                                if active {
                                    pal.accent_text
                                } else {
                                    pal.text_muted
                                },
                            ))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(rgb(pal.text_primary))
                                    .truncate()
                                    .child(org.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(11.))
                            .text_color(rgb(if available > 0 {
                                pal.status_online_fg
                            } else {
                                pal.text_muted
                            }))
                            .child(format!("{available}/{total}")),
                    ),
            );
        }

        let hover_item = pal.bg_surface_2;
        menu = menu
            .child(
                div()
                    .my(px(3.))
                    .w_full()
                    .h(px(1.))
                    .bg(rgba(pal.border_subtle)),
            )
            .child(
                div()
                    .id("org-menu-create")
                    .role(Role::MenuItem)
                    .aria_label("创建组织")
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover_item)))
                    .child(icon("icon/plus.svg", 12., pal.accent_text))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(pal.text_secondary))
                            .child("创建组织"),
                    )
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.edit(Action::Create, w, cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("org-menu-join")
                    .role(Role::MenuItem)
                    .aria_label("加入组织")
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover_item)))
                    .child(icon("icon/key.svg", 12., pal.text_secondary))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(pal.text_secondary))
                            .child("加入组织"),
                    )
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.edit(Action::Join, w, cx);
                        cx.notify();
                    })),
            );

        div()
            .id("org-menu-backdrop")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.hub.close_overlay();
                    cx.notify();
                }),
            )
            .child(menu)
    }

    pub(crate) fn render_palette(&mut self, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette();
        self.sync_palette_field(cx);
        let (Some((entries, selected)), Some(query_field)) =
            (self.hub.palette_view(), self.palette_query.clone())
        else {
            return div().id("palette-empty");
        };

        let mut list = col()
            .id("palette-list")
            .max_h(px(252.))
            .overflow_y_scroll()
            .gap(px(2.));

        if entries.is_empty() {
            list = list.child(
                div()
                    .py(px(16.))
                    .flex()
                    .justify_center()
                    .text_size(px(12.))
                    .text_color(rgb(pal.text_muted))
                    .child("无匹配项"),
            );
        }

        for (idx, entry) in entries.into_iter().enumerate() {
            let is_sel = idx == selected;
            let choice = entry.clone();
            let row_el = match entry {
                PaletteItem::Connect {
                    org_name, device, ..
                } => {
                    let (badge, fg_col, bg_col, border_col) =
                        device_status_for(pal, device.online, device.busy);
                    row()
                        .justify_between()
                        .w_full()
                        .child(
                            row()
                                .gap(px(8.))
                                .min_w_0()
                                .child(icon(
                                    "icon/monitor.svg",
                                    13.5,
                                    if device.online && !device.busy {
                                        pal.status_online_fg
                                    } else {
                                        pal.text_muted
                                    },
                                ))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(pal.text_primary))
                                        .truncate()
                                        .child(device.name.clone()),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(11.))
                                        .text_color(rgb(pal.text_muted))
                                        .child(format!("#{}", device.id)),
                                ),
                        )
                        .child(
                            row()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgb(pal.text_muted))
                                        .child(org_name),
                                )
                                .child(
                                    row()
                                        .gap(px(4.))
                                        .h(px(20.))
                                        .px(px(7.))
                                        .rounded_full()
                                        .bg(rgb(bg_col))
                                        .border_1()
                                        .border_color(rgb(border_col))
                                        .child(div().size(px(5.)).rounded_full().bg(rgb(fg_col)))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgb(fg_col))
                                                .child(badge),
                                        ),
                                ),
                        )
                }
                PaletteItem::SwitchOrg { org_name, role, .. } => row()
                    .justify_between()
                    .w_full()
                    .child(
                        row()
                            .gap(px(8.))
                            .child(icon("icon/org.svg", 13.5, pal.accent_text))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(pal.text_primary))
                                    .child(format!("切换至 {org_name}")),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_muted))
                            .child(if role.is_owner() {
                                "所有者"
                            } else {
                                "成员"
                            }),
                    ),
                other => {
                    let (ic, title, tag) = match other {
                        PaletteItem::PairCurrentOrg => ("icon/plus.svg", "添加设备", "配对码"),
                        PaletteItem::InviteCurrentOrg => ("icon/users.svg", "邀请成员", "邀请码"),
                        PaletteItem::CreateOrg => ("icon/org.svg", "创建组织", "新建"),
                        PaletteItem::JoinOrg => ("icon/key.svg", "加入组织", "邀请码"),
                        PaletteItem::OpenSharing => ("icon/cast.svg", "本机共享", "被控机"),
                        PaletteItem::ChangePassword => ("icon/shield.svg", "修改密码", "账号"),
                        PaletteItem::Connect { .. } | PaletteItem::SwitchOrg { .. } => {
                            unreachable!()
                        }
                    };
                    row()
                        .justify_between()
                        .w_full()
                        .child(
                            row()
                                .gap(px(8.))
                                .child(icon(ic, 13.5, pal.accent_text))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(rgb(pal.text_primary))
                                        .child(title),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(pal.text_muted))
                                .child(tag),
                        )
                }
            };

            let sel_bg = pal.bg_surface_3;
            let row_bg = if is_sel {
                pal.bg_surface_3
            } else {
                pal.bg_hud_solid
            };
            list = list.child(
                div()
                    .id(("pal-item", idx))
                    .role(Role::ListBoxOption)
                    .relative()
                    .px(px(10.))
                    .h(px(32.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .bg(rgb(row_bg))
                    .hover(move |s| s.bg(rgb(sel_bg)))
                    .when(is_sel, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(6.))
                                .w(px(2.5))
                                .h(px(20.))
                                .rounded_full()
                                .bg(rgb(pal.ring_focus)),
                        )
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let cmd = s.hub.execute_palette_item(choice.clone());
                        s.palette_query = None;
                        s.focus.focus(w, cx);
                        if let Some(cmd) = cmd {
                            s.apply_palette_command(cmd, w, cx);
                        }
                        cx.notify();
                    }))
                    .child(row_el),
            );
        }

        let card = col()
            .id("palette-card")
            .role(Role::Dialog)
            .aria_label("快速命令面板")
            .w(px(432.))
            .p(px(10.))
            .gap(px(8.))
            .rounded(px(14.))
            .bg(rgb(pal.bg_hud_solid))
            .border_1()
            .border_color(rgba(pal.border_strong))
            .shadow(hud_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                row()
                    .px(px(4.))
                    .gap(px(8.))
                    .child(icon("icon/search.svg", 14., pal.text_secondary))
                    .child(div().flex_1().child(query_field))
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(5.))
                            .bg(rgb(pal.bg_surface_2))
                            .border_1()
                            .border_color(rgba(pal.border_subtle))
                            .font_family(FONT_MONO)
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_muted))
                            .child("ESC"),
                    ),
            )
            .child(div().w_full().h(px(1.)).bg(rgba(pal.border_subtle)))
            .child(list);

        div()
            .id("palette-scrim")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .pt(px(56.))
            .flex()
            .items_start()
            .justify_center()
            .bg(rgba(pal.bg_scrim))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    s.close_palette(w, cx);
                    cx.notify();
                }),
            )
            .child(card)
    }

    fn edit(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        self.hub.open_dialog(action.clone());
        self.setup_dialog_fields(action, w, cx);
    }

    fn setup_dialog_fields(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        self.palette_query = None;
        let fields = match &action {
            Action::Password => [
                ("当前密码", "当前密码"),
                ("新密码", "至少 12 位"),
                ("确认新密码", "再次输入"),
            ]
            .map(|(lbl, ph)| Field::new_styled(lbl, ph, String::new(), true, false, false, cx))
            .into(),
            Action::Create => vec![Field::new_styled(
                "组织名称",
                "组织名称",
                String::new(),
                false,
                false,
                false,
                cx,
            )],
            Action::Join => vec![Field::new_styled(
                "邀请码",
                "一次性邀请码",
                String::new(),
                false,
                true,
                false,
                cx,
            )],
            Action::Rename(device) => vec![Field::new_styled(
                "设备名称",
                "设备名称",
                device.name.clone(),
                false,
                false,
                false,
                cx,
            )],
            _ => Vec::new(),
        };
        if let Some(input) = fields.first() {
            input.read(cx).focus_handle().focus(w, cx);
        } else {
            self.focus.focus(w, cx);
        }
        let issue = matches!(action, Action::Invite(_) | Action::Pair(_));
        self.dialog_fields = fields;
        if issue {
            self.submit(w, cx);
        }
    }

    pub(crate) fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hub.dismiss_dialog() {
            self.dialog_fields.clear();
            self.focus.focus(w, cx);
        }
    }

    pub(crate) fn copy_code(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(code) = self.hub.dialog_code().map(str::to_owned) {
            cx.write_to_clipboard(ClipboardItem::new_string(code));
            self.hub.set_status("已复制");
        }
    }

    pub(super) fn dialog_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        match k.key.as_str() {
            "escape" => self.dismiss(w, cx),
            "c" if k.modifiers.control || k.modifiers.platform => self.copy_code(w, cx),
            "tab" => {
                if !self.dialog_fields.is_empty() {
                    let fields: Vec<_> = self.dialog_fields.iter().collect();
                    Self::tab(&fields, k.modifiers.shift, w, cx);
                }
            }
            "enter" if !self.dialog_fields.is_empty() => self.submit(w, cx),
            _ => return,
        }
        cx.notify();
    }

    pub(crate) fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let inputs: Vec<String> = self
            .dialog_fields
            .iter()
            .map(|f| f.read(cx).value.clone())
            .collect();
        let Some(mutation) = self.hub.prepare_submit(&inputs) else {
            return;
        };
        self.focus.focus(w, cx);
        let task = tokio::spawn(async move { mutation.run().await });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                match s.hub.finish_submit(result) {
                    SubmitEffect::SignedOut => {
                        s.dialog_fields.clear();
                        s.palette_query = None;
                        s.password.read(cx).focus_handle().focus(w, cx);
                    }
                    SubmitEffect::CodeIssued => {}
                    SubmitEffect::Completed => {
                        s.dialog_fields.clear();
                        s.focus.focus(w, cx);
                    }
                    SubmitEffect::Failed => {
                        if let Some(input) = s.dialog_fields.first() {
                            input.read(cx).focus_handle().focus(w, cx);
                        }
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }

    pub(crate) fn render_rail(
        &self,
        active_section: RailSection,
        p: &Profile,
        pal: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let share_dot = self.sharing.rail_dot(pal);
        let avatar_char = p
            .name
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "R".into());

        let rail_icon_btn =
            |id: &'static str,
             label_str: &'static str,
             ic: &'static str,
             active: bool,
             dot: Option<u32>,
             action: fn(&mut Desk, &mut Window, &mut Context<Desk>)| {
                let hover_bg = pal.bg_surface_2;
                div()
                    .w_full()
                    .h(px(36.))
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(active, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(9.))
                                .w(px(3.))
                                .h(px(18.))
                                .rounded_r(px(3.))
                                .bg(rgb(pal.ring_focus)),
                        )
                    })
                    .child(
                        div()
                            .id(id)
                            .role(Role::Button)
                            .aria_label(label_str)
                            .relative()
                            .size(px(36.))
                            .rounded(px(9.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .when(active, |el| {
                                el.bg(rgb(pal.bg_surface_3))
                                    .border_1()
                                    .border_color(rgba(pal.accent_border))
                            })
                            .when(!active, |el| el.hover(move |s| s.bg(rgb(hover_bg))))
                            .child(icon(
                                ic,
                                15.,
                                if active {
                                    pal.accent_text
                                } else {
                                    pal.text_secondary
                                },
                            ))
                            .when_some(dot, |el, dot_col| {
                                el.child(
                                    div()
                                        .absolute()
                                        .top(px(5.))
                                        .right(px(5.))
                                        .size(px(6.5))
                                        .rounded_full()
                                        .bg(rgb(dot_col)),
                                )
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.hub.close_overlay();
                                action(s, w, cx);
                                cx.notify();
                            })),
                    )
            };

        let bottom_icon_btn =
            |id: &'static str,
             label_str: &'static str,
             ic: &'static str,
             danger: bool,
             action: fn(&mut Desk, &mut Window, &mut Context<Desk>)| {
                let hover_bg = if danger {
                    pal.danger_ghost_bg
                } else {
                    pal.bg_surface_2
                };
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(label_str)
                    .size(px(30.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover_bg)))
                    .child(icon(
                        ic,
                        14.,
                        if danger {
                            pal.danger_ghost_fg
                        } else {
                            pal.text_secondary
                        },
                    ))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.hub.close_overlay();
                        action(s, w, cx);
                        cx.notify();
                    }))
            };

        col()
            .w(px(RAIL_WIDTH))
            .flex_none()
            .h_full()
            .py(px(12.))
            .border_r_1()
            .border_color(rgba(pal.border_subtle))
            .bg(rgb(pal.bg_rail))
            .items_center()
            .justify_between()
            .child(
                col()
                    .w_full()
                    .items_center()
                    .gap(px(8.))
                    .child(brand_emblem(30., 8.).mb(px(4.)))
                    .child(rail_icon_btn(
                        "devices-tab",
                        "我的设备",
                        "icon/monitor.svg",
                        active_section == RailSection::Devices,
                        None,
                        |s, _, _| {
                            s.view_sharing = false;
                            s.hub.set_tab(HubTab::Devices);
                        },
                    ))
                    .child(rail_icon_btn(
                        "org-tab",
                        "组织管理",
                        "icon/users.svg",
                        active_section == RailSection::Organization,
                        None,
                        |s, _, _| {
                            s.view_sharing = false;
                            s.hub.set_tab(HubTab::Organization);
                        },
                    ))
                    .child(rail_icon_btn(
                        "host-rail",
                        "本机共享",
                        "icon/cast.svg",
                        active_section == RailSection::Sharing,
                        share_dot,
                        Self::open_sharing,
                    ))
                    .child(rail_icon_btn(
                        "palette-trigger",
                        "快速命令",
                        "icon/search.svg",
                        false,
                        None,
                        |s, w, cx| {
                            s.view_sharing = false;
                            s.open_palette(w, cx);
                        },
                    )),
            )
            .child(
                col()
                    .items_center()
                    .gap(px(6.))
                    .child(bottom_icon_btn(
                        "password",
                        "修改密码",
                        "icon/key.svg",
                        false,
                        |s, w, cx| {
                            s.view_sharing = false;
                            s.edit(Action::Password, w, cx);
                        },
                    ))
                    .child(
                        div()
                            .id("account-avatar")
                            .aria_label(p.name.clone())
                            .size(px(28.))
                            .rounded_full()
                            .bg(rgb(pal.bg_surface_3))
                            .border_1()
                            .border_color(rgba(pal.accent_border))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(pal.accent_text))
                            .child(avatar_char),
                    )
                    .child(bottom_icon_btn(
                        "logout",
                        "退出登录",
                        "icon/logout.svg",
                        true,
                        Self::logout,
                    )),
            )
    }

    pub(super) fn devices(&self, p: &Profile, w: &Window, cx: &Context<Self>) -> Div {
        let pal = palette();
        let in_management = self.hub.tab() == HubTab::Organization;
        let rail_section = if in_management {
            RailSection::Organization
        } else {
            RailSection::Devices
        };

        let mut content = col().flex_1().min_w_0().h_full().bg(rgb(pal.bg_app));
        if let Some(org) = p.orgs.get(self.hub.active_org_index()) {
            content = if in_management {
                self.members(content, p, org, pal, cx)
            } else {
                self.machines(content, org, w, pal, cx)
            };
        }
        let status = self.hub.status();
        if !status.is_empty() && !matches!(self.hub.overlay(), Overlay::Dialog(_)) {
            content = content.child(
                div()
                    .px(px(16.))
                    .pb(px(10.))
                    .text_size(px(11.5))
                    .text_color(rgb(pal.status_warn_fg))
                    .child(status.to_owned()),
            );
        }
        row()
            .size_full()
            .gap(px(0.))
            .bg(rgb(pal.bg_app))
            .child(self.render_rail(rail_section, p, pal, cx))
            .child(content)
    }

    fn org_switcher_pill(
        &self,
        org: &Org,
        show_ratio: bool,
        pal: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let hover_bg = pal.bg_surface_2;
        let menu_open = matches!(self.hub.overlay(), Overlay::OrgMenu);
        let idle = org.devices.iter().filter(|d| d.online && !d.busy).count();
        let total = org.devices.len();
        div()
            .id("org-switcher")
            .role(Role::Button)
            .aria_label("切换组织")
            .h(px(28.))
            .px(px(9.))
            .rounded(px(8.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(if menu_open {
                rgb(pal.ring_focus)
            } else {
                rgba(pal.border_strong)
            })
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(hover_bg)))
            .on_click(cx.listener(|s, _, _, cx| {
                s.hub.toggle_org_menu();
                cx.notify();
            }))
            .child(icon("icon/org.svg", 12.5, pal.text_secondary))
            .child(
                div()
                    .max_w(px(148.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(pal.text_primary))
                    .truncate()
                    .child(org.name.clone()),
            )
            .when(show_ratio, |el| {
                el.child(
                    div()
                        .px(px(6.))
                        .h(px(18.))
                        .rounded_full()
                        .bg(rgb(if idle > 0 {
                            pal.status_online_bg
                        } else {
                            pal.bg_surface_2
                        }))
                        .flex()
                        .items_center()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if idle > 0 {
                            pal.status_online_fg
                        } else {
                            pal.text_muted
                        }))
                        .child(format!("{idle}/{total}")),
                )
            })
            .child(icon("icon/chevron-down.svg", 10.5, pal.text_muted))
    }

    fn machines(
        &self,
        content: Div,
        org: &Org,
        w: &Window,
        pal: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let owner = org.role.is_owner();
        let id = org.id;
        let selected_idx = self.hub.selected_device_index();
        let cols: u16 = if f32::from(w.viewport_size().width) >= 1020.0 {
            3
        } else {
            2
        };

        let header = row()
            .w_full()
            .flex_none()
            .h(px(48.))
            .px(px(16.))
            .border_b_1()
            .border_color(rgba(pal.border_subtle))
            .justify_between()
            .child(
                row()
                    .gap(px(10.))
                    .child(heading("我的设备", pal))
                    .child(self.org_switcher_pill(org, true, pal, cx)),
            )
            .when(owner, |e| {
                e.child(
                    studio_button(
                        "pair-code",
                        "添加设备",
                        Some("icon/plus.svg"),
                        BtnKind::Primary,
                        cx,
                        move |s, w, cx| s.edit(Action::Pair(id), w, cx),
                    )
                    .w(px(92.))
                    .h(px(28.)),
                )
            });

        if org.devices.is_empty() {
            let empty = div()
                .id("devices")
                .flex_1()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(20.))
                .child(
                    col()
                        .w(px(340.))
                        .p(px(24.))
                        .gap(px(10.))
                        .rounded(px(14.))
                        .bg(rgb(pal.bg_surface_1))
                        .border_1()
                        .border_color(rgba(pal.border_subtle))
                        .shadow(card_shadow())
                        .items_center()
                        .child(
                            div()
                                .size(px(42.))
                                .rounded(px(12.))
                                .bg(rgb(pal.bg_surface_2))
                                .border_1()
                                .border_color(rgba(pal.border_subtle))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon("icon/monitor.svg", 20., pal.accent_text)),
                        )
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pal.text_primary))
                                .child("暂无已登记被控机"),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(pal.text_secondary))
                                .child(if owner {
                                    "签发一次性配对码并在目标主机登记即可开始控制。"
                                } else {
                                    "请联系组织所有者登记被控机后刷新。"
                                }),
                        )
                        .when(owner, |el| {
                            el.child(
                                studio_button(
                                    "empty-pair-code",
                                    "签发配对码",
                                    Some("icon/plus.svg"),
                                    BtnKind::Primary,
                                    cx,
                                    move |s, w, cx| s.edit(Action::Pair(id), w, cx),
                                )
                                .mt(px(4.))
                                .h(px(32.)),
                            )
                        }),
                );
            return content.child(header).child(empty);
        }

        let mut grid = div()
            .id("devices")
            .w_full()
            .grid()
            .grid_cols(cols)
            .gap(px(12.));

        for (idx, device) in org.devices.iter().enumerate() {
            let d = device.clone();
            let d_stage = d.clone();
            let rename = d.clone();
            let forget = d.clone();
            let connectable = d.online && !d.busy;
            let is_selected = selected_idx == Some(idx);
            let group_name = SharedString::from(format!("card-{idx}"));
            let (status_text, status_fg, status_bg, status_border) =
                device_status_for(pal, d.online, d.busy);
            let monogram = host_monogram(&d.name);

            let stage_bg = if connectable {
                linear_gradient(
                    140.,
                    linear_color_stop(rgb(0x29395c), 0.),
                    linear_color_stop(rgb(0x1e2840), 1.),
                )
            } else if d.online {
                linear_gradient(
                    140.,
                    linear_color_stop(rgb(0x3e3631), 0.),
                    linear_color_stop(rgb(0x22293c), 1.),
                )
            } else {
                linear_gradient(
                    140.,
                    linear_color_stop(rgb(0x2b3244), 0.),
                    linear_color_stop(rgb(0x232a3a), 1.),
                )
            };

            let stage = div()
                .id(("device-stage", d.id as usize))
                .relative()
                .w_full()
                .h(px(108.))
                .overflow_hidden()
                .bg(stage_bg)
                .when(!d.busy, |el| {
                    el.cursor_pointer()
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if let Some(target) = s.hub.request_connect(&d_stage) {
                                s.connect(target, w, cx);
                            }
                            cx.notify();
                        }))
                })
                .child(mini_desktop_art(&d))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(36.))
                                .rounded(px(10.))
                                .bg(rgba(0x252c3ed1))
                                .border_1()
                                .border_color(rgba(0xffffff2e))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(if d.online {
                                    pal.text_primary
                                } else {
                                    pal.status_offline_fg
                                }))
                                .child(monogram),
                        ),
                )
                .child(
                    row()
                        .absolute()
                        .top(px(8.))
                        .left(px(8.))
                        .gap(px(5.))
                        .h(px(21.))
                        .px(px(8.))
                        .rounded_full()
                        .bg(rgba((status_bg << 8) | 0xe6))
                        .border_1()
                        .border_color(rgb(status_border))
                        .child(div().size(px(5.5)).rounded_full().bg(rgb(status_fg)))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(status_fg))
                                .child(status_text),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .right(px(8.))
                        .h(px(20.))
                        .px(px(6.))
                        .rounded(px(5.))
                        .bg(rgba(0x212838d1))
                        .border_1()
                        .border_color(rgba(0xffffff1f))
                        .flex()
                        .items_center()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(rgb(pal.text_muted))
                        .child(format!("#{}", d.id)),
                );

            let hover_micro = pal.bg_surface_2;
            let hover_del_bg = pal.danger_ghost_bg;
            let hover_del_fg = pal.danger_ghost_fg;
            let action_btn = if connectable {
                let hover_grad = brand_hover_gradient();
                div()
                    .id(("connect", d.id as usize))
                    .role(Role::Button)
                    .aria_label(format!("连接 {}", d.name))
                    .w(px(58.))
                    .h(px(28.))
                    .rounded_full()
                    .bg(brand_gradient())
                    .border_1()
                    .border_color(rgba(0xffffff24))
                    .shadow(accent_shadow())
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.text_on_accent))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_grad))
                    .child("连接")
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(target) = s.hub.request_connect(&d) {
                            s.connect(target, w, cx);
                        }
                        cx.notify();
                    }))
            } else if d.busy {
                div()
                    .id(("connect", d.id as usize))
                    .role(Role::Button)
                    .aria_label(format!("{} 占用中", d.name))
                    .w(px(58.))
                    .h(px(28.))
                    .rounded_full()
                    .bg(rgb(pal.bg_surface_2))
                    .border_1()
                    .border_color(rgba(pal.border_subtle))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(pal.text_muted))
                    .child("占用中")
            } else {
                let offline_hover = pal.bg_surface_2;
                div()
                    .id(("connect", d.id as usize))
                    .role(Role::Button)
                    .aria_label(format!("连接 {}", d.name))
                    .w(px(58.))
                    .h(px(28.))
                    .rounded_full()
                    .bg(rgb(pal.bg_surface_2))
                    .border_1()
                    .border_color(rgba(pal.border_subtle))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(pal.text_muted))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(offline_hover)))
                    .child("离线")
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(target) = s.hub.request_connect(&d) {
                            s.connect(target, w, cx);
                        }
                        cx.notify();
                    }))
            };

            let footer = row()
                .w_full()
                .h(px(48.))
                .px(px(12.))
                .border_t_1()
                .border_color(rgba(pal.border_subtle))
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if device.online {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        }))
                        .truncate()
                        .child(device.name.clone()),
                )
                .child(
                    row()
                        .flex_none()
                        .gap(px(5.))
                        .when(owner, |e| {
                            let group_r = group_name.clone();
                            let group_f = group_name.clone();
                            e.child(
                                div()
                                    .id(("rename", device.id as usize))
                                    .role(Role::Button)
                                    .aria_label(format!("重命名 {}", device.name))
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .opacity(if is_selected { 1.0 } else { 0.0 })
                                    .group_hover(group_r, |s| s.opacity(1.0))
                                    .hover(move |s| s.opacity(1.0).bg(rgb(hover_micro)))
                                    .child(icon("icon/edit.svg", 13., pal.text_secondary))
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.edit(Action::Rename(rename.clone()), w, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id(("forget", device.id as usize))
                                    .role(Role::Button)
                                    .aria_label(format!("忘记 {}", device.name))
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .opacity(if is_selected { 1.0 } else { 0.0 })
                                    .group_hover(group_f, |s| s.opacity(1.0))
                                    .hover(move |s| {
                                        s.opacity(1.0)
                                            .bg(rgb(hover_del_bg))
                                            .text_color(rgb(hover_del_fg))
                                    })
                                    .child(icon("icon/trash.svg", 13., pal.text_secondary))
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.edit(Action::Forget(forget.clone()), w, cx);
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(action_btn),
                );

            let accent_hover_border = pal.accent_border;
            let card = col()
                .id(("device-card", idx))
                .group(group_name)
                .rounded(px(12.))
                .overflow_hidden()
                .bg(rgb(pal.bg_surface_1))
                .border_1()
                .border_color(if is_selected {
                    rgb(pal.ring_focus)
                } else {
                    rgba(pal.border_subtle)
                })
                .shadow(card_shadow())
                .when(connectable && !is_selected, |el| {
                    el.hover(move |s| s.border_color(rgba(accent_hover_border)))
                })
                .child(stage)
                .child(footer);

            grid = grid.child(card);
        }

        let scroll = div()
            .id("devices-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .px(px(16.))
            .py(px(14.))
            .child(grid);

        content.child(header).child(scroll)
    }

    fn members(
        &self,
        content: Div,
        profile: &Profile,
        org: &Org,
        pal: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let id = org.id;
        let owner = org.role.is_owner();
        let idle_count = org.devices.iter().filter(|d| d.online && !d.busy).count();
        let header = row()
            .w_full()
            .flex_none()
            .h(px(48.))
            .px(px(16.))
            .border_b_1()
            .border_color(rgba(pal.border_subtle))
            .justify_between()
            .child(
                row()
                    .gap(px(10.))
                    .child(heading("组织管理", pal))
                    .child(self.org_switcher_pill(org, false, pal, cx))
                    .child(
                        div()
                            .h(px(21.))
                            .px(px(8.))
                            .rounded_full()
                            .bg(rgb(if owner {
                                pal.bg_surface_3
                            } else {
                                pal.bg_surface_2
                            }))
                            .border_1()
                            .border_color(if owner {
                                rgba(pal.accent_border)
                            } else {
                                rgba(pal.border_subtle)
                            })
                            .flex()
                            .items_center()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if owner {
                                pal.accent_text
                            } else {
                                pal.text_secondary
                            }))
                            .child(if owner { "所有者" } else { "成员" }),
                    ),
            )
            .child(
                row()
                    .gap(px(6.))
                    .child(
                        studio_button(
                            "create",
                            "创建组织",
                            None,
                            BtnKind::Secondary,
                            cx,
                            |s, w, cx| s.edit(Action::Create, w, cx),
                        )
                        .w(px(76.))
                        .h(px(28.)),
                    )
                    .child(
                        studio_button(
                            "join",
                            "加入组织",
                            None,
                            BtnKind::Secondary,
                            cx,
                            |s, w, cx| s.edit(Action::Join, w, cx),
                        )
                        .w(px(76.))
                        .h(px(28.)),
                    )
                    .when(owner, |el| {
                        el.child(
                            studio_button(
                                "invite",
                                "邀请成员",
                                Some("icon/plus.svg"),
                                BtnKind::Primary,
                                cx,
                                move |s, w, cx| s.edit(Action::Invite(id), w, cx),
                            )
                            .w(px(88.))
                            .h(px(28.)),
                        )
                    }),
            );

        let metric_chip =
            |label_txt: &'static str, value: String, unit: &'static str, highlight: bool| {
                row()
                    .h(px(52.))
                    .px(px(14.))
                    .rounded(px(11.))
                    .bg(rgb(pal.bg_surface_1))
                    .border_1()
                    .border_color(rgba(pal.border_subtle))
                    .shadow(card_shadow())
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(pal.text_secondary))
                            .child(label_txt),
                    )
                    .child(
                        row()
                            .gap(px(3.))
                            .items_baseline()
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(if highlight {
                                        pal.status_online_fg
                                    } else {
                                        pal.text_primary
                                    }))
                                    .child(value),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(pal.text_muted))
                                    .child(unit),
                            ),
                    )
            };

        let metrics = div()
            .w_full()
            .grid()
            .grid_cols(3)
            .gap(px(10.))
            .child(metric_chip(
                "组织成员",
                if owner {
                    org.members.len().to_string()
                } else {
                    "已加入".into()
                },
                if owner { "人" } else { "" },
                false,
            ))
            .child(metric_chip(
                "已登记被控机",
                org.devices.len().to_string(),
                "台",
                false,
            ))
            .child(metric_chip(
                "当前在线空闲",
                idle_count.to_string(),
                "台",
                idle_count > 0,
            ));

        let mut body = col()
            .id("org-body")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .px(px(16.))
            .py(px(14.))
            .gap(px(12.))
            .child(metrics);

        if !owner {
            body = body.child(
                row()
                    .p(px(14.))
                    .rounded(px(12.))
                    .bg(rgb(pal.bg_surface_1))
                    .border_1()
                    .border_color(rgba(pal.border_subtle))
                    .shadow(card_shadow())
                    .gap(px(10.))
                    .child(icon("icon/shield.svg", 15., pal.accent_text))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(pal.text_secondary))
                            .child(format!(
                                "当前为「{}」普通成员，可向本组织在线被控机发起控制会话与收件箱传输。",
                                org.name
                            )),
                    ),
            );
            return content.child(header).child(body);
        }

        let mut sheet = col()
            .id("members")
            .rounded(px(12.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(rgba(pal.border_subtle))
            .shadow(card_shadow())
            .overflow_hidden()
            .child(
                row()
                    .h(px(36.))
                    .px(px(14.))
                    .border_b_1()
                    .border_color(rgba(pal.border_subtle))
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.text_primary))
                            .child("成员与权限"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_muted))
                            .child("所有者可签发配对码与邀请码；成员可发起控制会话"),
                    ),
            );

        for (idx, member) in org.members.iter().enumerate() {
            let name = member.name.clone();
            let member_id = member.id;
            let is_member_owner = member.role.is_owner();
            let is_self = member.id == profile.id;
            let removable = owner && !is_member_owner;
            let initial = name
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "U".into());
            sheet = sheet.child(
                row()
                    .h(px(44.))
                    .px(px(14.))
                    .when(idx > 0, |el| {
                        el.border_t_1().border_color(rgba(pal.border_subtle))
                    })
                    .justify_between()
                    .child(
                        row()
                            .gap(px(10.))
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .size(px(28.))
                                    .rounded_full()
                                    .bg(rgb(if is_member_owner {
                                        pal.bg_surface_3
                                    } else {
                                        pal.bg_surface_2
                                    }))
                                    .border_1()
                                    .border_color(if is_member_owner {
                                        rgba(pal.accent_border)
                                    } else {
                                        rgba(pal.border_subtle)
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(if is_member_owner {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    }))
                                    .child(initial),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(pal.text_primary))
                                    .truncate()
                                    .child(name.clone()),
                            )
                            .when(is_self, |el| {
                                el.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgb(pal.text_muted))
                                        .child("当前账号"),
                                )
                            }),
                    )
                    .child(
                        row()
                            .gap(px(8.))
                            .child(
                                div()
                                    .h(px(21.))
                                    .px(px(8.))
                                    .rounded_full()
                                    .bg(rgb(if is_member_owner {
                                        pal.bg_surface_3
                                    } else {
                                        pal.bg_surface_2
                                    }))
                                    .border_1()
                                    .border_color(if is_member_owner {
                                        rgba(pal.accent_border)
                                    } else {
                                        rgba(pal.border_subtle)
                                    })
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(if is_member_owner {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    }))
                                    .child(if is_member_owner {
                                        "所有者"
                                    } else {
                                        "成员"
                                    }),
                            )
                            .when(removable, |el| {
                                el.child(
                                    studio_button(
                                        ("remove", member_id as usize),
                                        "移除",
                                        None,
                                        BtnKind::DangerSubtle,
                                        cx,
                                        move |s, w, cx| {
                                            s.edit(
                                                Action::Remove {
                                                    org: id,
                                                    id: member_id,
                                                    name: name.clone(),
                                                },
                                                w,
                                                cx,
                                            )
                                        },
                                    )
                                    .w(px(48.))
                                    .h(px(24.))
                                    .px(px(6.))
                                    .rounded(px(6.))
                                    .text_size(px(11.5)),
                                )
                            }),
                    ),
            );
        }

        let hint_bar = row()
            .h(px(44.))
            .px(px(14.))
            .rounded(px(11.))
            .bg(rgb(pal.bg_surface_1))
            .border_1()
            .border_color(rgba(pal.border_subtle))
            .justify_between()
            .child(
                row()
                    .gap(px(8.))
                    .child(icon("icon/shield.svg", 13.5, pal.text_muted))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(pal.text_secondary))
                            .child("配对码登记新被控机，邀请码添加成员，有效期 10 分钟。"),
                    ),
            )
            .child(
                studio_button(
                    "org-pair-code",
                    "签发配对码",
                    None,
                    BtnKind::Secondary,
                    cx,
                    move |s, w, cx| s.edit(Action::Pair(id), w, cx),
                )
                .h(px(26.))
                .px(px(10.)),
            );

        body = body.child(sheet).child(hint_bar);
        content.child(header).child(body)
    }

    pub(crate) fn render_dialog(&self, dialog: &DialogState, cx: &Context<Self>) -> Stateful<Div> {
        let pal = palette();
        let status = self.hub.status();
        let busy = self.hub.is_busy();
        let org_name = self
            .hub
            .active_org()
            .map(|o| o.name.as_str())
            .unwrap_or("当前组织");
        let is_code_sheet = matches!(dialog.action, Action::Pair(_) | Action::Invite(_));
        let is_destructive = matches!(dialog.action, Action::Remove { .. } | Action::Forget(_));
        let (title, subtitle, confirm) = match &dialog.action {
            Action::Password => ("修改密码", None, "保存"),
            Action::Create => ("创建组织", None, "创建"),
            Action::Join => ("加入组织", None, "加入"),
            Action::Rename(_) => ("重命名被控机", None, "保存"),
            Action::Forget(d) => (
                "忘记被控机",
                Some(format!("确定移除被控机「{}」？", d.name)),
                "忘记",
            ),
            Action::Remove { name, .. } => (
                "移除成员",
                Some(format!("确定移除成员「{name}」？")),
                "移除",
            ),
            Action::Invite(_) => (
                "邀请成员",
                Some("对方在「加入组织」输入此一次性邀请码即可接入本组织。".into()),
                "重新生成",
            ),
            Action::Pair(_) => (
                "添加设备",
                Some("在目标主机「本机共享」输入此一次性配对码即可登记。".into()),
                "重新生成",
            ),
        };

        let copied = status.contains("已复制");
        let hover_close = pal.bg_surface_2;

        let mut card =
            col()
                .id("modal-card")
                .role(Role::Dialog)
                .aria_label(title)
                .w(px(if is_code_sheet { 396. } else { 368. }))
                .p(px(18.))
                .gap(px(12.))
                .rounded(px(14.))
                .bg(rgb(pal.bg_hud_solid))
                .border_1()
                .border_color(rgba(pal.border_strong))
                .shadow(hud_shadow())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    row()
                        .h(px(24.))
                        .justify_between()
                        .child(row().gap(px(7.)).child(heading(title, pal)).when(
                            is_code_sheet,
                            |el| {
                                el.child(
                                    div()
                                        .h(px(20.))
                                        .px(px(7.))
                                        .rounded_full()
                                        .bg(rgb(pal.bg_surface_3))
                                        .border_1()
                                        .border_color(rgba(pal.accent_border))
                                        .flex()
                                        .items_center()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(pal.accent_text))
                                        .child(org_name.to_owned()),
                                )
                                .child(
                                    div()
                                        .h(px(20.))
                                        .px(px(7.))
                                        .rounded_full()
                                        .bg(rgb(pal.status_warn_bg))
                                        .border_1()
                                        .border_color(rgb(pal.status_warn_border))
                                        .flex()
                                        .items_center()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(pal.status_warn_fg))
                                        .child("10m 有效"),
                                )
                            },
                        ))
                        .child(
                            div()
                                .id("dismiss-x")
                                .role(Role::Button)
                                .aria_label("关闭")
                                .size(px(24.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(hover_close)))
                                .child(icon("icon/close.svg", 12.5, pal.text_secondary))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.dismiss(w, cx);
                                    cx.notify();
                                })),
                        ),
                );

        if let Some(target_text) = subtitle {
            card = card.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(pal.text_secondary))
                    .child(target_text),
            );
        }

        for input in &self.dialog_fields {
            card = card.child(input.clone());
        }

        if let Some(code) = &dialog.code {
            card = card.child(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(13.))
                    .rounded(px(10.))
                    .bg(rgb(pal.bg_code_well))
                    .border_1()
                    .border_color(rgba(pal.accent_border))
                    .flex()
                    .justify_center()
                    .font_family(FONT_MONO)
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.text_primary))
                    .child(code.clone()),
            );
        }

        if !status.is_empty() && !(is_code_sheet && copied) {
            card = card.child(
                div()
                    .id("modal-alert")
                    .role(Role::Alert)
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(8.))
                    .bg(rgb(pal.danger_ghost_bg))
                    .border_1()
                    .border_color(rgb(pal.danger_ghost_border))
                    .text_size(px(11.5))
                    .text_color(rgb(pal.danger_ghost_fg))
                    .child(status.to_owned()),
            );
        }

        let footer = if is_code_sheet && dialog.code.is_some() {
            let copy_label = if copied {
                "已复制"
            } else if matches!(dialog.action, Action::Pair(_)) {
                "复制配对码"
            } else {
                "复制邀请码"
            };
            let copy_icon = if copied {
                "icon/check.svg"
            } else {
                "icon/copy.svg"
            };
            let btn = if copied {
                div()
                    .id("copy")
                    .role(Role::Button)
                    .aria_label("已复制")
                    .w_full()
                    .h(px(36.))
                    .rounded(px(9.))
                    .bg(rgb(pal.status_online_bg))
                    .border_1()
                    .border_color(rgb(pal.status_online_border))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.status_online_fg))
                    .cursor_pointer()
                    .child(icon(copy_icon, 13.5, pal.status_online_fg))
                    .child(copy_label)
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.copy_code(w, cx);
                        cx.notify();
                    }))
            } else {
                studio_button(
                    "copy",
                    copy_label,
                    Some(copy_icon),
                    BtnKind::Primary,
                    cx,
                    Desk::copy_code,
                )
                .w_full()
                .h(px(36.))
                .rounded(px(9.))
                .text_size(px(12.5))
            };
            row().w_full().child(btn)
        } else {
            row()
                .h(px(32.))
                .justify_end()
                .gap(px(8.))
                .child(
                    studio_button(
                        "dismiss",
                        "取消",
                        None,
                        BtnKind::Secondary,
                        cx,
                        Desk::dismiss,
                    )
                    .w(px(64.))
                    .h(px(30.)),
                )
                .child(
                    studio_button(
                        "submit",
                        if busy { "处理中…" } else { confirm },
                        None,
                        if is_destructive {
                            BtnKind::Danger
                        } else {
                            BtnKind::Primary
                        },
                        cx,
                        Desk::submit,
                    )
                    .w(px(72.))
                    .h(px(30.)),
                )
        };

        div()
            .id("modal-scrim")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(pal.bg_scrim))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    s.dismiss(w, cx);
                    cx.notify();
                }),
            )
            .child(card.child(footer))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AccountClient, Action, DesktopHub, HubTab, Overlay, PaletteCommand, PaletteItem,
        SubmitEffect, device_status_for, fuzzy_match, host_monogram,
    };
    use crate::theme::palette;
    use anyhow::{Result, bail};
    use raydesk_shared::{CreatedEntity, Device, IssuedCode, Member, Org, Profile, Role};
    use std::sync::{Arc, Mutex};

    fn dev(id: i64, name: &str, online: bool, busy: bool) -> Device {
        Device {
            id,
            name: name.into(),
            online,
            busy,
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
        assert_eq!(hub.status(), "该被控机占用中");

        hub.clear_status();
        assert!(hub.request_connect(&rich.orgs[1].devices[0]).is_none());
        assert_eq!(hub.status(), "该被控机占用中");

        hub.clear_status();
        hub.open_palette();
        hub.set_palette_query("Render Node");
        assert!(hub.execute_palette_selection().is_none());
        assert_eq!(hub.status(), "该被控机占用中");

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
        assert_eq!(hub.status(), "两次输入的新密码不一致");
        let spaced = " new passphrase with spaces ";
        let outcome = hub
            .prepare_submit(&["secret-pass-12".into(), spaced.into(), spaced.into()])
            .unwrap()
            .run()
            .await;
        assert_eq!(hub.finish_submit(outcome), SubmitEffect::SignedOut);
        assert!(!hub.is_authenticated());
        assert_eq!(hub.status(), "密码已修改，请重新登录");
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
    fn device_status_monogram_and_fuzzy_match_support_hero_cards_and_filtering() {
        assert!(fuzzy_match("", "Studio Linux"));
        assert!(fuzzy_match("stlnx", "Studio Linux"));
        assert!(fuzzy_match("渲染", "4K 渲染工作站"));
        assert!(!fuzzy_match("mac", "Studio Linux"));
        assert_eq!(host_monogram("Studio Linux 工作站"), "SL");
        assert_eq!(host_monogram("RTX 渲染节点"), "RT");
        assert_eq!(host_monogram("Render-Node-02"), "RN");
        assert_eq!(host_monogram("Library"), "LI");

        let pal = palette();
        assert_eq!(
            device_status_for(pal, true, false),
            (
                "空闲",
                pal.status_online_fg,
                pal.status_online_bg,
                pal.status_online_border
            )
        );
        assert_eq!(
            device_status_for(pal, true, true),
            (
                "占用中",
                pal.status_warn_fg,
                pal.status_warn_bg,
                pal.status_warn_border
            )
        );
        assert_eq!(
            device_status_for(pal, false, false),
            (
                "离线",
                pal.status_offline_fg,
                pal.status_offline_bg,
                pal.status_offline_border
            )
        );
    }
}
