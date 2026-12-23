//! The usage summary's token figures: a typical run and a typical completed
//! task, apart by all that changes how many tokens they take.

use super::Version;
use crate::board::run_usage::model_name;
use crate::versions::semver;
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// The efforts Solace names; a model set up by hand can have another.
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// What one run or completed task took.
struct Spent {
    /// All input, the cached part included.
    input: u64,
    /// The input read from cache, in hundredths of a percent; none when it wasn't reported.
    cached: Option<u64>,
    output: u64,
    /// Whether the run continued an earlier conversation.
    resumed: bool,
    /// The runs a task took.
    runs: u64,
    /// The lines a task changed; none when they couldn't be measured.
    lines: Option<u64>,
}

/// What runs or tasks took, by what they were done on, then by Solace version, the newest first.
#[derive(Default)]
pub(super) struct Figures {
    groups: BTreeMap<(usize, String), BTreeMap<Reverse<Version>, Vec<Spent>>>,
    /// Those whose tokens aren't fully known.
    unknown: usize,
    /// Tasks completed without a run.
    without_runs: usize,
    /// Tasks with a run on a version before those chosen.
    begun_earlier: usize,
}

impl Figures {
    /// Adds a run of `kind`: its place in the summary and its name there.
    pub(super) fn add_run(&mut self, run: &Value, kind: (usize, &str), version: &Version) {
        let Some(mut spent) = spent(&run["tokens"]) else {
            self.unknown += 1;
            return;
        };
        spent.resumed = run["resumed"] == true;
        let done_on = format!("{}, {}", kind.1, model_and_effort(run));
        self.add((kind.0, done_on), (version.0, format!("Solace {}", version.1)), spent);
    }

    /// Adds a completed task, by the model that did its work. Runs on several
    /// versions, or work on several models, can't be told apart in its total,
    /// so a task with a run on a version before `since` is left out whole.
    pub(super) fn add_task(&mut self, task: &Value, since: Option<&str>) {
        let runs = task["runs"].as_array().map_or(&[][..], Vec::as_slice);
        let earlier = |run: &Value| run["version"].as_str().and_then(semver).is_some_and(|version| Some(version) < since.and_then(semver));
        if runs.iter().any(earlier) {
            self.begun_earlier += 1;
            return;
        }
        let Some(mut spent) = spent(&task["tokens"]) else {
            self.unknown += 1;
            return;
        };
        if runs.is_empty() {
            self.without_runs += 1;
            return;
        }
        spent.runs = runs.iter().filter_map(|run| run["count"].as_u64()).sum();
        spent.lines = task["lines"]["added"].as_u64().zip(task["lines"]["removed"].as_u64()).map(|(added, removed)| added + removed);
        let mut versions: Vec<&str> = runs.iter().map(|run| run["version"].as_str().unwrap_or("")).collect();
        crate::unique(&mut versions);
        let version = match versions.as_slice() {
            [version] if semver(version).is_some() => (semver(version).unwrap_or_default(), format!("Solace {version}")),
            _ => ([0; 3], "Mixed versions".to_string()),
        };
        let mut models: Vec<String> = runs.iter().filter(|run| run["kind"] == "work").map(model_and_effort).collect();
        crate::unique(&mut models);
        let done_on = match models.as_slice() {
            [] => (2, "No work run".to_string()),
            [model] => (0, format!("Work by {model}")),
            _ => (1, "Work by mixed models or efforts".to_string()),
        };
        self.add(done_on, version, spent);
    }

    fn add(&mut self, done_on: (usize, String), version: Version, spent: Spent) {
        self.groups.entry(done_on).or_default().entry(Reverse(version)).or_default().push(spent);
    }

    pub(super) fn run_lines(&self) -> Vec<String> {
        let mut lines = self.lines(run_figures);
        if self.unknown > 0 {
            lines.push(format!("Left out: {} whose tokens are unknown or incomplete", crate::count(self.unknown, "run")));
        }
        lines
    }

