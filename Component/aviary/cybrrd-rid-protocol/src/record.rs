// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! The G2 record: one received Remote ID payload, complete, with the receiver's own evidence.
//!
//! [`Recorder`] takes each candidate frame with its [`Reception`] and gives back records of the
//! protocol `RemoteID_F3411_22a`. Every field keeps its raw code, state and decoded value. A framing
//! value that a cut or unusual frame does not have, or that the radio did not report, is listed as
//! absent with the reason. None is ever filled in.
//!
//! Authentication pages stay as received. What they come to when joined is added as an inference, and no
//! record waits for a page. No signature is checked.
//!
//! A frame without Remote ID gives no record. It is counted with a reason, and
//! [`Recorder::take_drops`] reports the counts.
//!
//! Building a record sends nothing. The engine still sends the older one, [`crate::models`].

use crate::authentication::{Joined, Pages};
use crate::observation::{
    observe_wifi, AddressType, Beacon, Bluetooth, BluetoothDecoder, Content, Controller, Envelope,
    EventType, Inference, Nan, NanSyncBeacon, NotRemoteId, Observation, Phy,
};
use cybrrd_rid_core::message::{
    authentication_type, BasicId, Body, Code, FieldState, Id, Location, Message, Number, System,
    Text, Timestamp, MESSAGE_LEN,
};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write;
use std::time::{Duration, Instant};

pub const PROTOCOL: &str = "RemoteID_F3411_22a";
/// The version of the record format these records conform to.
pub const PROTOCOL_VERSION: &str = "0.6.0";

const HOUR_US: i64 = 3_600_000_000;
/// 128 addresses with 16 ID types each: as many as [`BluetoothDecoder`] can hold.
const REMEMBERED: usize = 128 * 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Transport {
    Bluetooth4,
    Bluetooth5,
    Nan,
    Beacon,
}

