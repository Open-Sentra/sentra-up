use anyhow::{anyhow, Result};
use ring::{
    pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    collections::{HashMap, VecDeque},
    num::NonZeroU32,
    time::{Duration, Instant},
};

pub(super) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow!("System randomness is unavailable."))?;
    Ok(bytes)
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Login {
    pub name: String,
    salt: [u8; 16],
    hash: [u8; 32],
}
impl Login {
    pub fn new(name: String, password: &str) -> Result<Self> {
        let salt = random()?;
        let mut hash = [0; 32];
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            NonZeroU32::new(600_000).unwrap(),
            &salt,
            password.as_bytes(),
            &mut hash,
        );
        Ok(Self { name, salt, hash })
    }
    pub fn accepts(&self, name: &str, password: &str) -> bool {
        let valid = pbkdf2::verify(
            pbkdf2::PBKDF2_HMAC_SHA256,
            NonZeroU32::new(600_000).unwrap(),
            &self.salt,
            password.as_bytes(),
            &self.hash,
        )
        .is_ok();
        valid && name == self.name
    }
}
#[derive(Default)]
pub(super) struct Access {
    sessions: HashMap<String, Instant>,
    attempts: VecDeque<Instant>,
}
impl Access {
    pub fn allow_attempt(&mut self) -> bool {
        let now = Instant::now();
        self.attempts
            .retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        if self.attempts.len() >= 8 {
            return false;
        }
        self.attempts.push_back(now);
        true
    }
    pub fn issue(&mut self) -> Result<String> {
        let token = random::<32>()?
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let now = Instant::now();
        self.sessions.retain(|_, expiry| *expiry > now);
        if self.sessions.len() >= 16 {
            if let Some(old) = self
                .sessions
                .iter()
                .min_by_key(|(_, t)| **t)
                .map(|(s, _)| s.clone())
            {
                self.sessions.remove(&old);
            }
        }
        self.sessions
            .insert(token.clone(), now + Duration::from_secs(8 * 3600));
        Ok(token)
    }
    pub fn valid(&self, token: &str) -> bool {
        self.sessions
            .get(token)
            .is_some_and(|e| *e > Instant::now())
    }
    pub fn revoke(&mut self, token: &str) {
        self.sessions.remove(token);
    }
}
