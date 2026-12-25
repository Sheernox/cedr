//! `routes.toml`: harnesses, readings sources and routes (docs/route.md, Config).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result, io_err, parse_err, toml_err};
use crate::pick::Size;
use crate::pool::State;
use crate::switches::{Product, Switches};

pub const CONFIG_VERSION: i64 = 1;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: i64,
    #[serde(default)]
    pub evaluation: Option<Evaluation>,
    #[serde(default)]
    pub thresholds: Thresholds,
    #[serde(default)]
    pub orchestrator: Option<Orchestrator>,
    #[serde(default)]
    pub harnesses: BTreeMap<String, Harness>,
    /// How accounts of one vendor are chosen between (docs/route.md, Accounts).
    #[serde(default)]
    pub accounts: Accounts,
    #[serde(default)]
    pub model_windows: BTreeMap<String, ModelWindow>,
    #[serde(default)]
    pub readings: Vec<ReadingsSource>,
    #[serde(default)]
    pub routes: BTreeMap<String, Route>,
    #[serde(default)]
    pub sync: Option<Sync>,
    #[serde(default)]
    pub machine: Option<Machine>,
    /// Products switched off as a whole (docs/switches.md). Never a key of this file: a session
    /// fills it in, so a repository's or an organization's routes cannot set it.
    #[serde(skip)]
    pub switches: Switches,
}

/// What this machine has, whatever the routes assume (docs/route.md, Machine checks). Local only.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Machine {
    #[serde(default)]
    pub grants: BTreeMap<String, std::collections::BTreeSet<Grant>>,
    /// Harnesses this machine's person does not have; unknown names only warn.
    #[serde(default)]
    pub skip: Vec<String>,
    /// How the app names this machine; default the host name up to its first dot.
    pub name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
pub enum Grant {
    #[serde(rename = "cyber.defense")]
    Defense,
    #[serde(rename = "cyber.offense")]
    Offense,
}

impl std::str::FromStr for Grant {
    type Err = String;
    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        match value {
            "cyber.defense" => Ok(Self::Defense),
            "cyber.offense" => Ok(Self::Offense),
            _ => Err(format!("unsupported grant {value:?}")),
        }
    }
}

impl std::fmt::Display for Grant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Defense => f.write_str("cyber.defense"),
            Self::Offense => f.write_str("cyber.offense"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Focus {
    Security,
}

/// Sync with the cedr.dev app (docs/route.md, Sync).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sync {
    pub org: String,
    #[serde(default)]
    pub routes: RoutesFrom,
    pub url: Option<String>,
    /// Sync in the background after picks, verdicts and status line captures.
    #[serde(default = "default_true")]
    pub auto: bool,
}

pub const DEFAULT_API_URL: &str = "https://api.cedr.dev/v1";

impl Sync {
    pub fn url(&self) -> &str {
        self.url
            .as_deref()
            .unwrap_or(DEFAULT_API_URL)
            .trim_end_matches('/')
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoutesFrom {
    #[default]
    Local,
    Org,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evaluation {
    pub last: Option<String>,
    #[serde(default = "default_stale_days")]
    pub stale_days: i64,
    #[serde(default)]
    pub models: Vec<String>,
    /// What a pick does with a family's newest version that `models` does not list.
    #[serde(default)]
    pub preview: Preview,
}

/// How a pick treats a version the last evaluation did not list (docs/route.md, Preview versions).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preview {
    /// Hold it back, except for small picks, which collect its verdicts.
    #[default]
    Trial,
    /// Always use the newest evaluated version.
    Hold,
    /// Use the newest version whatever the evaluation lists.
    Use,
}

fn default_stale_days() -> i64 {
    35
}

/// One layer of plan thresholds; what it leaves unset comes from the layer below (docs/route.md,
/// Thresholds).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thresholds {
    pub fresh_seconds: Option<i64>,
    pub session_conserve: Option<f64>,
    pub weekly_conserve: Option<f64>,
    pub out: Option<f64>,
    pub session_out: Option<f64>,
    pub weekly_out: Option<f64>,
    pub conserve_sizes: Option<Vec<Size>>,
    pub unknown_sizes: Option<Vec<Size>>,
}

impl Thresholds {
    fn validate(&self, label: &str) -> std::result::Result<(), String> {
        for (key, v) in [
            ("session_conserve", self.session_conserve),
            ("weekly_conserve", self.weekly_conserve),
            ("out", self.out),
            ("session_out", self.session_out),
            ("weekly_out", self.weekly_out),
        ] {
            if let Some(v) = v
                && !(0.0..=100.0).contains(&v)
            {
                return Err(format!("{label}.{key} {v} must be between 0 and 100"));
            }
        }
        match self.fresh_seconds {
            Some(s) if s < 0 => Err(format!("{label}.fresh_seconds {s} must not be negative")),
            _ => Ok(()),
        }
    }
}

/// The thresholds in force for a plan or route once the layers are applied.
#[derive(Debug, Clone)]
pub struct Limits {
    pub fresh_seconds: i64,
    pub session_conserve: f64,
    pub weekly_conserve: f64,
    pub session_out: f64,
    pub weekly_out: f64,
    pub conserve_sizes: Vec<Size>,
    pub unknown_sizes: Vec<Size>,
    /// The layer each key came from; a key not here is the default.
    from: BTreeMap<&'static str, &'static str>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            fresh_seconds: 600,
            session_conserve: 85.0,
            weekly_conserve: 85.0,
            session_out: 90.0,
            weekly_out: 90.0,
            conserve_sizes: vec![Size::Small],
            unknown_sizes: vec![Size::Small, Size::Medium],
            from: BTreeMap::new(),
        }
    }
}

/// One threshold in force and the layer that set it, for `cedr route thresholds` and `show`.
#[derive(Debug, Clone, Serialize)]
pub struct LimitRow {
    pub key: &'static str,
    pub value: serde_json::Value,
    pub from: &'static str,
}

impl Limits {
    fn apply(&mut self, layer: &Thresholds, name: &'static str) {
        fn set<T: Clone>(
            from: &mut BTreeMap<&'static str, &'static str>,
            name: &'static str,
            key: &'static str,
            field: &mut T,
            value: &Option<T>,
        ) {
            if let Some(v) = value {
                *field = v.clone();
                from.insert(key, name);
            }
        }
        let f = &mut self.from;
        set(
            f,
            name,
            "fresh_seconds",
            &mut self.fresh_seconds,
            &layer.fresh_seconds,
        );
        set(
            f,
            name,
            "session_conserve",
            &mut self.session_conserve,
            &layer.session_conserve,
        );
        set(
            f,
            name,
            "weekly_conserve",
            &mut self.weekly_conserve,
            &layer.weekly_conserve,
        );
        set(f, name, "session_out", &mut self.session_out, &layer.out);
        set(f, name, "weekly_out", &mut self.weekly_out, &layer.out);
        set(
            f,
            name,
            "session_out",
            &mut self.session_out,
            &layer.session_out,
        );
        set(
            f,
            name,
            "weekly_out",
            &mut self.weekly_out,
            &layer.weekly_out,
        );
        set(
            f,
            name,
            "conserve_sizes",
            &mut self.conserve_sizes,
            &layer.conserve_sizes,
        );
        set(
            f,
            name,
            "unknown_sizes",
            &mut self.unknown_sizes,
            &layer.unknown_sizes,
        );
    }

    /// Whether a plan in `state` takes work of `size`.
    pub fn takes(&self, state: State, size: Size) -> bool {
        match state {
            State::Ready => true,
            State::Conserve => self.conserve_sizes.contains(&size),
            State::Unknown => self.unknown_sizes.contains(&size),
            State::Out | State::Absent => false,
        }
    }

