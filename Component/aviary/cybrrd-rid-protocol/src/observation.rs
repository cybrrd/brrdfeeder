// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Complete transport decode: what one received frame carries, with nothing dropped or corrected.
//!
//! [`observe_wifi`] and [`observe_bluetooth`] give one [`Observation`] for each Remote ID payload in
//! a frame. The framing is reported as sent. Where it departs from ASTM F3411-22a the observation is
//! kept and each departure is listed in [`Observation::nonconformities`], by framing row.
//!
//! A frame with no Remote ID signature gives a [`NotRemoteId`] reason instead, so every call ends in
//! an observation or a reason, never in silence.
//!
//! [`BluetoothDecoder`] also remembers the Basic ID messages each address sent. When a later
//! advertisement holds none, they are attached as an [`Inference`], apart from what was received.

use cybrrd_rid_core::message::{decode_message, Body, FieldState, Message, MESSAGE_LEN};
use cybrrd_rid_core::pack::{decode_pack, MessagePack, MAX_MESSAGES, PACK_TYPE};
use std::collections::HashMap;
use std::time::{Duration, Instant};

const ODID_TYPE: u8 = 0x0D;

const BEACON: u8 = 0x80;
const PROBE_RESPONSE: u8 = 0x50;
const ACTION: u8 = 0xD0;
/// To or from a distribution system, more fragments, protected, or order: none belongs in these
/// broadcast frames, and some change the layout.
const UNEXPECTED_FLAGS: u8 = 0xC7;
const MGMT_HEADER_LEN: usize = 24;
/// Header, then timestamp, interval and capabilities.
const BEACON_ELEMENTS: usize = 36;

const VENDOR_ELEMENT: u8 = 221;
const ODID_OUI: [u8; 3] = [0xFA, 0x0B, 0xBC];
const NAN_OUI_TYPE: [u8; 4] = [0x50, 0x6F, 0x9A, 0x13];
const NAN_CLUSTER: [u8; 6] = [0x50, 0x6F, 0x9A, 0x01, 0x00, 0xFF];
const ODID_SERVICE_ID: [u8; 6] = [0x88, 0x69, 0x19, 0x9D, 0x92, 0x09];
const NAN_ACTION: [u8; 2] = [0x04, 0x09];
const PUBLISH_WITH_INFO: u8 = 0x10;
/// Matching filter, response filter and binding bitmap: each puts more fields before the service info.
const EXTRA_CONTROL_FIELDS: u8 = 0x4C;
const NAN_FREQUENCIES_MHZ: [u32; 2] = [2437, 5745];

const SERVICE_DATA_16: u8 = 0x16;
const ODID_UUID: [u8; 2] = [0xFA, 0xFF];
/// AD type, service UUID, application code, message counter.
const AD_PREFIX_LEN: usize = 5;

const IDENTITY_TTL: Duration = Duration::from_secs(60);
const IDENTITY_ADDRESSES: usize = 128;

/// Why a frame gave no observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotRemoteId {
    /// Another kind of frame, or no Remote ID signature in it.
    NoSignature,
    /// The frame ends before its own framing says it does, and no Remote ID signature was reached.
    Truncated,
}

/// One departure from the standard's framing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nonconformity {
    /// The framing row it departs from.
    pub row: &'static str,
    pub detail: &'static str,
}

