//! The kinds of context an agent is given, as a person reads them. A kind is the start of an
//! item's key: `docs` of `docs:src/loans.py`.

/// What an item's key says it is.
pub fn sort_of(key: &str) -> &str {
    key.split(':').next().unwrap_or(key)
}

const HINTS: &str = "context.hints: off";
const RULES: &str = "context.agent_rules: false";
const MESSAGES: &str = "context.messages: off";
const SIMILAR: &str = "context.similar: false";

/// (kind, what it is, the setting in gittem.toml that turns it off). A kind without a
/// setting can't be turned off.
const SORTS: &[(&str, &str, Option<&str>)] = &[
    ("agent-rules", "The repository's agent rules for a file", Some(RULES)),
    ("base-moved", "The base changed the same lines", None),
    ("base-red", "Tests that fail on the base branch", None),
    ("behind", "The branch is behind its base", None),
    ("breaks", "What merging would break", None),
    ("changelog", "A missing changelog entry", None),
    ("checks", "Enforced rules the change breaks", None),
    ("ci-flaky", "Tests that are flaky in CI", None),
    ("cochange", "Files that usually change together", None),
    ("dependents", "Who uses a file", None),
    ("docbreaks", "Doc references the change broke", None),
    ("docs", "Docs that name a file", None),
    ("dropped", "What the prompt asked for and the change lacks", None),
    ("elsewhere", "Removed code that other work still uses", None),
    ("explore", "Files that match a prompt's words", Some(HINTS)),
    ("failed", "Help with a command that failed", None),
    ("failures", "Whose fault failing tests are", None),
    ("failures-unknown", "Failing tests nothing is known about", None),
    ("file", "Files a prompt names", Some(HINTS)),
    ("flaky", "Tests that are flaky here", None),
    ("flaky-passed", "Flaky tests that passed again", None),
    ("generated", "Generated files", None),
    ("hooks", "Commit hooks that don't run", None),
    ("inbox", "Teammates' messages", Some(MESSAGES)),
    ("inflight", "Other work on the same files", None),
    ("last-run", "The result of the last test run", None),
    ("left", "What a session leaves running", None),
    ("lesson-offer", "Offers to write a lesson down", None),
    ("migration", "Migrations that will collide", None),
    ("msg", "Messages about a file", Some(MESSAGES)),
    ("name", "Names defined in several places", Some(HINTS)),
    ("note", "Notes on the code", None),
    ("note-state", "Notes whose code changed", None),
    ("notes-moved", "Notes to look at again", None),
    ("notes-here", "How many notes the code has", None),
    ("on-it", "Who is on an issue already", Some(SIMILAR)),
    ("overlap", "Other work on the branch's files", None),
    ("owed", "Checks still to run", None),
    ("owners", "Who usually changes a file", None),
    ("pr", "The branch's pull request and its CI", None),
    ("problems", "New type and lint errors", None),
    ("revert", "Changes that were reverted", None),
    ("rules", "Enforced rules for a file", None),
    ("similar", "Issues and pull requests like yours", Some(SIMILAR)),
    ("still-failing", "Commands that still fail", None),
    ("sym", "Symbols a prompt or a search names", Some(HINTS)),
    ("teammates", "Teammates' work on a file", None),
    ("tests", "Tests that use what changed", None),
    ("told", "What a session was told before", None),
    ("twin", "The same code written twice", None),
    ("untested", "Edits no test ran for", None),
    ("users", "Who uses the code being edited", None),
    ("where", "Where the agent works", None),
];

/// What a kind is called, and the setting that turns it off. One this list lacks is called by its
/// own name.
pub fn about(sort: &str) -> (&str, Option<&'static str>) {
    match SORTS.iter().find(|(s, _, _)| *s == sort) {
        Some((_, label, setting)) => (label, *setting),
        None => (sort, None),
    }
}

/// Whether an item only helps to find one's way. Said to be irrelevant, one of these stays away
/// from the session whatever it says next. Everything else can warn of something, so it is held
/// back only while it says the same: a new failure or conflict is told.
pub fn only_helps(key: &str) -> bool {
    matches!(
        sort_of(key),
        "cochange" | "dependents" | "docs" | "explore" | "file" | "name" | "owners" | "sym" | "users" | "where"
    )
}
