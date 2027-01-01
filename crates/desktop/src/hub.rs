use raydesk_client::api::User;
use raydesk_shared::{CreatedEntity, Device, IssuedCode, Org, Profile};
use std::future::Future;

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// Asks for the password of another computer.
    Call(Device),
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
    /// Chooses the permanent password of this machine.
    AccessPassword,
    /// Adds this machine to the computers of the account.
    Adopt,
    /// Takes this machine out of its organization.
    Leave,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DialogState {
    pub action: Action,
    pub code: Option<String>,
}

/// What lies over the page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Overlay {
    #[default]
    None,
    /// The menu of a computer.
    Computer(i64),
    Dialog(DialogState),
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
            Action::Call(_)
            | Action::Password
            | Action::AccessPassword
            | Action::Adopt
            | Action::Leave => unreachable!(),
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

    pub(crate) fn overlay(&self) -> &Overlay {
        &self.overlay
    }

    pub(crate) fn open_menu(&mut self, menu: Overlay) {
        self.overlay = menu;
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
            self.status.clear();
        }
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

#[cfg(test)]
mod tests;
