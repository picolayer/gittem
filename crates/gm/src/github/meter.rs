//! What GitHub allows and what gittem has used: each account's hourly limits as GitHub's answers
//! give them, the pace that stays under its per-minute limit, and how long to wait once it refuses.
//!
//! The headers on an answer are GitHub's own account of the limit; `GET /rate_limit` can disagree
//! with them, so it isn't asked.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Mutex, MutexGuard};

use serde::Serialize;

/// GitHub's per-minute limits, in points: a read is one, a write five.
const REST_PER_MINUTE: u32 = 900;
const GRAPHQL_PER_MINUTE: u32 = 2000;
/// Left unused of a minute's points: other tools use the account too.
const MARGIN: u32 = 60;
/// Left for reads someone waits for, past what background reads may use.
const FOR_WAITING: u32 = 60;
/// The minute, with room for clocks that disagree.
const WINDOW_MS: u64 = 62_000;
/// The first wait after a refusal that doesn't say how long; doubled each time, up to the last.
const FIRST_WAIT_MS: u64 = 60_000;
const LONGEST_WAIT_MS: u64 = 15 * 60_000;

/// Whose limit a request counts against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// The person's own sign-in, which their `gh` and other tools use too.
    Person,
    /// A GitHub App's installation, which has a limit of its own.
    App,
}

impl Kind {
    /// The part of an hour's limit background reads leave alone, as a divisor.
    fn reserve(self) -> u64 {
        match self {
            Kind::Person => 5,
            Kind::App => 20,
        }
    }
}

/// How much a read can wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// A page, a command or an agent waits for it.
    Now,
    /// One of hundreds that make up a report: it leaves part of the limit for everything else.
    Bulk,
}

/// An hourly limit as GitHub last gave it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Limit {
    pub limit: u64,
    pub used: u64,
    pub remaining: u64,
    /// When it starts over, in ms since the epoch.
    pub resets_at: u64,
}

/// What an answer's headers and message say of the limits.
#[derive(Debug, Default)]
pub struct Said {
    pub status: u16,
    /// Which limit it counts against (`core`, `graphql`).
    pub resource: Option<String>,
    pub limit: Option<Limit>,
    pub retry_after_s: Option<u64>,
    /// The error, when it is one.
    pub message: Option<String>,
}

impl Said {
    /// GitHub refused for the number of requests, and not for access.
    fn refused(&self) -> bool {
        let limited = self.message.as_deref().is_some_and(|m| m.to_lowercase().contains("rate limit"));
        match self.status {
            429 => true,
            403 => limited || self.retry_after_s.is_some(),
            // GraphQL says it in a 200.
            200 => limited,
            _ => false,
        }
    }

