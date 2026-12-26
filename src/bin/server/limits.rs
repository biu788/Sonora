use sonora::Id;
use std::{
    collections::{HashMap, hash_map::Entry},
    net::IpAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const FAIL_LIMIT: usize = 5;
const WINDOW: Duration = Duration::from_secs(5 * 60);
const BAN: Duration = Duration::from_secs(10 * 60);
const SWEEP: Duration = Duration::from_secs(30);
const MAX_ATTEMPTS: usize = 8192;
const MAX_ADDRESSES: usize = 4096;
const PER_IP_PENDING: usize = 8;

#[derive(Clone, Copy, Debug, Hash, Eq, PartialEq)]
pub(super) enum Scope {
    Server,
    Admin,
    Channel(Id),
}

#[derive(Debug, PartialEq)]
pub(super) enum Verdict {
    Allowed,
    Wrong(usize),
    Locked { seconds: u64, just_locked: bool },
    Busy,
}

#[derive(Default)]
struct Attempts {
    failures: Vec<Instant>,
    until: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Passwords {
    entries: HashMap<(IpAddr, Scope), Attempts>,
    last_sweep: Option<Instant>,
}
impl Passwords {
    pub(super) fn check(
        &mut self,
        ip: IpAddr,
        scope: Scope,
        expected: &str,
        supplied: &str,
        now: Instant,
    ) -> Verdict {
        if self
            .last_sweep
            .is_none_or(|t| now.duration_since(t) >= SWEEP)
        {
            self.entries.retain(|_, entry| {
                entry.until.is_some_and(|end| end > now)
                    || entry
                        .failures
                        .last()
                        .is_some_and(|t| now.duration_since(*t) < WINDOW)
            });
            self.last_sweep = Some(now);
        }
        let key = (ip.to_canonical(), scope);
        if let Some(end) = self.entries.get(&key).and_then(|e| e.until)
            && end > now
        {
            return Verdict::Locked {
                seconds: (end - now).as_millis().div_ceil(1000).max(1) as u64,
                just_locked: false,
            };
        }
        // Fail closed for untracked challenges when the table fills up.
        if self.entries.len() >= MAX_ATTEMPTS && !self.entries.contains_key(&key) {
            return Verdict::Busy;
        }
        if supplied == expected {
            self.entries.remove(&key);
            return Verdict::Allowed;
        }
        let entry = self.entries.entry(key).or_default();
        entry.failures.retain(|t| now.duration_since(*t) < WINDOW);
        entry.failures.push(now);
        if entry.failures.len() == FAIL_LIMIT {
            entry.failures.clear();
            entry.until = Some(now + BAN);
            return Verdict::Locked {
                seconds: BAN.as_secs(),
                just_locked: true,
            };
        }
        Verdict::Wrong(FAIL_LIMIT - entry.failures.len())
    }
}

// Continuous refill avoids allowing two full bursts across a clock boundary.
pub(super) struct Bucket {
    updated: Instant,
    tokens: f64,
    burst: f64,
    per_second: f64,
}
impl Bucket {
    pub(super) fn new(burst: u32, per_second: u32, now: Instant) -> Self {
        Self {
            updated: now,
            tokens: burst.into(),
            burst: burst.into(),
            per_second: per_second.into(),
        }
    }
    pub(super) fn take(&mut self, now: Instant) -> bool {
        self.tokens = (self.tokens
            + now.duration_since(self.updated).as_secs_f64() * self.per_second)
            .min(self.burst);
        self.updated = now;
        if self.tokens < 1. {
            return false;
        }
        self.tokens -= 1.;
        true
    }
}

struct Address {
    rate: Bucket,
    pending: Arc<Semaphore>,
}
pub(super) type Slots = (OwnedSemaphorePermit, OwnedSemaphorePermit);
pub(super) struct Admission {
    pub retries: Bucket,
    global: Bucket,
    pending: Arc<Semaphore>,
    addresses: HashMap<IpAddr, Address>,
    last_sweep: Instant,
}
impl Admission {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            retries: Bucket::new(256, 256, now),
            global: Bucket::new(64, 32, now),
            pending: Arc::new(Semaphore::new(32)),
            addresses: HashMap::new(),
            last_sweep: now,
        }
    }
    // Called only after QUIC validates the return path to this address.
    pub(super) fn admit(&mut self, ip: IpAddr, now: Instant) -> Option<Slots> {
        if now.duration_since(self.last_sweep) >= SWEEP {
            self.addresses.retain(|_, addr| {
                addr.pending.available_permits() < PER_IP_PENDING
                    || now.duration_since(addr.rate.updated) < Duration::from_secs(120)
            });
            self.last_sweep = now;
        }
        let ip = ip.to_canonical();
        let global = self.pending.clone().try_acquire_owned().ok()?;
        let full = self.addresses.len() >= MAX_ADDRESSES;
        let addr = match self.addresses.entry(ip) {
            Entry::Occupied(entry) => {
                let addr = entry.into_mut();
                if addr.pending.available_permits() == 0
                    || !addr.rate.take(now)
                    || !self.global.take(now)
                {
                    return None;
                }
                addr
            }
            Entry::Vacant(entry) => {
                if full || !self.global.take(now) {
                    return None;
                }
                let mut rate = Bucket::new(12, 1, now);
                rate.take(now);
                entry.insert(Address {
                    rate,
                    pending: Arc::new(Semaphore::new(PER_IP_PENDING)),
                })
            }
        };
        let local = addr.pending.clone().try_acquire_owned().ok()?;
        Some((global, local))
    }
}

