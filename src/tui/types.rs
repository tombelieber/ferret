use crate::control::ProtectedReason;

pub type NodeId = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TuiTab {
    #[default]
    Live,
    Advisor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TuiSortMode {
    #[default]
    Heat,
    Cpu,
    Gpu,
    Memory,
}

impl TuiSortMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Heat => Self::Cpu,
            Self::Cpu => Self::Gpu,
            Self::Gpu => Self::Memory,
            Self::Memory => Self::Heat,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Heat => "Heat",
            Self::Cpu => "CPU",
            Self::Gpu => "GPU",
            Self::Memory => "RAM",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuiTarget {
    pub pid: u32,
    pub start_time_seconds: u64,
    /// Frozen evidence shown at confirmation time. Execution must not replace
    /// these fields with data from a later process snapshot.
    pub label: String,
    pub command: String,
    pub cwd: Option<String>,
    pub owner_uid: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TuiNode {
    pub id: NodeId,
    pub label: String,
    pub cpu_percent: f64,
    pub gpu_percent: Option<f64>,
    pub runtime: String,
    pub rss: String,
    pub memory_bytes: u64,
    pub memory_trend: String,
    pub confidence: String,
    pub evidence: Vec<String>,
    pub target: Option<TuiTarget>,
    pub protected_reason: Option<ProtectedReason>,
    pub children: Vec<TuiNode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Empty,
    Checked,
    Partial,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuiKey {
    Up,
    Down,
    Right,
    Left,
    Space,
    Delete,
    Backspace,
    Enter,
    Esc,
    PageUp,
    PageDown,
    Export,
    Quit,
    Tab,
    Sort,
    Pause,
    FilterStart,
    FilterChar(char),
    FilterBackspace,
    RefreshAdvisor,
    Help,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirmation {
    pub targets: Vec<TuiTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuiOutcome {
    pub success: bool,
    pub summary: String,
    pub measurements: Vec<(String, String, String)>,
    pub details: Vec<String>,
    pub respawn: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TuiAction {
    None,
    Exit,
    OpenedConfirmation,
    CancelledConfirmation,
    Confirmed(Confirmation),
    ExportRequested,
    RefreshAdvisorRequested,
}
