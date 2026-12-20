---
type: fixed
scope: conflicts
---
Breaks see more definitions, by language: Python module variables (`logger = …`), Go names and types in `const (`, `var (` and `type (` blocks, C# properties (expression-bodied ones too), interface members and methods returning tuples, JavaScript and TypeScript methods and class fields holding functions, type aliases below the top level, and Rust `macro_rules!` and constants in `impl` blocks. On 15 public repositories, the share of definitions whose removal is seen rose from 50–88% to 87–100%.
