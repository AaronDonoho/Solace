//! The usage summary (D-266 point 10): the usage record of every workspace on
//! this computer, as plain text a person can read, copy and send. It names only
//! what Solace itself names, and models.

use crate::board::run_log::SERVER_RESTARTED;
use crate::decisions::{days_ago, today};
use crate::failure::Failure;
use crate::usage::{PAGES, action_names, each_entry};
use crate::versions::semver;
use serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

mod figures;
#[cfg(test)]
#[path = "usage_summary_tests.rs"]
mod tests;
use figures::{Figures, median};

/// What the page says while the record is empty.
const NOTHING: &str = "Nothing recorded yet. Use Solace for a while, then come back.";

/// What the page says when only the choice leaves nothing to show.
const NO_MATCH: &str = "Nothing recorded for this choice. Choose a longer period or an earlier version.";

/// The periods that end today, by name, and their days; `all` is everything recorded.
const PERIODS: [(&str, i64); 2] = [("30", 30), ("90", 90)];

/// Run kinds as the record and the summary name them, in the summary's order.
pub(crate) const RUN_KINDS: [(&str, &str); 9] = [
    ("work", "Work"),
    ("review", "Review"),
    ("investigate", "Investigation"),
    ("discuss", "Discussion"),
    ("strategy", "Strategy"),
    ("design", "Design"),
    ("system_review", "System review"),
    ("notes", "Release notes"),
    ("other", "Other"),
];

/// Whom a message is to, as the record and the summary name it.
pub(crate) const CONVERSATIONS: [(&str, &str); 5] = [
    ("task", "task"),
    ("discuss", "discussion"),
    ("strategy", "strategy conversation"),
    ("design", "design conversation"),
    ("notes", "release notes conversation"),
];

/// The sign that also names the action it shows in.
pub(crate) const REFUSED_REPEATEDLY: &str = "action refused repeatedly";

/// The signs of being stuck, as the record and the summary name them.
pub(crate) const SIGNS: [(&str, &str); 4] = [
    (REFUSED_REPEATEDLY, "Same action refused three times in a row"),
    ("run repeated after it failed or was stopped", "Run started again after it failed or was stopped"),
    ("task sent back after several reviews", "Task sent back after several reviews"),
    ("question unanswered for a day", "Question unanswered for a day"),
];

type Counts = BTreeMap<String, u64>;

/// A Solace version in its order as a number, then as it is written.
type Version = ([u64; 3], String);

/// The part of the record a person chose to see.
struct Choice {
    /// The first day included; empty for everything recorded.
    first: String,
    last: String,
    /// The oldest Solace version included; none for all.
    since: Option<String>,
}

impl Choice {
    /// The choice a request's `period` and `since` name: 30 days of every version when they name none.
    fn named(url: &str) -> Result<Choice, Failure> {
        let query = url.split_once('?').map_or("", |(_, query)| query);
        let value = |key: &str| {
            let found = query.split('&').filter_map(|pair| pair.split_once('=')).find(|(name, _)| *name == key);
            found.map(|(_, value)| crate::view::percent_decode(value)).filter(|value| !value.is_empty())
        };
        let period = value("period").unwrap_or_else(|| "30".into());
        let first = match PERIODS.iter().find(|(name, _)| *name == period) {
            Some((_, days)) => days_ago(days - 1),
            None if period == "all" => String::new(),
            None => return Err(Failure("E7001 period must be 30, 90 or all".into(), 1)),
        };
        let since = value("since");
        if since.as_deref().is_some_and(|version| semver(version).is_none()) {
            return Err(Failure("E7001 since must be a version, such as 0.2.12".into(), 1));
        }
        Ok(Choice { first, last: today(), since })
    }

    fn includes(&self, day: &str, version: &str) -> bool {
        (self.first.as_str()..=self.last.as_str()).contains(&day)
            && self.since.as_deref().is_none_or(|since| semver(version) >= semver(since))
    }
}

