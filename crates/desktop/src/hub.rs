use raydesk_client::api::User;
use raydesk_shared::{CreatedEntity, Device, IssuedCode, Org, Profile};
use std::{borrow::Cow, future::Future};

pub(crate) trait AccountClient: Clone + Send + Sync + 'static {
    fn profile(&self) -> impl Future<Output = anyhow::Result<Profile>> + Send;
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
}

impl AccountClient for User {
    fn profile(&self) -> impl Future<Output = anyhow::Result<Profile>> + Send {
        User::profile(self)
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
}

/// What the main window shows while no computer is controlled. All but the first belong to the
/// settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Home,
    Sharing,
    Account,
    Program,
    Server,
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
    /// Whether the code was copied.
    pub copied: bool,
    /// Whether the dialog asked for something, rather than waits for its turn.
    pub asked: bool,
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
    PasswordChanged(String),
    IssuedCode(String),
    Updated {
        selected_org: Option<i64>,
        forgotten: Option<i64>,
        profile: Option<Profile>,
    },
}

/// Holds a password, so nothing can print it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum SubmitEffect {
    /// The account has this password now.
    PasswordChanged {
        password: String,
        /// Whether someone was still signed in, who has to do that again.
        signed_in: bool,
    },
    CodeIssued,
    Completed {
        /// The computer that the account does not have any more.
        forgotten: Option<i64>,
        /// Whether the dialog that asked was still open.
        closed: bool,
    },
    Failed,
}

/// What a filled in dialog asks of the server.
enum Change {
    Password { current: String, new: String },
    Create(String),
    Join(String),
    Rename(i64, String),
    Invite(i64),
    Pair(i64),
    Forget(i64),
    Remove { org: i64, member: i64 },
}

impl Change {
    /// Returns what is missing as the error, and nothing for dialogs that ask something else.
    fn read(action: &Action, inputs: &[String]) -> Option<Result<Self, Cow<'static, str>>> {
        let typed = |index: usize| inputs.get(index).map_or("", String::as_str);
        let text = || match typed(0).trim() {
            "" => Err(t!("dialog.incomplete")),
            text => Ok(text.to_owned()),
        };
        Some(match action {
            Action::Password if typed(0).is_empty() || typed(1).is_empty() => {
                Err(t!("dialog.incomplete"))
            }
            Action::Password if typed(1) != typed(2) => Err(t!("account.password_mismatch")),
            Action::Password => Ok(Self::Password {
                current: typed(0).to_owned(),
                new: typed(1).to_owned(),
            }),
            Action::Create => text().map(Self::Create),
            Action::Join => text().map(Self::Join),
            Action::Rename(device) => text().map(|name| Self::Rename(device.id, name)),
            Action::Invite(org) => Ok(Self::Invite(*org)),
            Action::Pair(org) => Ok(Self::Pair(*org)),
            Action::Forget(device) => Ok(Self::Forget(device.id)),
            Action::Remove { org, id, .. } => Ok(Self::Remove {
                org: *org,
                member: *id,
            }),
            Action::Call(_) | Action::AccessPassword | Action::Adopt | Action::Leave => {
                return None;
            }
        })
    }
}

pub(crate) struct DialogMutation<C> {
    client: C,
    change: Change,
}

impl<C: AccountClient> DialogMutation<C> {
    pub(crate) async fn run(self) -> anyhow::Result<MutationOutcome> {
        let Self { client, change } = self;
        let (mut selected_org, mut forgotten) = (None, None);
        match change {
            Change::Password { current, new } => {
                client.change_password(&current, &new).await?;
                return Ok(MutationOutcome::PasswordChanged(new));
            }
            Change::Invite(org) => {
                let code = client.issue_invite(org).await?.code;
                return Ok(MutationOutcome::IssuedCode(code));
            }
            Change::Pair(org) => {
                let code = client.issue_pairing(org).await?.code;
                return Ok(MutationOutcome::IssuedCode(code));
            }
            Change::Create(name) => selected_org = Some(client.create_org(&name).await?.id),
            Change::Join(code) => selected_org = Some(client.join_org(&code).await?.id),
            Change::Rename(device, name) => client.rename_device(device, &name).await?,
            Change::Forget(device) => {
                client.forget_device(device).await?;
                forgotten = Some(device);
            }
            Change::Remove { org, member } => client.remove_member(org, member).await?,
        }
        // A successful mutation must not be retried if only the refresh failed.
        let profile = client.profile().await.ok();
        Ok(MutationOutcome::Updated {
            selected_org,
            forgotten,
            profile,
        })
    }
}

