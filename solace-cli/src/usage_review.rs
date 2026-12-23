//! What a Usage review reads (D-270): the usage record of every workspace on
//! this computer, counted by what was used. Only words Solace itself defines,
//! numbers and days leave it; anything else in the record is `other`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use serde_json::{Value, json};

use crate::board::in_parts;
use crate::board::run_usage::{outcome_names, question_subjects};
use crate::failure::{Failure, Out};
use crate::lockdown::settings::{check_switch, switched_on};
use crate::log_review::picked;
use crate::usage::{PAGES, action_names, each_entry};
use crate::usage_summary::{CONVERSATIONS, REFUSED_REPEATEDLY, RUN_KINDS, SIGNS, long_date, typical_and_most};
use crate::versions::semver;

/// How a Usage review works, for its brief.
pub(crate) const INSTRUCTIONS: &str = concat!(
    "For Usage, read how Solace itself is used on this computer and suggest improvements to Solace. ",
    "Look at parts that go unused, places where people get stuck, runs that fail or are started again, ",
    "and patterns in talking to agents, such as how many messages a task takes and how often agents ask.\n",
    "- `review usage` counts every use recorded in every workspace on this computer; `review usage <numbers>` shows single counts. ",
    "Each has its first and last day and its count in each Solace version. ",
    "`recorded` gives the whole period, the days with any use, and the workspaces and ended runs. ",
    "A long list ends in a `Next:` line, the command that reads on.\n",
    "- An `action refused` has the error code it was refused with. `actionsNeverDone` lists the actions that never succeeded, ",
    "including those refused every time.\n",
    "- `repeated` counts second and later runs of one kind on a task, which can be a normal next round. ",
    "Only the sign `run repeated after it failed or was stopped` shows trouble.\n",
    "- The record isn't complete: changes of theme and font size are never recorded, ",
    "an action added in a later version has no use from before it, and old months are dropped.\n",
    "- File one finding per cause, and give its evidence: the counts, the period and the versions. ",
    "Say what the record shows, and what is a guess. Low use alone doesn't prove that a part is unwanted.\n",
    "- Before you suggest a change, read the code of the page or feature it is about, and say what you found there.\n",
    "- Before you report, read `review tasks`, the open tasks, and `review tasks closed`, the completed and canceled ones, newest first. ",
    "Read those that may be about the same problem with `review tasks show <numbers>` or `review tasks closed show <numbers>`.\n",
    "- Leave out a problem an open task already covers. Report one a closed task covers only when the record shows it on a day after ",
    "the task's `closed` day, and name the task (`task:<id>`). The record has days, not times, so the same day proves nothing.\n",
    "- Findings are shared with others through git: give counts and patterns only, ",
    "and never name another workspace, its projects, its tasks or a person.\n",
    "- With too little recorded to judge, file no Usage finding, and finish with `review findings --too-little-use` in place of ",
    "`review findings`, with the other kinds' findings, or `[]`, in `text`. Solace writes how much is recorded in the review log.\n",
);

const SECTION: &str = "usage";

const SETTING: &str = "review";

/// Checks `[usage]`, the setting that offers this review.
pub(crate) fn check(settings: &toml::Value) -> Result<(), Failure> {
    check_switch(settings, SECTION, SETTING)
}

/// Whether `top` offers this review; settings that can't be read don't.
pub(crate) fn is_offered(top: &Path) -> bool {
    switched_on(top, SECTION, SETTING)
}

/// One kind of use, and how often it was recorded.
struct Tally {
    what: Value,
    count: u64,
    first: String,
    last: String,
    versions: BTreeMap<[u64; 3], u64>,
    /// Runs of a kind already run on their task.
    repeated: u64,
    /// How many messages had each number in their conversation.
    messages: BTreeMap<u64, usize>,
}

const PAGE: &str = "page shown";

const DONE: &str = "action done";

const RUN: &str = "run ended";

const MESSAGE: &str = "message sent";

