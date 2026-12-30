use raydesk_client::{api::User, settings::other_languages};
use raydesk_shared::{CreatedEntity, Device, IssuedCode, Org, Profile, Role};
use std::{borrow::Cow, future::Future};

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
    Remove {
        org: i64,
        id: i64,
        name: String,
    },
    /// Asks for what opens a machine of another account.
    Unlock(Device),
    /// The password that opens this machine to other accounts.
    AccessPassword,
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
        role: Role,
    },
    PairCurrentOrg,
    InviteCurrentOrg,
    CreateOrg,
    JoinOrg,
    OpenSharing,
    ChangePassword,
    /// To the language of this locale.
    SwitchLanguage(Cow<'static, str>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PaletteCommand {
    Connect(Device),
    OpenDialog(Action),
    OpenSharing,
    SwitchLanguage(Cow<'static, str>),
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
            Action::Password | Action::Unlock(_) | Action::AccessPassword => unreachable!(),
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

    pub(crate) fn sign_out(&mut self, message: impl Into<String>) {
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
            self.sign_out(t!("auth.expired"));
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
            PaletteItem::PairCurrentOrg => {
                active_org_id.map(|id| PaletteCommand::OpenDialog(Action::Pair(id)))
            }
            PaletteItem::InviteCurrentOrg => {
                active_org_id.map(|id| PaletteCommand::OpenDialog(Action::Invite(id)))
            }
            PaletteItem::CreateOrg => Some(PaletteCommand::OpenDialog(Action::Create)),
            PaletteItem::JoinOrg => Some(PaletteCommand::OpenDialog(Action::Join)),
            PaletteItem::OpenSharing => Some(PaletteCommand::OpenSharing),
            PaletteItem::ChangePassword => Some(PaletteCommand::OpenDialog(Action::Password)),
            PaletteItem::SwitchLanguage(locale) => Some(PaletteCommand::SwitchLanguage(locale)),
        }
    }

    fn gate_device_connection(&mut self, device: &Device) -> Option<Device> {
        if device.busy {
            self.status = t!("devices.busy_notice").into();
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
            self.status = t!("dialog.incomplete").into();
            return None;
        }
        let new_password = if is_password {
            let new_pw = inputs.get(1).map(String::as_str).unwrap_or_default();
            let confirm_pw = inputs.get(2).map(String::as_str).unwrap_or_default();
            if new_pw.is_empty() {
                self.status = t!("dialog.incomplete").into();
                return None;
            }
            if new_pw != confirm_pw {
                self.status = t!("account.password_mismatch").into();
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
                self.sign_out(t!("account.password_changed"));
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
                    self.status = t!("dialog.done").into();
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

fn palette_entries(profile: &Profile, active_org: usize, query: &str) -> Vec<PaletteItem> {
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
            let haystack = t!("palette.keywords.switch_org", name = org.name);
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
    let actions: &[(Cow<str>, PaletteItem, bool)] = &[
        (
            t!("palette.keywords.add_device"),
            PaletteItem::PairCurrentOrg,
            is_owner,
        ),
        (
            t!("palette.keywords.invite"),
            PaletteItem::InviteCurrentOrg,
            is_owner,
        ),
        (
            t!("palette.keywords.create_org"),
            PaletteItem::CreateOrg,
            true,
        ),
        (t!("palette.keywords.join_org"), PaletteItem::JoinOrg, true),
        (
            t!("palette.keywords.sharing"),
            PaletteItem::OpenSharing,
            true,
        ),
        (
            t!("palette.keywords.password"),
            PaletteItem::ChangePassword,
            true,
        ),
    ];
    for (keywords, item, allowed) in actions {
        if *allowed && fuzzy_match(query, keywords) {
            items.push(item.clone());
        }
    }
    if fuzzy_match(query, &t!("palette.keywords.language")) {
        items.extend(
            other_languages()
                .into_iter()
                .map(PaletteItem::SwitchLanguage),
        );
    }
    items
}

#[cfg(test)]
mod tests;
