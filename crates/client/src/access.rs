//! What lets callers in who do not own this machine: a random password that changes every day, and
//! one that its user chose and switched on.

use crate::settings::Settings;
use anyhow::{Result, ensure};
use argon2::{
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
    password_hash::{SaltString, rand_core::OsRng},
};
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

const LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);
/// How often programs should ask for a new random password.
pub const ROTATION_CHECK: Duration = Duration::from_secs(60);
const TRIES: u32 = 5;
const PAUSE: Duration = Duration::from_secs(60);
/// Up to about an hour.
const DOUBLINGS: u32 = 6;

/// Eight digits that this machine made up.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RandomPassword {
    pub digits: String,
    pub since: SystemTime,
}

impl RandomPassword {
    fn new(since: SystemTime) -> Self {
        let digits = format!("{:08}", rand::rngs::OsRng.gen_range(0..100_000_000));
        Self { digits, since }
    }

    /// A clock that was set back a little, as at the start of some computers, changes nothing.
    fn is_fresh(&self, now: SystemTime) -> bool {
        let age = now.duration_since(self.since);
        age.unwrap_or_else(|ahead| ahead.duration()) < LIFETIME
            && self.digits.len() == 8
            && self.digits.bytes().all(|b| b.is_ascii_digit())
    }
}

/// Every copy judges by the same passwords, also after they change.
#[derive(Clone)]
pub struct Access(Arc<Mutex<State>>);

struct State {
    random: RandomPassword,
    single_use: bool,
    /// The hash of the password that the user chose, which counts only while it is on.
    chosen: Option<String>,
    chosen_on: bool,
    /// Wrong tries since the last caller was let in. While a chosen password is on, only that one
    /// starts anew, so that whoever knows the random one does not get more guesses at it.
    failures: u32,
    paused_until: Option<Instant>,
}

impl State {
    fn end_pause(&mut self) {
        self.failures = 0;
        self.paused_until = None;
    }

    fn chosen(&self) -> Option<&String> {
        self.chosen.as_ref().filter(|_| self.chosen_on)
    }
}

/// What to remember of a password that the user chose.
pub fn hash_password(typed: &str) -> Result<String> {
    let password = typed.trim();
    ensure!(
        (8..=64).contains(&password.chars().count()),
        t!("error.access.password")
    );
    Argon2::default()
        .hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng))
        .map(|hash| hash.to_string())
        .map_err(|e| anyhow::anyhow!("{e}"))
}

fn is_password(typed: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(typed.trim().as_bytes(), &hash)
            .is_ok()
    })
}

impl Access {
    /// Goes on with the passwords of an earlier run, except for a random one that is too old or
    /// good for one caller only.
    pub fn new(settings: &Settings) -> Self {
        let now = SystemTime::now();
        let kept = settings.random.clone();
        Self(Arc::new(Mutex::new(State {
            random: kept
                .filter(|random| !settings.single_use && random.is_fresh(now))
                .unwrap_or_else(|| RandomPassword::new(now)),
            single_use: settings.single_use,
            chosen: settings.password.clone(),
            chosen_on: settings.password_on,
            failures: 0,
            paused_until: None,
        })))
    }

    /// Puts what a later run goes on with into the settings.
    pub fn store(&self, settings: &mut Settings) {
        settings.random = self.lasting();
        let state = self.0.lock().unwrap();
        settings.single_use = state.single_use;
        settings.password = state.chosen.clone();
        settings.password_on = state.chosen_on;
    }

    /// The random password, if a later run may go on with it.
    pub fn lasting(&self) -> Option<RandomPassword> {
        let state = self.0.lock().unwrap();
        (!state.single_use).then(|| state.random.clone())
    }

    /// The digits of the random password.
    pub fn random(&self) -> String {
        self.0.lock().unwrap().random.digits.clone()
    }

    /// Also ends a pause, so that someone at this machine can let a caller in.
    pub fn renew(&self) {
        let mut state = self.0.lock().unwrap();
        state.random = RandomPassword::new(SystemTime::now());
        state.end_pause();
    }

    /// Replaces a random password that has served its day, and tells whether it did.
    pub fn rotate(&self, now: SystemTime) -> bool {
        let mut state = self.0.lock().unwrap();
        let old = !state.random.is_fresh(now);
        if old {
            state.random = RandomPassword::new(now);
        }
        old
    }

    pub fn is_single_use(&self) -> bool {
        self.0.lock().unwrap().single_use
    }