impl Transport {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Bluetooth4 => "bt4_legacy",
            Self::Bluetooth5 => "bt5_long_range",
            Self::Nan => "wifi_nan",
            Self::Beacon => "wifi_beacon",
        }
    }

    /// The Remote ID transport an 802.11 frame could belong to, by its first byte. `None` means the
    /// frame is no candidate.
    pub fn of_wifi(frame: &[u8]) -> Option<Self> {
        match frame.first()? {
            0x80 | 0x50 => Some(Self::Beacon),
            0xD0 => Some(Self::Nan),
            _ => None,
        }
    }

    pub const fn of_bluetooth(controller: &Controller) -> Self {
        if controller.extended {
            Self::Bluetooth5
        } else {
            Self::Bluetooth4
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockTrust {
    Trusted,
    Untrusted,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelSource {
    /// Read from the frame's receive header.
    Radiotap,
    /// The channel the receiver was tuned to.
    Configured,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channel {
    /// `None` when the frequency is not a channel the receiver has a number for.
    pub number: Option<u32>,
    pub frequency_mhz: u32,
    pub source: ChannelSource,
}

/// Where the receiver was. An absent value was not reported.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReceiverPosition {
    pub latitude: f64,
    pub longitude: f64,
    pub altitude_m: Option<f32>,
    pub source: ReceiverPositionSource,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ReceiverPositionSource {
    /// The position in the receiver's settings. When it was measured is not known.
    Configured,
    Gps {
        /// Microseconds since 1970, UTC, by the receiver's clock.
        measured_at_us: u64,
        fix_quality: u8,
        satellites: Option<u8>,
        hdop: Option<f32>,
    },
}

/// The receiver's evidence for one frame. An absent value was not reported.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reception {
    /// Microseconds since 1970, UTC, by the receiver's clock.
    pub received_at_us: u64,
    /// A clock that never steps, on the same base for every frame of one [`Recorder`].
    pub monotonic_ns: u64,
    pub clock_trust: ClockTrust,
    /// What vouches for the clock: `gps`, `network`, or `system` when nothing does.
    pub clock_source: &'static str,
    pub rssi_dbm: Option<i32>,
    pub channel: Option<Channel>,
    pub data_rate_kbps: Option<u32>,
    /// `None` when neither the GPS nor the settings say where the receiver is.
    pub position: Option<ReceiverPosition>,
}

struct Earlier {
    address: [u8; 6],
    message: [u8; MESSAGE_LEN],
    observation_id: String,
}

/// The radio a frame was lost on when nothing more is known about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Radio {
    Wifi,
    Bluetooth,
}

/// Turns candidate frames into records, and counts those it cannot.
pub struct Recorder {
    node: Value,
    random: Box<dyn FnMut() -> [u8; 16] + Send>,
    sequence: u64,
    start: Instant,
    bluetooth: BluetoothDecoder,
    /// Which observation held each Basic ID a Bluetooth address sent, oldest first.
    earlier: VecDeque<Earlier>,
    pages: Pages,
    drops: BTreeMap<(Transport, String), u64>,
    lost_unseen: BTreeMap<Radio, u64>,
}

impl Recorder {
    /// `random` gives 16 fresh random bytes for each observation ID.
    pub fn new(
        node_id: &str,
        software_version: &str,
        random: impl FnMut() -> [u8; 16] + Send + 'static,
    ) -> Self {
        Self {
            node: json!({"node_id": node_id, "software_version": software_version}),
            random: Box::new(random),
            sequence: 0,
            start: Instant::now(),
            bluetooth: BluetoothDecoder::default(),
            earlier: VecDeque::new(),
            pages: Pages::default(),
            drops: BTreeMap::new(),
            lost_unseen: BTreeMap::new(),
        }
    }

    /// Record one 802.11 frame, without radiotap header or check sequence.
    pub fn wifi(&mut self, frame: &[u8], reception: &Reception) -> Vec<Value> {
        let Some(transport) = Transport::of_wifi(frame) else {
            return Vec::new();
        };
        // The channel the radio was set to does not show where this frame was received.
        let measured = reception
            .channel
            .filter(|c| c.source == ChannelSource::Radiotap)
            .map(|c| c.frequency_mhz);
        self.keep(transport, reception, observe_wifi(frame, measured))
    }

    /// Record one advertisement: `data` is its whole advertising data.
    pub fn bluetooth(
        &mut self,
        data: &[u8],
        controller: Controller,
        reception: &Reception,
    ) -> Vec<Value> {
        let now = self
            .start
            .checked_add(Duration::from_nanos(reception.monotonic_ns))
            .unwrap_or(self.start);
        let observed = self.bluetooth.observe(data, controller, now);
        self.keep(Transport::of_bluetooth(&controller), reception, observed)
    }

    /// Count a candidate frame lost before it could be observed.
    pub fn drop_frame(&mut self, transport: Transport, reason: &str) {
        *self
            .drops
            .entry((transport, reason.to_owned()))
            .or_default() += 1;
    }

    /// Count frames of any kind that the operating system dropped before anyone could read them.
    pub fn lost_unseen(&mut self, radio: Radio, count: u64) {
        if count > 0 {
            *self.lost_unseen.entry(radio).or_default() += count;
        }
    }

    /// The frames, and the authentication page sets given up, that were counted since the last call.
    /// `None` when there were none.
    pub fn take_drops(&mut self, from_us: u64, to_us: u64) -> Option<Value> {
        let counts: Vec<Value> = std::mem::take(&mut self.drops)
            .into_iter()
            .map(|((transport, reason), count)| {
                json!({"transport": transport.name(), "reason": reason, "count": count})
            })
            .collect();
        let given_up: Vec<Value> = self
            .pages
            .take_given_up()
            .into_iter()
            .map(|((transport, reason), count)| {
                json!({"transport": transport.name(), "reason": reason, "count": count})
            })
            .collect();
        let lost_unseen: Vec<Value> = std::mem::take(&mut self.lost_unseen)
            .into_iter()
            .map(|(radio, count)| {
                let radio = match radio {
                    Radio::Wifi => "wifi",
                    Radio::Bluetooth => "bluetooth",
                };
                json!({"radio": radio, "count": count})
            })
            .collect();
        let any = !counts.is_empty() || !given_up.is_empty() || !lost_unseen.is_empty();
        any.then(|| {
            let mut report = json!({
                "node": self.node,
                "interval_start_utc": utc(from_us),
                "interval_end_utc": utc(to_us),
                "counts": counts,
            });
            if !given_up.is_empty() {
                report["authentication_given_up"] = given_up.into();
            }
            if !lost_unseen.is_empty() {
                report["lost_unseen"] = lost_unseen.into();
            }
            report
        })
    }

    fn keep(
        &mut self,
        transport: Transport,
        reception: &Reception,
        observed: Result<Vec<Observation<'_>>, NotRemoteId>,
    ) -> Vec<Value> {
        self.pages.expire(reception.monotonic_ns);
        let observations = match observed {
            Ok(observations) => observations,
            Err(NotRemoteId::NoSignature) => {
                self.drop_frame(transport, "no_signature");
                return Vec::new();
            }
            Err(NotRemoteId::Truncated) => {
                self.drop_frame(transport, "truncated");
                return Vec::new();
            }
        };
        let records: Vec<Value> = observations
            .iter()
            .map(|o| self.record(transport, reception, o))
            .collect();
        // Payloads of one frame share its number, so a gap means records were lost.
        self.sequence += u64::from(!records.is_empty());
        records
    }

    fn record(
        &mut self,
        transport: Transport,
        reception: &Reception,
        o: &Observation<'_>,
    ) -> Value {
        let messages = o.content.messages();
        let sent = messages.iter().filter_map(|m| match (o.envelope, m.body) {
            (Envelope::Bluetooth4(b) | Envelope::Bluetooth5(b), Body::BasicId(_)) => {
                Some((b.controller.address, *m.raw))
            }
            _ => None,
        });
        let sent: Vec<_> = sent.collect();
        // Only the latest observation of each is the origin of a later inference.
        for (address, message) in &sent {
            self.earlier
                .retain(|e| e.address != *address || e.message[1] >> 4 != message[1] >> 4);
        }

        let (slot, envelope) = envelope(&o.envelope);
        let observation_id = uuid4((self.random)());
        let mut record = json!({
            "ecologee_protocol": PROTOCOL,
            "ecologee_protocol_version": PROTOCOL_VERSION,
            "generation": "G2",
            "identity": {"observation_id": observation_id, "capture_sequence": self.sequence},
            "node": self.node,
            "reception": reception_value(transport, reception, o),
        });
        record[slot] = envelope;
        let mut decoded = messages
            .iter()
            .enumerate()
            .map(|(index, m)| message(m, index, reception));
        match o.content {
            Content::Pack(p) => {
                record["pack"] = json!({
                    "header": header(p.message_type, p.protocol_version),
                    "message_size": integer(p.message_size),
                    "message_count": integer(p.count),
                    "messages": decoded.collect::<Vec<_>>(),
                    "raw_hex": hex(p.raw),
                });
            }
            Content::Message { .. } => put(&mut record, "message", decoded.next()),
            // The raw frame holds the bytes, and the nonconformities say why they were not read.
            Content::Unreadable(_) | Content::None => {}
        }
        let mut inferences: Vec<Value> = o.inferences.iter().map(|i| self.inference(i)).collect();
        if let Some((sender, counter)) = sender(&o.envelope) {
            let pages: Vec<_> = messages
                .iter()
                .filter(|m| {
                    matches!(
                        m.body,
                        Body::AuthenticationPage0(_) | Body::AuthenticationPage(_)
                    )
                })
                .map(|m| m.raw)
                .collect();
            let now = reception.monotonic_ns;
            let joined = self
                .pages
                .join(transport, sender, counter, &pages, &observation_id, now);
            inferences.extend(joined.into_iter().map(reassembled));
        }
        if !inferences.is_empty() {
            record["inferences"] = inferences.into();
        }
        let framing = o
            .nonconformities
            .iter()
            .map(|n| json!({"register_id": n.row, "element": element(n.row), "detail": n.detail}));
        let packed = matches!(o.content, Content::Pack(_));
        let unexpected = messages.iter().enumerate().filter_map(|(index, m)| {
            let (row, detail) = unexpected_data(m)?;
            let element = if packed {
                format!("pack.messages[{index}]")
            } else {
                "message".to_owned()
            };
            Some(json!({"register_id": row, "element": element, "detail": detail}))
        });
        let nonconformities: Vec<Value> = framing.chain(unexpected).collect();
        if !nonconformities.is_empty() {
            record["nonconformities"] = nonconformities.into();
        }
        for (address, message) in sent {
            if self.earlier.len() >= REMEMBERED {
                self.earlier.pop_front();
            }
            self.earlier.push_back(Earlier {
                address,
                message,
                observation_id: observation_id.clone(),
            });
        }
        record
    }

    fn inference(&self, inference: &Inference) -> Value {
        let Inference::EarlierBasicId {
            address,
            message,
            age,
        } = inference;
        let mut value = json!({
            "kind": "earlier_basic_id",
            "basis": format!(
                "address {} sent Basic ID message {} {:.3} s before this advertisement",
                hex(address), hex(message), age.as_secs_f64()
            ),
            "basic_id_raw_hex": hex(message),
        });
        let found = self
            .earlier
            .iter()
            .find(|e| e.address == *address && e.message == *message);
        if let Some(e) = found {
            value["related_observation_ids"] = json!([e.observation_id]);
        }
        value
    }
}

/// The address and message counter a frame's pages came under. Without a counter there is no payload.
fn sender(envelope: &Envelope<'_>) -> Option<([u8; 6], u8)> {
    let (address, counter) = match envelope {
        Envelope::Beacon(b) => (b.transmitter, b.message_counter),
        Envelope::Nan(n) => (n.transmitter, n.message_counter),
        Envelope::Bluetooth4(b) | Envelope::Bluetooth5(b) => {
            (b.controller.address, b.message_counter)
        }
        Envelope::NanSyncBeacon(_) => return None,
    };
    Some((address, counter?))
}

/// Joined authentication pages, as an inference.
fn reassembled(j: Joined) -> Value {
    let state = authentication_type(j.auth_type);
    let mut joined = json!({
        "auth_type": listed(Code { raw: j.auth_type, state }, AUTH_TYPES),
        "message_counter": j.counter,
        "state": j.state,
        "pages_held": j.held,
        "missing_pages": j.missing,
        "identical_duplicate_pages": j.identical,
        "conflicting_duplicate_pages": j.conflicting,
        "pages_beyond_last": j.beyond_last,
    });
    put(&mut joined, "last_page_index", j.announced.map(|a| a.0));
    put(&mut joined, "length", j.announced.map(|a| a.1));
    put(&mut joined, "data_hex", j.data.map(|d| hex(&d)));
    put(&mut joined, "additional_data_length", j.additional_length);
    let additional = j.additional.map(|d| hex(&d));
    put(&mut joined, "additional_data_hex", additional);
    let mut value = json!({
        "kind": "reassembled_authentication",
        "basis": "pages of one sender address, transport, message counter value and authentication type, \
                  joined by page number; no signature was checked",
        "authentication": joined,
    });
    if !j.earlier.is_empty() {
        value["related_observation_ids"] = j.earlier.into();
    }
    value
}

/// Authentication types 0 and 4 carry no data. Is there any?
fn unexpected_data(m: &Message<'_>) -> Option<(&'static str, &'static str)> {
    let (auth_type, length, data) = match m.body {
        Body::AuthenticationPage0(a) => (a.auth_type.raw, a.length.raw, a.data),
        Body::AuthenticationPage(a) => (a.auth_type.raw, 0, a.data),
        _ => return None,
    };
    if length == 0 && data.iter().all(|b| *b == 0) {
        return None;
    }
    match auth_type {
        0 => Some(("BMG0120", "authentication type 0 with data")),
        4 => Some(("BMG0180", "authentication type 4 with data")),
        _ => None,
    }
}

fn put(object: &mut Value, key: &str, value: Option<impl Into<Value>>) {
    if let Some(value) = value {
        object[key] = value.into();
    }
}

fn position_value(p: Option<&ReceiverPosition>) -> Value {
    let Some(p) = p else {
        return json!({"source": "unknown"});
    };
    // As the shortest decimal that names the value: 320.1, not 320.1000061035156.
    let decimal = |v: f32| v.to_string().parse::<f64>().ok().filter(|v| v.is_finite());
    let mut value = json!({"latitude": p.latitude, "longitude": p.longitude});
    put(&mut value, "altitude_m", p.altitude_m.and_then(decimal));
    match p.source {
        ReceiverPositionSource::Configured => value["source"] = "configured".into(),
        ReceiverPositionSource::Gps {
            measured_at_us,
            fix_quality,
            satellites,
            hdop,
        } => {
            value["source"] = "gps".into();
            value["measured_at_utc"] = utc(measured_at_us).into();
            value["fix_quality"] = fix_quality.into();
            put(&mut value, "satellites", satellites);
            put(&mut value, "hdop", hdop.and_then(decimal));
        }
    }
    value
}

fn reception_value(transport: Transport, r: &Reception, o: &Observation<'_>) -> Value {
    // This beacon is part of NAN, though the frame that carries it is an ordinary one.
    let transport = match o.envelope {
        Envelope::NanSyncBeacon(_) => Transport::Nan,
        _ => transport,
    };
    let mut value = json!({
        "received_at_utc": utc(r.received_at_us),
        "monotonic_ns": r.monotonic_ns,
        "clock_trust": match r.clock_trust {
            ClockTrust::Trusted => "trusted",
            ClockTrust::Untrusted => "untrusted",
            ClockTrust::Unknown => "unknown",
        },
        "clock_source": r.clock_source,
        "transport": transport.name(),
        "raw_frame_hex": hex(o.raw),
        "receiver_position": position_value(r.position.as_ref()),
    });
    put(&mut value, "rssi_dbm", r.rssi_dbm);
    put(&mut value, "data_rate_kbps", r.data_rate_kbps);
    if let Some(c) = r.channel {
        put(&mut value, "channel", c.number);
        value["frequency_mhz"] = c.frequency_mhz.into();
        value["channel_source"] = match c.source {
            ChannelSource::Radiotap => "radiotap",
            ChannelSource::Configured => "configured",
        }
        .into();
        let band = match c.frequency_mhz {
            2400..=2500 => Some("2.4GHz"),
            5000..=5925 => Some("5GHz"),
            _ => None,
        };
        put(&mut value, "band", band);
    }
    if let Envelope::Bluetooth4(b) | Envelope::Bluetooth5(b) = o.envelope {
        // The secondary channel, where there is one, carried the data.
        value["phy"] = phy(b
            .controller
            .secondary_phy
            .unwrap_or(b.controller.primary_phy))
        .into();
    }
    value
}

const fn phy(phy: Phy) -> &'static str {
    match phy {
        Phy::Le1M => "le_1m",
        Phy::Le2M => "le_2m",
        Phy::LeCoded => "le_coded",
    }
}

/// An envelope's values. One that was not received is listed as absent, with the reason.
struct Slots {
    given: Value,
    absent: Vec<Value>,
}

/// Why a value a whole frame would hold is missing.
const fn missing(cut: bool) -> &'static str {
    if cut {
        "cut_short"
    } else {
        "not_sent"
    }
}