/// How the runs of one kind went.
#[derive(Default)]
struct Runs {
    count: usize,
    failed: u64,
    stopped: u64,
    restarted: u64,
    repeated: u64,
}

/// What the chosen part of the record adds up to.
#[derive(Default)]
struct Use {
    versions: BTreeSet<Version>,
    workspaces: BTreeSet<String>,
    pages: Counts,
    actions: Counts,
    refused: Counts,
    /// How the runs of each kind went, by the kind's place in `RUN_KINDS`.
    runs: BTreeMap<usize, Runs>,
    /// How many messages had each number, by the conversation's place in
    /// `CONVERSATIONS`, or past its end for any other.
    messages: BTreeMap<usize, BTreeMap<u64, usize>>,
    questions: u64,
    answers: Counts,
    signs: Counts,
    refused_repeatedly: BTreeSet<String>,
    run_tokens: Figures,
    task_tokens: Figures,
}

impl Use {
    fn add(&mut self, entry: &Value, version: Version, since: Option<&str>) {
        let word = |key: &str| entry[key].as_str().unwrap_or("").to_string();
        let count = |counts: &mut Counts, key: &str| *counts.entry(word(key)).or_default() += 1;
        match entry["event"].as_str().unwrap_or("") {
            "page" => count(&mut self.pages, "page"),
            "action" => count(&mut self.actions, "action"),
            "refused" => count(&mut self.refused, "action"),
            "run" => self.add_run(entry, &version),
            "task" => self.task_tokens.add_task(entry, since),
            "message" => {
                let to = CONVERSATIONS.iter().position(|(to, _)| entry["to"] == *to).unwrap_or(CONVERSATIONS.len());
                *self.messages.entry(to).or_default().entry(entry["number"].as_u64().unwrap_or(0)).or_default() += 1;
            }
            "question" if entry["about"] == "question" => self.questions += 1,
            "answer" if entry["about"] == "question" => count(&mut self.answers, "by"),
            "stuck" => {
                count(&mut self.signs, "sign");
                if entry["sign"] == REFUSED_REPEATEDLY {
                    self.refused_repeatedly.insert(word("action"));
                }
            }
            _ => {}
        }
        self.workspaces.extend(entry["workspace"].as_str().map(String::from));
        self.versions.insert(version);
    }

    fn add_run(&mut self, run: &Value, version: &Version) {
        let kind = RUN_KINDS.iter().position(|(kind, _)| run["kind"] == *kind).unwrap_or(RUN_KINDS.len() - 1);
        let runs = self.runs.entry(kind).or_default();
        runs.count += 1;
        runs.repeated += u64::from(run["repeated"] == true);
        match run["outcome"].as_str() {
            Some("failed") => runs.failed += 1,
            Some("stopped") => runs.stopped += 1,
            Some(SERVER_RESTARTED) => runs.restarted += 1,
            _ => {}
        }
        self.run_tokens.add_run(run, (kind, RUN_KINDS[kind].1), version);
    }
}

/// `GET /usage-summary`: the summary of what the request chooses, or a notice
/// when there is nothing to sum up, and the versions recorded, newest first.
pub(crate) fn api(url: &str) -> Result<Value, Failure> {
    reply(&Choice::named(url)?, &system())
}

fn reply(choice: &Choice, system: &str) -> Result<Value, Failure> {
    let mut chosen = Use::default();
    let mut versions = BTreeSet::new();
    let mut began: Option<String> = None;
    each_entry(|entry| {
        let (Some(day), Some(version)) = (entry["day"].as_str(), entry["version"].as_str()) else { return };
        let Some(order) = semver(version) else { return };
        let version = (order, version.to_string());
        if began.as_deref().is_none_or(|first| day < first) {
            began = Some(day.to_string());
        }
        versions.insert(version.clone());
        if choice.includes(day, &version.1) {
            chosen.add(entry, version, choice.since.as_deref());
        }
    })?;
    let (text, notice) = match began {
        None => (None, Some(NOTHING)),
        Some(_) if chosen.versions.is_empty() => (None, Some(NO_MATCH)),
        Some(began) => (Some(text(&chosen, choice, &began, system)), None),
    };
    let versions: Vec<&String> = versions.iter().rev().map(|(_, version)| version).collect();
    Ok(json!({"text": text, "notice": notice, "versions": versions}))
}