/// One Remote ID payload as received.
#[derive(Debug, Clone, PartialEq)]
pub struct Observation<'a> {
    /// The whole frame or advertisement.
    pub raw: &'a [u8],
    pub envelope: Envelope<'a>,
    pub content: Content<'a>,
    pub nonconformities: Vec<Nonconformity>,
    /// What the receiver concluded. None of it was in this frame.
    pub inferences: Vec<Inference>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Envelope<'a> {
    Beacon(Beacon),
    Nan(Nan<'a>),
    NanSyncBeacon(NanSyncBeacon<'a>),
    Bluetooth4(Bluetooth),
    Bluetooth5(Bluetooth),
}

/// The payload after the message counter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Content<'a> {
    Pack(MessagePack<'a>),
    /// One message. `surplus` holds any bytes after it.
    Message {
        raw: &'a [u8; MESSAGE_LEN],
        surplus: &'a [u8],
    },
    /// Bytes this decoder has no layout for, or too few to hold a message.
    Unreadable(&'a [u8]),
    /// The frame carries no payload by design.
    None,
}

impl<'a> Content<'a> {
    fn read(payload: &'a [u8]) -> Self {
        let pack = decode_pack(payload)
            .filter(|p| p.message_type.raw == PACK_TYPE || p.claimed_len() == payload.len());
        match (pack, payload.split_first_chunk()) {
            (Some(pack), _) => Self::Pack(pack),
            (None, Some((raw, surplus))) => Self::Message { raw, surplus },
            (None, None) => Self::Unreadable(payload),
        }
    }

    /// Every message received, in the order sent.
    pub fn messages(&self) -> Vec<Message<'a>> {
        match self {
            Self::Pack(pack) => pack.messages().collect(),
            Self::Message { raw, .. } => vec![decode_message(raw)],
            Self::Unreadable(_) | Self::None => Vec::new(),
        }
    }

    /// The count claimed by a Message Pack header.
    fn claimed(&self) -> Option<usize> {
        match self {
            Self::Pack(pack) => Some(usize::from(pack.count.raw)),
            _ => None,
        }
    }
}

/// The management frame type as sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeaconFrame {
    Beacon,
    ProbeResponse,
}

/// Wi-Fi Beacon framing. An absent value was not reached, or was not supplied by the receiver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Beacon {
    pub frame: BeaconFrame,
    /// The two frame control bytes.
    pub frame_control: [u8; 2],
    pub transmitter: [u8; 6],
    pub bssid: [u8; 6],
    pub element_id: u8,
    pub element_length: u8,
    pub oui: [u8; 3],
    pub vendor_type: Option<u8>,
    pub message_counter: Option<u8>,
    pub frequency_mhz: Option<u32>,
    /// The frame ends inside this element.
    pub cut: bool,
}

/// Neighbour Awareness Networking service discovery framing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nan<'a> {
    pub frame_control: [u8; 2],
    pub transmitter: [u8; 6],
    /// Address 3.
    pub cluster_id: [u8; 6],
    /// Category, then action.
    pub category_action: [u8; 2],
    /// OUI, then OUI type.
    pub oui_type: [u8; 4],
    pub attribute_id: u8,
    pub attribute_length: u16,
    pub service_id: [u8; 6],
    pub instance_id: Option<u8>,
    pub requestor_id: Option<u8>,
    pub service_control: Option<u8>,
    pub service_info_length: Option<u8>,
    pub message_counter: Option<u8>,
    /// The first service descriptor extension attribute, header included.
    pub extension: Option<&'a [u8]>,
    pub frequency_mhz: Option<u32>,
    /// The frame ends inside this attribute.
    pub cut: bool,
    /// The frame ends inside an attribute, this one or a later one.
    pub attributes_cut: bool,
}

impl Nan<'_> {
    /// Is the layout after the service control byte known? Only when no optional field comes first.
    pub fn layout_known(&self) -> bool {
        self.service_control.is_some_and(plain_publish)
    }
}

const fn plain_publish(service_control: u8) -> bool {
    service_control & (EXTRA_CONTROL_FIELDS | PUBLISH_WITH_INFO) == PUBLISH_WITH_INFO
}

/// A NAN synchronisation beacon of the Remote ID cluster. It carries no Remote ID message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NanSyncBeacon<'a> {
    pub frame_control: [u8; 2],
    pub transmitter: [u8; 6],
    pub cluster_id: [u8; 6],
    pub master_preference: Option<u8>,
    pub random_factor: Option<u8>,
    /// The cluster attribute, without its header.
    pub cluster_attribute: Option<&'a [u8]>,
    pub announces_remote_id: bool,
    pub frequency_mhz: Option<u32>,
    /// The frame ends inside the element that holds these.
    pub cut: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phy {
    Le1M,
    Le2M,
    LeCoded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressType {
    Public,
    Random,
}

/// The advertising type a controller reports. The two reports use different lists of codes, and one
/// is never converted to the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventType {
    /// The event type bits of an extended advertising report.
    Extended(u16),
    /// The event type code of a legacy advertising report.
    Legacy(u8),
}

