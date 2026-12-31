pub mod relay;
pub mod signal;

use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// Called on a blocking worker once a short-lived, large allocation is gone.
pub fn release_idle_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: glibc trims only unused allocator pages and takes no pointers.
    unsafe {
        libc::malloc_trim(0);
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Owner,
    Member,
}

impl Role {
    pub fn is_owner(&self) -> bool {
        matches!(self, Self::Owner)
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Member => "member",
        }
    }
}

impl FromStr for Role {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "owner" => Ok(Self::Owner),
            "member" => Ok(Self::Member),
            _ => Err("error.account.role"),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: i64,
    pub name: String,
    pub orgs: Vec<Org>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Org {
    pub id: i64,
    pub name: String,
    pub role: Role,
    pub devices: Vec<Device>,
    pub members: Vec<Member>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: i64,
    pub name: String,
    pub online: bool,
    #[serde(default)]
    pub busy: bool,
    /// The account that asks enrolled this machine.
    #[serde(default)]
    pub own: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub id: i64,
    pub name: String,
    pub role: Role,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Enrollment {
    /// What others type to reach the machine.
    pub id: i64,
    pub token: String,
    /// Empty for a machine that belongs to nobody.
    pub organization: String,
    /// The account that may connect without a secret. Older servers do not tell.
    #[serde(default)]
    pub account: String,
}

/// Shows that a caller without an account knows the key of the server.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Guest {
    #[serde(rename = "serverKey", default, skip_serializing_if = "Option::is_none")]
    pub server_key: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Credentials {
    pub name: String,
    pub password: String,
    #[serde(rename = "serverKey", default, skip_serializing_if = "Option::is_none")]
    pub server_key: Option<String>,
    /// Asks for a login that outlives the day.
    #[serde(default)]
    pub remember: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PasswordChange {
    pub current_password: String,
    pub new_password: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct RedeemCode {
    pub code: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct PairRequest {
    pub name: String,
    pub code: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct IssuedCode {
    pub code: String,
    pub expires: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreatedEntity {
    pub id: i64,
}

pub fn validate_account_name(name: &str) -> Result<&str, &'static str> {
    let name = name.trim();
    if !(3..=32).contains(&name.chars().count())
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || "-_.".contains(c))
    {
        return Err("error.account.name");
    }
    Ok(name)
}

pub fn validate_password(password: &str) -> Result<(), &'static str> {
    if password.chars().count() < 12 || password.len() > 256 {
        return Err("error.account.password");
    }
    Ok(())
}

pub fn validate_label(name: &str) -> Result<&str, &'static str> {
    let name = name.trim();
    if !(1..=64).contains(&name.chars().count()) || name.chars().any(char::is_control) {
        return Err("error.account.label");
    }
    Ok(name)
}
