//! `skyplane-desktop dry-run`: whether the saved routines could be done without the model.

use crate::{Failure, folders};
use cg_core::memory::{DryRun, MemoryStore, Verdict};
use std::collections::BTreeMap;
use std::fmt::Write;

const NOTHING: &str = "Nothing to compare yet. Teach a routine, or teach an old one again, and then run it.\n";

pub fn run() -> Result<(), Failure> {
    print!("{}", report(&MemoryStore::open(&folders::memory())?.dry_runs()?));
    Ok(())
}

fn report(runs: &[DryRun]) -> String {
    let mut routines: BTreeMap<&str, Vec<&DryRun>> = BTreeMap::new();
    for run in runs {
        routines.entry(&run.routine).or_default().push(run);
    }
    if routines.is_empty() {
        return NOTHING.into();
    }
    routines.into_iter().map(|(name, runs)| routine(name, &runs)).collect::<Vec<_>>().join("\n")
}

fn routine(name: &str, runs: &[&DryRun]) -> String {
    let (mut same, mut not_found) = (0, 0);
    let mut rules: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut different, mut more) = (Vec::new(), Vec::new());
    for (run, compared) in runs.iter().flat_map(|run| run.compared.iter().map(move |compared| (run, compared))) {
        match &compared.verdict {
            Verdict::Same => same += 1,
            Verdict::NotFound => not_found += 1,
            Verdict::Left { rule } => *rules.entry(rule).or_default() += 1,
            Verdict::Different { model } => different.push((run, compared, model)),
            Verdict::More { model } => more.push((run, compared, model)),
        }
    }
    let left: usize = rules.values().sum();
    let mut rules: Vec<_> = rules.into_iter().collect();
    rules.sort_by_key(|(_, count)| std::cmp::Reverse(*count));

    let count = if runs.len() == 1 { "1 run".to_owned() } else { format!("{} runs", runs.len()) };
    let mut out = format!("{name}: {count}\n");
    // Writing to a string cannot fail.
    for (what, count) in [
        ("same", same),
        ("different", different.len()),
        ("the model did more", more.len()),
        ("not found", not_found),
        ("left to the model", left),
    ] {
        let _ = writeln!(out, "  {count:>5}  {what}");
    }
    for (rule, count) in rules {
        let _ = writeln!(out, "         {count:>5}  {rule}");
    }
    let different = different.into_iter().map(|row| ("Different", row));
    for (what, (run, compared, model)) in different.chain(more.into_iter().map(|row| ("The model did more", row))) {
        let _ = writeln!(out, "\n  {what} on {}, step {}, action {}", run.at, compared.step, compared.action);
        let _ = writeln!(out, "    replay: {}\n    model:  {model}", compared.replay);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cg_core::memory::Compared;

    #[test]
    fn the_report_counts_each_routine_and_lists_every_difference() {
        assert_eq!(report(&[]), NOTHING);
        let left = |rule: &str| Verdict::Left { rule: rule.into() };
        let run = |routine: &str, verdicts: Vec<Verdict>| DryRun {
            routine: routine.into(),
            at: "2026-12-30 14:05".into(),
            compared: verdicts
                .into_iter()
                .enumerate()
                .map(|(at, verdict)| Compared {
                    step: 2, action: at + 1, replay: "click the push button “Save”".into(), verdict
                })
                .collect(),
        };
        let other = Verdict::Different { model: "click the push button “Save as”".into() };
        let runs = [
            run("Report", vec![Verdict::Same, other, left("rule one")]),
            run("Morning", vec![Verdict::NotFound]),
            run("Report", vec![Verdict::Same, left("rule two"), left("rule two"), Verdict::More { model: "press tab".into() }]),
        ];
        let expected = "\
Morning: 1 run
      0  same
      0  different
      0  the model did more
      1  not found
      0  left to the model

Report: 2 runs
      2  same
      1  different
      1  the model did more
      0  not found
      3  left to the model
             2  rule two
             1  rule one

  Different on 2026-12-30 14:05, step 2, action 2
    replay: click the push button “Save”
    model:  click the push button “Save as”

  The model did more on 2026-12-30 14:05, step 2, action 4
    replay: click the push button “Save”
    model:  press tab
";
        assert_eq!(report(&runs), expected);
    }
}