pub(super) struct ControlLimit {
    commands: Bucket,
    chat: Bucket,
}
impl ControlLimit {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            commands: Bucket::new(20, 20, now),
            chat: Bucket::new(10, 5, now),
        }
    }
    pub(super) fn allow(&mut self, is_chat: bool, now: Instant) -> bool {
        self.commands.take(now) && (!is_chat || self.chat.take(now))
    }
}

#[derive(PartialEq, Debug)]
pub(super) enum AudioAction {
    Forward,
    Drop,
    Disconnect,
}
pub(super) struct AudioLimit {
    packets: Bucket,
    excess: Bucket,
}
impl AudioLimit {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            packets: Bucket::new(90, 90, now),
            excess: Bucket::new(30, 3, now),
        }
    }
    pub(super) fn check(&mut self, len: usize, now: Instant) -> AudioAction {
        // A four-byte room ID alone is a speaking indicator, not Opus.
        if (len == 4 || (9..=1008).contains(&len)) && self.packets.take(now) {
            AudioAction::Forward
        } else if self.excess.take(now) {
            AudioAction::Drop
        } else {
            AudioAction::Disconnect
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn ip(n: u8) -> IpAddr {
        IpAddr::from([192, 0, 2, n])
    }

    #[test]
    fn lock_is_scoped_and_does_not_extend_on_retry() {
        let mut passwords = Passwords::default();
        let now = Instant::now();
        let channel = Scope::Channel(1);
        for n in 1..5 {
            assert_eq!(
                passwords.check(ip(1), channel, "a", "b", now),
                Verdict::Wrong(5 - n)
            );
        }
        let mapped = IpAddr::V6(Ipv4Addr::new(192, 0, 2, 1).to_ipv6_mapped());
        assert_eq!(
            passwords.check(mapped, channel, "a", "b", now),
            Verdict::Locked {
                seconds: 600,
                just_locked: true
            }
        );
        for (source, scope) in [
            (ip(1), Scope::Admin),
            (ip(1), Scope::Server),
            (ip(1), Scope::Channel(2)),
            (ip(2), channel),
        ] {
            assert_eq!(
                passwords.check(source, scope, "a", "a", now),
                Verdict::Allowed
            );
        }
        let last = now + BAN - Duration::from_millis(10);
        assert_eq!(
            passwords.check(ip(1), channel, "a", "a", last),
            Verdict::Locked {
                seconds: 1,
                just_locked: false
            }
        );
        assert_eq!(
            passwords.check(ip(1), channel, "a", "a", now + BAN),
            Verdict::Allowed
        );
        assert!(passwords.entries.is_empty());
    }

    #[test]
    fn password_window_slides_and_success_clears_failures() {
        let mut passwords = Passwords::default();
        let now = Instant::now();
        let mut attempt = |t, s| passwords.check(ip(1), Scope::Server, "a", s, t);
        assert_eq!(attempt(now, "b"), Verdict::Wrong(4));
        assert_eq!(
            attempt(now + Duration::from_secs(20), "b"),
            Verdict::Wrong(3)
        );
        assert_eq!(attempt(now + WINDOW, "b"), Verdict::Wrong(3));
        assert_eq!(attempt(now + WINDOW, "a"), Verdict::Allowed);
        assert_eq!(attempt(now + WINDOW, "b"), Verdict::Wrong(4));
        assert_eq!(attempt(now + 2 * WINDOW, "b"), Verdict::Wrong(4));
    }

    #[test]
    fn connection_limits_refill_and_release_slots() {
        let now = Instant::now();
        let mut gate = Admission::new(now);
        let slots: Vec<_> = (0..8).map(|_| gate.admit(ip(1), now).unwrap()).collect();
        assert!(gate.admit(ip(1), now).is_none());
        assert!(gate.admit(ip(2), now).is_some());
        drop(slots);
        for _ in 0..4 {
            assert!(gate.admit(ip(1), now).is_some());
        }
        assert!(gate.admit(ip(1), now).is_none());
        assert!(gate.admit(ip(1), now + Duration::from_secs(1)).is_some());
        assert!(gate.admit(ip(3), now + Duration::from_secs(130)).is_some());
        assert_eq!(gate.addresses.len(), 1);
    }

    #[test]
    fn global_rate_applies_across_addresses() {
        let now = Instant::now();
        let mut gate = Admission::new(now);
        let slots: Vec<_> = (1..=32).map(|n| gate.admit(ip(n), now).unwrap()).collect();
        assert!(gate.admit(ip(33), now).is_none());
        drop(slots);
        for n in 33..=64 {
            assert!(gate.admit(ip(n), now).is_some());
        }
        assert!(gate.admit(ip(65), now).is_none());
        assert_eq!(gate.addresses.len(), 64);
        assert!(
            gate.admit(ip(65), now + Duration::from_millis(32))
                .is_some()
        );
    }

    #[test]
    fn chat_and_control_bursts_have_separate_limits() {
        let now = Instant::now();
        let mut control = ControlLimit::new(now);
        for _ in 0..10 {
            assert!(control.allow(true, now));
        }
        assert!(!control.allow(true, now));
        for _ in 0..9 {
            assert!(control.allow(false, now));
        }
        assert!(!control.allow(false, now));
        assert!(control.allow(true, now + Duration::from_millis(200)));
    }

    #[test]
    fn normal_audio_passes_and_excess_is_bounded() {
        let mut now = Instant::now();
        let mut audio = AudioLimit::new(now);
        for _ in 0..500 {
            assert_eq!(audio.check(500, now), AudioAction::Forward);
            now += Duration::from_millis(20);
        }
        assert_eq!(audio.check(8, now), AudioAction::Drop);
        assert_eq!(audio.check(1009, now), AudioAction::Drop);
        for _ in 0..90 {
            assert_eq!(audio.check(1008, now), AudioAction::Forward);
        }
        for _ in 0..28 {
            assert_eq!(audio.check(600, now), AudioAction::Drop);
        }
        assert_eq!(audio.check(600, now), AudioAction::Disconnect);
    }
}
