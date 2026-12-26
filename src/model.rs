use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SCHEMA_VERSION: &str = "0.2.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticCategory {
    TraitBound,
    AsyncSend,
    BorrowConflict,
    OwnershipMove,
    Lifetime,
    Other,
}

impl DiagnosticCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TraitBound => "trait_bound",
            Self::AsyncSend => "async_send",
            Self::BorrowConflict => "borrow_conflict",
            Self::OwnershipMove => "ownership_move",
            Self::Lifetime => "lifetime",
            Self::Other => "other",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::TraitBound => "TRAIT",
            Self::AsyncSend => "SEND",
            Self::BorrowConflict => "BORROW",
            Self::OwnershipMove => "MOVE",
            Self::Lifetime => "LIFE",
            Self::Other => "OTHER",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::TraitBound => "Trait Bound",
            Self::AsyncSend => "Async Send/Sync",
            Self::BorrowConflict => "Borrow Conflict",
            Self::OwnershipMove => "Ownership / Move",
            Self::Lifetime => "Lifetime",
            Self::Other => "Other",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    Exact,
    Heuristic,
}

impl Confidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Heuristic => "heuristic",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SourceLocation {
    pub file: String,
    pub line_start: usize,
    pub line_end: usize,
    pub column_start: usize,
    pub column_end: usize,
}

impl SourceLocation {
    pub fn normalized_file(&self) -> String {
        self.file.replace('\\', "/")
    }

