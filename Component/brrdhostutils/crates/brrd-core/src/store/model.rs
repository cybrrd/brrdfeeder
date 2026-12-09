// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Host,
    Engine,
    Containers,
    Writer,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    Event,
    Reconcile,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lifecycle {
    Starting,
    Running,
    Stopped,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Replay {
    Rebuilding,
    Complete,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageState {
    Starting,
    Observing,
    Lost,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    Wifi,
    Bluetooth,
    Gps,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Eligibility {
    Eligible,
    Pending,
    Refused,
    Faulted,
    Unassigned,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    Engine,
    Host,
    Other,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bus {
    Usb,
    Pci,
    Other,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Wifi,
    Bluetooth,
    Receiver,
    Peripheral,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Auto,
    Preferred,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Default,
    Operator,
    Migration,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Selection {
    Legacy,
    Auto,
    Operator,
    Fallback,
    None,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotState {
    Empty,
    Unsupported,
    Ready,
    Active,
    Faulted,
    Off,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SensorState {
    Initializing,
    Healthy,
    Degraded,
    Failed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rating {
    Unknown,
    Insufficient,
    Acceptable,
    StandardPrecision,
    HighPrecision,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerName {
    Engine,
    Brrdhouse,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Runtime {
    Running,
    Starting,
    Stopped,
    Failed,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Healthy,
    Unhealthy,
    Starting,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pending,
    RetryWait,
    Applied,
    Deferred,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifiedOwner {
    Legacy,
    Hostd,
    None,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    WriterStart,
    WriterStop,
    InventoryComplete,
    SourceLost,
    SourceRecovered,
    CatalogueActivated,
    PreferenceChanged,
    DeviceSeen,
    DeviceChanged,
    DeviceRemoved,
    DeviceReturned,
    Qualified,
    Refused,
    DeviceFault,
    DeviceRecovered,
    MissedEvent,
    BindingChanged,
    TransportPublished,
    EngineUse,
    SlotChanged,
    GpsStatus,
    ContainerStatus,
    SourceInvalidated,
    Rollup,
    MigrationChanged,
    Upgrade,
    Checkpoint,
    HistoryRetired,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct Flag(pub bool);
impl From<Flag> for u8 {
    fn from(value: Flag) -> Self {
        value.0.into()
    }
}
impl TryFrom<u8> for Flag {
    type Error = &'static str;
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self(false)),
            1 => Ok(Self(true)),
            _ => Err("invalid v1 flag"),
        }
    }
}
pub type Image = BTreeMap<String, Value>;
pub type BaseImages = BTreeMap<String, Vec<Image>>;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    pub revision: u64,
    pub boot_id: String,
    pub writer_id: String,
    pub boot_count: u64,
    pub source: Source,
    pub method: Method,
    pub observed_ms: u64,
    pub observed_utc_ms: Option<i64>,
    pub utc_trusted: Flag,
    pub valid_until_ms: Option<u64>,
    pub reason: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub table: String,
    pub key: Vec<Value>,
    pub before: Option<Image>,
    pub after: Option<Image>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventPayload {
    pub changes: Vec<Change>,
    pub detail: Image,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelEvidence {
    #[serde(flatten)]
    pub evidence: Evidence,
    pub attachment: u64,
    pub catalogue_digest: String,
    pub candidate_keys: Vec<String>,
    pub match_inputs: BTreeMap<String, String>,
    pub profile_revision: Option<String>,
    pub eligibility: Eligibility,
    pub preference_rank: Option<u64>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    #[serde(flatten)]
    pub evidence: Evidence,
    pub attachment: u64,
    pub bus: Bus,
    pub kind: DeviceKind,
    pub details: BTreeMap<String, String>,
    pub candidate_keys: Vec<String>,
    pub slot: Option<Slot>,
    pub eligibility: Eligibility,
    pub owner: Owner,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preference {
    #[serde(flatten)]
    pub evidence: Evidence,
    pub slot: Slot,
    pub mode: Mode,
    pub desired_key: Option<String>,
    pub preference_revision: u64,
    pub request_id: Option<String>,
    pub intent_origin: Origin,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlotStatus {
    #[serde(flatten)]
    pub evidence: Evidence,
    pub slot: Slot,
    pub implemented: Flag,
    pub binding_gen: Option<u64>,
    pub model_key: Option<String>,
    pub attachment: Option<u64>,
    pub selection: Selection,
    pub state: SlotState,
    pub mapped_gen: Option<u64>,
    pub transport_ref: Option<String>,
    pub engine_gen: Option<u64>,
    pub next_action: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReceiverStatus {
    #[serde(flatten)]
    pub evidence: Evidence,
    pub binding_gen: u64,
    pub engine_invocation: Option<String>,
    pub report_utc_ms: Option<i64>,
    pub sample_utc_ms: Option<i64>,
    pub import_ms: u64,
    pub interval_s: Option<u64>,
    pub sensor_state: Option<SensorState>,
    pub fix_quality: Option<u64>,
    pub satellites_used: Option<u64>,
    pub hdop: Option<f64>,
    pub error_count: Option<u64>,
    pub rating: Option<Rating>,
    pub clock_trusted: Option<Flag>,
    pub cleared: Option<Flag>,
    pub per_system: Option<BTreeMap<String, u64>>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Container {
    #[serde(flatten)]
    pub evidence: Evidence,
    pub name: ContainerName,
    pub invocation: Option<String>,
    pub runtime: Runtime,
    pub health: Option<Health>,
    pub transition_ms: Option<u64>,
    pub exit_cause: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Coverage {
    #[serde(flatten)]
    pub evidence: Evidence,
    pub covered_source: Source,
    pub epoch: u64,
    pub coverage_state: CoverageState,
    pub last_positive_ms: Option<u64>,
    pub deadline_ms: Option<u64>,
    pub gaps: Vec<(u64, Option<u64>)>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HistoryWindow {
    #[serde(flatten)]
    pub evidence: Evidence,
    pub stream_gen: String,
    pub lifecycle: Lifecycle,
    pub lease_until_ms: u64,
    pub floor_rev: u64,
    pub head_rev: u64,
    pub base_last_seq: u64,
    pub head_seq: u64,
    pub retired_count: u64,
    pub byte_limit: u64,
    pub age_limit_s: u64,
    pub replay_state: Replay,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Migration {
    #[serde(flatten)]
    pub evidence: Evidence,
    pub slot: Slot,
    pub series_id: String,
    pub attempt_count: u64,
    pub outcome: Outcome,
    pub retry_delay_s: Option<u64>,
    pub verified_owner: VerifiedOwner,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub stream_gen: String,
    pub seq: u64,
    pub revision: u64,
    pub boot_id: String,
    pub boot_count: u64,
    pub writer_id: String,
    pub source: Source,
    pub method: Method,
    pub observed_ms: u64,
    pub observed_utc_ms: Option<i64>,
    pub utc_trusted: Flag,
    pub kind: EventKind,
    pub payload_version: u64,
    pub payload: EventPayload,
    pub reason: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReplayBase {
    pub stream_gen: String,
    pub floor_rev: u64,
    pub base_last_seq: u64,
    pub boot_id: String,
    pub boot_count: u64,
    pub writer_id: String,
    pub payload_version: u64,
    pub payload: BaseImages,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct Snapshot {
    pub model_evidence: Vec<ModelEvidence>,
    pub devices: Vec<Device>,
    pub preferences: Vec<Preference>,
    pub slots: Vec<SlotStatus>,
    pub receiver_status: Vec<ReceiverStatus>,
    pub containers: Vec<Container>,
    pub coverage: Vec<Coverage>,
    pub history_window: Vec<HistoryWindow>,
    pub migration: Vec<Migration>,
    pub events: Vec<Event>,
    pub replay_base: Vec<ReplayBase>,
}