const NOT_REPORTED: &str = "not_reported";

impl Slots {
    const fn new(given: Value) -> Self {
        Self {
            given,
            absent: Vec::new(),
        }
    }

    fn put(&mut self, slot: &str, value: Option<impl Into<Value>>, otherwise: &str) {
        match value {
            Some(value) => self.given[slot] = value.into(),
            None => self.absent.push(json!({"slot": slot, "reason": otherwise})),
        }
    }

    fn finish(mut self) -> Value {
        if !self.absent.is_empty() {
            self.given["absent"] = self.absent.into();
        }
        self.given
    }
}

/// The envelope's place in the record, and its value.
fn envelope(envelope: &Envelope<'_>) -> (&'static str, Value) {
    match envelope {
        Envelope::Beacon(b) => ("beacon", beacon(b)),
        Envelope::Nan(n) => ("nan", nan(n)),
        Envelope::NanSyncBeacon(s) => ("nan_sync", nan_sync(s)),
        Envelope::Bluetooth4(b) => {
            let mut slots = bluetooth(b);
            slots.given["phy"] = phy(b.controller.primary_phy).into();
            slots.put("tx_power_dbm", b.controller.tx_power_dbm, NOT_REPORTED);
            ("bt4", slots.finish())
        }
        Envelope::Bluetooth5(b) => {
            let c = &b.controller;
            let mut slots = bluetooth(b);
            slots.given["primary_phy"] = phy(c.primary_phy).into();
            slots.put("secondary_phy", c.secondary_phy.map(phy), NOT_REPORTED);
            slots.put("adi_data_id", c.data_id, NOT_REPORTED);
            slots.put("adi_set_id", c.set_id, NOT_REPORTED);
            slots.put("secondary_length", c.secondary_length, NOT_REPORTED);
            slots.put("tx_power_dbm", c.tx_power_dbm, NOT_REPORTED);
            ("bt5", slots.finish())
        }
    }
}