/// What the Bluetooth controller reports beside the advertising data. An absent value means the
/// controller did not report it; it is never filled in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Controller {
    pub address: [u8; 6],
    pub address_type: Option<AddressType>,
    /// Extended advertising, as opposed to legacy.
    pub extended: bool,
    pub primary_phy: Phy,
    pub secondary_phy: Option<Phy>,
    pub event_type: Option<EventType>,
    pub data_id: Option<u16>,
    pub set_id: Option<u8>,
    /// Length of the secondary packet.
    pub secondary_length: Option<u16>,
    /// Transmit power, where the sender included it.
    pub tx_power_dbm: Option<i8>,
}

/// Bluetooth framing, 4 or 5. An absent value was not reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bluetooth {
    pub controller: Controller,
    pub ad_length: u8,
    pub ad_type: u8,
    pub service_uuid: [u8; 2],
    pub application_code: Option<u8>,
    pub message_counter: Option<u8>,
    /// The advertising data ends inside this structure.
    pub cut: bool,
}

/// A conclusion of the receiver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inference {
    /// This address sent this Basic ID earlier. It was not in the present advertisement.
    EarlierBasicId {
        address: [u8; 6],
        /// The Basic ID message as it was received.
        message: [u8; MESSAGE_LEN],
        /// How long before the present advertisement.
        age: Duration,
    },
}

/// Collects departures from the standard for one observation.
#[derive(Default)]
struct Findings(Vec<Nonconformity>);

impl Findings {
    fn require(&mut self, ok: bool, row: &'static str, detail: &'static str) {
        if !ok {
            self.0.push(Nonconformity { row, detail });
        }
    }
}

/// Observe one 802.11 frame, without radiotap header or check sequence. `frequency_mhz` is the
/// receive channel's centre, when known.
pub fn observe_wifi(
    frame: &[u8],
    frequency_mhz: Option<u32>,
) -> Result<Vec<Observation<'_>>, NotRemoteId> {
    let first = *frame.first().ok_or(NotRemoteId::Truncated)?;
    match first {
        BEACON => observe_beacon(frame, BeaconFrame::Beacon, frequency_mhz),
        PROBE_RESPONSE => observe_beacon(frame, BeaconFrame::ProbeResponse, frequency_mhz),
        ACTION => observe_nan(frame, frequency_mhz),
        _ => Err(NotRemoteId::NoSignature),
    }
}

/// The start of every management frame.
struct Management {
    frame_control: [u8; 2],
    transmitter: [u8; 6],
    address3: [u8; 6],
    plain: bool,
}

impl Management {
    fn read(frame: &[u8]) -> Option<Self> {
        let h: &[u8; MGMT_HEADER_LEN] = frame.first_chunk()?;
        Some(Self {
            frame_control: [h[0], h[1]],
            transmitter: [h[10], h[11], h[12], h[13], h[14], h[15]],
            address3: [h[16], h[17], h[18], h[19], h[20], h[21]],
            plain: h[1] & UNEXPECTED_FLAGS == 0 && h[22] & 0x0F == 0,
        })
    }
}

const NOT_PLAIN: &str = "protected, fragmented, ordered or relayed frame";

fn finish<'a>(found: Vec<Observation<'a>>, cut: bool) -> Result<Vec<Observation<'a>>, NotRemoteId> {
    match (found.is_empty(), cut) {
        (false, _) => Ok(found),
        (true, true) => Err(NotRemoteId::Truncated),
        (true, false) => Err(NotRemoteId::NoSignature),
    }
}

