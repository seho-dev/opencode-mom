// Domain-grouped module tree. `#[path]` keeps every historical `crate::<module>`
// path stable so internal and external callers are untouched. Files live in
// cohesive group directories; module identity stays flat at the crate root.

// --- Storage: config file parsing, atomic writes, secrets at rest -------------
#[path = "storage/document.rs"]
pub mod document;
#[path = "storage/jsonc.rs"]
pub mod jsonc;
#[path = "storage/private_file.rs"]
pub mod private_file;
#[path = "storage/protected_data.rs"]
pub mod protected_data;
#[path = "storage/resource_file.rs"]
pub mod resource_file;

// --- Agents: agent catalog, markdown documents, references --------------------
#[path = "agents/agent_sources.rs"]
pub mod agent_sources;
pub mod agents;
#[path = "agents/agents_md.rs"]
pub mod agents_md;
#[path = "agents/model_ref.rs"]
pub mod model_ref;
#[path = "agents/refs.rs"]
pub mod refs;

// --- Config: model groups, projection, presets --------------------------------
#[path = "config/groups.rs"]
pub mod groups;
#[path = "config/models.rs"]
pub mod models;
#[path = "config/projection.rs"]
pub mod projection;
#[path = "config/slim_presets.rs"]
pub mod slim_presets;

// --- Resources: skills, MCP, custom commands, behavior ------------------------
#[path = "resources/behavior.rs"]
pub mod behavior;
#[path = "resources/custom_commands.rs"]
pub mod custom_commands;
#[path = "resources/mcp.rs"]
pub mod mcp;
#[path = "resources/skills.rs"]
pub mod skills;

// --- Infra: errors, paths, background work, updates ---------------------------
#[path = "infra/accepted_work.rs"]
pub mod accepted_work;
#[path = "infra/error.rs"]
pub mod error;
#[path = "infra/paths.rs"]
pub mod paths;
#[path = "infra/updates.rs"]
pub mod updates;

// --- Root: orchestration and platform hosts -----------------------------------
pub mod providers;
pub mod use_cases;

// Excluded from this refactor (owned elsewhere): http_server, logging,
// mcp_proxy, opencode.
pub mod http_server;
pub mod logging;
pub mod mcp_proxy;
pub mod opencode;
