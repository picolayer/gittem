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
}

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
}

/// Messages sent by a node to the hub.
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
    Welcome { node_id: String },
    RunJob {
        job_id: String,
        command: String,
        sync: bool,
        /// Project whose snapshot to sync (older hubs omit it: the default project).
        #[serde(default)]
        project: Option<String>,
    },
    CancelJob { job_id: String },
}
