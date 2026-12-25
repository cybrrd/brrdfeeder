// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! What the receive paths can tell a G2 record about one frame, as reported and never filled in.
//!
//! Nothing here is sent. The capture loops do not call it yet: moving to G2 output is a separate
//! decision. See `cybrrd_rid_protocol::record`.

use crate::clock_discipline::TimeTrust;
use cybrrd_rid_protocol::observation::{AddressType, Controller, EventType, Phy};
use cybrrd_rid_protocol::record::{Channel, ChannelSource, ClockTrust, Reception};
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

/// The two clocks, read at capture. `monotonic` counts from the start of the recorder, and `kernel`
/// is [`kernel_synchronised`].
pub fn reception(
    received: SystemTime,
    monotonic: Duration,
    gps: &TimeTrust,
    kernel: Option<bool>,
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
    }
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
    reception.rssi_dbm = header.antenna_signal.map(|s| i32::from(s.value));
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
        )
    }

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
            let r = reception(SystemTime::now(), Duration::ZERO, gps, kernel);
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