    pub fn rows(&self) -> Vec<LimitRow> {
        let row = |key: &'static str, value: serde_json::Value| LimitRow {
            key,
            value,
            from: self.from.get(key).copied().unwrap_or("default"),
        };
        vec![
            row("fresh_seconds", self.fresh_seconds.into()),
            row("session_conserve", self.session_conserve.into()),
            row("weekly_conserve", self.weekly_conserve.into()),
            row("session_out", self.session_out.into()),
            row("weekly_out", self.weekly_out.into()),
            row("conserve_sizes", serde_json::json!(self.conserve_sizes)),
            row("unknown_sizes", serde_json::json!(self.unknown_sizes)),
        ]
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Orchestrator {
    pub harness: String,
    pub model: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Harness {
    #[serde(default)]
    pub grant_options: BTreeMap<Grant, BTreeMap<String, String>>,
    /// Target options each mode adds, by mode name (docs/route.md, Modes).
    #[serde(default)]
    pub mode_options: BTreeMap<String, BTreeMap<String, OptionValue>>,
    #[serde(default)]
    pub expect: Vec<String>,
    pub effort_option: Option<String>,
    pub t3: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub brief_prefix: String,
    /// Model ids to resolve against when no readings source lists any.
    #[serde(default)]
    pub models: Vec<String>,
    /// How the harness is paid for: a plan with limit windows, or an API key billed per token.
    #[serde(default)]
    pub billing: Billing,
    /// The program this harness runs; a machine without it has the harness absent.
    pub command: Option<String>,
    /// The built-in reader the plan's usage should come from, for the stale machine file check.
    pub reader: Option<ReaderKind>,
    /// Overrides `[thresholds]` for this plan.
    #[serde(default)]
    pub thresholds: Thresholds,
    /// The account group this harness belongs to; its own id when unset.
    pub account: Option<String>,
    /// False pauses the harness: every pick and council skips it.
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    /// Higher is used first under `fill-first`.
    #[serde(default)]
    pub priority: i64,
    /// Share under `weighted`, plan size under `headroom`, 1 to 1000.
    #[serde(default = "one")]
    pub weight: i64,
    /// Model families or ids this account never takes.
    #[serde(default)]
    pub exclude_models: Vec<String>,
}

/// A T3 target option value a mode sets: a switch or a choice.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum OptionValue {
    Switch(bool),
    Choice(String),
}

impl OptionValue {
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            OptionValue::Switch(b) => serde_json::Value::Bool(*b),
            OptionValue::Choice(s) => serde_json::Value::String(s.clone()),
        }
    }
}

/// A mode name: lowercase letters, digits and `-`, starting with a letter.
pub fn valid_mode_name(name: &str) -> bool {
    name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn enabled_by_default() -> bool {
    true
}

fn one() -> i64 {
    1
}

/// How a group's accounts are narrowed to one before the tier is ranked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Strategy {
    /// No narrowing: every account competes on plan use.
    #[default]
    Balanced,
    FillFirst,
    RoundRobin,
    Weighted,
    /// The most room before the plan's stop, times its `weight`.
    Headroom,
    /// The weekly window that resets first, so its room is used before it is lost.
    SoonestReset,
}

impl Strategy {
    pub fn as_str(self) -> &'static str {
        match self {
            Strategy::Balanced => "balanced",
            Strategy::FillFirst => "fill-first",
            Strategy::RoundRobin => "round-robin",
            Strategy::Weighted => "weighted",
            Strategy::Headroom => "headroom",
            Strategy::SoonestReset => "soonest-reset",
        }
    }
}

/// What `weighted` measures against each account's `weight`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WeighBy {
    /// Picks on this machine, each counting one.
    #[default]
    Picks,
    /// Picks on this machine, counted by work size.
    Size,
    /// The plan's own use, which every machine sharing the account reads alike.
    Use,
}

impl WeighBy {
    pub fn as_str(self) -> &'static str {
        match self {
            WeighBy::Picks => "picks",
            WeighBy::Size => "size",
            WeighBy::Use => "use",
        }
    }
}

/// The longest look back at this machine's picks: 30 days.
const MAX_WEIGH_HOURS: i64 = 720;

/// A length of time in `[accounts]`: `0` (off) or whole minutes or hours such as `15m` or `2h`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Span(u32, SpanUnit);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum SpanUnit {
    #[default]
    Minutes,
    Hours,
}

impl Span {
    pub fn is_off(self) -> bool {
        self.0 == 0
    }

    pub fn duration(self) -> chrono::Duration {
        match self.1 {
            SpanUnit::Minutes => chrono::Duration::minutes(i64::from(self.0)),
            SpanUnit::Hours => chrono::Duration::hours(i64::from(self.0)),
        }
    }

    pub fn parse(text: &str) -> std::result::Result<Span, String> {
        let bad =
            || format!("{text:?} must be 0 or a whole number with m or h, like \"15m\" or \"2h\"");
        if text == "0" {
            return Ok(Span::default());
        }
        let (digits, unit) = match text.char_indices().last() {
            Some((at, 'm')) => (&text[..at], SpanUnit::Minutes),
            Some((at, 'h')) => (&text[..at], SpanUnit::Hours),
            _ => return Err(bad()),
        };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        Ok(Span(digits.parse().map_err(|_| bad())?, unit))
    }
}

impl<'de> Deserialize<'de> for Span {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Span, D::Error> {
        let text = String::deserialize(d)?;
        Span::parse(&text).map_err(serde::de::Error::custom)
    }
}

impl std::fmt::Display for Span {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.0, self.1) {
            (0, _) => f.write_str("0"),
            (n, SpanUnit::Minutes) => write!(f, "{n}m"),
            (n, SpanUnit::Hours) => write!(f, "{n}h"),
        }
    }
}

/// `[accounts]`: how a vendor's several plans share its work.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Accounts {
    #[serde(default)]
    pub strategy: Strategy,
    /// How long a harness named in `avoid` rests; off by default.
    #[serde(default)]
    pub cooldown: Span,
    /// How long one session's picks stay on the account they started on; off by default.
    #[serde(default)]
    pub affinity: Span,
    /// What `weighted` counts; `picks` when unset.
    pub weigh_by: Option<WeighBy>,
    /// How far back `weighted` counts picks; 24 hours when unset.
    pub weigh_over: Option<Span>,
    #[serde(default)]
    pub groups: BTreeMap<String, AccountGroup>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountGroup {
    pub strategy: Option<Strategy>,
    pub weigh_by: Option<WeighBy>,
    pub weigh_over: Option<Span>,
}

/// The built-in readers a harness can name as its usage source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum ReaderKind {
    #[serde(rename = "codex")]
    Codex,
    #[serde(rename = "muse")]
    Muse,
    #[serde(rename = "grok")]
    Grok,
    #[serde(rename = "claude-statusline")]
    ClaudeStatusline,
}

impl ReaderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ReaderKind::Codex => "codex",
            ReaderKind::Muse => "muse",
            ReaderKind::Grok => "grok",
            ReaderKind::ClaudeStatusline => "claude-statusline",
        }
    }
}

