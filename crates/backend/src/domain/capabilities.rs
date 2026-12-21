//! Evidence about features a backend can provide.

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Support {
    #[default]
    Unknown,
    Supported,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Evidence {
    Static,
    Runtime,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Capability {
    pub support: Support,
    pub evidence: Option<Evidence>,
}

impl Capability {
    pub const fn new(support: Support, evidence: Evidence) -> Self {
        Self {
            support,
            evidence: Some(evidence),
        }
    }

    pub const fn is_supported(self) -> bool {
        matches!(self.support, Support::Supported)
    }

    pub const fn from_legacy(value: bool) -> Self {
        Self::new(
            if value {
                Support::Supported
            } else {
                Support::Unsupported
            },
            Evidence::Static,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Capabilities {
    pub streaming: Capability,
    pub steering: Capability,
    pub approvals: Capability,
    pub questions: Capability,
    pub elicitation: Capability,
    pub multiselect: Capability,
    pub session_resume: Capability,
    pub session_create: Capability,
    pub mcp: Capability,
    pub images: Capability,
    pub files: Capability,
    pub extra_dirs: Capability,
    pub effort: Capability,
    pub persistent_execution: Capability,
    pub models: Capability,
    pub usage: Capability,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_is_not_support_and_evidence_is_preserved() {
        assert!(!Capability::default().is_supported());
        let runtime = Capability::new(Support::Supported, Evidence::Runtime);
        assert!(runtime.is_supported());
        assert_eq!(runtime.evidence, Some(Evidence::Runtime));
        assert!(!Capability::from_legacy(false).is_supported());
        assert!(Capability::from_legacy(true).is_supported());
    }

    #[test]
    fn runtime_refusal_replaces_static_support_without_affecting_other_features() {
        let mut capabilities = Capabilities { extra_dirs: Capability::from_legacy(true),
            mcp: Capability::from_legacy(true), ..Default::default() };
        capabilities.extra_dirs = Capability::new(Support::Unsupported, Evidence::Runtime);
        assert!(!capabilities.extra_dirs.is_supported());
        assert!(capabilities.mcp.is_supported());
        assert_eq!(capabilities.questions.support, Support::Unknown);
        assert_eq!(capabilities.persistent_execution.support, Support::Unknown);
    }
}