    pub fn display_short(&self) -> String {
        format!(
            "{}:{}:{}",
            self.normalized_file(),
            self.line_start,
            self.column_start
        )
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawDiagnosticCode {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub explanation: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawSpanText {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub highlight_start: usize,
    #[serde(default)]
    pub highlight_end: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawSpan {
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub byte_start: usize,
    #[serde(default)]
    pub byte_end: usize,
    #[serde(default)]
    pub line_start: usize,
    #[serde(default)]
    pub line_end: usize,
    #[serde(default)]
    pub column_start: usize,
    #[serde(default)]
    pub column_end: usize,
    #[serde(default)]
    pub is_primary: bool,
    #[serde(default)]
    pub text: Vec<RawSpanText>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub suggested_replacement: Option<String>,
    #[serde(default)]
    pub suggestion_applicability: Option<String>,
}

impl RawSpan {
    pub fn to_location(&self) -> SourceLocation {
        SourceLocation {
            file: self.file_name.clone(),
            line_start: self.line_start,
            line_end: self.line_end,
            column_start: self.column_start,
            column_end: self.column_end,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawDiagnostic {
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub code: Option<RawDiagnosticCode>,
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub spans: Vec<RawSpan>,
    #[serde(default)]
    pub children: Vec<RawDiagnostic>,
    #[serde(default)]
    pub rendered: Option<String>,
}

impl RawDiagnostic {
    pub fn code_str(&self) -> Option<&str> {
        self.code
            .as_ref()
            .map(|c| c.code.as_str())
            .filter(|s| !s.is_empty())
    }

    pub fn primary_span(&self) -> Option<&RawSpan> {
        self.spans
            .iter()
            .find(|s| s.is_primary)
            .or_else(|| self.spans.first())
    }
}

#[derive(Debug, Clone)]
pub struct ParsedDiagnostic {
    pub raw: RawDiagnostic,
    pub package: Option<String>,
    pub target: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObligationFrameKind {
    LeafMissingTrait,
    AsyncAwaitPoint,
    StructField,
    ConditionalImpl,
    WrapperImpl,
    BoundRequirement,
    HiddenRedundant,
    HelpNote,
}

impl ObligationFrameKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::LeafMissingTrait => "root",
            Self::AsyncAwaitPoint => "await",
            Self::StructField => "field",
            Self::ConditionalImpl => "impl",
            Self::WrapperImpl => "wrapper",
            Self::BoundRequirement => "bound",
            Self::HiddenRedundant => "hidden",
            Self::HelpNote => "help",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObligationFrame {
    pub index: usize,
    pub kind: ObligationFrameKind,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<SourceLocation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObligationTree {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leaf_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leaf_trait: Option<String>,
    pub leaf_reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enclosing_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub await_binding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_site: Option<SourceLocation>,
    pub frames: Vec<ObligationFrame>,
    pub hidden_redundant_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineEventKind {
    Decl,
    ImmBorrowStart,
    MutBorrowStart,
    BorrowUse,
    Move,
    Drop,
    Escape,
    LifetimeBound,
    Conflict,
}

impl TimelineEventKind {
    pub fn short_tag(self) -> &'static str {
        match self {
            Self::Decl => "decl",
            Self::ImmBorrowStart => "imm-borrow",
            Self::MutBorrowStart => "mut-borrow",
            Self::BorrowUse => "last-use",
            Self::Move => "move",
            Self::Drop => "drop",
            Self::Escape => "escape",
            Self::LifetimeBound => "lifetime",
            Self::Conflict => "conflict",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineEvent {
    pub line: usize,
    pub column_start: usize,
    pub column_end: usize,
    pub kind: TimelineEventKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding: Option<String>,
    pub label: String,
    pub is_primary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameworkInsight {
    pub framework: String,
    pub pattern: String,
    pub diagnosis: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineLane {
    pub lane_id: usize,
    pub kind: String,
    pub label: String,
    pub start_line: usize,
    pub end_line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineRow {
    pub line: usize,
    pub source: String,
    pub gutter: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caret_line: Option<String>,
    pub annotations: Vec<String>,
    pub is_conflict: bool,
    pub is_highlighted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BorrowTimeline {
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding: Option<String>,
    pub start_line: usize,
    pub end_line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflict_line: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lanes: Vec<TimelineLane>,
    pub events: Vec<TimelineEvent>,
    pub rows: Vec<TimelineRow>,
    pub window_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AstContext {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enclosing_item: Option<String>,
    pub is_async: bool,
    pub existing_derives: Vec<String>,
    pub target_struct_fields: Vec<String>,
    pub await_lines: Vec<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_origin: Option<String>,
    pub snippet_start_line: usize,
    pub snippet_lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompilerSuggestion {
    pub message: String,
    pub file: String,
    pub line_start: usize,
    pub line_end: usize,
    pub replacement: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applicability: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixStrategy {
    pub rank: u8,
    pub title: String,
    pub idiomatic_level: String,
    pub summary: String,
    pub trade_off: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_hint: Option<String>,
    pub confidence: Confidence,
    pub from_compiler: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalyzedDiagnostic {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub level: String,
    pub category: DiagnosticCategory,
    pub title: String,
    pub root_cause: String,
    pub confidence: Confidence,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_location: Option<SourceLocation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub obligation_tree: Option<ObligationTree>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub borrow_timeline: Option<BorrowTimeline>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ast_context: Option<AstContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framework_insight: Option<FrameworkInsight>,
    pub compiler_suggestions: Vec<CompilerSuggestion>,
    pub fixes: Vec<FixStrategy>,
    pub raw_rendered: String,
    pub raw_line_count: usize,
    pub xray_line_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticGroup {
    pub group_id: String,
    pub category: DiagnosticCategory,
    pub root_cause_key: String,
    pub headline: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leaf_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leaf_trait: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_location: Option<SourceLocation>,
    pub diagnostic_ids: Vec<String>,
    pub affected_locations: Vec<SourceLocation>,
    pub count: usize,
    pub fixes: Vec<FixStrategy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenStats {
    pub raw_lines: usize,
    pub xray_lines: usize,
    pub raw_chars: usize,
    pub xray_chars: usize,
    pub raw_est_tokens: usize,
    pub xray_est_tokens: usize,
    pub reduction_percent: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XrayReport {
    pub schema_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_root: Option<String>,
    pub total_errors: usize,
    pub total_warnings: usize,
    pub group_count: usize,
    pub token_stats: TokenStats,
    pub category_counts: BTreeMap<String, usize>,
    pub groups: Vec<DiagnosticGroup>,
    pub diagnostics: Vec<AnalyzedDiagnostic>,
}
