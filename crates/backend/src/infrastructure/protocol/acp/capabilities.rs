//! ACP capability evidence. Wire defaults are interpreted only after initialization.
//! Reference: https://agentclientprotocol.com/protocol/v1/initialization

use serde_json::Value;
use super::{Acp, Agent};
use crate::{Capabilities, Capability, Evidence, Support};

pub(super) struct Negotiated {
    extra_dirs: bool,
    images: bool,
    resume: bool,
}

impl Negotiated {
    pub(super) fn read(agent: Agent, initialized: &Value) -> Self {
        let caps = &initialized["agentCapabilities"];
        Self {
            extra_dirs: caps["sessionCapabilities"]["additionalDirectories"].is_object(),
            images: caps["promptCapabilities"]["image"] == true,
            resume: match agent {
                Agent::DeepSeek => caps["sessionCapabilities"]["resume"].is_object(),
                _ => caps["loadSession"] == true,
            },
        }
    }
}

fn observed(supported: bool) -> Capability {
    Capability::new(if supported { Support::Supported } else { Support::Unsupported }, Evidence::Runtime)
}

impl Acp {
    pub(super) fn takes_dirs(&self) -> bool {
        self.negotiated.as_ref().is_some_and(|c| c.extra_dirs)
    }

    pub(super) fn takes_images(&self) -> bool {
        self.negotiated.as_ref().is_some_and(|c| c.images)
    }

    pub(crate) fn refine_capabilities(&self, capabilities: &mut Capabilities) {
        capabilities.persistent_execution = Capability::from_legacy(false);
        let Some(negotiated) = &self.negotiated else { return };
        capabilities.extra_dirs = observed(negotiated.extra_dirs);
        capabilities.images = observed(negotiated.images);
        capabilities.session_resume = observed(negotiated.resume);
        capabilities.session_create = observed(true);
        if self.mcp_refused.is_some() {
            capabilities.mcp = observed(false);
        } else if self.active && self.session.is_some() && !self.mcp_servers.is_empty() {
            capabilities.mcp = observed(true);
        }
    }
}