fn bluetooth(b: &Bluetooth) -> Slots {
    let c = &b.controller;
    let mut slots = Slots::new(json!({
        "address_hex": hex(&c.address),
        "address_type": match c.address_type {
            Some(AddressType::Public) => "public",
            Some(AddressType::Random) => "random",
            None => "unknown",
        },
        "ad_length": b.ad_length,
        "ad_type": b.ad_type,
        "service_uuid": u16::from_le_bytes(b.service_uuid),
    }));
    let (code, list) = match c.event_type {
        Some(EventType::Extended(bits)) => (Some(bits), Some("hci_extended_event_type")),
        Some(EventType::Legacy(code)) => (Some(code.into()), Some("hci_legacy_event_type")),
        None => (None, None),
    };
    slots.put("advertising_type", code, NOT_REPORTED);
    slots.put("advertising_type_list", list, NOT_REPORTED);
    slots.put("application_code", b.application_code, missing(b.cut));
    slots.put("message_counter", b.message_counter, missing(b.cut));
    slots
}

fn beacon(b: &Beacon) -> Value {
    let mut slots = Slots::new(json!({
        "frame_type": b.frame_control[0] >> 2 & 0b11,
        "frame_subtype": b.frame_control[0] >> 4,
        "transmitter_address_hex": hex(&b.transmitter),
        "bssid_hex": hex(&b.bssid),
        "element_id": b.element_id,
        "element_length": b.element_length,
        "oui_hex": hex(&b.oui),
    }));
    slots.put("vendor_type", b.vendor_type, missing(b.cut));
    slots.put("message_counter", b.message_counter, missing(b.cut));
    slots.finish()
}