pub(crate) struct DesktopHub<C = User> {
    account: Option<(C, Profile)>,
    active_org: usize,
    page: Page,
    overlay: Overlay,
    registering: bool,
    busy: bool,
    /// What the page or the dialog says about the last thing that was asked of it.
    status: String,
    /// What is said over any page, such as why the last call went nowhere.
    refusal: String,
    revision: u64,
}

impl<C: AccountClient> DesktopHub<C> {
    pub(crate) fn new(page: Page) -> Self {
        Self {
            account: None,
            active_org: 0,
            page,
            overlay: Overlay::None,
            registering: false,
            busy: false,
            status: String::new(),
            refusal: String::new(),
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

    pub(crate) fn page(&self) -> Page {
        self.page
    }

    /// A page opens without anything that was said or asked before.
    pub(crate) fn open_page(&mut self, page: Page) {
        self.page = page;
        self.close_overlay();
        self.clear_notice();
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

    /// Whether a request may begin. There is one at a time.
    pub(crate) fn begin_request(&mut self) -> bool {
        if self.busy {
            return false;
        }
        self.busy = true;
        self.status.clear();
        if let Overlay::Dialog(dialog) = &mut self.overlay {
            dialog.asked = true;
        }
        true
    }

    pub(crate) fn end_request(&mut self) {
        self.busy = false;
    }

    pub(crate) fn status(&self) -> &str {
        &self.status
    }

    pub(crate) fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
    }

    pub(crate) fn refuse(&mut self, reason: impl Into<String>) {
        self.refusal = reason.into();
    }

    /// Whether someone is still at this page, and not in a dialog over it.
    pub(crate) fn is_used(&self, page: Page) -> bool {
        self.page == page && !matches!(self.overlay, Overlay::Dialog(_))
    }

    /// Says what went wrong in the form of this page, or over whatever is open by now.
    pub(crate) fn fail_page(&mut self, page: Page, reason: impl Into<String>) {
        if self.is_used(page) {
            self.set_status(reason);
        } else {
            self.refuse(reason);
        }
    }

    pub(crate) fn clear_refusal(&mut self) {
        self.refusal.clear();
    }

    /// What went wrong, over the page it happened on. Forms and dialogs say it themselves.
    pub(crate) fn notice(&self) -> Option<&str> {
        let in_form = match self.page {
            Page::Account => !self.is_authenticated(),
            Page::Server => true,
            Page::Home | Page::Sharing | Page::Program => false,
        };
        let message = if !self.refusal.is_empty() {
            &self.refusal
        } else if in_form || matches!(self.overlay, Overlay::Dialog(_)) {
            return None;
        } else {
            &self.status
        };
        (!message.is_empty()).then_some(message)
    }

    pub(crate) fn clear_notice(&mut self) {
        self.refusal.clear();
        self.status.clear();
    }

    pub(crate) fn sign_in(&mut self, client: C, profile: Profile) {
        self.account = Some((client, profile));
        self.active_org = 0;
        self.status.clear();
        self.revision += 1;
    }

    pub(crate) fn take_client_for_logout(&mut self) -> Option<C> {
        self.account.take().map(|(c, _)| c)
    }

    pub(crate) fn sign_out(&mut self) {
        self.account = None;
        self.status.clear();
        self.active_org = 0;
        self.overlay = Overlay::None;
        self.revision += 1;
        self.registering = false;
    }

    /// The reason stays readable over the password.
    fn sign_in_again(&mut self, reason: Cow<'static, str>) {
        self.sign_out();
        self.open_page(Page::Account);
        self.status = reason.into();
    }

    pub(crate) fn begin_profile_poll(&self, remote_active: bool) -> Option<(C, u64)> {
        if self.busy || remote_active || self.overlay != Overlay::None {
            return None;
        }
        self.account
            .as_ref()
            .map(|(client, _)| (client.clone(), self.revision))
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
            self.sign_in_again(t!("auth.expired"));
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
        self.overlay = Overlay::Dialog(DialogState {
            action,
            code: None,
            copied: false,
            asked: false,
        });
    }

    /// Whether the dialog that asked for this is still open, and not another one for the same.
    pub(crate) fn asks(&self, action: &Action) -> bool {
        matches!(&self.overlay, Overlay::Dialog(dialog) if dialog.asked && dialog.action == *action)
    }

    /// The open dialog, if all that it is there for is a code that it has not asked for yet.
    pub(crate) fn wanted_code(&self) -> Option<&Action> {
        match &self.overlay {
            Overlay::Dialog(dialog) if !dialog.asked => Some(&dialog.action)
                .filter(|action| matches!(action, Action::Invite(_) | Action::Pair(_))),
            _ => None,
        }
    }

    pub(crate) fn dismiss_dialog(&mut self) -> bool {
        match &self.overlay {
            Overlay::Dialog(dialog) if !(self.busy && dialog.asked) => {
                self.overlay = Overlay::None;
                self.status.clear();
                true
            }
            _ => false,
        }
    }

    /// Says what went wrong in the dialog that asked, or over the page if that is gone by now.
    pub(crate) fn fail(&mut self, asked: &Action, reason: impl Into<String>) {
        if self.asks(asked) {
            self.status = reason.into();
        } else {
            self.refuse(reason);
        }
    }

    /// Takes the code that someone is going to pass on.
    pub(crate) fn copy_code(&mut self) -> Option<String> {
        let Overlay::Dialog(dialog) = &mut self.overlay else {
            return None;
        };
        let code = dialog.code.clone()?;
        dialog.copied = true;
        Some(code)
    }

    /// What the open dialog asks of the server, unless something is missing.
    pub(crate) fn prepare_submit(&mut self, inputs: &[String]) -> Option<DialogMutation<C>> {
        if self.busy {
            return None;
        }
        let client = self.client()?.clone();
        let Overlay::Dialog(dialog) = &self.overlay else {
            return None;
        };
        match Change::read(&dialog.action, inputs)? {
            Ok(change) => Some(DialogMutation { client, change }),
            Err(missing) => {
                self.status = missing.into();
                None
            }
        }
    }

    /// Takes the answer to what the dialog with this action asked. It may be gone by now.
    pub(crate) fn finish_submit(
        &mut self,
        asked: &Action,
        result: anyhow::Result<MutationOutcome>,
    ) -> SubmitEffect {
        let dialog = match &mut self.overlay {
            Overlay::Dialog(dialog) if dialog.asked && dialog.action == *asked => Some(dialog),
            _ => None,
        };
        match result {
            Ok(MutationOutcome::PasswordChanged(password)) => {
                let signed_in = self.is_authenticated();
                if signed_in {
                    self.sign_in_again(t!("account.password_changed"));
                }
                SubmitEffect::PasswordChanged {
                    password,
                    signed_in,
                }
            }
            Ok(MutationOutcome::IssuedCode(code)) => {
                let Some(dialog) = dialog else {
                    return SubmitEffect::Completed {
                        forgotten: None,
                        closed: false,
                    };
                };
                dialog.code = Some(code);
                SubmitEffect::CodeIssued
            }
            Ok(MutationOutcome::Updated {
                selected_org,
                forgotten,
                profile,
            }) => {
                let closed = dialog.is_some();
                if closed {
                    self.overlay = Overlay::None;
                }
                if let Some(profile) = profile {
                    self.update_profile(profile, selected_org);
                } else if closed {
                    self.status = t!("dialog.done").into();
                } else {
                    self.refuse(t!("dialog.done"));
                }
                SubmitEffect::Completed { forgotten, closed }
            }
            Err(e) => {
                self.fail(asked, e.to_string());
                SubmitEffect::Failed
            }
        }
    }
}

#[cfg(test)]
mod tests;
