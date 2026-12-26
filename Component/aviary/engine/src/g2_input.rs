// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! What the receive paths can tell a G2 record about one frame, as reported and never filled in.
//!
//! Used only by [`crate::g2_records`], which writes to local files. Nothing here is sent. See
//! `cybrrd_rid_protocol::record`.

use crate::capture::GPS_FIX_FRESH_THRESHOLD_MS;
use crate::clock_discipline::TimeTrust;
use crate::sensor_gps::GpsFix;
use cybrrd_rid_protocol::models::NodeLocation;
use cybrrd_rid_protocol::observation::{AddressType, Controller, EventType, Phy};
use cybrrd_rid_protocol::record::{
    Channel, ChannelSource, ClockTrust, ReceiverPosition, ReceiverPositionSource, Reception,
    Transport,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Does the kernel say a time service keeps the clock synchronised? `None` when it does not answer.
///
/// The kernel cannot say which service, or what that service follows. On these units it is the host's
/// network time service. The call only reads, and needs no privilege.
pub fn kernel_synchronised() -> Option<bool> {
    // SAFETY: `timex` is plain integers, for which zero is valid, and `modes` 0 changes nothing.
    let mut state: libc::timex = unsafe { std::mem::zeroed() };
    // SAFETY: `state` is a valid `timex` for the length of the call.
    let result = unsafe { libc::adjtimex(&mut state) };
    synchronised(result, state.maxerror)
}

/// The kernel holds the largest possible error at 16 s from boot, and again after every step of the
/// clock, whatever a battery clock said. Only a time service lowers it. Without one it climbs back.
/// The return value is not used: some services leave the unsynchronised flag set on purpose, to keep
/// the kernel from writing the battery clock.
fn synchronised(result: libc::c_int, max_error_us: libc::c_long) -> Option<bool> {
    const LIMIT_US: libc::c_long = 16_000_000;
    (result != -1).then_some(max_error_us < LIMIT_US)
}

/// Where the receiver was at `received`: the GPS fix while it is as fresh as the published record asks,
/// or else the position in the settings, if they hold one.
pub fn receiver_position(
    settings: &NodeLocation,
    fix: Option<&GpsFix>,
    received: SystemTime,
) -> Option<ReceiverPosition> {
    let now = received.duration_since(UNIX_EPOCH).unwrap_or_default();
    let now_ms = now.as_millis() as i64;
    match fix.filter(|fix| now_ms - fix.fix_at_ms <= GPS_FIX_FRESH_THRESHOLD_MS) {
        Some(fix) => Some(ReceiverPosition {
            latitude: fix.lat,
            longitude: fix.lon,
            altitude_m: fix.altitude_reported.then_some(fix.alt_m),
            source: ReceiverPositionSource::Gps {
                measured_at_us: u64::try_from(fix.fix_at_ms).unwrap_or_default() * 1000,
                fix_quality: fix.fix_quality,
                // The GPS sensor gives zero for a value it did not get.
                satellites: Some(fix.sat_count).filter(|n| *n > 0),
                hdop: Some(fix.hdop).filter(|h| *h > 0.0),
            },
        }),
        // Settings without a position are zeros without a source.
        None => settings.position_source.map(|_| ReceiverPosition {
            latitude: settings.lat,
            longitude: settings.lon,
            altitude_m: Some(settings.alt_m),
            source: ReceiverPositionSource::Configured,
        }),
    }
}

/// The two clocks, read at capture. `monotonic` counts from the start of the recorder, and `kernel`
/// is [`kernel_synchronised`].
pub fn reception(
    received: SystemTime,
    monotonic: Duration,
    gps: &TimeTrust,
    kernel: Option<bool>,
    position: Option<ReceiverPosition>,
) -> Reception {
    // This judges the record's clock only. What the engine reports about its clock is unchanged.
    let (clock_trust, clock_source) = match (gps.is_trusted(), kernel) {
        (true, _) => (ClockTrust::Trusted, "gps"),
        (false, Some(true)) => (ClockTrust::Trusted, "network"),
        (false, Some(false)) => (ClockTrust::Untrusted, "system"),
        (false, None) => (ClockTrust::Unknown, "system"),
    };
    let since_1970 = received.duration_since(UNIX_EPOCH).unwrap_or_default();
    Reception {
        received_at_us: since_1970.as_micros() as u64,
        monotonic_ns: monotonic.as_nanos() as u64,
        clock_trust,
        clock_source,
        rssi_dbm: None,
        channel: None,
        data_rate_kbps: None,
        position,
    }
}

/// The transport of a monitor-mode packet, or `None` when it is a frame that cannot carry Remote ID.
pub fn wifi_transport(packet: &[u8]) -> Option<Transport> {
    let header = match packet {
        [_, _, low, high, ..] => usize::from(u16::from_le_bytes([*low, *high])),
        _ => return None,
    };
    if let Some(frame) = packet.get(header..) {
        return Transport::of_wifi(frame);
    }
    // No telling where the frame starts, so only a Remote ID signature can show there is one.
    let holds = |signature: &[u8]| packet.windows(signature.len()).any(|w| w == signature);
    if holds(&[0xFA, 0x0B, 0xBC, 0x0D]) {
        Some(Transport::Beacon)
    } else if holds(&[0x88, 0x69, 0x19, 0x9D, 0x92, 0x09]) {
        Some(Transport::Nan)
    } else {
        None
    }
}

/// The signal strength of the frame in dBm. A radio with several antennas reports the frame's first,
/// then each antenna's; the `Radiotap` summary keeps the last.
pub fn signal_dbm(radiotap_header: &[u8]) -> Option<i32> {
    radiotap::RadiotapIterator::from_bytes(radiotap_header)
        .ok()?
        .into_iter()
        .find_map(|field| match field {
            Ok((radiotap::field::Kind::AntennaSignal, &[dbm])) => Some(i32::from(dbm as i8)),
            _ => None,
        })
}

/// Split a monitor-mode packet into the 802.11 frame, without check sequence, and add what its
/// radiotap header reports to `reception`. `configured` is the channel the radio was set to, used
/// only when the header names none. An error is the reason no frame can be read.
pub fn wifi<'a>(
    packet: &'a [u8],
    configured: Option<u32>,
    mut reception: Reception,
) -> Result<(&'a [u8], Reception), &'static str> {
    const BAD_HEADER: &str = "bad_radiotap_header";
    let length = match packet {
        [_, _, low, high, ..] => usize::from(u16::from_le_bytes([*low, *high])),
        _ => return Err(BAD_HEADER),
    };
    let (header, mut frame) = packet.split_at_checked(length).ok_or(BAD_HEADER)?;
    let signal = signal_dbm(header);
    let header = radiotap::Radiotap::from_bytes(header).map_err(|_| BAD_HEADER)?;
    if let Some(flags) = header.flags {
        if flags.bad_fcs {
            return Err("bad_fcs");
        }
        if flags.fcs {
            frame = frame
                .len()
                .checked_sub(4)
                .and_then(|n| frame.get(..n))
                .ok_or("truncated")?;
        }
    }
    reception.rssi_dbm = signal;
    // Halves of a megabit, so the product is exact.
    reception.data_rate_kbps = header
        .rate
        .map(|r| (r.value * 1000.0) as u32)
        .filter(|kbps| *kbps != 0);
    // Zero megahertz is a header that names no channel.
    let measured = header
        .channel
        .map(|c| u32::from(c.freq))
        .filter(|mhz| *mhz != 0);
    reception.channel = match measured {
        Some(frequency_mhz) => Some(Channel {
            number: crate::nl80211::freq_mhz_to_channel(frequency_mhz),
            frequency_mhz,
            source: ChannelSource::Radiotap,
        }),
        None => configured.and_then(|number| {
            Some(Channel {
                number: Some(number),
                frequency_mhz: crate::nl80211::channel_to_freq_mhz(number).ok()?,
                source: ChannelSource::Configured,
            })
        }),
    };
    Ok((frame, reception))
}

/// A power in dBm, where 127 means the controller does not know it.
fn known(byte: u8) -> Option<i8> {
    Some(byte as i8).filter(|dbm| *dbm != 127)
}

/// The controller's report for one extended advertising report header (HCI event 0x3E, subevent
/// 0x0D). `None` when it names a PHY the Bluetooth rules do not list.
pub fn extended_report(h: &[u8; 24]) -> Option<(Controller, Option<i32>)> {
    let phy = |code| match code {
        1 => Some(Phy::Le1M),
        2 => Some(Phy::Le2M),
        3 => Some(Phy::LeCoded),
        _ => None,
    };
    let event_type = u16::from_le_bytes([h[0], h[1]]);
    let mut address = [h[3], h[4], h[5], h[6], h[7], h[8]];
    address.reverse();
    let controller = Controller {
        address,
        // Other codes are an address the controller resolved, or none at all.
        address_type: match h[2] {
            0 => Some(AddressType::Public),
            1 => Some(AddressType::Random),
            _ => None,
        },
        extended: event_type & 0x10 == 0,
        primary_phy: phy(h[9])?,
        secondary_phy: phy(h[10]),
        event_type: Some(EventType::Extended(event_type)),
        // The report has the set ID, but neither the data ID nor the secondary packet length.
        data_id: None,
        set_id: (h[11] != 0xFF).then_some(h[11]),
        secondary_length: None,
        tx_power_dbm: known(h[12]),
    };
    Some((controller, known(h[13]).map(i32::from)))
}

/// The same for one legacy advertising report (subevent 0x02), from its first eight bytes. These use
/// another list of event types, which is named with the code.
pub fn legacy_report(h: &[u8; 8]) -> Controller {
    let mut address = [h[2], h[3], h[4], h[5], h[6], h[7]];
    address.reverse();
    Controller {
        address,
        address_type: match h[1] {
            0 => Some(AddressType::Public),
            1 => Some(AddressType::Random),
            _ => None,
        },
        extended: false,
        primary_phy: Phy::Le1M,
        secondary_phy: None,
        event_type: Some(EventType::Legacy(h[0])),
        data_id: None,
        set_id: None,
        secondary_length: None,
        tx_power_dbm: None,
    }
}

/// One advertising report of a controller event.
pub enum Report<'a> {
    Whole {
        data: &'a [u8],
        controller: Controller,
        rssi_dbm: Option<i32>,
        /// The controller splits long advertisements. `None` where it cannot.
        piece: Option<Piece>,
    },
    /// Not readable as one whole advertisement, and why.
    Unusable {
        transport: Transport,
        reason: &'static str,
    },
}