fn observe_beacon(
    frame: &[u8],
    kind: BeaconFrame,
    frequency_mhz: Option<u32>,
) -> Result<Vec<Observation<'_>>, NotRemoteId> {
    let header = Management::read(frame).ok_or(NotRemoteId::Truncated)?;
    let mut rest = frame.get(BEACON_ELEMENTS..).ok_or(NotRemoteId::Truncated)?;
    let mut found = Vec::new();
    let mut cut = false;
    while let [id, length, after @ ..] = rest {
        let whole = after.split_at_checked(usize::from(*length));
        let (body, next) = whole.unwrap_or((after, &[]));
        cut |= whole.is_none();
        rest = next;
        if *id != VENDOR_ELEMENT {
            continue;
        }
        if let Some(attributes) = body.strip_prefix(&NAN_OUI_TYPE) {
            found.extend(observe_sync(
                frame,
                &header,
                attributes,
                whole.is_some(),
                frequency_mhz,
            ));
        }
        let Some(after_oui) = body.strip_prefix(&ODID_OUI) else {
            continue;
        };
        let vendor_type = after_oui.first().copied();
        let message_counter = after_oui.get(1).copied();
        let payload = after_oui.get(2..).unwrap_or_default();
        let content = if vendor_type == Some(ODID_TYPE) {
            Content::read(payload)
        } else {
            Content::Unreadable(payload)
        };
        let mut f = Findings::default();
        f.require(
            kind == BeaconFrame::Beacon,
            "T-BCN-FRAME",
            "a probe response, not a beacon",
        );
        f.require(header.plain, "T-BCN-FRAME", NOT_PLAIN);
        f.require(whole.is_some(), "T-BCN-IE", "the element is cut short");
        if let (Some(_), Some(count)) = (whole, content.claimed()) {
            f.require(
                usize::from(*length) == 8 + MESSAGE_LEN * count,
                "T-BCN-IE",
                "the element length does not fit the message count",
            );
        }
        f.require(
            vendor_type == Some(ODID_TYPE),
            "T-BCN-OUI",
            "not the Remote ID vendor type",
        );
        f.require(
            message_counter.is_some(),
            "T-BCN-COUNTER",
            "no message counter",
        );
        f.require(pack_is_whole(&content), "T-BCN-PACK", BAD_PACK);
        found.push(Observation {
            raw: frame,
            envelope: Envelope::Beacon(Beacon {
                frame: kind,
                frame_control: header.frame_control,
                transmitter: header.transmitter,
                bssid: header.address3,
                element_id: *id,
                element_length: *length,
                oui: ODID_OUI,
                vendor_type,
                message_counter,
                frequency_mhz,
                cut: whole.is_none(),
            }),
            content,
            nonconformities: f.0,
            inferences: Vec::new(),
        });
    }
    finish(found, cut || rest.len() == 1)
}

const BAD_PACK: &str = "not a Message Pack of 1 to 9 whole 25-byte messages";

/// A Message Pack header the standard allows, and at least the messages it claims.
fn pack_is_whole(content: &Content) -> bool {
    let Content::Pack(pack) = content else {
        return false;
    };
    pack.message_type.raw == PACK_TYPE
        && pack.message_size.state == FieldState::Value
        && (1..=MAX_MESSAGES).contains(&pack.count.raw)
        && pack.claimed_len() <= pack.raw.len()
}

/// Split off one NAN attribute: ID, declared length, the bytes present, whether that is all of them.
fn attribute<'a>(rest: &mut &'a [u8]) -> Option<(u8, u16, &'a [u8], bool)> {
    let [id, low, high, after @ ..] = *rest else {
        return None;
    };
    let length = u16::from_le_bytes([*low, *high]);
    let whole = after.split_at_checked(usize::from(length));
    let (body, next) = whole.unwrap_or((after, &[]));
    *rest = next;
    Some((*id, length, body, whole.is_some()))
}

fn observe_sync<'a>(
    frame: &'a [u8],
    header: &Management,
    mut attributes: &'a [u8],
    element_whole: bool,
    frequency_mhz: Option<u32>,
) -> Option<Observation<'a>> {
    let mut sync = NanSyncBeacon {
        frame_control: header.frame_control,
        transmitter: header.transmitter,
        cluster_id: header.address3,
        master_preference: None,
        random_factor: None,
        cluster_attribute: None,
        announces_remote_id: false,
        frequency_mhz,
        cut: !element_whole,
    };
    while let Some((id, _, body, complete)) = attribute(&mut attributes) {
        sync.cut |= !complete;
        match id {
            0 => {
                sync.master_preference = body.first().copied();
                sync.random_factor = body.get(1).copied();
            }
            1 => sync.cluster_attribute = Some(body),
            2 => sync.announces_remote_id |= body.as_chunks().0.contains(&ODID_SERVICE_ID),
            _ => {}
        }
    }
    sync.cut |= !attributes.is_empty();
    if !sync.announces_remote_id && sync.cluster_id != NAN_CLUSTER {
        return None; // Another NAN service's cluster.
    }
    let mut f = Findings::default();
    f.require(header.plain, "T-NAN-SYNCBEACON", NOT_PLAIN);
    f.require(
        !sync.cut,
        "T-NAN-SYNCBEACON",
        "the attributes are cut short",
    );
    f.require(
        sync.cluster_id == NAN_CLUSTER,
        "T-NAN-SYNCBEACON",
        "not the Remote ID cluster",
    );
    f.require(
        (sync.master_preference, sync.random_factor) == (Some(0xFE), Some(0xEA)),
        "T-NAN-SYNCBEACON",
        "another master indication",
    );
    f.require(
        sync.cluster_attribute.is_some(),
        "T-NAN-SYNCBEACON",
        "no cluster attribute",
    );
    Some(Observation {
        raw: frame,
        envelope: Envelope::NanSyncBeacon(sync),
        content: Content::None,
        nonconformities: f.0,
        inferences: Vec::new(),
    })
}

