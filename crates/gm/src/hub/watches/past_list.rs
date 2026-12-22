//! Pull requests that GitHub's list of open ones leaves out: when to ask about them.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// When each pull request outside the open list was last asked about.
pub type Asked = HashMap<(String, u64), std::time::Instant>;

/// Pull requests asked about at once, in one request.
const ASK_AT_ONCE: usize = 40;

/// The pull requests of `ask` to ask GitHub about now. GitHub lists the 100 last updated: on a
/// repository with more open, the others look gone each time, so one nobody watches is asked about
/// every five minutes.
pub fn due(
    project: &str,
    ask: Vec<u64>,
    watched: &HashSet<u64>,
    asked: &mut Asked,
    now: std::time::Instant,
) -> Vec<u64> {
    let mut out: Vec<u64> = ask
        .into_iter()
        .filter(|n| {
            let every = Duration::from_secs(if watched.contains(n) { 30 } else { 300 });
            asked.get(&(project.to_string(), *n)).is_none_or(|at| now.duration_since(*at) >= every)
        })
        .collect();
    // The longest not asked about first, so that none is always left out.
    out.sort_by_key(|n| (!watched.contains(n), asked.get(&(project.to_string(), *n)).copied()));
    out.truncate(ASK_AT_ONCE);
    asked.extend(out.iter().map(|n| ((project.to_string(), *n), now)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pull_requests_past_the_list_are_asked_about_now_and_then() {
        let (t0, mut asked) = (std::time::Instant::now(), Asked::new());
        let watched = HashSet::from([3]);
        let all: Vec<u64> = (1..=50).collect();
        let mut ask = |s: u64| due("shop", all.clone(), &watched, &mut asked, t0 + Duration::from_secs(s));
        let first = ask(0);
        assert_eq!((first.len(), first[0]), (40, 3), "in one request, the watched one first");
        assert_eq!(ask(10).len(), 10, "then the ones left out");
        assert!(ask(20).is_empty());
        assert_eq!(ask(30), [3]);
        assert_eq!(ask(300).len(), 40);
    }
}