/// Which advertisement a report belongs to, and whether it ends it.
#[derive(Clone, Copy)]
pub struct Piece {
    /// The report header up to the set ID, without the data status: the same in every piece.
    set: [u8; 12],
    last: bool,
}

/// The transport of a controller event with advertising reports, from the first of them. `None` for
/// any other event.
pub fn event_transport(event: &[u8]) -> Option<Transport> {
    match event {
        [4, 0x3E, _, 0x02, ..] => Some(Transport::Bluetooth4),
        [4, 0x3E, _, 0x0D, _, flags, ..] if flags & 0x10 != 0 => Some(Transport::Bluetooth4),
        [4, 0x3E, _, 0x0D, ..] => Some(Transport::Bluetooth5),
        _ => None,
    }
}

/// Every advertising report in one controller event, whatever its kind. [`Joiner`] puts the pieces of
/// one advertisement together.
pub fn reports(event: &[u8]) -> Vec<Report<'_>> {
    let Some(transport) = event_transport(event) else {
        return Vec::new();
    };
    let [_, _, length, kind, count, rest @ ..] = event else {
        return vec![unusable(transport, "malformed_report", event)];
    };
    if usize::from(*length) + 3 != event.len() {
        return vec![unusable(transport, "malformed_report", event)];
    }
    let mut out = Vec::new();
    let mut rest = rest;
    for _ in 0..*count {
        let read = if *kind == 2 {
            legacy(rest)
        } else {
            extended(rest)
        };
        let Some((report, after)) = read else {
            break;
        };
        out.push(report);
        rest = after;
    }
    // A report that runs past the end, or bytes after the last.
    if out.len() < usize::from(*count) || !rest.is_empty() {
        out.push(unusable(transport, "malformed_report", rest));
    }
    out
}