fn observe_nan(
    frame: &[u8],
    frequency_mhz: Option<u32>,
) -> Result<Vec<Observation<'_>>, NotRemoteId> {
    let header = Management::read(frame).ok_or(NotRemoteId::Truncated)?;
    let [category, action, o0, o1, o2, oui_type, attributes @ ..] = &frame[MGMT_HEADER_LEN..]
    else {
        return Err(NotRemoteId::Truncated);
    };
    let category_action = [*category, *action];
    let oui_type = [*o0, *o1, *o2, *oui_type];
    if oui_type != NAN_OUI_TYPE {
        return Err(NotRemoteId::NoSignature);
    }
    // Attributes can come in any order, so the extension is found before the descriptors are read.
    let mut rest = attributes;
    let mut extensions = 0;
    let mut extension = None;
    let mut cut = false;
    loop {
        let start = rest;
        let Some((id, _, _, whole)) = attribute(&mut rest) else {
            break;
        };
        cut |= !whole;
        if id == 0x0E {
            extensions += 1;
            extension = extension.or(start.get(..start.len() - rest.len()));
        }
    }
    cut |= !rest.is_empty();

    let mut found = Vec::new();
    let mut rest = attributes;
    while let Some((id, attribute_length, body, whole)) = attribute(&mut rest) {
        let Some(after_id) = body.strip_prefix(&ODID_SERVICE_ID) else {
            continue;
        };
        if id != 0x03 {
            continue;
        }
        let at = |i: usize| after_id.get(i).copied();
        let service_control = at(2);
        let readable = service_control.is_some_and(plain_publish);
        let service_info_length = at(3).filter(|_| readable);
        let message_counter = at(4).filter(|_| readable);
        let content = if readable {
            Content::read(after_id.get(5..).unwrap_or_default())
        } else {
            Content::Unreadable(after_id.get(3..).unwrap_or_default())
        };

        let mut f = Findings::default();
        f.require(header.plain, "T-NAN-FRAME", NOT_PLAIN);
        f.require(!cut, "T-NAN-FRAME", "the attributes are cut short");
        f.require(
            category_action == NAN_ACTION,
            "T-NAN-CATEGORY",
            "not a public action, vendor specific",
        );
        f.require(
            header.address3 == NAN_CLUSTER,
            "T-NAN-CLUSTER",
            "not the Remote ID cluster",
        );
        f.require(
            whole
                && service_info_length
                    .is_none_or(|n| usize::from(attribute_length) == 10 + usize::from(n)),
            "T-NAN-SDA",
            "the attribute length does not fit the service info",
        );
        f.require(
            (at(0), at(1)) == (Some(1), Some(0)),
            "T-NAN-INSTANCE",
            "not instance 1, requestor 0",
        );
        f.require(
            service_control == Some(PUBLISH_WITH_INFO),
            "T-NAN-CONTROL",
            "not a plain publish with service info",
        );
        f.require(
            service_info_length.is_some_and(|n| {
                content
                    .claimed()
                    .is_none_or(|count| usize::from(n) == 4 + MESSAGE_LEN * count)
            }),
            "T-NAN-INFOLEN",
            "the service info length does not fit the message count",
        );
        f.require(
            message_counter.is_some(),
            "T-NAN-COUNTER",
            "no message counter",
        );
        f.require(
            pack_is_whole(&content) && pack_is_exact(&content),
            "T-NAN-PACK",
            BAD_PACK,
        );
        f.require(
            extensions <= 1,
            "T-NAN-SDEA",
            "more than one extension attribute",
        );
        f.require(
            extension.is_none_or(|e| e.len() == 7 && e.starts_with(&[0x0E, 0x04, 0, 1, 0, 2])),
            "T-NAN-SDEA",
            "not the extension attribute the standard gives",
        );
        f.require(
            frequency_mhz.is_none_or(|m| NAN_FREQUENCIES_MHZ.contains(&m)),
            "T-NAN-CHANNEL",
            "neither channel 6 nor channel 149",
        );
        found.push(Observation {
            raw: frame,
            envelope: Envelope::Nan(Nan {
                frame_control: header.frame_control,
                transmitter: header.transmitter,
                cluster_id: header.address3,
                category_action,
                oui_type,
                attribute_id: id,
                attribute_length,
                service_id: ODID_SERVICE_ID,
                instance_id: at(0),
                requestor_id: at(1),
                service_control,
                service_info_length,
                message_counter,
                extension,
                frequency_mhz,
                cut: !whole,
                attributes_cut: cut,
            }),
            content,
            nonconformities: f.0,
            inferences: Vec::new(),
        });
    }
    finish(found, cut)
}