    pub(super) fn task_lines(&self) -> Vec<String> {
        let mut lines = self.lines(task_figures);
        for (tasks, why) in [
            (self.unknown, "whose tokens are unknown or incomplete"),
            (self.without_runs, "no agent worked on"),
            (self.begun_earlier, "with runs on earlier Solace versions"),
        ] {
            if tasks > 0 {
                lines.push(format!("Left out: {} {why}", crate::count(tasks, "completed task")));
            }
        }
        lines
    }

    fn lines(&self, figures: fn(&[Spent]) -> String) -> Vec<String> {
        let mut lines = vec![];
        for ((_, done_on), versions) in &self.groups {
            lines.push(done_on.clone());
            lines.extend(versions.iter().map(|(Reverse((_, version)), all)| format!("  {version}: {}", figures(all))));
        }
        lines
    }
}

/// What `tokens`, in the usage record's form, add up to; none unless they are complete.
fn spent(tokens: &Value) -> Option<Spent> {
    if tokens["reported"] != "complete" {
        return None;
    }
    let read = tokens["cacheRead"].as_u64();
    let input = tokens["input"].as_u64()? + read.unwrap_or(0) + tokens["cacheWrite"].as_u64().unwrap_or(0);
    let cached = read.and_then(|read| (read * 10_000).checked_div(input));
    Some(Spent { input, cached, output: tokens["output"].as_u64()?, resumed: false, runs: 0, lines: None })
}

/// What a run ran on; a path in the model's name shows only its file.
fn model_and_effort(run: &Value) -> String {
    let model = run["model"].as_str().map(model_name).filter(|name| !name.is_empty()).unwrap_or("unknown model");
    match run["effort"].as_str() {
        None => model.to_string(),
        Some(effort) => format!("{model}, {} effort", if EFFORTS.contains(&effort) { effort } else { "other" }),
    }
}

fn run_figures(all: &[Spent]) -> String {
    let resumed = all.iter().filter(|run| run.resumed).count();
    let continued = if resumed > 0 { format!(", {resumed} continued an earlier conversation") } else { String::new() };
    let (input, cached, output) = typical_tokens(all);
    format!("{}, input {input}{cached}, output {output}{continued}", crate::count(all.len(), "run"))
}

fn task_figures(all: &[Spent]) -> String {
    let (input, cached, output) = typical_tokens(all);
    let runs = median(all.iter().map(|task| task.runs).collect()).unwrap_or(0) as usize;
    let lines = median(all.iter().filter_map(|task| task.lines).collect());
    let lines = lines.map_or(String::new(), |lines| format!(", {}", crate::count(lines as usize, "changed line")));
    let tasks = crate::count(all.len(), "completed task");
    format!("{tasks}, typically {input} input{cached} and {output} output, {}{lines}", crate::count(runs, "run"))
}

/// The median input, the share of it read from cache, and the median output.
fn typical_tokens(all: &[Spent]) -> (String, String, String) {
    let typical = |of: fn(&Spent) -> u64| short(median(all.iter().map(of).collect()).unwrap_or(0));
    let cached = median(all.iter().filter_map(|one| one.cached).collect());
    let cached = cached.map_or(String::new(), |share| format!(" ({}% from cache)", (share + 50) / 100));
    (typical(|one| one.input), cached, typical(|one| one.output))
}

/// The middle value, or the mean of the two in the middle; none of nothing.
pub(super) fn median(mut values: Vec<u64>) -> Option<u64> {
    values.sort_unstable();
    let middle = values.len() / 2;
    let upper = *values.get(middle)?;
    Some(if values.len() % 2 == 1 { upper } else { (values[middle - 1] + upper) / 2 })
}

/// `1900000` as `1.9M`, `24000` as `24k`.
fn short(n: u64) -> String {
    let (value, unit) = match n {
        0..1_000 => return n.to_string(),
        1_000..999_500 => (n as f64 / 1e3, "k"),
        _ => (n as f64 / 1e6, "M"),
    };
    let digits = if unit == "k" && value >= 10.0 { format!("{value:.0}") } else { format!("{value:.1}") };
    format!("{}{unit}", digits.strip_suffix(".0").unwrap_or(&digits))
}
