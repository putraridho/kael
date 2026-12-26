//! ACP capability evidence. Wire defaults are interpreted only after initialization.
//! Reference: https://agentclientprotocol.com/protocol/v1/initialization

use serde_json::Value;
use super::{Acp, Agent};
use crate::{Capabilities, Capability, Evidence, Support};

pub(super) struct Negotiated {
    extra_dirs: bool,
    images: bool,
    resume: bool,
    fork: bool,
}

impl Negotiated {
    pub(super) fn read(agent: Agent, initialized: &Value) -> Self {
        let caps = &initialized["agentCapabilities"];
        Self {
            extra_dirs: caps["sessionCapabilities"]["additionalDirectories"].is_object(),
            images: caps["promptCapabilities"]["image"] == true,
            fork: caps["sessionCapabilities"]["fork"].is_object(),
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
    pub(crate) fn takes_dirs(&self) -> bool {
        self.negotiated.as_ref().is_some_and(|c| c.extra_dirs)
    }

    pub(super) fn takes_images(&self) -> bool {
        self.negotiated.as_ref().is_some_and(|c| c.images)
    }

    pub(super) fn forks(&self) -> bool {
        self.negotiated.as_ref().is_some_and(|c| c.fork)
    }

    pub(crate) fn refine_capabilities(&self, capabilities: &mut Capabilities) {
        let supported = Capability::from_legacy(true);
        let unsupported = Capability::from_legacy(false);
        capabilities.streaming = supported;
        capabilities.elicitation = supported;
        capabilities.questions = unsupported;
        capabilities.multiselect = unsupported;
        capabilities.session_create = supported;
        capabilities.session_resume = supported;
        capabilities.effort = supported;
        capabilities.models = supported;
        capabilities.usage = supported;
        capabilities.persistent_execution = unsupported;
        let Some(negotiated) = &self.negotiated else { return };
        capabilities.extra_dirs = observed(self.agent == Agent::Antigravity || negotiated.extra_dirs);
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
