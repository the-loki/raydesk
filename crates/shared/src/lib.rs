use serde::{Deserialize, Serialize};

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
