use serde::{Deserialize, Serialize};

/// Called on a blocking worker once a short-lived, large allocation is gone.
pub fn release_idle_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: glibc trims only unused allocator pages and takes no pointers.
    unsafe {
        libc::malloc_trim(0);
    }
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Profile {
    pub id: i64,
    pub name: String,
    pub orgs: Vec<Org>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Org {
    pub id: i64,
    pub name: String,
    pub role: String,
    pub devices: Vec<Device>,
    pub members: Vec<Member>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Device {
    pub id: i64,
    pub name: String,
    pub online: bool,
    #[serde(default)]
    pub busy: bool,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Member {
    pub id: i64,
    pub name: String,
    pub role: String,
}

#[derive(Serialize, Deserialize)]
pub struct Enrollment {
    pub id: i64,
    pub token: String,
    pub organization: String,
}