/// Everything recorded, each kind of use in the order it first appears.
#[derive(Default)]
struct Recorded {
    tallies: Vec<Tally>,
    days: BTreeSet<String>,
    workspaces: BTreeSet<String>,
}

/// What `entry` records, in Solace's own words.
fn what(entry: &Value, actions: &[String]) -> Value {
    let action = || known(&entry["action"], actions.iter().map(String::as_str));
    let about = || known(&entry["about"], question_subjects());
    match entry["event"].as_str().unwrap_or("") {
        "page" => json!({"use": PAGE, "page": known(&entry["page"], PAGES.iter().map(|(_, name)| *name))}),
        "action" => json!({"use": DONE, "action": action()}),
        "refused" => json!({"use": "action refused", "action": action(), "code": entry["code"].as_str().and_then(crate::error_log::code)}),
        "run" => json!({"use": RUN, "kind": known(&entry["kind"], RUN_KINDS.iter().map(|(kind, _)| *kind)),
            "outcome": known(&entry["outcome"], outcome_names())}),
        "message" => json!({"use": MESSAGE, "to": known(&entry["to"], CONVERSATIONS.iter().map(|(to, _)| *to))}),
        "question" => json!({"use": "question asked", "about": about()}),
        "answer" => json!({"use": "question answered", "about": about(), "by": known(&entry["by"], ["option", "text"].into_iter())}),
        "stuck" if entry["sign"] == REFUSED_REPEATEDLY => {
            json!({"use": "sign of being stuck", "sign": REFUSED_REPEATEDLY, "action": action()})
        }
        "stuck" => json!({"use": "sign of being stuck", "sign": known(&entry["sign"], SIGNS.iter().map(|(sign, _)| *sign))}),
        "task" => json!({"use": "task completed"}),
        _ => json!({"use": "other"}),
    }
}

fn known<'a>(said: &Value, mut names: impl Iterator<Item = &'a str>) -> &'a str {
    names.find(|name| *said == **name).unwrap_or("other")
}

/// `review usage`: the kinds of use, the most frequent of each first. A number
/// follows the first entry of its kind, so new entries renumber none.
pub(crate) fn command(rest: &[&str], budget: usize) -> Out {
    let recorded = Recorded::read()?;
    let tallies = &recorded.tallies;
    let mut order: Vec<usize> = (1..=tallies.len()).collect();
    order.sort_by_key(|n| (tallies[n - 1].what["use"].to_string(), Reverse(tallies[n - 1].count)));
    let (numbers, from) = picked(rest, tallies.len(), "uses", order)?;
    let actions = action_names();
    let reply = json!({
        "solaceVersion": env!("CARGO_PKG_VERSION"),
        "recorded": {
            "first": recorded.days.first(),
            "last": recorded.days.last(),
            "days": recorded.days.len(),
            "workspaces": recorded.workspaces.len(),
            "runs": recorded.runs(),
        },
        "pagesNeverShown": recorded.never(PAGE, "page", PAGES.iter().map(|(_, name)| *name)),
        "actionsNeverDone": recorded.never(DONE, "action", actions.iter().map(String::as_str)),
        "uses": numbers.iter().map(|&n| tallies[n - 1].shown(n)).collect::<Vec<_>>(),
    });
    in_parts(reply, "uses", "number", "review usage", from, budget)
}