fn legacy(bytes: &[u8]) -> Option<(Report<'_>, &[u8])> {
    let (header, rest) = bytes.split_first_chunk::<9>()?;
    let (data, rest) = rest.split_at_checked(usize::from(header[8]))?;
    let (rssi, rest) = rest.split_first()?;
    let report = Report::Whole {
        data,
        controller: legacy_report(header.first_chunk()?),
        rssi_dbm: known(*rssi).map(i32::from),
        piece: None,
    };
    Some((report, rest))
}

fn extended(bytes: &[u8]) -> Option<(Report<'_>, &[u8])> {
    let (header, rest) = bytes.split_first_chunk::<24>()?;
    let (data, rest) = rest.split_at_checked(usize::from(header[23]))?;
    let transport = if header[0] & 0x10 != 0 {
        Transport::Bluetooth4
    } else {
        Transport::Bluetooth5
    };
    // Data status: 0 complete, 1 more to come, 2 cut by the controller, 3 reserved.
    let status = header[0] >> 5 & 3;
    let report = match extended_report(header) {
        _ if status == 3 => unusable(transport, "malformed_report", data),
        Some((controller, rssi_dbm)) => {
            let mut set = *header.first_chunk()?;
            set[0] &= !0x60;
            Report::Whole {
                data,
                controller,
                rssi_dbm,
                piece: Some(Piece {
                    set,
                    last: status != 1,
                }),
            }
        }
        None => unusable(transport, "unlisted_phy", data),
    };
    Some((report, rest))
}

