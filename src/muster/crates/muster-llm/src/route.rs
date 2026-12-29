//! Ordered per-host selection. Secrets and network addresses never enter the plan.
use crate::wire::Protocol;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Skip {
    External,
    Protocol,
    Tools,
    Images,
    Pinned,
    Cooling,
}
#[derive(Clone, Copy, Debug)]
pub struct Needs {
    pub wire: Protocol,
    pub tools: bool,
    pub images: bool,
    pub allow_external: bool,
    /// An in-progress tool chain or opaque provider-owned state.
    pub pinned: Option<usize>,
}
#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    pub wire: Protocol,
    pub external: bool,
    pub tools: bool,
    pub images: bool,
}

impl Needs {
    pub fn eligible(&self, index: usize, c: Candidate) -> Result<(), Skip> {
        if c.external && !self.allow_external {
            return Err(Skip::External);
        }
        if self.pinned.is_some_and(|n| n != index) {
            return Err(Skip::Pinned);
        }
        if c.wire != self.wire && c.wire != Protocol::Chat {
            return Err(Skip::Protocol);
        }
        if self.tools && !c.tools {
            return Err(Skip::Tools);
        }
        if self.images && !c.images {
            return Err(Skip::Images);
        }
        Ok(())
    }
}

#[derive(Hash, PartialEq, Eq, Clone, Debug)]
pub struct Target {
    pub provider: String,
    pub model: String,
    pub wire: Protocol,
}
#[derive(Default)]
struct Health {
    failures: u8,
    until: Option<Instant>,
    probing: bool,
    generation: u64,
}

#[derive(Clone, Default)]
pub struct Breakers(Arc<Mutex<HashMap<Target, Health>>>);

/// A single half-open probe. Dropping an unfinished request (including
/// cancellation and policy errors) releases the slot without penalizing it.
pub struct Permit {
    breakers: Breakers,
    target: Target,
    generation: u64,
    probe: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Transient,
    RateLimit(Option<Duration>),
}

impl Breakers {
    pub fn cooling(&self, target: &Target, now: Instant) -> bool {
        self.0
            .lock()
            .unwrap()
            .get(target)
            .is_some_and(|s| s.probing || s.until.is_some_and(|until| until > now))
    }
    pub fn attempt(&self, target: Target, now: Instant) -> Result<Permit, Skip> {
        let mut table = self.0.lock().unwrap();
        let h = table.entry(target.clone()).or_default();
        if h.probing || h.until.is_some_and(|t| t > now) {
            return Err(Skip::Cooling);
        }
        h.probing = h.until.is_some();
        Ok(Permit {
            breakers: self.clone(),
            target,
            generation: h.generation,
            probe: h.probing,
        })
    }
}
impl Permit {
    pub fn finish(mut self, outcome: Outcome, now: Instant) {
        let mut table = self.breakers.0.lock().unwrap();
        let h = table
            .get_mut(&self.target)
            .expect("attempt has a health entry");
        if h.generation != self.generation {
            return;
        }
        h.probing = false;
        self.probe = false;
        let delay = match outcome {
            Outcome::Success => {
                h.failures = 0;
                if h.until.take().is_some() {
                    h.generation = h.generation.wrapping_add(1);
                }
                return;
            }
            Outcome::Transient => {
                h.failures = h.failures.saturating_add(1);
                if h.failures < 3 && h.until.is_none() {
                    return;
                }
                Duration::from_secs(60)
            }
            Outcome::RateLimit(wait) => wait
                .unwrap_or(Duration::from_secs(30))
                .min(Duration::from_secs(86400)),
        };
        h.until = Some(now + delay);
        h.generation = h.generation.wrapping_add(1);
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        if self.probe {
            let mut table = self.breakers.0.lock().unwrap();
            if let Some(h) = table.get_mut(&self.target)
                && h.generation == self.generation
            {
                h.probing = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope_and_tool_pins_precede_compatibility() {
        let mut n = Needs {
            wire: Protocol::Responses,
            tools: true,
            images: false,
            allow_external: false,
            pinned: Some(0),
        };
        let mut c = Candidate {
            wire: Protocol::Chat,
            external: true,
            tools: true,
            images: false,
        };
        assert_eq!(n.eligible(0, c), Err(Skip::External));
        n.allow_external = true;
        assert_eq!(n.eligible(1, c), Err(Skip::Pinned));
        assert_eq!(n.eligible(0, c), Ok(()));
        c.tools = false;
        assert_eq!(n.eligible(0, c), Err(Skip::Tools));
        c.wire = Protocol::Messages;
        assert_eq!(n.eligible(0, c), Err(Skip::Protocol));
    }
    #[test]
    fn one_probe_and_no_late_reopening() {
        let b = Breakers::default();
        let target = Target {
            provider: "fixture".into(),
            model: "one".into(),
            wire: Protocol::Chat,
        };
        let t = Instant::now();
        let late = b.attempt(target.clone(), t).unwrap();
        for _ in 0..3 {
            b.attempt(target.clone(), t)
                .unwrap()
                .finish(Outcome::Transient, t);
        }
        late.finish(Outcome::Success, t);
        assert!(b.cooling(&target, t));
        let later = t + Duration::from_secs(60);
        let probe = b.attempt(target.clone(), later).unwrap();
        assert!(b.attempt(target.clone(), later).is_err());
        drop(probe);
        b.attempt(target.clone(), later)
            .unwrap()
            .finish(Outcome::Success, later);
        assert!(!b.cooling(&target, later));
        b.attempt(target.clone(), later)
            .unwrap()
            .finish(Outcome::RateLimit(Some(Duration::from_secs(4))), later);
        assert!(b.cooling(&target, later + Duration::from_secs(3)));
        assert!(!b.cooling(&target, later + Duration::from_secs(4)));
    }
}
