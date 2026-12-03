use std::fmt;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Diagnostic {
    InvalidManifest,
    VerificationRequired,
    InvalidVerification,
    UnsupportedCandidate,
    StaleCandidate,
    FixturePolicy,
    BrowserScopeDenied,
    BrowserOriginDenied,
    BrowserRequestLimit,
    CandidateAttempted,
    MissingBinding,
    BindingMismatch,
    ExcludedNoBinding,
    ExplicitSelectionRequired,
    SequentialRequired,
    NoEligibleSuites,
    UnknownSelector,
    AmbiguousSelector,
    FixtureUnavailable,
    PlatformUnavailable,
    PreconditionFailed,
    SetupFailed,
    AuthEnvironment,
    AuthLoginTransport,
    AuthLoginStatus,
    AuthToken,
    AuthDestination,
    TransportFailed,
    InteractionFailed,
    SupervisionFailed,
    InvalidRecipeResult,
    AssertionMismatch,
    CleanupFailed,
    Cancelled,
    ProvenanceUnavailable,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            self.preflight_message()
                .or_else(|| self.auth_message())
                .unwrap_or_else(|| self.replay_message()),
        )
    }
}

impl Diagnostic {
    fn preflight_message(self) -> Option<&'static str> {
        Some(match self {
            Self::InvalidManifest => "invalid or unsupported suite manifest",
            Self::VerificationRequired => "suite verification evidence required",
            Self::InvalidVerification => "invalid or mismatched suite verification",
            Self::UnsupportedCandidate => {
                "staged verification requires a supported version-4 manifest and no candidate executables"
            }
            Self::StaleCandidate => {
                "staged candidate or covered inputs are invalid or changed (including fixture policy)"
            }
            Self::FixturePolicy => {
                "invalid operator fixture policy, binding, step scope, or required cleanup"
            }
            Self::CandidateAttempted => "candidate already attempted or could not be reserved",
            Self::MissingBinding => "required binding missing",
            Self::BindingMismatch => "binding is invalid or does not match",
            Self::ExcludedNoBinding => "excluded: no binding for this format",
            Self::ExplicitSelectionRequired => {
                "excluded: interactive browser requires explicit selection"
            }
            Self::SequentialRequired => "interactive browser requires sequential mode",
            Self::NoEligibleSuites => "no eligible suites",
            Self::UnknownSelector => "unknown suite or scenario ID",
            Self::AmbiguousSelector => "ambiguous suite or scenario ID",
            _ => return None,
        })
    }

    fn auth_message(self) -> Option<&'static str> {
        Some(match self {
            Self::AuthEnvironment => "authentication environment input missing or invalid",
            Self::AuthLoginTransport => "authentication login request failed",
            Self::AuthLoginStatus => "authentication login returned an unexpected HTTP status",
            Self::AuthToken => "authentication token missing or invalid",
            Self::AuthDestination => "authentication request destination not allowed",
            _ => return None,
        })
    }

    fn replay_message(self) -> &'static str {
        match self {
            Self::FixtureUnavailable => "fixture unavailable",
            Self::BrowserScopeDenied => "browser traffic outside operator fixture policy",
            Self::BrowserOriginDenied => {
                "browser traffic outside saved browser origin or supported scope"
            }
            Self::BrowserRequestLimit => "browser request limit exceeded",
            Self::PlatformUnavailable => "platform unavailable",
            Self::PreconditionFailed => "precondition failed",
            Self::SetupFailed => "setup failed",
            Self::TransportFailed => "transport failed",
            Self::InteractionFailed => "browser interaction failed",
            Self::SupervisionFailed => "process supervision failed",
            Self::InvalidRecipeResult => "invalid recipe result",
            Self::AssertionMismatch => "assertion mismatch",
            Self::CleanupFailed => "cleanup failed",
            Self::Cancelled => "run cancelled",
            Self::ProvenanceUnavailable => "Git provenance unavailable",
            _ => unreachable!("diagnostic is rendered separately"),
        }
    }
}