/// `reason` when the bytes show Remote ID. Without its signature they are like any other advertisement.
fn unusable<'a>(transport: Transport, reason: &'static str, bytes: &[u8]) -> Report<'a> {
    let marked = bytes.windows(3).any(|w| w == [0x16, 0xFA, 0xFF]);
    Report::Unusable {
        transport,
        reason: if marked { reason } else { "no_signature" },
    }
}

/// One advertisement, as far as its pieces have come. The controller's report is the latest piece's, so
/// its data status says whether the rest came; the time and signal strength are the first piece's.
pub struct Advertisement {
    pub data: Vec<u8>,
    pub controller: Controller,
    pub reception: Reception,
}

/// The pieces of one advertisement follow each other within milliseconds.
const JOIN_LIMIT: Duration = Duration::from_millis(500);
/// The most data one advertisement can have, by the Bluetooth rules.
const JOIN_BYTES: usize = 1650;
const JOIN_SETS: usize = 64;

/// Puts together the advertisements that the controller split. One whose rest never came is handed on
/// with what there is.
#[derive(Default)]
pub struct Joiner {
    /// Oldest first.
    open: Vec<([u8; 12], Advertisement)>,
}

impl Joiner {
    /// Take one report, and hand on every advertisement that is now done.
    pub fn add(
        &mut self,
        piece: Option<Piece>,
        data: &[u8],
        controller: Controller,
        reception: Reception,
    ) -> Vec<Advertisement> {
        let mut done = self.expired(reception.monotonic_ns);
        let new = Advertisement {
            data: data.to_vec(),
            controller,
            reception,
        };
        let Some(Piece { set, last }) = piece else {
            done.push(new);
            return done;
        };
        let advertisement = match self.open.iter().position(|(s, _)| *s == set) {
            None => new,
            Some(at) => {
                let (_, mut earlier) = self.open.remove(at);
                // A piece that opens with the Remote ID header is the start of another advertisement.
                let another = data.get(1..5) == Some(&[0x16, 0xFA, 0xFF, 0x0D]);
                if another || earlier.data.len() + data.len() > JOIN_BYTES {
                    done.push(earlier);
                    new
                } else {
                    earlier.data.extend_from_slice(data);
                    earlier.controller = controller;
                    earlier
                }
            }
        };
        if last {
            done.push(advertisement);
        } else {
            if self.open.len() == JOIN_SETS {
                done.push(self.open.remove(0).1);
            }
            self.open.push((set, advertisement));
        }
        done
    }

