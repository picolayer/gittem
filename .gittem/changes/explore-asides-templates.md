---
type: changed
scope: agents
---
`explore` reads an issue more like a person would. It ranks demos, examples, samples, playgrounds, benchmarks and stories after the product's code, as it already does tests, unless the question is about them. It ignores the parts of an issue template that are the same in every issue: checklists, and the version, environment, prerequisites, debug output and screenshot sections. These pointed at the wrong code; in one docusaurus issue, "I have tried `npm run clear`" put the `clear` command first. Terminal sessions and program output in an issue now count as prose, except their stack frames. A fenced block's contents are no longer counted twice as code.

On the benchmark's dev tasks (44 tasks in 13 repositories):
- recall@10 rose from 0.788 to 0.833;
- MRR rose from 0.618 to 0.632.

On 99 Python issues:
- recall@10 rose from 0.829 to 0.839;
- MRR rose from 0.612 to 0.637.

Across both sets, one task got slightly worse: it fell from 5th to 6th.