fn nan(n: &Nan<'_>) -> Value {
    let mut slots = Slots::new(json!({
        "frame_type": n.frame_control[0] >> 2 & 0b11,
        "frame_subtype": n.frame_control[0] >> 4,
        "transmitter_address_hex": hex(&n.transmitter),
        "cluster_id_hex": hex(&n.cluster_id),
        "category": n.category_action[0],
        "action": n.category_action[1],
        "oui_hex": hex(&n.oui_type[..3]),
        "oui_type": n.oui_type[3],
        "attribute_id": n.attribute_id,
        "attribute_length": n.attribute_length,
        "service_id_hex": hex(&n.service_id),
    }));
    let not_reached = missing(n.cut);
    slots.put("instance_id", n.instance_id, not_reached);
    slots.put("requestor_id", n.requestor_id, not_reached);
    slots.put("service_control", n.service_control, not_reached);
    let after_control = if n.service_control.is_none() || n.layout_known() {
        not_reached
    } else {
        "unreadable"
    };
    slots.put("service_info_length", n.service_info_length, after_control);
    slots.put("message_counter", n.message_counter, after_control);
    let later = missing(n.attributes_cut);
    match n.extension {
        Some([id, l0, l1, instance, c0, c1, rest @ ..]) => {
            slots.given["sdea"] = json!({
                "attribute_id": id,
                "length": u16::from_le_bytes([*l0, *l1]),
                "instance_id": instance,
                "control": u16::from_le_bytes([*c0, *c1]),
            });
            const INDICATOR: &str = "service_update_indicator";
            match rest.first() {
                Some(indicator) => slots.given["sdea"][INDICATOR] = (*indicator).into(),
                None => slots.put(&format!("sdea.{INDICATOR}"), None::<u8>, later),
            }
        }
        // Whole, but too short for its own layout. The raw frame holds its bytes.
        Some(_) if !n.attributes_cut => slots.put("sdea", None::<u8>, "unreadable"),
        _ => slots.put("sdea", None::<u8>, later),
    }
    slots.finish()
}

fn nan_sync(s: &NanSyncBeacon<'_>) -> Value {
    let mut slots = Slots::new(json!({
        "frame_type": s.frame_control[0] >> 2 & 0b11,
        "frame_subtype": s.frame_control[0] >> 4,
        "transmitter_address_hex": hex(&s.transmitter),
        "cluster_id_hex": hex(&s.cluster_id),
        "announces_remote_id": s.announces_remote_id,
    }));
    let otherwise = missing(s.cut);
    slots.put("master_preference", s.master_preference, otherwise);
    slots.put("random_factor", s.random_factor, otherwise);
    let cluster = s.cluster_attribute.map(hex);
    slots.put("cluster_attribute_hex", cluster, otherwise);
    slots.finish()
}