    fn secondary(&self) -> bool {
        self.message.as_deref().is_some_and(|m| m.to_lowercase().contains("secondary rate limit"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go {
    Now,
    /// Send it in this many ms.
    In(u64),
    /// Not before this time.
    Not(Stop),
}

/// Why a request isn't sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// GitHub refused, or its limit is used up: until then.
    Refused(u64),
    /// What is left of the limit is kept for reads someone waits for: until then.
    Kept { left: u64, until: u64 },
}

#[derive(Debug, Default)]
struct Account {
    label: String,
    kind: Option<Kind>,
    limits: BTreeMap<String, Limit>,
    /// Limits not to be used until a time, by name; `*` is all of them.
    stopped: BTreeMap<String, u64>,
    /// Refusals in a row that didn't say how long to wait.
    strikes: u32,
    /// The last minute's requests: when, and their points. One queue per API.
    minute: [VecDeque<(u64, u32)>; 2],
    sent: u64,
    unchanged: u64,
    kept: u64,
    refused: u64,
    by: BTreeMap<&'static str, u64>,
}

/// An account's use, for people and agents.
#[derive(Debug, Clone, Serialize)]
pub struct Usage {
    pub id: String,
    pub label: String,
    pub kind: Kind,
    pub limits: BTreeMap<String, Limit>,
    /// GitHub refused: nothing is sent until then (ms since the epoch).
    pub waiting_until: Option<u64>,
    /// Which limit is waited for (`core`, `graphql`), or `*` for all of GitHub.
    pub waiting_for: Option<String>,
    /// Requests sent since the hub started.
    pub requests: u64,
    /// Of those, answered "not changed", which GitHub doesn't count.
    pub unchanged: u64,
    /// Answered from what was read before, with no request.
    pub from_cache: u64,
    /// Refused for the number of requests.
    pub refused: u64,
    /// Requests by what they were for, most first.
    pub by: Vec<(&'static str, u64)>,
}

#[derive(Debug, Default)]
pub struct Meter(Mutex<BTreeMap<String, Account>>);

const ALL: &str = "*";

impl Meter {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Account>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The account is known by this name; `id` names it in every other call.
    pub fn name(&self, id: &str, label: &str, kind: Kind) {
        let mut g = self.lock();
        let a = g.entry(id.to_string()).or_default();
        if a.label != label {
            a.label = label.to_string();
        }
        a.kind = Some(kind);
    }

    /// Whether a request that costs `points` can go now. When it can, it counts as sent.
    pub fn ask(&self, id: &str, resource: &str, need: Need, points: u32, what: &'static str, now: u64) -> Go {
        let mut g = self.lock();
        let a = g.entry(id.to_string()).or_default();
        a.stopped.retain(|_, until| *until > now);
        if let Some(until) = a.stopped.get(ALL).max(a.stopped.get(resource)) {
            return Go::Not(Stop::Refused(*until));
        }
        if let Some(l) = a.limits.get(resource).filter(|l| l.resets_at > now) {
            if l.remaining == 0 {
                return Go::Not(Stop::Refused(l.resets_at));
            }
            if need == Need::Bulk && l.remaining <= l.limit / a.kind.unwrap_or(Kind::Person).reserve() {
                return Go::Not(Stop::Kept { left: l.remaining, until: l.resets_at });
            }
        }
        let graphql = resource == "graphql";
        let most = if graphql { GRAPHQL_PER_MINUTE } else { REST_PER_MINUTE }
            - MARGIN
            - if need == Need::Bulk { FOR_WAITING } else { 0 };
        let minute = &mut a.minute[usize::from(graphql)];
        while minute.front().is_some_and(|(at, _)| at + WINDOW_MS <= now) {
            minute.pop_front();
        }
        let used: u32 = minute.iter().map(|(_, p)| p).sum();
        if used + points > most {
            // When enough of the minute's points are a minute old.
            let mut over = used + points - most;
            for (at, p) in minute.iter() {
                over = over.saturating_sub(*p);
                if over == 0 {
                    return Go::In((at + WINDOW_MS).saturating_sub(now).max(1));
                }
            }
        }
        minute.push_back((now, points));
        a.sent += 1;
        *a.by.entry(what).or_default() += 1;
        Go::Now
    }

    /// Learn from an answer. When GitHub refused for the number of requests: the time to wait for,
    /// and whether that is news (requests sent together are refused together).
    pub fn learn(&self, id: &str, resource: &str, said: &Said, now: u64) -> Option<(u64, bool)> {
        let mut g = self.lock();
        let a = g.entry(id.to_string()).or_default();
        let resource = said.resource.as_deref().unwrap_or(resource);
        if let Some(new) = &said.limit {
            match a.limits.get_mut(resource) {
                // Answers to requests sent together arrive in any order: the lowest is the latest.
                Some(old) if old.resets_at.abs_diff(new.resets_at) < 5_000 => {
                    old.limit = new.limit;
                    old.used = old.used.max(new.used);
                    old.remaining = old.remaining.min(new.remaining);
                }
                Some(old) if old.resets_at > new.resets_at && old.resets_at > now => {}
                _ => {
                    a.limits.insert(resource.to_string(), new.clone());
                }
            }
        }
        if said.status == 304 {
            a.unchanged += 1;
        }
        if !said.refused() {
            if said.status < 400 {
                a.strikes = 0;
            }
            return None;
        }
        a.refused += 1;
        let used_up = said.limit.as_ref().filter(|l| l.remaining == 0 && l.resets_at > now && !said.secondary());
        let (on, until) = match (said.retry_after_s, used_up) {
            (Some(s), _) => (ALL, now + s.max(1) * 1000),
            (None, Some(l)) => (resource, l.resets_at),
            (None, None) => {
                if let Some(until) = a.stopped.get(ALL).filter(|t| **t > now) {
                    return Some((*until, false));
                }
                let wait = (FIRST_WAIT_MS << a.strikes.min(4)).min(LONGEST_WAIT_MS);
                a.strikes += 1;
                (ALL, now + wait)
            }
        };
        let e = a.stopped.entry(on.to_string()).or_default();
        let news = *e <= now;
        *e = (*e).max(until);
        Some((*e, news))
    }

    /// An answer came from what was read before.
    pub fn reused(&self, id: &str) {
        self.lock().entry(id.to_string()).or_default().kept += 1;
    }

    pub fn usage(&self, now: u64) -> Vec<Usage> {
        self.lock()
            .iter()
            .filter_map(|(id, a)| {
                let mut by: Vec<(&'static str, u64)> = a.by.iter().map(|(k, v)| (*k, *v)).collect();
                by.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
                let waiting = a.stopped.iter().filter(|(_, t)| **t > now).max_by_key(|(_, t)| **t);
                Some(Usage {
                    id: id.clone(),
                    label: a.label.clone(),
                    kind: a.kind?,
                    limits: a
                        .limits
                        .iter()
                        .filter(|(_, l)| l.resets_at > now)
                        .map(|(k, l)| (k.clone(), l.clone()))
                        .collect(),
                    waiting_until: waiting.map(|(_, t)| *t),
                    waiting_for: waiting.map(|(k, _)| k.clone()),
                    requests: a.sent,
                    unchanged: a.unchanged,
                    from_cache: a.kept,
                    refused: a.refused,
                    by,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3_600_000;

    fn limit(remaining: u64, resets_at: u64) -> Option<Limit> {
        Some(Limit { limit: 5000, used: 5000 - remaining, remaining, resets_at })
    }

    fn ask(m: &Meter, need: Need, now: u64) -> Go {
        m.ask("me", "core", need, 1, "test", now)
    }

    #[test]
    fn a_used_up_limit_waits_for_its_reset() {
        let m = Meter::default();
        m.name("me", "your GitHub sign-in", Kind::Person);
        assert_eq!(ask(&m, Need::Now, 1000), Go::Now);
        let said = Said {
            status: 403,
            limit: limit(0, HOUR),
            message: Some("API rate limit exceeded for user ID 1.".into()),
            ..Default::default()
        };
        assert_eq!(m.learn("me", "core", &said, 1000), Some((HOUR, true)));
        assert_eq!(ask(&m, Need::Now, 2000), Go::Not(Stop::Refused(HOUR)));
        assert_eq!(m.ask("me", "graphql", Need::Now, 1, "test", 2000), Go::Now, "a limit of its own");
        assert_eq!(ask(&m, Need::Now, HOUR + 1), Go::Now);
        assert_eq!(m.usage(2000)[0].refused, 1);
    }

    #[test]
    fn a_refusal_with_requests_left_waits_longer_each_time() {
        // Seen on GitHub: refused, while its own count said none were used.
        let m = Meter::default();
        let said = Said {
            status: 403,
            limit: limit(5000, HOUR),
            message: Some("You have exceeded a secondary rate limit.".into()),
            ..Default::default()
        };
        assert_eq!(m.learn("me", "core", &said, 0), Some((60_000, true)));
        assert_eq!(m.learn("me", "core", &said, 5), Some((60_000, false)), "refused together: one wait");
        assert_eq!(m.ask("me", "graphql", Need::Now, 1, "test", 1), Go::Not(Stop::Refused(60_000)), "all of GitHub");
        assert_eq!(m.learn("me", "core", &said, 60_000), Some((180_000, true)));
        assert_eq!(m.learn("me", "core", &Said { status: 200, ..Default::default() }, 180_000), None);
        assert_eq!(m.learn("me", "core", &said, 200_000), Some((260_000, true)), "an answer starts the waits over");
        let after = Said { retry_after_s: Some(7), ..said };
        assert_eq!(m.learn("me", "core", &after, 300_000), Some((307_000, true)), "GitHub said how long");
    }

    #[test]
    fn no_access_is_not_a_limit() {
        let m = Meter::default();
        let said = Said {
            status: 403,
            limit: limit(4000, HOUR),
            message: Some("Resource not accessible by integration".into()),
            ..Default::default()
        };
        assert_eq!(m.learn("me", "core", &said, 0), None);
        assert_eq!(ask(&m, Need::Now, 1), Go::Now);
    }

    #[test]
    fn bulk_reads_leave_part_of_the_limit() {
        let m = Meter::default();
        m.name("me", "you", Kind::Person);
        m.learn("me", "core", &Said { status: 200, limit: limit(1000, HOUR), ..Default::default() }, 0);
        assert_eq!(ask(&m, Need::Bulk, 1), Go::Not(Stop::Kept { left: 1000, until: HOUR }));
        assert_eq!(ask(&m, Need::Now, 1), Go::Now);
        m.name("app", "an app", Kind::App);
        m.learn("app", "core", &Said { status: 200, limit: limit(1000, HOUR), ..Default::default() }, 0);
        assert_eq!(m.ask("app", "core", Need::Bulk, 1, "test", 1), Go::Now, "nobody else uses an app's");
    }

    #[test]
    fn a_minute_is_paced() {
        let m = Meter::default();
        for _ in 0..780 {
            assert_eq!(ask(&m, Need::Bulk, 10), Go::Now);
        }
        assert_eq!(ask(&m, Need::Bulk, 1010), Go::In(WINDOW_MS - 1000));
        assert_eq!(ask(&m, Need::Now, 1010), Go::Now, "room for a read someone waits for");
        assert_eq!(ask(&m, Need::Bulk, 10 + WINDOW_MS), Go::Now);
    }

    #[test]
    fn answers_out_of_order_keep_the_lowest() {
        let m = Meter::default();
        m.name("me", "you", Kind::Person);
        for left in [90, 88, 89] {
            m.learn("me", "core", &Said { status: 200, limit: limit(left, HOUR), ..Default::default() }, 0);
        }
        assert_eq!(m.usage(1)[0].limits["core"].remaining, 88);
        m.learn("me", "core", &Said { status: 200, limit: limit(4999, 2 * HOUR), ..Default::default() }, HOUR + 1);
        assert_eq!(m.usage(HOUR + 2)[0].limits["core"].remaining, 4999, "a new hour");
    }
}