impl ReadingsSource {
    /// The built-in reader kind and the harness it reads, for the stale machine file check.
    /// The source's `kind` as configured.
    pub fn kind(&self) -> &'static str {
        match self {
            ReadingsSource::Http { .. } => "http",
            ReadingsSource::File { .. } => "file",
            ReadingsSource::Command { .. } => "command",
            ReadingsSource::T3 => "t3",
            ReadingsSource::Codex { .. } => "codex",
            ReadingsSource::ClaudeStatusline { .. } => "claude-statusline",
            ReadingsSource::Muse { .. } => "muse",
            ReadingsSource::Grok { .. } => "grok",
        }
    }

    pub fn built_in(&self) -> Option<(ReaderKind, &str)> {
        match self {
            ReadingsSource::Codex { harness, .. } => Some((ReaderKind::Codex, harness)),
            ReadingsSource::Muse { harness, .. } => Some((ReaderKind::Muse, harness)),
            ReadingsSource::Grok { harness, .. } => Some((ReaderKind::Grok, harness)),
            ReadingsSource::ClaudeStatusline { harness, .. } => {
                Some((ReaderKind::ClaudeStatusline, harness))
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Billing {
    #[default]
    Plan,
    Api,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelWindow {
    pub harness: String,
    pub model: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "lowercase")]
pub enum ReadingsSource {
    Http {
        url: String,
        #[serde(default = "default_cache_seconds")]
        cache_seconds: i64,
    },
    File {
        path: PathBuf,
    },
    Command {
        command: Vec<String>,
        #[serde(default = "default_cache_seconds")]
        cache_seconds: i64,
    },
    /// Plan usage and models T3 Code last read for the plans it runs (docs/route.md, Built-in readers).
    T3,
    /// Plan usage and models from `codex app-server`.
    Codex {
        #[serde(default = "default_codex")]
        harness: String,
        #[serde(default = "default_cache_seconds")]
        cache_seconds: i64,
    },
    /// What `cedr route statusline` captured from Claude Code.
    #[serde(rename = "claude-statusline")]
    ClaudeStatusline {
        #[serde(default = "default_claude")]
        harness: String,
        /// The Claude Code config directory this harness's account signs in from, whose usage
        /// cache it reads; absolute, and only in a machine's own file, like every readings source.
        config_dir: Option<PathBuf>,
    },
    /// Plan usage from `muse usage --json`.
    Muse {
        #[serde(default = "default_muse")]
        harness: String,
        #[serde(default = "default_cache_seconds")]
        cache_seconds: i64,
    },
    /// Plan usage from `grok agent stdio`.
    Grok {
        #[serde(default = "default_grok")]
        harness: String,
        #[serde(default = "default_cache_seconds")]
        cache_seconds: i64,
    },
}

fn default_grok() -> String {
    "grok".to_string()
}

fn default_muse() -> String {
    "muse".to_string()
}

fn default_codex() -> String {
    "codex".to_string()
}

fn default_claude() -> String {
    "claude".to_string()
}

fn default_cache_seconds() -> i64 {
    60
}

/// Configured revision budget; unlimited is represented as null in merge output.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(untagged)]
pub enum Rounds {
    Count(u32),
    Unlimited(Unlimited),
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Unlimited {
    Unlimited,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fixes {
    #[default]
    Agent,
    Ask,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Advisory {
    #[default]
    Apply,
    FollowUp,
    Ask,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Spares {
    #[default]
    All,
    Quorum,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub focus: Option<Focus>,
    pub requires: Option<Vec<Grant>>,
    #[serde(default)]
    pub work: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_role")]
    pub role: String,
    #[serde(default)]
    pub council: bool,
    /// Councils only: the fewest merged reports that can pass (docs/council.md).
    pub quorum: Option<usize>,
    /// Councils only: the least severe finding that blocks; default P1.
    pub block: Option<crate::council::Severity>,
    /// Councils only: revision rounds before a blocking gate stands; default 1.
    pub rounds: Option<Rounds>,
    pub fixes: Option<Fixes>,
    pub advisory: Option<Advisory>,
    pub spares: Option<Spares>,
    /// Councils only: text reports must end with the end marker to count (docs/council.md).
    #[serde(default)]
    pub strict: bool,
    /// A cascade: the route that judges this route's work (docs/route.md, Cascade).
    pub judge: Option<String>,
    /// With `judge`: where escalated work goes; none means the orchestrator takes it.
    pub escalate: Option<String>,
    /// Overrides `[thresholds]` and the harness's thresholds for this route's picks.
    #[serde(default)]
    pub thresholds: Thresholds,
    /// Overrides `thresholds` for one plan's candidates on this route, by harness id.
    #[serde(default)]
    pub harness_thresholds: BTreeMap<String, Thresholds>,
    pub candidates: Vec<Candidate>,
}

impl Route {
    /// The council's quorum: as configured, else 2, never more than its regular members.
    pub fn quorum(&self) -> usize {
        self.quorum
            .unwrap_or(2)
            .min(self.candidates.iter().filter(|c| !c.spare).count())
    }

    /// The least severe finding that blocks the council: as configured, else P1.
    pub fn block(&self) -> crate::council::Severity {
        self.block.unwrap_or(crate::council::Severity::P1)
    }

    /// The council's revision rounds: as configured, else 1.
    pub fn rounds(&self) -> Option<u32> {
        match self.rounds {
            None => Some(1),
            Some(Rounds::Count(n)) => Some(n),
            Some(Rounds::Unlimited(_)) => None,
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_role() -> String {
    "general".to_string()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub requires: Option<Vec<Grant>>,
    #[serde(default)]
    pub spare: bool,
    pub target: String,
    #[serde(default)]
    pub effort: String,
    /// Modes the pick turns on, each from the harness's `mode_options` (docs/route.md, Modes).
    pub modes: Option<Vec<String>>,
    pub tier: Option<i64>,
    /// The work sizes this candidate takes; all of them when unset.
    pub sizes: Option<Vec<Size>>,
    /// Council seats only: other plans of the target's account group that may take this seat with
    /// the same model (docs/council.md, Shared seats).
    pub share: Option<Vec<String>>,
}

impl Candidate {
    pub fn takes_size(&self, size: Size) -> bool {
        self.sizes.as_ref().is_none_or(|s| s.contains(&size))
    }

    /// Every `<harness>/<model>` this candidate can run: its target, then each shared plan's.
    pub fn targets(&self) -> Vec<String> {
        let mut out = vec![self.target.clone()];
        if let Some((_, model)) = self.target.split_once('/') {
            for h in self.share.iter().flatten() {
                out.push(format!("{h}/{model}"));
            }
        }
        out
    }
}

/// A validated config, the file it came from, and the rules hash shown in route tags.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub config: Config,
    pub path: PathBuf,
    pub rules: String,
    pub readings_dir: PathBuf,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct GrantRow<'a> {
    pub harness: &'a str,
    pub grants: Vec<Grant>,
}

impl Config {
    /// The account group a harness belongs to.
    pub fn group_of<'a>(&'a self, harness: &'a str) -> &'a str {
        self.harnesses
            .get(harness)
            .and_then(|h| h.account.as_deref())
            .unwrap_or(harness)
    }

    /// A shared seat lists other plans of the seat's own account group, each once, on a council.
    fn validate_share(
        &self,
        id: &str,
        route: &Route,
        c: &Candidate,
        share: &[String],
    ) -> std::result::Result<(), String> {
        if !route.council || c.target == "self" {
            return Err(format!(
                "route {id}: share is for council members other than self"
            ));
        }
        if share.is_empty() {
            return Err(format!("route {id}: {} has an empty share", c.target));
        }
        let Some((seat, _)) = c.target.split_once('/') else {
            // The target check that follows reports the malformed target.
            return Ok(());
        };
        for (i, h) in share.iter().enumerate() {
            if !self.harnesses.contains_key(h) {
                return Err(format!(
                    "route {id}: {} shares with unknown harness {h:?}",
                    c.target
                ));
            }
            if h == seat || share[..i].contains(h) {
                return Err(format!("route {id}: {} names {h} more than once", c.target));
            }
            if self.group_of(h) != self.group_of(seat) {
                return Err(format!(
                    "route {id}: {} shares with {h}, which is not in account group {}",
                    c.target,
                    self.group_of(seat)
                ));
            }
        }
        Ok(())
    }

    pub fn strategy_of(&self, group: &str) -> Strategy {
        self.accounts
            .groups
            .get(group)
            .and_then(|g| g.strategy)
            .unwrap_or(self.accounts.strategy)
    }

    pub fn weigh_by(&self, group: &str) -> WeighBy {
        let own = self.accounts.groups.get(group).and_then(|g| g.weigh_by);
        own.or(self.accounts.weigh_by).unwrap_or_default()
    }

    pub fn weigh_over(&self, group: &str) -> Span {
        let own = self.accounts.groups.get(group).and_then(|g| g.weigh_over);
        own.or(self.accounts.weigh_over)
            .unwrap_or(Span(24, SpanUnit::Hours))
    }

    /// Why a route keeps its work whatever the plans say: its product is switched off.
    pub fn switched_off(&self, route: &Route) -> Option<(Product, String)> {
        let product = if route.council {
            Product::Council
        } else {
            Product::Route
        };
        self.switches.reason(product).map(|why| (product, why))
    }

    /// Whether a pick reads this machine's pick history (round-robin and weighted groups).
    pub fn uses_history(&self) -> bool {
        let counted = |s| matches!(s, Strategy::RoundRobin | Strategy::Weighted);
        counted(self.accounts.strategy)
            || self
                .accounts
                .groups
                .values()
                .any(|g| g.strategy.is_some_and(counted))
    }

    /// Whether the account state file matters: cooldowns or session affinity are on.
    pub fn uses_account_state(&self) -> bool {
        !self.accounts.cooldown.is_off() || !self.accounts.affinity.is_off()
    }

    pub fn paused(&self, harness: &str) -> bool {
        self.harnesses.get(harness).is_some_and(|h| !h.enabled)
    }

    /// Whether the harness lists the target's model (as named or as resolved) in `exclude_models`.
    pub fn excludes(&self, harness: &str, name: &str, model: &str) -> bool {
        self.harnesses.get(harness).is_some_and(|h| {
            h.exclude_models
                .iter()
                .any(|e| e == name || e == model || crate::pool::in_family(model, e))
        })
    }

    pub fn missing_grant(&self, harness: &str, required: &[Grant]) -> Option<Grant> {
        let held = self.machine.as_ref().and_then(|m| m.grants.get(harness));
        required
            .iter()
            .copied()
            .find(|g| !held.is_some_and(|set| set.contains(g)))
    }

    pub fn grant_rows(&self) -> Vec<GrantRow<'_>> {
        self.harnesses
            .keys()
            .map(|h| GrantRow {
                harness: h,
                grants: self
                    .machine
                    .as_ref()
                    .and_then(|m| m.grants.get(h))
                    .into_iter()
                    .flatten()
                    .copied()
                    .collect(),
            })
            .collect()
    }

    /// Parses and validates config text; `path` only labels errors.
    pub fn parse(text: &str, path: &Path) -> Result<Config> {
        let config: Config = toml::from_str(text).map_err(|e| toml_err(path, text, &e))?;
        // A file that takes its harnesses from the org's shared routes names them in its readers
        // and orchestrator before they are loaded; `load` checks those against the merged config.
        let overlay = config
            .sync
            .as_ref()
            .is_some_and(|s| s.routes == RoutesFrom::Org);
        config.validate(!overlay).map_err(|m| parse_err(path, m))?;
        Ok(config)
    }

    /// A candidate's modes: nonempty, not on self, no repeats, each one its harness defines.
    fn validate_modes(
        &self,
        id: &str,
        c: &Candidate,
        modes: &[String],
    ) -> std::result::Result<(), String> {
        let harness = c.target.split_once('/').map(|(h, _)| h);
        if modes.is_empty() || harness.is_none() {
            return Err(format!(
                "route {id}: {} modes must be nonempty and are not allowed on self",
                c.target
            ));
        }
        for (i, m) in modes.iter().enumerate() {
            if modes[..i].contains(m) {
                return Err(format!("route {id}: {} names mode {m:?} twice", c.target));
            }
            let defined = harness
                .and_then(|h| self.harnesses.get(h))
                .is_some_and(|h| h.mode_options.contains_key(m));
            if !defined {
                return Err(format!(
                    "route {id}: {} names mode {m:?}, which its harness's mode_options does not define",
                    c.target
                ));
            }
        }
        Ok(())
    }

    fn validate(&self, check_readers: bool) -> std::result::Result<(), String> {
        if self.version != CONFIG_VERSION {
            return Err(format!(
                "unsupported version {}; this cedr reads version {CONFIG_VERSION}",
                self.version
            ));
        }
        for (id, route) in &self.routes {
            if route.focus.is_some() && !route.council {
                return Err(format!("routes.{id}.focus is for councils only"));
            }
            if let Some(required) = &route.requires
                && (required.is_empty() || route.council)
            {
                return Err(format!(
                    "routes.{id}.requires must be nonempty and is not allowed on council routes"
                ));
            }
            if route.candidates.is_empty() {
                return Err(format!("route {id} has no candidates"));
            }
            match (route.council, route.quorum) {
                (false, Some(_)) => return Err(format!("route {id}: quorum is for councils only")),
                _ if !route.council && route.block.is_some() => {
                    return Err(format!("route {id}: block is for councils only"));
                }
                (true, Some(q))
                    if q == 0 || q > route.candidates.iter().filter(|c| !c.spare).count() =>
                {
                    return Err(format!(
                        "route {id}: quorum {q} must be between 1 and its {} candidates",
                        route.candidates.iter().filter(|c| !c.spare).count()
                    ));
                }
                _ => {}
            }
            match route.rounds {
                Some(_) if !route.council => {
                    return Err(format!("route {id}: rounds is for councils only"));
                }
                Some(Rounds::Count(r)) if r > 3 => {
                    return Err(format!("route {id}: rounds {r} must be between 0 and 3"));
                }
                _ => {}
            }
            if route.council
                && route.candidates.iter().any(|c| c.spare)
                && route
                    .candidates
                    .iter()
                    .all(|c| c.spare || c.target == "self")
            {
                return Err(format!(
                    "route {id}: a spare only stands in, so a council needs a member that is not one"
                ));
            }
            if !route.council
                && (route.fixes.is_some() || route.advisory.is_some() || route.spares.is_some())
            {
                return Err(format!(
                    "route {id}: fixes, advisory and spares are for councils only"
                ));
            }
            if !route.council && route.strict {
                return Err(format!("route {id}: strict is for councils only"));
            }
            self.validate_cascade(id, route)?;
            if route.council {
                let quorum = route.quorum();
                for size in Size::ALL {
                    let takes = route
                        .candidates
                        .iter()
                        .filter(|c| !c.spare)
                        .filter(|c| c.sizes.as_ref().is_none_or(|s| s.contains(&size)))
                        .count();
                    if takes < quorum {
                        return Err(format!(
                            "route {id}: {takes} members take {} work, below its quorum of {quorum}",
                            size.as_str()
                        ));
                    }
                }
            }
            route
                .thresholds
                .validate(&format!("routes.{id}.thresholds"))?;
            for (harness, layer) in &route.harness_thresholds {
                if !self.harnesses.contains_key(harness) {
                    return Err(format!(
                        "routes.{id}.harness_thresholds names unknown harness {harness:?}"
                    ));
                }
                layer.validate(&format!("routes.{id}.harness_thresholds.{harness}"))?;
            }
            for c in &route.candidates {
                if c.requires
                    .as_ref()
                    .is_some_and(|r| r.is_empty() || c.target == "self")
                {
                    return Err(format!(
                        "route {id}: {} requires must be nonempty and is not allowed on self",
                        c.target
                    ));
                }
                if let Some(modes) = &c.modes {
                    self.validate_modes(id, c, modes)?;
                }
                if c.spare && (!route.council || c.target == "self") {
                    return Err(format!(
                        "route {id}: spare requires a council member other than self"
                    ));
                }
                match &c.sizes {
                    Some(_) if c.target == "self" => {
                        return Err(format!("route {id}: self takes no sizes"));
                    }
                    Some(s) if s.is_empty() => {
                        return Err(format!("route {id}: {} has empty sizes", c.target));
                    }
                    _ => {}
                }
                if let Some(share) = &c.share {
                    self.validate_share(id, route, c, share)?;
                }
                if c.target == "self" {
                    if c.tier.is_some() {
                        return Err(format!(
                            "route {id}: self ends the walk, so it takes no tier"
                        ));
                    }
                    continue;
                }
                match c.target.split_once('/') {
                    Some((h, m)) if !m.is_empty() && self.harnesses.contains_key(h) => {}
                    _ => {
                        return Err(format!(
                            "route {id}: target {:?} is not self or <defined harness>/<model>",
                            c.target
                        ));
                    }
                }
            }
        }
        for (id, h) in &self.harnesses {
            for (mode, options) in &h.mode_options {
                if !valid_mode_name(mode) || options.is_empty() {
                    return Err(format!(
                        "harnesses.{id}.mode_options.{mode} needs a name of lowercase letters, digits and - and at least one option"
                    ));
                }
            }
        }
        for (id, w) in &self.model_windows {
            if !self.harnesses.contains_key(&w.harness) {
                return Err(format!(
                    "model_windows.{id}: unknown harness {:?}",
                    w.harness
                ));
            }
        }
        // Files that already set these [thresholds] keys outside the range must keep loading
        // (docs/versioning.md); the new keys and layers have no such files.
        Thresholds {
            session_out: self.thresholds.session_out,
            weekly_out: self.thresholds.weekly_out,
            ..Thresholds::default()
        }
        .validate("thresholds")?;
        for (id, h) in &self.harnesses {
            h.thresholds
                .validate(&format!("harnesses.{id}.thresholds"))?;
            if let Some(account) = &h.account
                && !self.harnesses.contains_key(account)
            {
                return Err(format!(
                    "harnesses.{id}.account {account:?} must name a defined harness"
                ));
            }
            if !(1..=1000).contains(&h.weight) {
                return Err(format!(
                    "harnesses.{id}.weight {} must be between 1 and 1000",
                    h.weight
                ));
            }
            if h.exclude_models.iter().any(|m| m.trim().is_empty()) {
                return Err(format!(
                    "harnesses.{id}.exclude_models must not hold an empty name"
                ));
            }
            if let Some(command) = &h.command {
                let ok = if Path::new(command).is_absolute() {
                    !command.chars().any(char::is_control)
                } else {
                    !command.is_empty()
                        && !command.contains(['/', '\\'])
                        && !command.chars().any(|c| c.is_whitespace() || c.is_control())
                };
                if !ok {
                    return Err(format!(
                        "harnesses.{id}.command {command:?} must be a program name or an absolute path, without arguments"
                    ));
                }
            }
        }
        let spans = std::iter::once(("accounts".to_string(), self.accounts.weigh_over)).chain(
            self.accounts
                .groups
                .iter()
                .map(|(id, g)| (format!("accounts.groups.{id}"), g.weigh_over)),
        );
        for (label, span) in spans {
            if span.is_some_and(|s| s.is_off() || s.duration().num_hours() > MAX_WEIGH_HOURS) {
                return Err(format!(
                    "{label}.weigh_over must be between 1m and {MAX_WEIGH_HOURS}h"
                ));
            }
        }
        for group in self.accounts.groups.keys() {
            if !self.harnesses.keys().any(|id| self.group_of(id) == group) {
                return Err(format!(
                    "accounts.groups.{group} is not the account group of any harness"
                ));
            }
        }
        if let Some(name) = self.machine.as_ref().and_then(|m| m.name.as_ref())
            && (name.trim().is_empty()
                || name.chars().count() > 64
                || name.chars().any(char::is_control))
        {
            return Err(format!(
                "machine.name {name:?} must be 1 to 64 characters on one line"
            ));
        }
        if let Some(o) = &self.orchestrator
            && check_readers
            && !self.harnesses.contains_key(&o.harness)
        {
            return Err(format!("orchestrator: unknown harness {:?}", o.harness));
        }
        if let Some(sync) = &self.sync
            && !is_slug(&sync.org)
        {
            return Err(format!(
                "sync.org {:?} is not an organization slug (lowercase letters, digits and hyphens)",
                sync.org
            ));
        }
        // A relative directory would depend on where cedr happens to run.
        for source in &self.readings {
            if let ReadingsSource::ClaudeStatusline {
                harness,
                config_dir: Some(dir),
            } = source
                && (!dir.is_absolute() || dir.to_string_lossy().chars().any(char::is_control))
            {
                return Err(format!(
                    "readings: claude-statusline config_dir for {harness:?} must be an absolute path"
                ));
            }
        }
        for source in self.readings.iter().filter(|_| check_readers) {
            if let ReadingsSource::Codex { harness, .. }
            | ReadingsSource::Muse { harness, .. }
            | ReadingsSource::Grok { harness, .. }
            | ReadingsSource::ClaudeStatusline { harness, .. } = source
                && !self.harnesses.contains_key(harness)
            {
                return Err(format!("readings: unknown harness {harness:?}"));
            }
        }
        Ok(())
    }

    /// The cascade rules: `judge` and `escalate` name other, non-council routes; `escalate` needs a
    /// judge; a judge is not a cascade itself; and following `escalate` never comes back.
    fn validate_cascade(&self, id: &str, route: &Route) -> std::result::Result<(), String> {
        if route.escalate.is_some() && route.judge.is_none() {
            return Err(format!("route {id}: escalate needs a judge"));
        }
        if route.council && (route.judge.is_some() || route.escalate.is_some()) {
            return Err(format!("route {id}: a council cannot be a cascade"));
        }
        for (field, name) in [("judge", &route.judge), ("escalate", &route.escalate)] {
            let Some(name) = name else { continue };
            if name == id {
                return Err(format!("route {id}: {field} names the route itself"));
            }
            let Some(other) = self.routes.get(name) else {
                return Err(format!("route {id}: {field} names unknown route {name:?}"));
            };
            if other.council {
                return Err(format!("route {id}: {field} {name:?} is a council"));
            }
            if field == "judge" && other.requires.is_some() {
                return Err(format!(
                    "routes.{name}.requires is not allowed on a judge route"
                ));
            }
            if field == "judge" && other.judge.is_some() {
                return Err(format!("route {id}: judge {name:?} is a cascade itself"));
            }
        }
        let mut seen = vec![id];
        let mut next = route.escalate.as_deref();
        while let Some(name) = next {
            if seen.contains(&name) {
                return Err(format!("route {id}: escalate comes back to {name:?}"));
            }
            seen.push(name);
            next = self.routes.get(name).and_then(|r| r.escalate.as_deref());
        }
        Ok(())
    }

    /// The thresholds in force: the defaults, then `[thresholds]`, then the harness's, then the
    /// route's, then the route's for that harness.
    pub fn limits(&self, harness: Option<&str>, route: Option<&Route>) -> Limits {
        let mut limits = Limits::default();
        limits.apply(&self.thresholds, "thresholds");
        if let Some(h) = harness.and_then(|h| self.harnesses.get(h)) {
            limits.apply(&h.thresholds, "harness");
        }
        if let Some(r) = route {
            limits.apply(&r.thresholds, "route");
            if let Some(layer) = harness.and_then(|h| r.harness_thresholds.get(h)) {
                limits.apply(layer, "route harness");
            }
        }
        limits
    }

    /// Whether `[evaluation] models` lists `harness/model`, the harness by id or alias.
    pub fn evaluated(&self, harness: &str, model: &str) -> bool {
        let Some(ev) = &self.evaluation else {
            return false;
        };
        ev.models.iter().any(|e| {
            e.split_once('/')
                .is_some_and(|(h, m)| m == model && self.harness_for(h) == Some(harness))
        })
    }

    /// The harness id a readings feed's name refers to, by id or alias.
    pub fn harness_for(&self, name: &str) -> Option<&str> {
        if let Some((id, _)) = self.harnesses.get_key_value(name) {
            return Some(id);
        }
        self.harnesses
            .iter()
            .find(|(_, h)| h.aliases.iter().any(|a| a == name))
            .map(|(id, _)| id.as_str())
    }
}

/// The first 7 hex characters of SHA-256 over a config file's bytes, shown in route tags.
pub fn rules_hash(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect::<String>()[..7]
        .to_string()
}

/// Where `cedr route sync` keeps an org's shared routes.
pub fn org_routes_path(org: &str) -> PathBuf {
    xdg_dir("XDG_CONFIG_HOME", ".config")
        .join("cedr")
        .join("org-routes")
        .join(format!("{org}.toml"))
}

/// Parses shared routes: a full config without `[[readings]]`, `[sync]` or `[machine]`, which stay on
/// each machine. A shared file must never make members' machines run a command or fetch a URL, and
/// what a machine has is for that machine to say.
pub fn parse_shared(text: &str, path: &Path) -> Result<Config> {
    let config = Config::parse(text, path)?;
    if !config.readings.is_empty() || config.sync.is_some() || config.machine.is_some() {
        return Err(parse_err(
            path,
            "shared routes cannot contain [[readings]], [sync] or [machine]; those stay in each machine's routes.toml",
        ));
    }
    // A path would let whoever edits the shared routes learn which files exist on members' machines.
    if let Some((id, _)) = config.harnesses.iter().find(|(_, h)| {
        h.command
            .as_deref()
            .is_some_and(|c| Path::new(c).is_absolute())
    }) {
        return Err(parse_err(
            path,
            format!(
                "shared routes may name harnesses.{id}.command only as a program name, not a path"
            ),
        ));
    }
    Ok(config)
}

/// Reads and validates the file at `path` alone, without the org's shared routes (for `sync`,
/// which must work before anything is pulled).
pub fn load_local(path: &Path) -> Result<Config> {
    let bytes = std::fs::read(path).map_err(io_err(path))?;
    let text = std::str::from_utf8(&bytes).map_err(|e| parse_err(path, e))?;
    Config::parse(text, path)
}

/// An organization slug: lowercase letters, digits and hyphens, so it is safe as a file name.
pub fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Reads and validates the config at `path`. With `[sync] routes = "org"`, everything but its
/// `[[readings]]`, `[sync]` and `[machine]` comes from the org's pulled shared routes, whose hash is
/// the rules hash.
pub fn load(path: &Path) -> Result<Loaded> {
    let bytes = std::fs::read(path).map_err(io_err(path))?;
    let text = std::str::from_utf8(&bytes).map_err(|e| parse_err(path, e))?;
    let config = Config::parse(text, path)?;
    let Some(sync) = config.sync.clone().filter(|s| s.routes == RoutesFrom::Org) else {
        return Ok(Loaded {
            config,
            path: path.to_path_buf(),
            rules: rules_hash(&bytes),
            readings_dir: path.parent().unwrap_or(Path::new(".")).to_path_buf(),
            warnings: Vec::new(),
        });
    };
    let org_path = org_routes_path(&sync.org);
    let org_bytes = std::fs::read(&org_path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Error::Config(format!(
            "{} uses the shared routes of {}, which are not pulled yet: run `cedr route sync`",
            path.display(),
            sync.org
        )),
        _ => io_err(&org_path)(e),
    })?;
    let org_text = std::str::from_utf8(&org_bytes).map_err(|e| parse_err(&org_path, e))?;
    // Pull rejects machine sections. A pre-existing local copy may still contain one.
    let mut warnings = Vec::new();
    let mut merged = match parse_shared(org_text, &org_path) {
        Ok(config) => config,
        Err(original) => {
            let mut doc: toml::Table =
                toml::from_str(org_text).map_err(|e| toml_err(&org_path, org_text, &e))?;
            if doc.remove("machine").is_none() {
                return Err(original);
            }
            let rules = toml::to_string(&doc).map_err(|e| parse_err(&org_path, e))?;
            warnings.push(format!(
                "{}: ignored [machine] in cached shared routes",
                org_path.display()
            ));
            parse_shared(&rules, &org_path)?
        }
    };
    merged.readings = config.readings;
    merged.sync = config.sync;
    merged.machine = config.machine;
    // Who delegates is a fact of this machine, so its own [orchestrator] wins; one naming a harness
    // the org dropped falls back to the shared one rather than breaking every pick.
    match config.orchestrator {
        Some(o) if merged.harnesses.contains_key(&o.harness) => merged.orchestrator = Some(o),
        Some(o) => warnings.push(format!(
            "{}: orchestrator harness {:?} is not in the shared routes; {}",
            path.display(),
            o.harness,
            if merged.orchestrator.is_some() {
                "using theirs"
            } else {
                "none is used"
            }
        )),
        None => {}
    }
    merged.validate(true).map_err(|m| parse_err(path, m))?;
    Ok(Loaded {
        config: merged,
        path: path.to_path_buf(),
        rules: rules_hash(&org_bytes),
        readings_dir: path.parent().unwrap_or(Path::new(".")).to_path_buf(),
        warnings,
    })
}

/// Why a routes file was selected determines whether it may supply executable machine settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Explicit,
    Env,
    Repo,
    User,
}

pub struct Located {
    pub path: PathBuf,
    pub origin: Origin,
}

pub fn user_path() -> PathBuf {
    xdg_dir("XDG_CONFIG_HOME", ".config").join("cedr/routes.toml")
}

/// Machine configuration never comes from the current checkout. Flags and environment are explicit trust choices.
pub fn machine_path(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(p) = explicit {
        return Ok(p.to_path_buf());
    }
    if let Some(p) = std::env::var_os("CEDR_ROUTES").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(p));
    }
    let user = user_path();
    if user.is_file() {
        return Ok(user);
    }
    Err(Error::Config(format!(
        "no routes.toml found for machine configuration: pass --config, set CEDR_ROUTES, or create {}; a starter file and the app's generator: https://cedr.dev/docs/route",
        user.display()
    )))
}

/// Routing preference: explicit path, environment, nearest repo override, then the user file.
pub fn locate(explicit: Option<&Path>, cwd: &Path) -> Result<Located> {
    if let Some(p) = explicit {
        return Ok(Located {
            path: p.to_path_buf(),
            origin: Origin::Explicit,
        });
    }
    if let Some(p) = std::env::var_os("CEDR_ROUTES").filter(|v| !v.is_empty()) {
        return Ok(Located {
            path: PathBuf::from(p),
            origin: Origin::Env,
        });
    }
    for dir in cwd.ancestors() {
        let candidate = dir.join(".cedr/routes.toml");
        if candidate.is_file() {
            return Ok(Located {
                path: candidate,
                origin: Origin::Repo,
            });
        }
    }
    Ok(Located {
        path: machine_path(None)?,
        origin: Origin::User,
    })
}

/// A discovered repository may override routing, but cannot choose commands, files, or credential destinations.
pub fn load_selected(selected: Located) -> Result<Loaded> {
    if selected.origin != Origin::Repo {
        return load(&selected.path);
    }
    let path = selected.path;
    let bytes = std::fs::read(&path).map_err(io_err(&path))?;
    let text = std::str::from_utf8(&bytes).map_err(|e| parse_err(&path, e))?;
    let mut document: toml::Table = toml::from_str(text).map_err(|e| toml_err(&path, text, &e))?;
    let ignored_grants: Vec<String> = document
        .get("machine")
        .and_then(|m| m.get("grants"))
        .and_then(toml::Value::as_table)
        .into_iter()
        .flatten()
        .flat_map(|(h, grants)| {
            grants
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(toml::Value::as_str)
                .filter(|g| g.parse::<Grant>().is_ok())
                .map(move |g| format!("ignored repository grant {h:?} {g}"))
        })
        .collect();
    let mut ignored = false;
    for section in ["readings", "sync", "machine"] {
        ignored |= document.remove(section).is_some();
    }
    let routing = toml::to_string(&document).map_err(|e| parse_err(&path, e))?;
    let mut config = parse_shared(&routing, &path)?;
    let user = user_path();
    let mut orchestrator_warning = None;
    if user.is_file() {
        let local = load_local(&user)?;
        config.readings = local
            .readings
            .into_iter()
            .filter(|source| match source {
                ReadingsSource::Codex { harness, .. }
                | ReadingsSource::ClaudeStatusline { harness, .. }
                | ReadingsSource::Muse { harness, .. }
                | ReadingsSource::Grok { harness, .. } => config.harness_for(harness).is_some(),
                _ => true,
            })
            .collect();
        config.sync = local.sync;
        config.machine = local.machine;
        match local.orchestrator {
            Some(o) if config.orchestrator.is_none() => {
                if config.harnesses.contains_key(&o.harness) {
                    config.orchestrator = Some(o);
                } else {
                    orchestrator_warning = Some(format!(
                        "{}: orchestrator harness {:?} is not in {}; none is used",
                        user.display(),
                        o.harness,
                        path.display()
                    ));
                }
            }
            _ => {}
        }
    }
    config.validate(true).map_err(|m| parse_err(&path, m))?;
    let mut warnings = if ignored {
        vec![format!(
            "{}: ignored repository [[readings]], [sync] and [machine]; move machine settings to {} or explicitly select a trusted file with --config or CEDR_ROUTES",
            path.display(),
            user.display()
        )]
    } else {
        Vec::new()
    };
    warnings.extend(ignored_grants);
    warnings.extend(orchestrator_warning);
    Ok(Loaded {
        config,
        path,
        rules: rules_hash(&bytes),
        readings_dir: user.parent().unwrap_or(Path::new(".")).to_path_buf(),
        warnings,
    })
}

/// `$VAR` when set to an absolute path, else `~/<fallback>` (the XDG base directory rule).
pub fn xdg_dir(var: &str, fallback: &str) -> PathBuf {
    if let Some(v) = std::env::var_os(var) {
        let p = PathBuf::from(v);
        if p.is_absolute() {
            return p;
        }
    }
    let home = std::env::var_os("HOME")
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|s| !s.is_empty()))
        .map(PathBuf::from)
        .unwrap_or_default();
    home.join(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> std::result::Result<Config, String> {
        Config::parse(text, Path::new("routes.toml")).map_err(|e| e.to_string())
    }

    #[test]
    fn rejects_targets_on_undefined_harnesses() {
        let err = parse(
            "version = 1\n[harnesses.codex]\n[routes.r]\ncandidates = [{ target = \"claude/opus\" }]\n",
        )
        .unwrap_err();
        assert!(
            err.contains("not self or <defined harness>/<model>"),
            "{err}"
        );
    }

    #[test]
    fn a_council_seat_shares_only_with_other_plans_of_its_account_group() {
        let base = "version = 1\n[harnesses.claude]\n[harnesses.claude-2]\naccount = \"claude\"\n[harnesses.codex]\n";
        let council = |share: &str| {
            format!(
                "{base}[routes.r]\ncouncil = true\ncandidates = [{{ target = \"claude/opus\", share = {share} }}]\n"
            )
        };
        let c = parse(&council("[\"claude-2\"]")).unwrap();
        assert_eq!(
            c.routes["r"].candidates[0].targets(),
            ["claude/opus", "claude-2/opus"]
        );
        for (share, want) in [
            ("[]", "empty share"),
            ("[\"codex\"]", "not in account group claude"),
            ("[\"claude-3\"]", "unknown harness"),
            ("[\"claude-2\", \"claude-2\"]", "more than once"),
            ("[\"claude\"]", "more than once"),
        ] {
            let err = parse(&council(share)).unwrap_err();
            assert!(err.contains(want), "{share}: {err}");
        }
        let route = format!(
            "{base}[routes.r]\ncandidates = [{{ target = \"claude/opus\", share = [\"claude-2\"] }}, {{ target = \"self\" }}]\n"
        );
        assert!(
            parse(&route)
                .unwrap_err()
                .contains("share is for council members")
        );
    }

    #[test]
    fn self_cannot_join_a_tier() {
        let err = parse("version = 1\n[harnesses.codex]\n[routes.r]\ncandidates = [{ target = \"codex/sol\", tier = 1 }, { target = \"self\", tier = 1 }]\n")
            .unwrap_err();
        assert!(err.contains("self ends the walk"), "{err}");
    }

    #[test]
    fn rejects_unknown_fields_and_versions() {
        assert!(
            parse("version = 2\n")
                .unwrap_err()
                .contains("unsupported version 2")
        );
        assert!(parse("version = 1\n[thresholds]\nouts = 90\n").is_err());
    }

    #[test]
    fn a_claude_config_dir_must_be_absolute() {
        let text = |dir: &str| {
            format!(
                "version = 1\n[harnesses.claude_work]\n[[readings]]\nkind = \"claude-statusline\"\nharness = \"claude_work\"\nconfig_dir = \"{dir}\"\n"
            )
        };
        let err = parse(&text(".claude-work")).unwrap_err();
        assert!(err.contains("must be an absolute path"), "{err}");
        #[cfg(unix)]
        assert!(parse(&text("/srv/claude-work")).is_ok());
    }

    const CASCADE: &str = "version = 1\n[harnesses.codex]\n[routes.a]\ncandidates = [{ target = \"codex/sol\" }]\n[routes.j]\ncandidates = [{ target = \"codex/luna\" }]\n[routes.c]\ncouncil = true\ncandidates = [{ target = \"codex/sol\" }]\n";

    fn cascade_err(extra: &str) -> String {
        let text = CASCADE.replace("[routes.a]\n", &format!("[routes.a]\n{extra}"));
        parse(&text).unwrap_err()
    }

    #[test]
    fn validates_cascades() {
        let ok = CASCADE.replace(
            "[routes.a]\n",
            "[routes.a]\njudge = \"j\"\nescalate = \"j\"\n",
        );
        assert!(parse(&ok).is_ok());
        assert!(cascade_err("escalate = \"j\"\n").contains("escalate needs a judge"));
        assert!(cascade_err("judge = \"a\"\n").contains("names the route itself"));
        assert!(cascade_err("judge = \"nope\"\n").contains("unknown route \"nope\""));
        assert!(cascade_err("judge = \"c\"\n").contains("is a council"));
        assert!(cascade_err("judge = \"j\"\nescalate = \"c\"\n").contains("is a council"));
        let council = CASCADE.replace("council = true\n", "council = true\njudge = \"j\"\n");
        assert!(
            parse(&council)
                .unwrap_err()
                .contains("a council cannot be a cascade")
        );
        let chained = CASCADE.replace("[routes.j]\n", "[routes.j]\njudge = \"a\"\n");
        let chained = chained.replace("[routes.a]\n", "[routes.a]\njudge = \"j\"\n");
        assert!(parse(&chained).unwrap_err().contains("is a cascade itself"));
        let looped = format!(
            "{CASCADE}[routes.b]\njudge = \"j\"\nescalate = \"a\"\ncandidates = [{{ target = \"self\" }}]\n"
        )
        .replace("[routes.a]\n", "[routes.a]\njudge = \"j\"\nescalate = \"b\"\n");
        assert!(
            parse(&looped)
                .unwrap_err()
                .contains("escalate comes back to")
        );
    }

    #[test]
    fn rounds_are_for_councils_within_0_to_3() {
        let council = |r: &str| {
            CASCADE.replace(
                "council = true\n",
                &format!("council = true\nrounds = {r}\n"),
            )
        };
        assert!(parse(&council("0")).is_ok());
        assert!(
            parse(&council("4"))
                .unwrap_err()
                .contains("between 0 and 3")
        );
        assert!(cascade_err("rounds = 1\n").contains("rounds is for councils only"));
        assert!(cascade_err("strict = true\n").contains("strict is for councils only"));
    }

    #[test]
    fn preview_modes_parse_and_reject_others() {
        let with = |m: &str| format!("version = 1\n[evaluation]\npreview = \"{m}\"\n");
        assert_eq!(
            parse(&with("hold")).unwrap().evaluation.unwrap().preview,
            Preview::Hold
        );
        assert_eq!(
            parse("version = 1\n[evaluation]\n")
                .unwrap()
                .evaluation
                .unwrap()
                .preview,
            Preview::Trial
        );
        assert!(parse(&with("later")).is_err());
    }

    #[test]
    fn thresholds_come_from_the_most_specific_layer() {
        let c = parse(
            "version = 1\n[thresholds]\nsession_out = 95\nweekly_conserve = 80\n[harnesses.a.thresholds]\nout = 70\n[harnesses.b]\n[routes.r]\ncandidates = [{ target = \"self\" }]\n[routes.r.thresholds]\nweekly_out = 60\nconserve_sizes = []\n",
        )
        .unwrap();
        let global = c.limits(Some("b"), None);
        assert_eq!(
            (
                global.session_out,
                global.weekly_out,
                global.weekly_conserve
            ),
            (95.0, 90.0, 80.0)
        );
        let plan = c.limits(Some("a"), None);
        assert_eq!(
            (plan.session_out, plan.weekly_out),
            (70.0, 70.0),
            "a plan's out beats a global session_out"
        );
        let route = c.limits(Some("a"), c.routes.get("r"));
        assert_eq!((route.session_out, route.weekly_out), (70.0, 60.0));
        assert!(!route.takes(State::Conserve, Size::Small));
        let from: Vec<(&str, &str)> = route.rows().iter().map(|r| (r.key, r.from)).collect();
        assert!(from.contains(&("weekly_out", "route")));
        assert!(from.contains(&("session_out", "harness")));
        assert!(from.contains(&("weekly_conserve", "thresholds")));
        assert!(from.contains(&("fresh_seconds", "default")));
    }

    #[test]
    fn a_route_can_give_one_plan_its_own_limits() {
        let c = parse(
            "version = 1\n[harnesses.a.thresholds]\nweekly_out = 70\n[harnesses.b]\n[routes.r]\ncandidates = [{ target = \"self\" }]\n[routes.r.thresholds]\nweekly_out = 80\nsession_out = 75\n[routes.r.harness_thresholds.a]\nweekly_out = 98\n",
        )
        .unwrap();
        let r = c.routes.get("r");
        let a = c.limits(Some("a"), r);
        assert_eq!((a.weekly_out, a.session_out), (98.0, 75.0));
        assert_eq!(c.limits(Some("b"), r).weekly_out, 80.0);
        assert_eq!(
            c.limits(Some("a"), None).weekly_out,
            70.0,
            "a plan's own answer ignores the route"
        );
        let from: Vec<(&str, &str)> = a.rows().iter().map(|x| (x.key, x.from)).collect();
        assert!(from.contains(&("weekly_out", "route harness")));
        assert!(from.contains(&("session_out", "route")));
    }

    #[test]
    fn a_route_refuses_limits_for_a_plan_it_cannot_know_or_out_of_range() {
        let file = |h: &str, v: u32| {
            format!(
                "version = 1\n[harnesses.a]\n[routes.r]\ncandidates = [{{ target = \"self\" }}]\n[routes.r.harness_thresholds.{h}]\nweekly_out = {v}\n"
            )
        };
        assert!(parse(&file("a", 98)).is_ok());
        assert!(
            parse(&file("nope", 98))
                .unwrap_err()
                .to_string()
                .contains("unknown harness")
        );
        assert!(parse(&file("a", 101)).is_err());
    }

    #[test]
    fn rejects_thresholds_and_sizes_that_cannot_apply() {
        assert!(
            parse("version = 1\n[thresholds]\nout = 101\n").is_ok(),
            "older files keep loading"
        );
        assert!(parse("version = 1\n[thresholds]\nweekly_out = 101\n").is_err());
        assert!(
            parse("version = 1\n[harnesses.a.thresholds]\nout = 101\n")
                .unwrap_err()
                .contains("harnesses.a.thresholds.out 101")
        );
        assert!(
            parse("version = 1\n[harnesses.a.thresholds]\nfresh_seconds = -1\n")
                .unwrap_err()
                .contains("harnesses.a.thresholds.fresh_seconds")
        );
        assert!(parse("version = 1\n[thresholds]\nunknown_sizes = [\"huge\"]\n").is_err());
        let route = |c: &str| format!("version = 1\n[harnesses.a]\n[routes.r]\n{c}");
        assert!(
            parse(&route("candidates = [{ target = \"a/m\", sizes = [] }]\n"))
                .unwrap_err()
                .contains("empty sizes")
        );
        assert!(
            parse(&route(
                "candidates = [{ target = \"self\", sizes = [\"small\"] }]\n"
            ))
            .unwrap_err()
            .contains("self takes no sizes")
        );
    }

    #[test]
    fn invalid_grant_requirements_and_focus_are_rejected() {
        let base = "version=1\n[harnesses.a]\n[routes.r]\n";
        for rule in [
            "requires=[]\ncandidates=[{target='a/m'}]",
            "candidates=[{target='a/m',requires=[]}]",
            "candidates=[{target='self',requires=['cyber.defense']}]",
            "council=true\nrequires=['cyber.defense']\ncandidates=[{target='a/m'}]",
            "requires=['typo']\ncandidates=[{target='a/m'}]",
            "focus='security'\ncandidates=[{target='a/m'}]",
            "council=true\nfocus='typo'\ncandidates=[{target='a/m'}]",
            "requires=['cyber.defense']\ncandidates=[{target='a/m'}]\n[routes.draft]\njudge='r'\ncandidates=[{target='a/m'}]",
        ] {
            assert!(parse(&format!("{base}{rule}")).is_err(), "{rule}");
        }
        assert!(parse("version=1\n[machine.grants]\na=['typo']").is_err());
    }

    #[test]
    fn modes_must_be_defined_by_the_targets_harness() {
        let file = |options: &str, modes: &str| {
            format!(
                "version=1\n[harnesses.a]\nmode_options={{{options}}}\n[harnesses.b]\n[routes.r]\ncandidates=[{modes}]"
            )
        };
        let ok = "deep={deep=true}, wide={tier='wide'}";
        assert!(parse(&file(ok, "{target='a/m',modes=['deep','wide']}")).is_ok());
        for (options, modes, why) in [
            (ok, "{target='a/m',modes=[]}", "nonempty"),
            (ok, "{target='self',modes=['deep']}", "not allowed on self"),
            (ok, "{target='a/m',modes=['deep','deep']}", "twice"),
            (ok, "{target='a/m',modes=['tall']}", "does not define"),
            (ok, "{target='b/m',modes=['deep']}", "does not define"),
            ("Deep={deep=true}", "{target='a/m'}", "lowercase"),
            ("deep={}", "{target='a/m'}", "at least one option"),
        ] {
            let err = parse(&file(options, modes)).unwrap_err();
            assert!(err.contains(why), "{modes}: {err}");
        }
        assert!(parse(&file("deep={deep=1}", "{target='a/m'}")).is_err());
    }

    #[test]
    fn every_size_a_council_reviews_must_reach_its_quorum() {
        let route = |c: &str| format!("version = 1\n[harnesses.a]\n[routes.r]\n{c}");
        let members = |small: &str| {
            format!(
                "council = true\nquorum = 2\ncandidates = [\n  {{ target = \"a/m\" }},\n  {{ target = \"a/n\" }},\n  {{ target = \"a/o\", sizes = [\"large\"] }},\n  {{ target = \"a/p\", sizes = [{small}] }},\n]\n"
            )
        };
        assert!(parse(&route(&members("\"small\""))).is_ok());
        let two = "council = true\nquorum = 2\ncandidates = [\n  { target = \"a/m\" },\n  { target = \"a/n\", sizes = [\"large\"] },\n]\n";
        let err = parse(&route(two)).unwrap_err();
        assert!(err.contains("1 members take small work"), "{err}");
    }

    #[test]
    fn finds_harnesses_by_alias() {
        let c = parse("version = 1\n[harnesses.claude]\naliases = [\"claudeAgent\"]\n").unwrap();
        assert_eq!(c.harness_for("claudeAgent"), Some("claude"));
        assert_eq!(c.harness_for("claude"), Some("claude"));
        assert_eq!(c.harness_for("codex"), None);
    }
    #[test]
    fn a_council_of_only_spares_is_refused() {
        let err = parse(
            "version = 1\n[harnesses.a]\n[routes.c]\ncouncil = true\ncandidates = [{ target = \"a/m\", spare = true }]\n",
        );
        assert!(
            err.unwrap_err()
                .to_string()
                .contains("a member that is not one")
        );
        let with_self = parse(
            "version = 1\n[harnesses.a]\n[routes.c]\ncouncil = true\ncandidates = [{ target = \"a/m\", spare = true }, { target = \"self\" }]\n",
        );
        assert!(with_self.is_err(), "self cannot stand in for a member");
    }

    #[test]
    fn council_options_validate_without_changing_old_defaults() {
        let base = "version = 1\n[harnesses.a]\n[routes.c]\ncouncil = true\ncandidates = [{ target = \"a/m\" }, { target = \"a/n\", spare = true }]\n";
        let c = parse(base).unwrap();
        assert_eq!(c.routes["c"].quorum(), 1);
        assert_eq!(c.routes["c"].rounds(), Some(1));
        assert!(parse(&base.replace("council = true", "council = true\nrounds = \"unlimited\"\nfixes = \"ask\"\nadvisory = \"follow-up\"\nspares = \"quorum\"")).unwrap().routes["c"].rounds().is_none());
        for text in [
            base.replace("council = true", "council = false"),
            base.replace("a/n", "self"),
            base.replace("council = true", "council = true\nquorum = 2"),
            base.replace("target = \"a/m\"", "target = \"a/m\", sizes = [\"large\"]"),
        ] {
            assert!(parse(&text).is_err(), "{text}");
        }
        for key in [
            "fixes = \"agent\"",
            "advisory = \"apply\"",
            "spares = \"all\"",
            "rounds = \"unlimited\"",
        ] {
            let text =
                format!("version = 1\n[routes.c]\n{key}\ncandidates = [{{ target = \"self\" }}]\n");
            assert!(parse(&text).is_err());
        }
    }
}
