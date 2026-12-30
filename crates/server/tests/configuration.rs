use std::process::{Command, Output};

fn start(name: &str, value: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_raydesk-server"))
        .env("RAYDESK_DB", ":memory:")
        .env("RAYDESK_LISTEN", "192.0.2.1:9120")
        .env(name, value)
        .output()
        .unwrap()
}

#[test]
fn a_key_under_its_former_name_stops_the_server_instead_of_opening_registration() {
    let refused = start("RAYDESK_SIGNUP_KEY", "secret");
    assert!(!refused.status.success());
    let message = String::from_utf8_lossy(&refused.stderr);
    assert!(message.contains("RAYDESK_SERVER_KEY"), "{message}");
    assert!(!message.contains("secret"));
}

#[test]
fn a_relay_for_other_computers_needs_an_address_they_can_reach() {
    let refused = start("RAYDESK_RELAY_LISTEN", "0.0.0.0:0");
    assert!(!refused.status.success());
    let message = String::from_utf8_lossy(&refused.stderr);
    assert!(message.contains("RAYDESK_PUBLIC_IP"), "{message}");
}
