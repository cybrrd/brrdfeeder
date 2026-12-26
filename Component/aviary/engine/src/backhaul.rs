// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Telemetry pump — drains captured frames onto the single multiplexed,
//! supervised NATS connection (#178).
//!
//! ## History
//! This module *was* the Warm-Capture Supervisor (#176, ratified 2026-06-16):
//! it owned a dedicated telemetry NATS connection plus all the edge-buffering /
//! wedge-detect / in-place-reconnect armor. #178 (ratified 2026-06-17, the release approver +
//! the reviewer + the development team) lifted that supervisor out into [`crate::nats_publisher`] and
//! generalized it to carry ALL message types (telemetry / heartbeat / audit /
//! substrate-audit / green-tick) over ONE connection. The armor is now shared by
//! every path — most importantly the heartbeat liveness nerve, which previously
//! rode a bare unsupervised client and could silently wedge while telemetry
//! pumped fine.
//!
//! ## What's left here
//! Just the telemetry-specific glue: drain the capture handoff channel
//! (`mpsc::Receiver<NormalizedTelemetry>`), JSON-serialize each frame, derive its
//! per-node subject, and hand the bytes to the [`NatsHandle`]. All buffering,
//! batching, broker confirmation, and reconnect live in the supervisor.
//! `handle.publish` awaits durable disk acceptance independently of the network.
//! Capture uses a separate bounded handoff. A serialization failure is a bug, not a
//! network condition: it's counted and the poison frame dropped.

use crate::audit::DropCounters;
use crate::nats_publisher::NatsHandle;
use cybrrd_rid_protocol::models::NormalizedTelemetry;
use std::sync::atomic::Ordering;
use tokio::sync::mpsc;

/// Telemetry subject prefix; full subject is `<prefix>.<node_id>`.
const TELEMETRY_SUBJECT_PREFIX: &str = "cybrrd.telemetry.frame.rid";

fn subject(node_id: &str) -> String {
    format!("{TELEMETRY_SUBJECT_PREFIX}.{node_id}")
}

/// Sends G2 records the way the pump below sends G0. For use from a thread outside the runtime.
pub struct G2Sender {
    handle: NatsHandle,
    counters: DropCounters,
    runtime: tokio::runtime::Handle,
    subject: String,
}

impl G2Sender {
    /// Must be called on the runtime that is to do the sending.
    pub fn new(handle: NatsHandle, counters: DropCounters, node_id: &str) -> Self {
        Self {
            handle,
            counters,
            runtime: tokio::runtime::Handle::current(),
            subject: subject(node_id),
        }
    }

    /// Returns once the record is safe on disk, or refused and counted as lost.
    pub fn send(&self, record: &serde_json::Value, received_at_us: u64) {
        let sent = self.handle.publish_captured_at(
            self.subject.clone(),
            record.to_string().into_bytes(),
            received_at_us / 1000,
        );
        self.runtime.block_on(sent);
    }

    /// A frame reached the queue, or found it full.
    pub fn queued(&self, accepted: bool, received_at_us: u64) {
        let boundary = crate::telemetry_loss::Boundary::CaptureBackhaul;
        if accepted {
            self.counters.resumed(boundary);
        } else {
            self.counters.buffer_full.fetch_add(1, Ordering::Relaxed);
            self.counters.record_loss(boundary, received_at_us / 1000);
        }
    }
}

/// Drain captured frames and publish them onto the shared supervised connection.
/// Returns when the capture channel closes (clean shutdown).
pub async fn run_telemetry_pump(
    mut rx: mpsc::Receiver<NormalizedTelemetry>,
    handle: NatsHandle,
    counters: DropCounters,
) {
    println!("[backhaul] telemetry pump starting (publishing via multiplexed NATS supervisor)");
    while let Some(frame) = rx.recv().await {
        let subject = subject(&frame.node.id);
        match serde_json::to_vec(&frame) {
            Ok(bytes) => {
                let _ = handle.publish(subject, bytes).await;
            }
            Err(e) => {
                // Serialization failure is a bug, not a network condition.
                // Count it; the poison frame is dropped.
                eprintln!("[backhaul] serde error (frame dropped): {}", e);
                counters.publish_failed.fetch_add(1, Ordering::Relaxed);
                counters.record_loss(
                    crate::telemetry_loss::Boundary::ProducerHandoff,
                    frame.timestamp_utc,
                );
            }
        }
    }
    println!("[backhaul] capture channel closed; telemetry pump exiting");
}
