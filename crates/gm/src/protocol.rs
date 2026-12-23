//! Wire protocol between `gm node` and `gm hub` (JSON over WebSocket).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeHello {
    pub name: String,
    pub kind: String,
    pub hostname: String,
    pub os: String,
    pub arch: String,
    pub cpus: u32,
    pub mem_total_mb: u64,
    pub tools: Vec<String>,
    pub agents: Vec<String>,
    pub workdir: Option<String>,
    pub version: String,
    pub labels: Vec<String>,
    /// What this node's gm can do beyond the basics (older nodes send none).
    #[serde(default)]
    pub caps: Vec<String>,
}

/// The node marks an agent's job and runs jobs with a secrets stage.
pub const CAP_JOB_SECRETS: &str = "job-secrets";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Metrics {
    pub cpu_usage: f32,
    pub mem_used_mb: u64,
    pub load: f64,
    #[serde(default)]
    pub disk_total_mb: u64,
    #[serde(default)]
    pub disk_used_mb: u64,
    #[serde(default)]
    pub gittem_used_mb: u64,
    /// Gittem's own processes: percent of the whole machine's CPU, and memory (older nodes send none).
    #[serde(default)]
    pub gittem_cpu: Option<f32>,
    #[serde(default)]
    pub gittem_mem_mb: Option<u64>,
}

/// Messages sent by a node to the hub.
#[expect(
    clippy::large_enum_variant,
    reason = "Hello is much bigger than the rest, but a node sends it once per connection"
)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NodeMsg {
    Hello(NodeHello),
    Heartbeat(Metrics),
    JobStarted { job_id: String },
    JobLog { job_id: String, stream: String, text: String },
    JobDone { job_id: String, exit_code: Option<i32>, cancelled: bool },
}

/// Messages sent by the hub to a node.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HubMsg {
    Welcome {
        node_id: String,
    },
    RunJob {
        job_id: String,
        command: String,
        sync: bool,
        /// Project whose snapshot to sync (older hubs omit it: the default project).
        #[serde(default)]
        project: Option<String>,
        /// The agent that asked for the job (None: a person). Commands in it get agent rules
        /// for secrets, whatever they do to their own environment.
        #[serde(default)]
        agent: Option<String>,
        /// Run the command with this stage's secrets (`gm run --stage`).
        #[serde(default)]
        stage: Option<String>,
        /// The project's repo id, which keys the secrets store (snapshots have no git remote).
        #[serde(default)]
        repo: Option<String>,
    },
    CancelJob {
        job_id: String,
    },
}
