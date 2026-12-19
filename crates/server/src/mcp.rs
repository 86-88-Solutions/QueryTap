//! The read-only MCP server at `/v1/mcp`. Any token or sign-in may use it, and it always shows
//! what a viewer sees, whatever the caller's role.

use querytap_core::Core;
use querytap_mcp::{Host, Info};

use crate::App;

impl Host for App {
    fn core(&self) -> &Core {
        &self.core
    }

    fn info(&self) -> Info {
        Info {
            name: "querytapd",
            version: env!("CARGO_PKG_VERSION"),
        }
    }

    fn authorize(&self, token: &str) -> Option<String> {
        crate::auth::check(&self.core.store(), token, querytap_core::now_ms(), None).map(|c| c.name)
    }

    /// Tool calls send captured data to an AI assistant, so they go in the audit log.
    fn called(&self, caller: &str, tool: &str) {
        self.audit(caller, "mcp.call", tool, None);
    }
}