    /// Those that have waited too long at this monotonic time.
    pub fn expired(&mut self, monotonic_ns: u64) -> Vec<Advertisement> {
        let limit = JOIN_LIMIT.as_nanos() as u64;
        self.open
            .extract_if(.., |(_, a)| {
                monotonic_ns.saturating_sub(a.reception.monotonic_ns) > limit
            })
            .map(|(_, a)| a)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cybrrd_rid_protocol::record::Recorder;
    use serde_json::{json, Value};

    const EXPECTED: &str =
        include_str!("../../cybrrd-rid-protocol/tests/conformance/expected-record.json");
    const TRANSPORTS: &str =
        include_str!("../../cybrrd-rid-protocol/tests/conformance/vectors/transports.jsonl");

    fn vector(id: &str) -> Vec<u8> {
        let v = TRANSPORTS
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .find(|v| v["id"] == id)
            .unwrap();
        hex::decode(v["frames"][0]["hex"].as_str().unwrap()).unwrap()
    }

    fn clocks() -> Reception {
        reception(
            UNIX_EPOCH + Duration::from_micros(1_797_854_400_250_000),
            Duration::from_nanos(7),
            &TimeTrust::new(),
            Some(false),
            Some(SETTINGS),
        )
    }

    const SETTINGS: ReceiverPosition = ReceiverPosition {
        latitude: 40.5,
        longitude: -95.25,
        altitude_m: Some(320.1),
        source: ReceiverPositionSource::Configured,
    };

    /// Radiotap header with flags, rate, channel and antenna signal.
    fn packet(flags: u8, rate: u8, mhz: u16, dbm: i8, frame: &[u8]) -> Vec<u8> {
        let [f0, f1] = mhz.to_le_bytes();
        let mut p = vec![0, 0, 15, 0, 0x2E, 0, 0, 0, flags, rate, f0, f1, 0, 0];
        p.push(dbm as u8);
        p.extend_from_slice(frame);
        p
    }

    fn recorder() -> Recorder {
        Recorder::new("test-node", "0.0.0-test", || [7; 16])
    }

    #[test]
    fn a_monitor_packet_gives_the_record_its_radio_evidence() {
        let frame = vector("bcn-ordinary");
        // Set to another channel: the header is what counts.
        let raw = packet(0, 11, 2437, -61, &frame);
        let (read, r) = wifi(&raw, Some(11), clocks()).unwrap();
        assert_eq!(read, frame);
        let record = recorder().wifi(read, &r).remove(0);
        assert_eq!(
            record["reception"],
            json!({
                "received_at_utc": "2026-12-21T12:00:00.250000Z", "monotonic_ns": 7,
                "clock_trust": "untrusted", "clock_source": "system",
                "transport": "wifi_beacon", "rssi_dbm": -61, "channel": 6, "frequency_mhz": 2437,
                "channel_source": "radiotap", "band": "2.4GHz", "data_rate_kbps": 5500,
                "raw_frame_hex": hex::encode(&frame),
                "receiver_position": {"source": "configured", "latitude": 40.5, "longitude": -95.25, "altitude_m": 320.1},
            })
        );
    }

    #[test]
    fn what_the_radio_did_not_report_stays_absent() {
        let frame = vector("bcn-ordinary");
        let mut raw = vec![0, 0, 8, 0, 0, 0, 0, 0];
        raw.extend_from_slice(&frame);
        let (read, r) = wifi(&raw, None, clocks()).unwrap();
        assert_eq!(read, frame);
        assert_eq!(
            (r.rssi_dbm, r.channel, r.data_rate_kbps),
            (None, None, None)
        );
        let channel = |configured| wifi(&raw, configured, clocks()).unwrap().1.channel;
        assert_eq!(
            channel(Some(149)),
            Some(Channel {
                number: Some(149),
                frequency_mhz: 5745,
                source: ChannelSource::Configured
            })
        );
        // Zero is how the scheduler says it does not know.
        assert_eq!(channel(Some(0)), None);
        // A measured frequency with no channel number is kept, not replaced by the configured one.
        let odd = packet(0, 0, 2400, -61, &frame);
        let (read, r) = wifi(&odd, Some(6), clocks()).unwrap();
        assert_eq!(r.data_rate_kbps, None);
        let record = recorder().wifi(read, &r).remove(0);
        let reception = &record["reception"];
        assert_eq!(reception["frequency_mhz"], 2400);
        assert_eq!(reception["channel_source"], "radiotap");
        assert!(reception.get("channel").is_none());
        // Zero megahertz names none.
        let blank = packet(0, 0, 0, -61, &frame);
        assert_eq!(wifi(&blank, None, clocks()).unwrap().1.channel, None);
        let r = wifi(&blank, Some(6), clocks()).unwrap().1;
        assert_eq!(r.channel.unwrap().source, ChannelSource::Configured);
    }

    #[test]
    fn signal_strength_is_that_of_the_frame_not_of_one_antenna() {
        // As a two-antenna radio reports it: -61 for the frame, then -70 on antenna 0 and -64 on 1.
        let mut raw = vec![0, 0, 21, 0];
        for present in [0xA000_0020_u32, 0xA000_0820, 0x0000_0820] {
            raw.extend(present.to_le_bytes());
        }
        raw.extend([-61i8 as u8, -70i8 as u8, 0, -64i8 as u8, 1]);
        let frame = vector("bcn-ordinary");
        raw.extend_from_slice(&frame);
        let (read, r) = wifi(&raw, None, clocks()).unwrap();
        assert_eq!((read, r.rssi_dbm), (&frame[..], Some(-61)));
    }

    #[test]
    fn the_check_sequence_is_not_part_of_the_frame() {
        let frame = vector("bcn-ordinary");
        let mut raw = packet(0x10, 2, 5745, -70, &frame);
        raw.extend_from_slice(&[1, 2, 3, 4]);
        let (read, r) = wifi(&raw, None, clocks()).unwrap();
        assert_eq!(read, frame);
        assert_eq!(r.channel.unwrap().number, Some(149));
        raw[8] = 0x50;
        assert_eq!(wifi(&raw, None, clocks()).unwrap_err(), "bad_fcs");
        let short = packet(0x10, 2, 2437, -70, &[1, 2, 3]);
        assert_eq!(wifi(&short, None, clocks()).unwrap_err(), "truncated");
        for n in 0..15 {
            let cut = wifi(&raw[..n], None, clocks());
            assert_eq!(cut.unwrap_err(), "bad_radiotap_header", "{n}");
        }
    }

    #[test]
    fn a_clock_is_trusted_when_gps_or_the_kernel_vouches_for_it() {
        let expected: Value = serde_json::from_str(EXPECTED).unwrap();
        let (unset, set) = (TimeTrust::new(), TimeTrust::new());
        let policy = crate::node_config::ClockYaml::default();
        let ms = |t: SystemTime| t.duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
        let start = ms(SystemTime::now());
        for n in 0..i64::from(policy.consistent_fixes) {
            crate::clock_discipline::discipline_from_gps(start + n, &set, &policy);
        }
        let cases = expected["clock"]["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 6);
        for case in cases {
            let gps = if case["gps"] == true { &set } else { &unset };
            let kernel = case["kernel"].as_bool();
            let r = reception(
                SystemTime::now(),
                Duration::ZERO,
                gps,
                kernel,
                Some(SETTINGS),
            );
            let trust = match r.clock_trust {
                ClockTrust::Trusted => "trusted",
                ClockTrust::Untrusted => "untrusted",
                ClockTrust::Unknown => "unknown",
            };
            assert_eq!(
                (trust, r.clock_source),
                (
                    case["trust"].as_str().unwrap(),
                    case["source"].as_str().unwrap()
                ),
                "{case}"
            );
        }
        // The kernel's word is the record's alone: the engine's own clock report does not take it.
        assert!(!unset.is_trusted());
    }

    #[test]
    fn the_kernel_is_believed_only_while_a_time_service_keeps_the_clock() {
        let expected: Value = serde_json::from_str(EXPECTED).unwrap();
        let cases = expected["clock"]["kernel_cases"].as_array().unwrap();
        assert_eq!(cases.len(), 6);
        for case in cases {
            let number = |key: &str| case[key].as_i64().unwrap();
            assert_eq!(
                synchronised(number("result") as i32, number("maxerror")),
                case["synchronised"].as_bool(),
                "{case}"
            );
        }
        // Whatever this machine's clock is, the answer is its kernel's, asked here another way.
        // SAFETY: as in `kernel_synchronised`; nothing is changed.
        let mut state: libc::timex = unsafe { std::mem::zeroed() };
        let result = unsafe { libc::clock_adjtime(libc::CLOCK_REALTIME, &mut state) };
        assert_ne!(result, -1);
        assert_eq!(kernel_synchronised(), Some(state.maxerror < 16_000_000));
    }

    #[test]
    fn a_controller_report_is_read_as_given() {
        let mut h = [0u8; 24];
        h[2] = 1;
        h[3..9].copy_from_slice(&[1, 2, 3, 4, 5, 6]);
        (h[9], h[10], h[11], h[12], h[13]) = (3, 2, 9, (-4_i8) as u8, (-80_i8) as u8);
        let (c, rssi) = extended_report(&h).unwrap();
        assert_eq!(
            c,
            Controller {
                address: [6, 5, 4, 3, 2, 1],
                address_type: Some(AddressType::Random),
                extended: true,
                primary_phy: Phy::LeCoded,
                secondary_phy: Some(Phy::Le2M),
                event_type: Some(EventType::Extended(0)),
                data_id: None,
                set_id: Some(9),
                secondary_length: None,
                tx_power_dbm: Some(-4),
            }
        );
        assert_eq!(rssi, Some(-80));
        (h[0], h[2], h[9], h[10], h[11], h[12], h[13]) = (0x10, 0xFF, 1, 0, 0xFF, 127, 127);
        let (c, rssi) = extended_report(&h).unwrap();
        assert!(!c.extended);
        assert_eq!(c.event_type, Some(EventType::Extended(0x10)));
        assert_eq!(c.tx_power_dbm, None);
        assert_eq!(
            (c.address_type, c.secondary_phy, c.set_id, rssi),
            (None, None, None, None)
        );
        assert_eq!(c.primary_phy, Phy::Le1M);
        h[2] = 0;
        assert_eq!(
            extended_report(&h).unwrap().0.address_type,
            Some(AddressType::Public)
        );
        h[9] = 0;
        assert!(extended_report(&h).is_none());

        let mut h = [3, 1, 1, 2, 3, 4, 5, 6];
        let c = legacy_report(&h);
        assert_eq!(c.address, [6, 5, 4, 3, 2, 1]);
        assert_eq!((c.extended, c.primary_phy), (false, Phy::Le1M));
        assert_eq!(
            (c.address_type, c.event_type),
            (Some(AddressType::Random), Some(EventType::Legacy(3)))
        );
        h[1] = 0;
        assert_eq!(legacy_report(&h).address_type, Some(AddressType::Public));
        h[1] = 2;
        assert_eq!(legacy_report(&h).address_type, None);
    }
}
