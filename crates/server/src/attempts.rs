//! How often a name may try a password.

use std::collections::HashMap;

const WINDOW_SECS: i64 = 60;
const TRIES_PER_WINDOW: u8 = 8;
const NAMES: usize = 1024;

/// Recent password checks per name. When it is full the oldest name makes room, so
/// strangers trying many names cannot keep everyone else out.
#[derive(Default)]
pub(crate) struct Attempts(HashMap<String, (i64, u8)>);

impl Attempts {
    /// Counts one more try, or refuses it when the name had its share of this window.
    pub fn admit(&mut self, name: &str, now: i64) -> bool {
        self.0.retain(|_, (start, _)| *start + WINDOW_SECS > now);
        let name = key(name);
        if self.0.len() >= NAMES && !self.0.contains_key(&name) {
            let oldest = self.0.iter().min_by_key(|(_, (start, _))| *start);
            if let Some(oldest) = oldest.map(|(name, _)| name.clone()) {
                self.0.remove(&oldest);
            }
        }
        let (_, tries) = self.0.entry(name).or_insert((now, 0));
        *tries += u8::from(*tries <= TRIES_PER_WINDOW);
        *tries <= TRIES_PER_WINDOW
    }

    pub fn forget(&mut self, name: &str) {
        self.0.remove(&key(name));
    }
}

fn key(name: &str) -> String {
    name.trim().to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::{Attempts, NAMES};

    #[test]
    fn a_name_gets_eight_tries_a_minute_in_any_spelling() {
        let mut attempts = Attempts::default();
        for _ in 0..8 {
            assert!(attempts.admit("alice", 100));
        }
        assert!(!attempts.admit(" ALICE ", 101));
        assert!(attempts.admit("bruce", 101));
        assert!(!attempts.admit("alice", 159));
        assert!(attempts.admit("alice", 160));
    }

    #[test]
    fn a_successful_login_clears_the_count() {
        let mut attempts = Attempts::default();
        for _ in 0..8 {
            attempts.admit("alice", 100);
        }
        attempts.forget("Alice");
        assert!(attempts.admit("alice", 100));
    }

    #[test]
    fn trying_many_names_does_not_lock_out_the_others() {
        let mut attempts = Attempts::default();
        for n in 0..NAMES {
            assert!(attempts.admit(&format!("guess{n}"), 100));
        }
        assert!(attempts.admit("alice", 101));
        for n in 0..NAMES * 2 {
            attempts.admit(&format!("more{n}"), 102);
        }
        assert!(attempts.0.len() <= NAMES);
    }
}