/// The part of the record a framing row is about.
fn element(row: &str) -> &str {
    match row {
        "T-BCN-FRAME" => "beacon.frame_subtype",
        "T-BCN-IE" => "beacon.element_length",
        "T-BCN-OUI" => "beacon.vendor_type",
        "T-BCN-COUNTER" => "beacon.message_counter",
        "T-NAN-FRAME" => "nan.frame_subtype",
        "T-NAN-CATEGORY" => "nan.category",
        "T-NAN-CLUSTER" => "nan.cluster_id_hex",
        "T-NAN-SDA" => "nan.attribute_length",
        "T-NAN-INSTANCE" => "nan.instance_id",
        "T-NAN-CONTROL" => "nan.service_control",
        "T-NAN-INFOLEN" => "nan.service_info_length",
        "T-NAN-COUNTER" => "nan.message_counter",
        "T-NAN-SDEA" => "nan.sdea",
        "T-NAN-SYNCBEACON" => "nan_sync",
        "T-NAN-CHANNEL" => "reception.channel",
        "T-BT4-ADVTYPE" => "bt4.advertising_type",
        "T-BT4-ADLEN" => "bt4.ad_length",
        "T-BT4-APPCODE" => "bt4.application_code",
        "T-BT4-COUNTER" => "bt4.message_counter",
        "T-BT4-MESSAGE" => "message",
        "T-BT4-PHY" => "bt4.phy",
        "T-BT5-ADVTYPE" => "bt5.advertising_type",
        "T-BT5-PHY" => "bt5.primary_phy",
        "T-BT5-ADSERVICE" => "bt5.application_code",
        "T-BT5-COUNTER" => "bt5.message_counter",
        "T-BT5-LENGTH" => "bt5.secondary_length",
        "T-BCN-PACK" | "T-NAN-PACK" | "T-BT5-PACK" => "pack",
        _ => row,
    }
}

const MESSAGE_TYPES: [&str; 16] = [
    "basic_id",
    "location_vector",
    "authentication",
    "self_id",
    "system",
    "operator_id",
    "",
    "",
    "",
    "",
    "",
    "",
    "",
    "",
    "",
    "message_pack",
];
const ID_TYPES: &[&str] = &[
    "none",
    "serial_number",
    "caa_registration_id",
    "utm_assigned_uuid",
    "specific_session_id",
];
const UA_TYPES: &[&str] = &[
    "none",
    "aeroplane",
    "helicopter_or_multirotor",
    "gyroplane",
    "hybrid_lift",
    "ornithopter",
    "glider",
    "kite",
    "free_balloon",
    "captive_balloon",
    "airship",
    "free_fall_or_parachute",
    "rocket",
    "tethered_powered_aircraft",
    "ground_obstacle",
    "other",
];
const STATUSES: &[&str] = &[
    "undeclared",
    "ground",
    "airborne",
    "emergency",
    "remote_id_system_failure",
];
const HEIGHT_TYPES: &[&str] = &["above_take_off", "above_ground_level"];
const DIRECTION_SEGMENTS: &[&str] = &["below_180", "at_or_above_180"];
const SPEED_MULTIPLIERS: &[&str] = &["x0.25", "x0.75"];
const VERTICAL_ACCURACIES: &[&str] = &[
    "ge_150m_or_unknown",
    "lt_150m",
    "lt_45m",
    "lt_25m",
    "lt_10m",
    "lt_3m",
    "lt_1m",
];
const HORIZONTAL_ACCURACIES: &[&str] = &[
    "ge_18520m_or_unknown",
    "lt_18520m",
    "lt_7408m",
    "lt_3704m",
    "lt_1852m",
    "lt_926m",
    "lt_555.6m",
    "lt_185.2m",
    "lt_92.6m",
    "lt_30m",
    "lt_10m",
    "lt_3m",
    "lt_1m",
];
const SPEED_ACCURACIES: &[&str] = &[
    "ge_10mps_or_unknown",
    "lt_10mps",
    "lt_3mps",
    "lt_1mps",
    "lt_0.3mps",
];
const AUTH_TYPES: &[&str] = &[
    "none",
    "uas_id_signature",
    "operator_id_signature",
    "message_set_signature",
    "network_remote_id",
    "specific_authentication",
];
const DESCRIPTION_TYPES: &[&str] = &["text", "emergency", "extended_status"];
const CLASSIFICATION_TYPES: &[&str] = &["undeclared", "european_union"];
const OPERATOR_LOCATION_TYPES: &[&str] = &["take_off", "dynamic", "fixed"];
const EU_CATEGORIES: &[&str] = &["undeclared", "open", "specific", "certified"];
const EU_CLASSES: &[&str] = &[
    "undeclared",
    "class_0",
    "class_1",
    "class_2",
    "class_3",
    "class_4",
    "class_5",
    "class_6",
];
const OPERATOR_ID_TYPES: &[&str] = &["operator_id"];

fn field(raw: impl Into<Value>, state: FieldState) -> Value {
    json!({"raw": raw.into(), "state": state.name()})
}

/// Reserved bits: raw and state only.
fn reserved<R: Into<Value>>(c: Code<R>) -> Value {
    field(c.raw, c.state)
}