    pub fn set_single_use(&self, single_use: bool) {
        self.0.lock().unwrap().single_use = single_use;
    }

    pub fn has_chosen(&self) -> bool {
        self.0.lock().unwrap().chosen.is_some()
    }

    pub fn is_chosen_on(&self) -> bool {
        self.0.lock().unwrap().chosen().is_some()
    }

    /// Takes the hash of a password and switches it on. Also ends a pause, like a new random one.
    pub fn choose(&self, hash: String) {
        let mut state = self.0.lock().unwrap();
        state.chosen = Some(hash);
        state.chosen_on = true;
        state.end_pause();
    }

    /// Keeps the password that the user chose for the next time when it goes off.
    pub fn switch_chosen(&self, on: bool) {
        let mut state = self.0.lock().unwrap();
        state.chosen_on = on && state.chosen.is_some();
    }

    /// Judges what a caller typed. Too many wrong tries turn everyone away for a while. The
    /// passwords stay the same then, so that strangers cannot take them from those who know them.
    /// Checking a chosen password takes a moment.
    pub fn admit(&self, typed: &str, now: Instant) -> bool {
        let digits: String = typed.chars().filter(|c| !c.is_whitespace()).collect();
        let chosen = {
            let mut state = self.0.lock().unwrap();
            if state.paused_until.is_some_and(|end| now < end) {
                return false;
            }
            if digits == state.random.digits {
                if state.chosen().is_none() {
                    state.failures = 0;
                }
                if state.single_use {
                    state.random = RandomPassword::new(SystemTime::now());
                }
                return true;
            }
            state.chosen().cloned()
        };
        let known = chosen.is_some_and(|hash| is_password(typed, &hash));
        let mut state = self.0.lock().unwrap();
        if known {
            state.failures = 0;
            return true;
        }
        state.failures += 1;
        if state.failures.is_multiple_of(TRIES) {
            // People choose passwords that are far easier to guess than random digits.
            let doublings = match state.chosen() {
                Some(_) => (state.failures / TRIES - 1).min(DOUBLINGS),
                None => 0,
            };
            state.paused_until = Some(now + PAUSE * 2u32.pow(doublings));
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{Access, LIFETIME, PAUSE, RandomPassword, TRIES, hash_password};
    use crate::settings::Settings;
    use std::time::{Duration, Instant, SystemTime};

    fn access() -> Access {
        Access::new(&Settings::default())
    }

    fn restarted(access: &Access) -> Access {
        let mut settings = Settings::default();
        access.store(&mut settings);
        Access::new(&settings)
    }

    #[test]
    fn a_random_password_works_until_it_is_renewed_and_also_after_a_restart() {
        let now = Instant::now();
        let access = access();
        let random = access.random();
        assert!(random.len() == 8 && random.bytes().all(|b| b.is_ascii_digit()));
        assert!(access.admit(&format!("{} {}\n", &random[..4], &random[4..]), now));
        assert!(access.admit(&random, now));
        let later = restarted(&access);
        assert!(later.admit(&random, now));

        let copy = later.clone();
        later.renew();
        assert!(!copy.admit(&random, now) && !copy.admit("", now));
    }

    #[test]
    fn a_random_password_changes_after_a_day_even_if_the_program_did_not_run() {
        let now = SystemTime::now();
        let access = access();
        let random = access.random();
        assert!(!access.rotate(now) && !access.rotate(now + LIFETIME - PAUSE));
        assert!(
            !access.rotate(now - PAUSE),
            "the clock was set back a little"
        );
        assert_eq!(access.random(), random);
        assert!(access.rotate(now + LIFETIME + PAUSE) && access.random() != random);
        assert!(!access.rotate(now + LIFETIME + PAUSE));

        let after = |age: Duration, digits: &str| {
            let random = RandomPassword {
                digits: digits.into(),
                since: now - age,
            };
            let settings = Settings {
                random: Some(random),
                ..Default::default()
            };
            Access::new(&settings).random()
        };
        assert_eq!(after(LIFETIME - PAUSE, "12345678"), "12345678");
        assert_ne!(after(LIFETIME + PAUSE, "12345678"), "12345678");
        assert_ne!(after(PAUSE, "1234"), "1234");
    }

    #[test]
    fn the_random_password_does_not_help_to_guess_the_chosen_one() {
        let now = Instant::now();
        let access = access();
        access.choose(hash_password("correct horse").unwrap());
        for guess in 1..TRIES {
            assert!(!access.admit("a wrong guess", now), "{guess}");
            assert!(access.admit(&access.random(), now));
        }
        assert!(!access.admit("a wrong guess", now));
        assert!(!access.admit(&access.random(), now) && !access.admit("correct horse", now));
        assert!(access.admit("correct horse", now + PAUSE));
        for _ in 1..TRIES {
            assert!(!access.admit("a wrong guess", now + PAUSE));
        }
        assert!(access.admit(&access.random(), now + PAUSE));
    }

    #[test]
    fn strangers_who_guess_stay_out_when_the_random_password_changes_by_itself() {
        let now = Instant::now();
        let access = access();
        for _ in 0..TRIES {
            assert!(!access.admit("a wrong guess", now));
        }
        assert!(access.rotate(SystemTime::now() + LIFETIME));
        assert!(!access.admit(&access.random(), now));
    }

    #[test]
    fn a_single_use_password_changes_with_every_caller_and_every_start() {
        let now = Instant::now();
        let access = access();
        access.set_single_use(true);
        let random = access.random();
        assert!(!access.admit("00", now) && access.random() == random);
        assert!(access.admit(&random, now));
        assert!(!access.admit(&random, now));
        let random = access.random();
        let later = restarted(&access);
        assert!(later.is_single_use() && later.random() != random);
        access.set_single_use(false);
        assert!(access.admit(&random, now) && access.admit(&random, now));
    }

    #[test]
    fn wrong_tries_turn_everyone_away_for_a_minute_and_keep_the_random_password() {
        let now = Instant::now();
        let access = access();
        let random = access.random();
        for _ in 0..TRIES {
            assert!(!access.admit("a wrong guess", now));
        }
        assert!(!access.admit(&random, now + PAUSE / 2));
        assert!(access.admit(&random, now + PAUSE));

        for _ in 0..TRIES {
            assert!(!access.admit("a wrong guess", now));
        }
        access.renew();
        assert!(access.admit(&access.random(), now));
    }

    #[test]
    fn a_chosen_password_works_beside_the_random_one_and_never_uses_it_up() {
        let now = Instant::now();
        let access = access();
        access.set_single_use(true);
        let random = access.random();
        assert!(!access.admit("correct horse", now));
        access.choose(hash_password(" correct horse\n").unwrap());
        assert!(access.admit("correct horse", now) && access.admit(" correct horse ", now));
        assert!(!access.admit("correct hors", now) && !access.admit("", now));
        assert!(access.random() == random && access.admit(&random, now));
        assert!(restarted(&access).admit("correct horse", now));
        for unfit in ["", "1234567", &"x".repeat(65)] {
            assert!(hash_password(unfit).is_err());
        }
    }

    #[test]
    fn a_chosen_password_counts_only_while_it_is_on_and_is_kept_while_it_is_off() {
        let now = Instant::now();
        let access = access();
        access.switch_chosen(true);
        assert!(!access.is_chosen_on() && !access.has_chosen());
        access.choose(hash_password("correct horse").unwrap());
        access.switch_chosen(false);
        assert!(!access.admit("correct horse", now));
        assert!(access.has_chosen() && !access.is_chosen_on());

        let later = restarted(&access);
        assert!(!later.admit("correct horse", now));
        later.switch_chosen(true);
        assert!(later.is_chosen_on() && later.admit("correct horse", now));

        // Settings of an earlier version hold a password but no switch.
        let earlier: Settings = serde_json::from_value(serde_json::json!({
            "password": hash_password("correct horse").unwrap()
        }))
        .unwrap();
        let earlier = Access::new(&earlier);
        assert!(earlier.has_chosen() && !earlier.admit("correct horse", now));
    }

    #[test]
    fn guessing_a_chosen_password_takes_ever_longer() {
        let mut now = Instant::now();
        let access = access();
        access.choose(hash_password("correct horse").unwrap());
        for pause in [1, 2, 4, 8, 16, 32, 64, 64] {
            for _ in 0..TRIES {
                assert!(!access.admit("a wrong guess", now));
            }
            now += PAUSE * pause;
            assert!(!access.admit("correct horse", now - PAUSE / 2));
        }
        assert!(access.admit("correct horse", now));

        for _ in 0..TRIES {
            assert!(!access.admit("a wrong guess", now));
        }
        assert!(
            access.admit("correct horse", now + PAUSE),
            "a caller got in, so it starts over"
        );
        for _ in 0..TRIES {
            assert!(!access.admit("a wrong guess", now + PAUSE));
        }
        access.choose(hash_password("another horse").unwrap());
        assert!(access.admit("another horse", now + PAUSE));
    }
}
