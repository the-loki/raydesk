//! What lets callers from other accounts in: a password that the user of this machine chose, or a
//! code that is good for one session.

use anyhow::{Result, ensure};
use argon2::{
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
    password_hash::{SaltString, rand_core::OsRng},
};
use rand::Rng;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const TRIES: u32 = 5;
const PAUSE: Duration = Duration::from_secs(60);
/// Each pause is twice as long as the one before, up to about an hour.
const DOUBLINGS: u32 = 6;

/// Every copy judges by the same secrets, also after they change.
#[derive(Clone)]
pub struct Access(Arc<Mutex<Secrets>>);

struct Secrets {
    password: Option<String>,
    code: String,
    /// Wrong tries since the last caller was let in.
    failures: u32,
    paused_until: Option<Instant>,
}

impl Secrets {
    fn new(password: Option<String>) -> Self {
        Self {
            password,
            code: new_code(),
            failures: 0,
            paused_until: None,
        }
    }

    fn renew(&mut self) {
        *self = Self::new(self.password.take());
    }
}

pub fn hash_password(password: &str) -> Result<String> {
    let password = password.trim();
    ensure!(
        (8..=64).contains(&password.chars().count()),
        t!("error.access.password")
    );
    Argon2::default()
        .hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng))
        .map(|hash| hash.to_string())
        .map_err(|e| anyhow::anyhow!("{e}"))
}

fn new_code() -> String {
    format!("{:08}", rand::rngs::OsRng.gen_range(0..100_000_000))
}

impl Access {
    /// Takes the hash of the password, if the user chose one.
    pub fn new(password: Option<String>) -> Self {
        Self(Arc::new(Mutex::new(Secrets::new(password))))
    }

    pub fn code(&self) -> String {
        self.0.lock().unwrap().code.clone()
    }

    /// Also ends a pause, so that someone at this machine can let a caller in.
    pub fn renew_code(&self) {
        self.0.lock().unwrap().renew();
    }

    pub fn password(&self) -> Option<String> {
        self.0.lock().unwrap().password.clone()
    }

    pub fn set_password(&self, hash: Option<String>) {
        self.0.lock().unwrap().password = hash;
    }

    /// Judges what a caller typed. Whoever it lets in may see the code, so the next one differs. Too
    /// many wrong tries also replace it and turn everyone away for a while. Checking a password
    /// takes a moment.
    pub fn admit(&self, typed: &str, now: Instant) -> bool {
        let digits: String = typed.chars().filter(|c| !c.is_whitespace()).collect();
        let password = {
            let mut secrets = self.0.lock().unwrap();
            if secrets.paused_until.is_some_and(|end| now < end) {
                return false;
            }
            if digits == secrets.code {
                secrets.renew();
                return true;
            }
            secrets.password.clone()
        };
        let known = password.is_some_and(|hash| {
            PasswordHash::new(&hash).is_ok_and(|hash| {
                Argon2::default()
                    .verify_password(typed.trim().as_bytes(), &hash)
                    .is_ok()
            })
        });
        let mut secrets = self.0.lock().unwrap();
        if known {
            secrets.renew();
            return true;
        }
        secrets.failures += 1;
        if secrets.failures.is_multiple_of(TRIES) {
            let doublings = (secrets.failures / TRIES - 1).min(DOUBLINGS);
            secrets.code = new_code();
            secrets.paused_until = Some(now + PAUSE * 2u32.pow(doublings));
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{Access, PAUSE, TRIES, hash_password};
    use std::time::Instant;

    #[test]
    fn a_code_lets_one_caller_in_and_a_password_any_number() {
        let now = Instant::now();
        let access = Access::new(Some(hash_password("correct horse").unwrap()));
        let code = access.code();
        assert!(code.len() == 8 && code.bytes().all(|b| b.is_ascii_digit()));
        assert!(access.admit(&format!("{} {}\n", &code[..4], &code[4..]), now));
        assert_ne!(access.code(), code);
        assert!(!access.admit(&code, now));
        assert!(!access.admit("", now));
        assert!(!access.admit("correct hors", now));
        let code = access.code();
        assert!(access.admit("correct horse", now) && access.admit("correct horse", now));
        assert_ne!(
            access.code(),
            code,
            "a caller could return with a code they saw"
        );

        let copy = access.clone();
        access.set_password(None);
        assert!(!copy.admit("correct horse", now));
        assert!(hash_password("short").is_err());
    }

    #[test]
    fn wrong_tries_replace_the_code_and_turn_everyone_away_ever_longer() {
        let now = Instant::now();
        let access = Access::new(Some(hash_password("correct horse").unwrap()));
        let guess = |now| {
            let code = access.code();
            for _ in 0..TRIES {
                assert!(!access.admit("a wrong guess", now));
            }
            assert_ne!(access.code(), code);
        };
        guess(now);
        assert!(!access.admit("correct horse", now));
        assert!(!access.admit(&access.code(), now + PAUSE / 2));
        guess(now + PAUSE);
        assert!(!access.admit("correct horse", now + PAUSE * 2));
        let mut later = now + PAUSE * 3;
        for _ in 0..20 {
            guess(later);
            later += PAUSE * 64;
        }
        assert!(access.admit("correct horse", later));
        guess(later);
        assert!(access.admit("correct horse", later + PAUSE));

        guess(later);
        access.renew_code();
        assert!(access.admit(&access.code(), later));
    }
}