fn text(used: &Use, choice: &Choice, began: &str, system: &str) -> String {
    let pages: Vec<String> = PAGES.iter().map(|(_, name)| name.to_string()).collect();
    let mut talk: Vec<String> = used.messages.iter().map(|(to, numbers)| messages_line(*to, numbers)).collect();
    talk.extend(questions_line(used));
    [
        heading(used, choice, began, system),
        section("PAGES", parts(&pages, &used.pages, &Counts::new(), page_title)),
        section("ACTIONS", parts(&action_names(), &used.actions, &used.refused, |name| name.replace('_', " "))),
        section("RUNS", used.runs.iter().map(|(kind, runs)| runs_line(RUN_KINDS[*kind].1, runs)).collect()),
        section("TALKING TO AGENTS", talk),
        section("SIGNS OF BEING STUCK", stuck_lines(used)),
        section("TOKENS, TYPICAL RUN", used.run_tokens.run_lines()),
        section("TOKENS, COMPLETED TASKS", used.task_tokens.task_lines()),
        "\"Typical\" is the median: half were higher, half lower.".to_string(),
    ]
    .join("\n\n")
}

fn section(title: &str, lines: Vec<String>) -> String {
    let body = if lines.is_empty() { "None recorded.".to_string() } else { lines.join("\n") };
    format!("{title}\n{body}")
}

fn heading(used: &Use, choice: &Choice, began: &str, system: &str) -> String {
    let first = if choice.first.is_empty() { began } else { &choice.first };
    let running = env!("CARGO_PKG_VERSION");
    let workspaces = match used.workspaces.len() {
        0 => String::new(),
        n => format!(", {}", crate::count(n, "workspace")),
    };
    let name = |version: Option<&Version>| version.map_or("", |(_, name)| name).to_string();
    let (oldest, newest) = (name(used.versions.first()), name(used.versions.last()));
    let covered = if oldest == newest { oldest } else { format!("{oldest} to {newest}") };
    let limit = choice.since.as_ref().map_or("all versions".to_string(), |since| format!("since {since}"));
    [
        "Solace usage summary".to_string(),
        format!("Period: {} (recording began {})", period(first, &choice.last), long_date(began)),
        format!("Solace {running}, {system}{workspaces}"),
        format!("Versions covered: {covered} ({limit})"),
    ]
    .join("\n")
}

/// `2026-11-23` to `2026-12-22` as `23 November to 22 December 2026`.
fn period(first: &str, last: &str) -> String {
    if first == last {
        return long_date(last);
    }
    let start = long_date(first);
    let start = if first.get(..4) == last.get(..4) { start.rsplit_once(' ').map_or("", |(day, _)| day) } else { &start };
    format!("{start} to {}", long_date(last))
}

/// `2026-12-22` as `22 December 2026`.
pub(crate) fn long_date(day: &str) -> String {
    const MONTHS: [&str; 12] =
        ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let mut numbers = day.splitn(3, '-').map(|part| part.parse::<usize>().unwrap_or(0));
    let mut next = || numbers.next().unwrap_or(0);
    let (year, month, date) = (next(), next(), next());
    format!("{date} {} {year}", MONTHS.get(month.wrapping_sub(1)).unwrap_or(&""))
}

/// A page's name as the menu bar writes it.
fn page_title(name: &str) -> String {
    let words = name.split(' ').map(|word| {
        let (first, rest) = word.split_at(word.len().min(1));
        format!("{}{rest}", first.to_ascii_uppercase())
    });
    words.collect::<Vec<_>>().join(" ")
}

