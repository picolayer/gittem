//! The report as text.

use super::Report;

fn dur(s: u64) -> String {
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => format!("{} min", (s + 30) / 60),
        _ => format!("{:.1} h", s as f64 / 3600.0),
    }
}

impl Report {
    pub fn render(&self) -> String {
        let mut o = String::new();
        let partial = if self.runs_listed < self.runs_counted {
            format!(
                " — partial: {} of {} runs read (GitHub lists 1,000 at most, even for a quarter of an hour); some PRs may miss runs",
                self.runs_listed, self.runs_counted
            )
        } else {
            String::new()
        };
        o.push_str(&format!("{}: {} pull requests merged since {}{partial}\n", self.repo, self.prs, self.since));
        if self.no_runner > 0 {
            let l: Vec<String> = self.no_runner_labels.iter().map(|(l, n)| format!("{l} {n}×")).collect();
            o.push_str(&format!(
                "No runner picked up a job: {} runs ({}); GitHub marks them failed, and they aren't counted as failures here\n",
                self.no_runner,
                l.join(", ")
            ));
        }
        if self.prs == 0 {
            return o.trim_end().to_string();
        }
        let known = self.prs - self.prs_without_runs;
        if known == 0 {
            o.push_str("Waiting on CI and runs per PR: unknown, no runs were found for any of them\n");
        } else {
            let of = if self.prs_without_runs > 0 {
                format!(" (the {known} PRs whose runs were found)")
            } else {
                String::new()
            };
            o.push_str(&format!(
                "Waiting on CI per PR{of}: median {}, 90th percentile {}, {} in all\nRuns per PR: median {}\n",
                dur(self.wait_median_s),
                dur(self.wait_p90_s),
                dur(self.wait_total_s),
                self.runs_per_pr_median,
            ));
        }
        if self.prs_without_runs > 0 {
            o.push_str(&format!(
                "No runs found for {} PRs: their wait and runs are unknown, not 0, and left out of the medians\n",
                self.prs_without_runs
            ));
        }
        o.push_str(&format!(
            "{} of {} PRs had a failed run before merging\nFailed, then passed on a re-run of the same commit: {} runs (flaky, not fixed)\nMerged while checks were still running: {}; while a check had failed: {}\n",
            self.prs_with_failure,
            self.prs,
            self.passed_on_rerun,
            self.merged_while_running,
            self.merged_while_red
        ));
        o.push_str(&format!("The base moved during the wait: median {} pushes per PR; {} PRs took it in (a merge of the base or a rebase), starting {} more runs\n", self.base_moves_median, self.prs_updated_from_base, self.runs_after_base_updates));
        if self.unread > 0 {
            o.push_str(&format!("({} runs' ends, jobs or earlier attempts weren't read, past the limit of GitHub calls: counted as done by the merge, as failed if GitHub says so, and not as flaky.)\n", self.unread));
        }
        o.push_str("\nBy author:\n");
        for a in &self.by_author {
            o.push_str(&format!(
                "  {:<24} {:<11} {:>3} PRs, median wait {:>7}, {:>3} runs, {} with a failed run\n",
                a.author,
                a.kind,
                a.prs,
                dur(a.wait_median_s),
                a.runs,
                a.prs_with_failure
            ));
        }
        o.push_str("\nLongest waits:\n");
        for p in self.pulls.iter().take(5) {
            o.push_str(&format!(
                "  #{} {} — {} on CI over {} open, {} runs, {} failed, {} re-run{}\n",
                p.number,
                p.title.chars().take(60).collect::<String>(),
                p.wait_s.map(dur).unwrap_or_else(|| "unknown".into()),
                dur(p.open_s),
                p.runs.map(|n| n.to_string()).unwrap_or_else(|| "unknown".into()),
                p.failed_runs,
                p.reruns,
                if p.merged_while_running { "; merged while running" } else { "" }
            ));
        }
        o.push_str("\nWorkflows:\n");
        for w in &self.workflows {
            o.push_str(&format!(
                "  {:<32} {:>4} runs, {:>3} failed, median {:>7}, {} passed on re-run\n",
                w.workflow.chars().take(32).collect::<String>(),
                w.runs,
                w.failed,
                dur(w.duration_median_s),
                w.passed_on_rerun
            ));
        }
        if !self.slowest.is_empty() {
            o.push_str("\nWhat the slowest PR runs waited on:\n");
            for s in &self.slowest {
                let via = if s.path.len() > 1 {
                    format!(" (critical path: {})", s.path.join(" → "))
                } else {
                    String::new()
                };
                o.push_str(&format!(
                    "  {} {}: job `{}`, {}, {} of it setup{via}\n    {}\n",
                    s.workflow,
                    dur(s.duration_s),
                    s.job,
                    dur(s.job_s),
                    dur(s.job_setup_s),
                    s.url
                ));
            }
        }
        o.trim_end().to_string()
    }
}