/// A count, a length or a page: the code is the value.
fn integer<R: Into<Value> + Copy>(c: Code<R>) -> Value {
    let mut value = field(c.raw, c.state);
    value["value"] = c.raw.into();
    value
}

fn number<R: Into<Value>>(n: Number<R>) -> Value {
    let mut value = field(n.raw, n.state);
    put(&mut value, "value", n.value);
    value
}

fn listed(c: Code, labels: &[&'static str]) -> Value {
    let mut value = field(c.raw, c.state);
    let label = labels.get(usize::from(c.raw)).filter(|l| !l.is_empty());
    put(&mut value, "label", label.copied());
    value
}

/// The method type of a specific authentication. The standard names only the experimental range.
fn method(c: Code) -> Value {
    let mut value = field(c.raw, c.state);
    if c.state == FieldState::Private {
        value["label"] = "experimental".into();
    }
    value
}

fn bytes(raw: &[u8], state: FieldState) -> Value {
    json!({"raw_hex": hex(raw), "state": state.name()})
}

fn text(t: Text<'_>) -> Value {
    let mut value = bytes(t.raw, t.state);
    put(&mut value, "value", t.value.map(|_| characters(t)));
    value["data_after_null"] = t.data_after_null.into();
    value["non_ascii"] = t.non_ascii.into();
    value
}

fn characters(t: Text<'_>) -> String {
    t.chars().collect()
}

fn instant(t: Timestamp) -> Value {
    let mut value = field(t.raw, t.state);
    value["value_utc"] = utc(t.unix_seconds * 1_000_000).into();
    value
}

/// Name the ruling a reading rests on.
fn ruled(mut field: Value, rests: bool, ruling: &str) -> Value {
    if rests {
        field["ambiguity"] = ruling.into();
    }
    field
}

fn header(message_type: Code, protocol_version: Code) -> Value {
    json!({
        "message_type": listed(message_type, &MESSAGE_TYPES),
        "protocol_version": ruled(integer(protocol_version), protocol_version.raw == 15, "AMB-08"),
    })
}

fn message(m: &Message<'_>, index: usize, reception: &Reception) -> Value {
    let (class, kind, fields) = match &m.body {
        Body::BasicId(b) => ("BasicIdMessage", "basic_id", basic_id(b)),
        Body::Location(l) => (
            "LocationVectorMessage",
            "location_vector",
            location(l, reception),
        ),
        Body::AuthenticationPage0(a) => {
            let mut fields = json!({
                "auth_type": listed(a.auth_type, AUTH_TYPES),
                "page_number": integer(a.page),
                "last_page_reserved": reserved(a.reserved),
                "last_page_index": integer(a.last_page_index),
                "length": integer(a.length),
                "timestamp": ruled(instant(a.timestamp), true, "AMB-05"),
                "data": bytes(a.data, FieldState::Value),
            });
            put(&mut fields, "specific_method_type", a.method.map(method));
            ("AuthenticationPage0Message", "authentication_page0", fields)
        }
        Body::AuthenticationPage(a) => (
            "AuthenticationPageMessage",
            "authentication_page",
            json!({
                "auth_type": listed(a.auth_type, AUTH_TYPES),
                "page_number": integer(a.page),
                "data": bytes(a.data, FieldState::Value),
            }),
        ),
        Body::SelfId(s) => (
            "SelfIdMessage",
            "self_id",
            json!({
                "description_type": listed(s.description_type, DESCRIPTION_TYPES),
                "description": text(s.description),
            }),
        ),
        Body::System(s) => ("SystemMessage", "system", system(s)),
        Body::OperatorId(o) => (
            "OperatorIdMessage",
            "operator_id",
            json!({
                "operator_id_type": listed(o.id_type, OPERATOR_ID_TYPES),
                "operator_id": text(o.id),
                "reserved": reserved(o.reserved),
            }),
        ),
        Body::Other => ("UndefinedTypeMessage", "undefined_type", json!({})),
    };
    let mut value = json!({
        "message_class": class,
        "kind": kind,
        "index": index,
        "raw_hex": hex(m.raw),
        "header": header(m.message_type, m.protocol_version),
    });
    if let (Value::Object(all), Value::Object(fields)) = (&mut value, fields) {
        all.extend::<Map<_, _>>(fields);
    }
    value
}

fn basic_id(b: &BasicId<'_>) -> Value {
    let mut id = bytes(b.uas_id.raw, b.uas_id.state);
    match b.uas_id.id {
        Id::Text(t) => {
            id["text"] = characters(t).into();
            id["data_after_null"] = t.data_after_null.into();
            id["non_ascii"] = t.non_ascii.into();
        }
        Id::Uuid(u) => id["uuid"] = u.to_string().into(),
        Id::Session { kind, id: rest } => {
            id["session_id_type"] = kind.into();
            id["session_id_hex"] = hex(rest).into();
        }
        Id::None | Id::Undefined => {}
    }
    json!({
        "id_type": ruled(listed(b.id_type, ID_TYPES), b.id_type.raw > 4, "AMB-12"),
        "ua_type": listed(b.ua_type, UA_TYPES),
        "uas_id": id,
        "reserved": reserved(b.reserved),
    })
}

fn location(l: &Location, reception: &Reception) -> Value {
    let special = |state| state != FieldState::Value;
    // 63.75 m/s can be sent with either multiplier.
    let speed_limit = special(l.speed.state) || l.speed.value == Some(63.75);
    json!({
        "operational_status": listed(l.operational_status, STATUSES),
        "flags_reserved": reserved(l.flag_reserved),
        "height_type": listed(l.height_type, HEIGHT_TYPES),
        "ew_direction_segment": listed(l.ew_segment, DIRECTION_SEGMENTS),
        "speed_multiplier": listed(l.speed_multiplier, SPEED_MULTIPLIERS),
        "track_direction": ruled(number(l.direction), special(l.direction.state), "AMB-17"),
        "speed": ruled(number(l.speed), speed_limit, "AMB-10"),
        "vertical_speed": ruled(number(l.vertical_speed), special(l.vertical_speed.state), "AMB-09"),
        "latitude": number(l.latitude),
        "longitude": number(l.longitude),
        "pressure_altitude": ruled(number(l.pressure_altitude), true, "AMB-06"),
        "geodetic_altitude": altitude(l.geodetic_altitude),
        "height": altitude(l.height),
        "vertical_accuracy": listed(l.vertical_accuracy, VERTICAL_ACCURACIES),
        "horizontal_accuracy": listed(l.horizontal_accuracy, HORIZONTAL_ACCURACIES),
        "baro_altitude_accuracy": listed(l.baro_altitude_accuracy, VERTICAL_ACCURACIES),
        "speed_accuracy": listed(l.speed_accuracy, SPEED_ACCURACIES),
        "timestamp": hour_timestamp(l, reception),
        "timestamp_reserved": reserved(l.timestamp_reserved),
        "timestamp_accuracy": number(l.timestamp_accuracy),
        "reserved": reserved(l.reserved),
    })
}

fn altitude(n: Number<u16>) -> Value {
    ruled(number(n), n.raw == u16::MAX, "AMB-03")
}

/// The message sends only the time within an hour. The hour is this receiver's reading, not the
/// standard's text: the one that puts the time closest to reception, before or after. At exactly 30
/// minutes from both it is the earlier one, since a sender reports a time already past. Only a
/// trusted clock can tell.
fn hour_timestamp(l: &Location, reception: &Reception) -> Value {
    let t = l.timestamp;
    let Some(tenths) = t.tenths_since_hour else {
        return field(t.raw, t.state);
    };
    let now = reception.received_at_us;
    let ahead = i64::from(tenths) * 100_000 - (now % HOUR_US as u64) as i64;
    let nearest = if ahead >= HOUR_US / 2 {
        ahead - HOUR_US
    } else if ahead < -HOUR_US / 2 {
        ahead + HOUR_US
    } else {
        ahead
    };
    let value = match now
        .checked_add_signed(nearest)
        .filter(|_| reception.clock_trust == ClockTrust::Trusted)
    {
        Some(sent) => {
            let mut value = field(t.raw, FieldState::Value);
            value["value_utc"] = utc(sent).into();
            value
        }
        None => field(t.raw, FieldState::Unresolved),
    };
    ruled(value, true, "AMB-15")
}

fn system(s: &System) -> Value {
    let mut classification = field(s.ua_classification.raw, s.ua_classification.state);
    if let Some(eu) = s.ua_classification.eu {
        classification["category"] = listed(eu.category, EU_CATEGORIES);
        classification["class_code"] = listed(eu.class, EU_CLASSES);
    }
    json!({
        "flags_reserved": reserved(s.flags_reserved),
        "classification_type": listed(s.classification_type, CLASSIFICATION_TYPES),
        "operator_location_type": ruled(
            listed(s.operator_location_type, OPERATOR_LOCATION_TYPES),
            s.operator_location_type.raw == 3,
            "AMB-11",
        ),
        "operator_latitude": number(s.operator_latitude),
        "operator_longitude": number(s.operator_longitude),
        "area_count": integer(s.area_count),
        "area_radius": number(s.area_radius),
        "area_ceiling": altitude(s.area_ceiling),
        "area_floor": altitude(s.area_floor),
        "ua_classification": classification,
        "operator_altitude": altitude(s.operator_altitude),
        "timestamp": instant(s.timestamp),
        "reserved": reserved(s.reserved),
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Sixteen random bytes as a version 4 UUID.
fn uuid4(mut b: [u8; 16]) -> String {
    b[6] = b[6] & 0x0F | 0x40;
    b[8] = b[8] & 0x3F | 0x80;
    cybrrd_rid_core::message::Uuid(&b).to_string()
}

/// Microseconds since 1970 as an RFC 3339 UTC time.
fn utc(us: u64) -> String {
    let (seconds, micros) = (us / 1_000_000, us % 1_000_000);
    let (mut days, second) = (seconds / 86_400, seconds % 86_400);
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let mut year = 1970;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let february = 28 + u64::from(leap(year));
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    format!(
        "{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}.{micros:06}Z",
        days + 1,
        second / 3600,
        second / 60 % 60,
        second % 60
    )
}