/// Which of `names` were used, the most used first, which were only refused,
/// and which weren't used. A name not in `names` is counted, never shown.
fn parts(names: &[String], used: &Counts, refused: &Counts, show: impl Fn(&str) -> String) -> Vec<String> {
    let mut counted: Vec<(String, u64)> = names.iter().filter_map(|name| Some((show(name), *used.get(name)?))).collect();
    counted.sort_by_key(|(_, times)| Reverse(*times));
    let other: u64 = used.iter().filter(|(name, _)| !names.contains(name)).map(|(_, times)| times).sum();
    if other > 0 {
        counted.push(("other".into(), other));
    }
    let counted: Vec<String> = counted.iter().map(|(name, times)| format!("{name} {times}")).collect();
    let (only_refused, unused): (Vec<&String>, Vec<&String>) =
        names.iter().filter(|name| !used.contains_key(*name)).partition(|name| refused.contains_key(*name));
    let list = |names: Vec<&String>| names.into_iter().map(|name| show(name)).collect::<Vec<_>>().join(", ");
    let mut lines = vec![format!("Used: {}", if counted.is_empty() { "none".to_string() } else { counted.join(", ") })];
    for (title, names) in [("Refused every time", list(only_refused)), ("Not used", list(unused))] {
        if !names.is_empty() {
            lines.push(format!("{title}: {names}"));
        }
    }
    lines
}

fn runs_line(kind: &str, runs: &Runs) -> String {
    let mut line = format!("{kind}: {}", crate::count(runs.count, "run"));
    for (times, what) in [
        (runs.failed, "failed"),
        (runs.stopped, "stopped"),
        (runs.restarted, "cut off by a restart"),
        (runs.repeated, "repeated on the same task"),
    ] {
        if times > 0 {
            line += &format!(", {times} {what}");
        }
    }
    line
}

fn messages_line(to: usize, numbers: &BTreeMap<u64, usize>) -> String {
    let (typical, most) = typical_and_most(numbers);
    let what = CONVERSATIONS.get(to).map_or("other conversation", |(_, name)| name);
    format!("Messages per {what}: typically {typical}, at most {most}")
}

fn questions_line(used: &Use) -> Option<String> {
    let by = |way: &str| used.answers.get(way).copied().unwrap_or(0);
    let (option, written) = (by("option"), by("text"));
    (used.questions + option + written > 0)
        .then(|| format!("Questions asked: {} (answered with an option {option}, in writing {written})", used.questions))
}

fn stuck_lines(used: &Use) -> Vec<String> {
    let known = action_names();
    let named: Vec<String> =
        used.refused_repeatedly.iter().filter(|name| known.contains(name)).map(|name| name.replace('_', " ")).collect();
    let line = |(sign, label): &(&str, &str)| {
        let times = used.signs.get(*sign)?;
        let actions = if *sign == REFUSED_REPEATEDLY && !named.is_empty() { format!(" ({})", named.join(", ")) } else { String::new() };
        Some(format!("{label}: {times}{actions}"))
    };
    SIGNS.iter().filter_map(line).collect()
}

/// The operating system Solace runs on.
fn system() -> String {
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    system_name(std::env::consts::OS, &kernel)
}

/// The system's own name; Linux inside Windows says so in its kernel's release.
fn system_name(os: &str, kernel: &str) -> String {
    match os {
        "linux" if kernel.to_lowercase().contains("microsoft") => "Linux (WSL)",
        "linux" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        other => other,
    }
    .to_string()
}

/// How many messages a conversation takes, typically and at most, from how many
/// messages had each number. One begun before the period has no entry for its
/// first messages, so a number was reached by at least as many conversations as
/// any later number was.
pub(crate) fn typical_and_most(numbers: &BTreeMap<u64, usize>) -> (u64, u64) {
    let mut lengths = vec![];
    for (number, times) in numbers.iter().rev() {
        lengths.resize(lengths.len().max(*times), *number);
    }
    let most = lengths.first().copied().unwrap_or(0);
    (median(lengths).unwrap_or(0), most)
}
