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
    ChangedManifest,
    ExcludedCommandProfile,
    ExcludedHttpUrl,
    ExcludedBrowserBinding,
    ExplicitSelectionRequired,
    MissingOrigin,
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
                .or_else(|| self.selection_message())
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
                "staged verification requires a verifiable suite manifest and no candidate executables"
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
            Self::ChangedManifest => "suite manifest changed during execution",
            _ => return None,
        })
    }

    fn selection_message(self) -> Option<&'static str> {
        Some(match self {
            Self::ExcludedCommandProfile => "excluded: command suite requires --profile",
            Self::ExcludedHttpUrl => "excluded: HTTP suite requires --url",
            Self::ExcludedBrowserBinding => "excluded: browser suite requires --url and --fixture",
            Self::ExplicitSelectionRequired => {
                "excluded: interactive browser requires explicit selection"
            }
            Self::MissingOrigin => "direct suite requires --origin",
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
                "browser traffic outside the bound origin or supported scope"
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