/// No bytes beyond the messages the count claims.
fn pack_is_exact(content: &Content) -> bool {
    matches!(content, Content::Pack(p) if p.claimed_len() == p.raw.len())
}

/// Observe one advertisement: `data` is its whole advertising data. No state is kept, so nothing is
/// inferred; see [`BluetoothDecoder`].
pub fn observe_bluetooth(
    data: &[u8],
    controller: Controller,
) -> Result<Vec<Observation<'_>>, NotRemoteId> {
    let mut rest = data;
    let mut found = Vec::new();
    let mut cut = false;
    while let [ad_length, after @ ..] = rest {
        if *ad_length == 0 {
            break; // Padding to the end, by the Bluetooth rules.
        }
        let whole = after.split_at_checked(usize::from(*ad_length));
        let (service, next) = whole.unwrap_or((after, &[]));
        cut |= whole.is_none();
        rest = next;
        let [SERVICE_DATA_16, u0, u1, after_uuid @ ..] = service else {
            continue;
        };
        if [*u0, *u1] != ODID_UUID {
            continue;
        }
        let application_code = after_uuid.first().copied();
        let message_counter = after_uuid.get(1).copied();
        let payload = service.get(AD_PREFIX_LEN..).unwrap_or_default();
        let content = if application_code == Some(ODID_TYPE) {
            Content::read(payload)
        } else {
            Content::Unreadable(payload)
        };
        let bluetooth = Bluetooth {
            controller,
            ad_length: *ad_length,
            ad_type: SERVICE_DATA_16,
            service_uuid: ODID_UUID,
            application_code,
            message_counter,
            cut: whole.is_none(),
        };
        let (envelope, nonconformities) = if controller.extended {
            (
                Envelope::Bluetooth5(bluetooth),
                bluetooth5_findings(&bluetooth, &content, whole.is_some()),
            )
        } else {
            (
                Envelope::Bluetooth4(bluetooth),
                bluetooth4_findings(&bluetooth, &content, whole.is_some()),
            )
        };
        found.push(Observation {
            raw: data,
            envelope,
            content,
            nonconformities,
            inferences: Vec::new(),
        });
    }
    finish(found, cut)
}

/// Connectable, scannable, directed, scan response and legacy bits of an extended report's type.
const EVENT_KIND: u16 = 0x1F;
const LEGACY_NONCONNECTABLE: u16 = 0x10;
/// The same kind of advertising in a legacy report.
const NONCONNECTABLE_CODE: u8 = 3;

fn bluetooth4_findings(b: &Bluetooth, content: &Content, whole: bool) -> Vec<Nonconformity> {
    let mut f = Findings::default();
    f.require(
        b.controller.event_type.is_none_or(|e| match e {
            EventType::Extended(bits) => bits & EVENT_KIND == LEGACY_NONCONNECTABLE,
            EventType::Legacy(code) => code == NONCONNECTABLE_CODE,
        }),
        "T-BT4-ADVTYPE",
        "not legacy non-connectable advertising",
    );
    f.require(
        whole && usize::from(b.ad_length) == AD_PREFIX_LEN + MESSAGE_LEN,
        "T-BT4-ADLEN",
        "not the length of one message",
    );
    f.require(
        b.application_code == Some(ODID_TYPE),
        "T-BT4-APPCODE",
        "not the Open Drone ID application",
    );
    f.require(
        b.message_counter.is_some(),
        "T-BT4-COUNTER",
        "no message counter",
    );
    f.require(
        matches!(content, Content::Message { raw, .. } if !matches!(decode_message(raw).body, Body::Other)),
        "T-BT4-MESSAGE",
        "not one message of a defined type",
    );
    f.require(
        b.controller.primary_phy == Phy::Le1M
            && b.controller.secondary_phy.is_none_or(|p| p == Phy::Le1M),
        "T-BT4-PHY",
        "not LE 1M",
    );
    f.0
}

