#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GateVerdict {
    Pass,
    Hold,
    Fail,
}

impl GateVerdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Hold => "hold",
            Self::Fail => "fail",
        }
    }

    pub fn decide(violation: bool, complete: bool) -> Self {
        if violation {
            Self::Fail
        } else if complete {
            Self::Pass
        } else {
            Self::Hold
        }
    }
}

macro_rules! pattern {
    ($text:expr) => {{
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        RE.get_or_init(|| regex::Regex::new(concat!("(?im)", $text)).unwrap())
    }};
}
pub(super) use pattern;

// None means no valid sample. Retain the worst value across repeated reports.
pub(super) fn peak(slot: &mut Option<f64>, value: f64) {
    *slot = Some(slot.unwrap_or_default().max(value));
}

#[derive(Default)]
pub(super) struct RtEvidence {
    pub interval: bool,
    pub refused: Option<f64>,
    pub instances: Option<f64>,
    pub skipped: Option<f64>,
    pub reasons: Option<f64>,
    pub geometry: Option<f64>,
    pub misses: Option<f64>,
    pub evictions: Option<f64>,
    pub memory: Option<f64>,
    pub other_fault: bool,
}

#[derive(Default)]
pub(super) struct SyncEvidence {
    pub waits: Option<u64>,
    pub forced: Option<u64>,
    pub presents: Option<u64>,
    pub bypass: bool,
}

#[derive(Default)]
pub(super) struct MeshEvidence {
    pub stopped: Option<u64>,
    pub limit: Option<u64>,
    pub ignored: Option<u64>,
    pub dropped: Option<u64>,
    pub dispatch: Option<u64>,
    pub indirect: Option<u64>,
    pub clamp: bool,
    pub fault: bool,
}

pub(super) fn record(slot: &mut Option<u64>, value: u64) {
    *slot = Some(slot.unwrap_or_default().max(value));
}