/// How much is recorded, for the log of a review that had too little to judge.
pub(crate) fn amount() -> Result<String, Failure> {
    let recorded = Recorded::read()?;
    Ok(match recorded.days.first() {
        None => "nothing recorded yet".to_string(),
        Some(began) => format!(
            "{} and {} recorded since {}",
            crate::count(recorded.days.len(), "day"),
            crate::count(recorded.runs() as usize, "run"),
            long_date(began)
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Scratch;

    /// What `ask` replies when the record holds `lines`.
    fn with_record<T>(lines: &[String], ask: impl FnOnce() -> T) -> T {
        let log = Scratch::new();
        std::fs::create_dir_all(log.join("usage")).unwrap();
        std::fs::write(log.join("usage/2026-12.jsonl"), lines.join("\n") + "\n").unwrap();
        crate::error_log::with_log(&log, ask)
    }

    fn line(day: &str, version: &str, mut entry: Value) -> String {
        entry["day"] = json!(day);
        entry["version"] = json!(version);
        if entry["workspace"].is_null() {
            entry["workspace"] = json!("w1");
        }
        entry.to_string()
    }

    fn read(rest: &[&str]) -> Value {
        serde_json::from_str(&command(rest, 1_000_000).unwrap()).unwrap()
    }

    /// The one use in `reply` with these `facts`.
    fn used<'a>(reply: &'a Value, facts: Value) -> &'a Value {
        let facts = facts.as_object().unwrap();
        let found: Vec<&Value> =
            reply["uses"].as_array().unwrap().iter().filter(|u| facts.iter().all(|(key, value)| u[key] == *value)).collect();
        assert_eq!(found.len(), 1, "{facts:?} in {reply}");
        found[0]
    }

    #[test]
    fn a_known_record_is_counted_by_use_and_version() {
        let run = |outcome: &str, repeated: bool| json!({"event": "run", "kind": "work", "outcome": outcome, "repeated": repeated});
        let save = json!({"event": "action", "action": "save design"});
        let refused = |code: &str| json!({"event": "refused", "action": "save design", "code": code});
        let message = |number: u64| json!({"event": "message", "to": "task", "number": number});
        let lines = [
            line("2026-12-01", "0.2.11", save.clone()),
            line("2026-12-01", "0.2.11", run("failed", false)),
            line("2026-12-20", "0.2.12", json!({"event": "page", "page": "board", "workspace": "w2"})),
            line("2026-12-20", "0.2.12", save.clone()),
            line("2026-12-22", "0.2.12", save),
            line("2026-12-20", "0.2.12", refused("E7028")),
            line("2026-12-20", "0.2.12", refused("E7028")),
            line("2026-12-20", "0.2.12", refused("E7001")),
            line("2026-12-20", "0.2.12", run("failed", true)),
            line("2026-12-20", "0.2.12", run("finished", true)),
            line("2026-12-20", "0.2.12", run("server restarted", false)),
            line("2026-12-20", "0.2.12", message(1)),
            line("2026-12-20", "0.2.12", message(1)),
            line("2026-12-20", "0.2.12", message(2)),
            line("2026-12-20", "0.2.12", message(3)),
            line("2026-12-20", "0.2.12", json!({"event": "question", "about": "question"})),
            line("2026-12-20", "0.2.12", json!({"event": "answer", "about": "question", "by": "option"})),
            line("2026-12-20", "0.2.12", json!({"event": "stuck", "sign": "action refused repeatedly", "action": "save design"})),
            line("2026-12-20", "0.2.12", json!({"event": "stuck", "sign": "question unanswered for a day"})),
            line("2026-12-20", "0.2.12", json!({"event": "task"})),
        ];
        let (reply, amount) = with_record(&lines, || (read(&[]), amount().unwrap()));
        assert_eq!(reply["recorded"], json!({"first": "2026-12-01", "last": "2026-12-22", "days": 3, "workspaces": 2, "runs": 4}));
        assert_eq!(amount, "3 days and 4 runs recorded since 1 December 2026");
        let done = used(&reply, json!({"use": "action done", "action": "save design"}));
        assert_eq!(
            (&done["count"], &done["first"], &done["last"], &done["versions"]),
            (&json!(3), &json!("2026-12-01"), &json!("2026-12-22"), &json!({"0.2.11": 1, "0.2.12": 2}))
        );
        assert_eq!(used(&reply, json!({"action": "save design", "code": "E7028"}))["count"], 2);
        assert_eq!(used(&reply, json!({"action": "save design", "code": "E7001"}))["count"], 1);
        let failed = used(&reply, json!({"kind": "work", "outcome": "failed"}));
        assert_eq!((&failed["versions"], &failed["repeated"]), (&json!({"0.2.11": 1, "0.2.12": 1}), &json!(1)));
        assert_eq!(used(&reply, json!({"outcome": "server restarted"}))["count"], 1);
        let messages = used(&reply, json!({"to": "task"}));
        assert_eq!((&messages["typicalPerConversation"], &messages["mostPerConversation"]), (&json!(2), &json!(3)));
        assert_eq!(used(&reply, json!({"use": "question asked", "about": "question"}))["count"], 1);
        assert_eq!(used(&reply, json!({"about": "question", "by": "option"}))["count"], 1);
        assert_eq!(used(&reply, json!({"sign": "action refused repeatedly"}))["action"], "save design");
        assert_eq!(used(&reply, json!({"sign": "question unanswered for a day"}))["count"], 1);
        assert_eq!(used(&reply, json!({"use": "task completed"}))["count"], 1);
        let never = |key: &str, name: &str| reply[key].as_array().unwrap().contains(&json!(name));
        assert!(never("pagesNeverShown", "design") && !never("pagesNeverShown", "board"), "{reply}");
        assert!(never("actionsNeverDone", "start build") && !never("actionsNeverDone", "save design"), "{reply}");
    }

    #[test]
    fn no_name_in_the_record_reaches_the_review() {
        let zebra = "zebra-project";
        let mut lines: Vec<String> = ["page", "action", "refused", "run", "message", "question", "answer", "stuck", "task", zebra]
            .iter()
            .map(|event| {
                let entry = json!({"event": event, "page": zebra, "action": zebra, "code": zebra, "kind": zebra, "outcome": zebra,
                    "to": zebra, "about": zebra, "by": zebra, "sign": zebra, "model": zebra, "runs": [{"model": zebra}],
                    "workspace": zebra, "title": zebra, "number": 1});
                line("2026-12-20", "0.2.12", entry)
            })
            .collect();
        lines.push(line("2026-12-20", "0.2.12", json!({"event": "stuck", "sign": "action refused repeatedly", "action": zebra})));
        lines.push(line("2026-12-20", "0.2.12", json!({"event": "refused", "action": "save design", "code": "E7001 /home/zebra"})));
        lines.push(line(zebra, "0.2.12", json!({"event": "page", "page": "board"})));
        lines.push(line("2026-12-20", zebra, json!({"event": "page", "page": "board"})));
        let reply = with_record(&lines, || read(&[]));
        assert!(!reply.to_string().contains("zebra"), "{reply}");
        assert_eq!(used(&reply, json!({"use": "page shown", "page": "other"}))["count"], 1);
        assert_eq!(used(&reply, json!({"action": "save design", "code": "E7001"}))["count"], 1);
        assert_eq!(reply["recorded"]["workspaces"], 2);
    }

    #[test]
    fn an_empty_missing_or_damaged_record_is_no_error() {
        let none = Scratch::new();
        let missing = crate::error_log::with_log(&none, || (read(&[]), amount().unwrap()));
        let empty = with_record(&[], || (read(&[]), amount().unwrap()));
        for (reply, amount) in [missing, empty] {
            assert_eq!((&reply["uses"], &reply["recorded"]["first"]), (&json!([]), &Value::Null));
            assert_eq!(amount, "nothing recorded yet");
        }
        let lines = [r#"{"event": "pa"#.to_string(), line("2026-12-20", "0.2.12", json!({"event": "page", "page": "board"}))];
        let (reply, amount) = with_record(&lines, || (read(&[]), amount().unwrap()));
        assert_eq!(used(&reply, json!({"page": "board"}))["count"], 1);
        assert_eq!(amount, "1 day and 0 runs recorded since 20 December 2026");
    }

    #[test]
    fn a_long_list_of_uses_says_how_to_read_on() {
        let lines: Vec<String> =
            PAGES.iter().map(|(_, page)| line("2026-12-20", "0.2.12", json!({"event": "page", "page": page}))).collect();
        with_record(&lines, || {
            let whole = command(&[], 1_000_000).unwrap();
            let part = command(&[], whole.len() - 200).unwrap();
            let next = part.lines().last().unwrap().strip_prefix("Next: review usage ").unwrap().to_string();
            let rest = read(&[&next]);
            let last = &read(&[])["uses"][PAGES.len() - 1];
            assert_eq!(rest["uses"].as_array().unwrap().last(), Some(last));
        });
    }

    #[test]
    fn the_setting_is_true_or_false() {
        let checked = |text: &str| crate::lockdown::parse_settings(text);
        assert!(checked("[usage]\nreview = true\n").is_ok());
        for bad in ["usage = true", "[usage]\nreview = \"yes\"", "[usage]\nall = true"] {
            let e = checked(bad).unwrap_err().0;
            assert!(e.starts_with("E6020") && e.contains("usage"), "{bad}: {e}");
        }
    }
}

impl Tally {
    fn new(what: Value, day: &str) -> Tally {
        Tally {
            what,
            count: 0,
            first: day.to_string(),
            last: day.to_string(),
            versions: BTreeMap::new(),
            repeated: 0,
            messages: BTreeMap::new(),
        }
    }

    fn add(&mut self, entry: &Value, day: &str, version: [u64; 3]) {
        self.count += 1;
        self.first = day.min(&self.first).to_string();
        self.last = day.max(&self.last).to_string();
        *self.versions.entry(version).or_default() += 1;
        self.repeated += u64::from(entry["repeated"] == true);
        if let Some(number) = entry["number"].as_u64() {
            *self.messages.entry(number).or_default() += 1;
        }
    }

    fn is(&self, name: &str) -> bool {
        self.what["use"] == *name
    }

    fn shown(&self, number: usize) -> Value {
        let mut shown = self.what.clone();
        shown["number"] = json!(number);
        shown["count"] = json!(self.count);
        shown["first"] = json!(self.first);
        shown["last"] = json!(self.last);
        shown["versions"] = self.versions.iter().map(|([a, b, c], times)| (format!("{a}.{b}.{c}"), json!(times))).collect();
        if self.is(RUN) {
            shown["repeated"] = json!(self.repeated);
        }
        if self.is(MESSAGE) {
            let (typical, most) = typical_and_most(&self.messages);
            shown["typicalPerConversation"] = json!(typical);
            shown["mostPerConversation"] = json!(most);
        }
        shown
    }
}

impl Recorded {
    fn read() -> Result<Recorded, Failure> {
        let actions = action_names();
        let mut recorded = Recorded::default();
        let mut places: HashMap<String, usize> = HashMap::new();
        each_entry(|entry| {
            let day = entry["day"].as_str().and_then(|day| chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok());
            let (Some(day), Some(version)) = (day, entry["version"].as_str().and_then(semver)) else { return };
            let day = day.to_string();
            let what = what(entry, &actions);
            let at = *places.entry(what.to_string()).or_insert_with(|| {
                recorded.tallies.push(Tally::new(what, &day));
                recorded.tallies.len() - 1
            });
            recorded.tallies[at].add(entry, &day, version);
            recorded.workspaces.extend(entry["workspace"].as_str().map(String::from));
            recorded.days.insert(day);
        })?;
        Ok(recorded)
    }

    fn runs(&self) -> u64 {
        self.tallies.iter().filter(|t| t.is(RUN)).map(|t| t.count).sum()
    }

    /// Those of `names` that no use called `name` has under `key`.
    fn never<'a>(&self, name: &str, key: &str, names: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
        names.filter(|n| !self.tallies.iter().any(|t| t.is(name) && t.what[key] == **n)).collect()
    }
}