fn bluetooth5_findings(b: &Bluetooth, content: &Content, whole: bool) -> Vec<Nonconformity> {
    let mut f = Findings::default();
    f.require(
        b.controller
            .event_type
            .is_none_or(|e| matches!(e, EventType::Extended(bits) if bits & EVENT_KIND == 0)),
        "T-BT5-ADVTYPE",
        "not extended non-connectable, non-scannable advertising",
    );
    f.require(
        b.controller.primary_phy == Phy::LeCoded
            && b.controller.secondary_phy.is_none_or(|p| p == Phy::LeCoded),
        "T-BT5-PHY",
        "not LE Coded",
    );
    f.require(
        whole && b.application_code == Some(ODID_TYPE),
        "T-BT5-ADSERVICE",
        "cut short, or not the Open Drone ID application",
    );
    f.require(
        b.message_counter.is_some(),
        "T-BT5-COUNTER",
        "no message counter",
    );
    f.require(
        pack_is_whole(content) && pack_is_exact(content),
        "T-BT5-PACK",
        BAD_PACK,
    );
    if let (Some(length), Some(count)) = (b.controller.secondary_length, content.claimed()) {
        // The standard prints 18 and real senders use 19; both are accepted, and the length is kept.
        f.require(
            [18, 19].contains(&usize::from(length).wrapping_sub(MESSAGE_LEN * count)),
            "T-BT5-LENGTH",
            "the packet length does not fit the message count",
        );
    }
    f.0
}

/// The Basic ID messages one address sent, one for each ID type, with the time of the latest.
type Identities = Vec<(Instant, [u8; MESSAGE_LEN])>;

/// Bluetooth observations, with each address's earlier Basic ID messages attached as inferences.
///
/// A Bluetooth 4 advertisement holds one message, so most of them name no aircraft. Memory is
/// bounded: 128 addresses, each Basic ID for 60 seconds after it was last received.
#[derive(Default)]
pub struct BluetoothDecoder {
    identities: HashMap<[u8; 6], Identities>,
}

impl BluetoothDecoder {
    /// Observe one advertisement received at `now`.
    pub fn observe<'a>(
        &mut self,
        data: &'a [u8],
        controller: Controller,
        now: Instant,
    ) -> Result<Vec<Observation<'a>>, NotRemoteId> {
        let mut observations = observe_bluetooth(data, controller)?;
        self.identities.retain(|_, sent| {
            sent.retain(|(at, _)| now.saturating_duration_since(*at) < IDENTITY_TTL);
            !sent.is_empty()
        });
        for o in &mut observations {
            let received: Vec<[u8; MESSAGE_LEN]> = o
                .content
                .messages()
                .iter()
                .filter(
                    |m| matches!(m.body, Body::BasicId(b) if b.uas_id.state != FieldState::Unknown),
                )
                .map(|m| *m.raw)
                .collect();
            if received.is_empty() {
                let earlier = self.identities.get(&controller.address);
                o.inferences
                    .extend(earlier.into_iter().flatten().map(|(at, message)| {
                        Inference::EarlierBasicId {
                            address: controller.address,
                            message: *message,
                            age: now.saturating_duration_since(*at),
                        }
                    }));
            }
            for message in received {
                self.remember(controller.address, message, now);
            }
        }
        Ok(observations)
    }

    fn remember(&mut self, address: [u8; 6], message: [u8; MESSAGE_LEN], now: Instant) {
        if self.identities.len() >= IDENTITY_ADDRESSES && !self.identities.contains_key(&address) {
            let oldest = self
                .identities
                .iter()
                .min_by_key(|(_, sent)| sent.iter().map(|(at, _)| *at).max())
                .map(|(address, _)| *address);
            if let Some(oldest) = oldest {
                self.identities.remove(&oldest);
            }
        }
        let sent = self.identities.entry(address).or_default();
        // The second byte holds the ID type in its high half.
        sent.retain(|(_, m)| m[1] >> 4 != message[1] >> 4);
        sent.push((now, message));
    }
}
