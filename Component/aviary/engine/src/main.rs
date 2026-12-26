// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
// #179: Sentinel-indestructibility, compiler-enforced. Runtime (non-test) code
// must never .unwrap()/.expect() — a panic under panic=abort aborts the whole
// engine. Tests are exempt. Use ? / match / graceful logging instead.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod audit;
mod backhaul;
mod blue_policy; // #185 Phase 3 — E-CNP-001 Blue policy verification (the cryptographic membrane)
mod capabilities;
mod capture;
mod capture_identity;
mod clock_discipline; // #183 — GPS clock discipline (no-RTC time correctness)
mod credential_renewal;
mod dedup;
mod forensic;
mod g2_input;
mod g2_records;
mod heartbeat;
mod hunter;
mod identity;
mod memory;
mod nats_publisher; // #178 — single multiplexed, supervised NATS connection
mod nl80211;
mod node_config;
mod outage_spool;
mod release_currency;
mod rfkill;
mod rid_ble;
mod route_guard; // C5 — device-boundary default-route gate
mod schedule; // channel scheduler (C1–C4)
mod sensor; // Wave 7.2 — Sensor trait (Anastomotic Reticulum scaffold)
mod sensor_gps; // Wave 7.2 — NmeaGps impl (first non-Wi-Fi producer)
mod silver;
mod status;
mod telemetry_loss;
mod tick_publisher; // Wave 6.5 — Green Protocol 1 Hz AirspaceState publisher
mod upward;
mod watchdog; // D40 — durable operational reports and independent algedonic Red

use std::sync::Arc;

use arc_swap::ArcSwap;
use audit::DropCounters;
use cybrrd_rid_protocol::models::NormalizedTelemetry;
use heartbeat::RadioState;
use node_config::EngineConfig;
use sensor::{Sensor, SensorContext, SensorState};
use sensor_gps::{GpsFix, NmeaGps};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

// Grace is a diagnostic cadence, never a deadline for process survival. The
// caller keeps heartbeat/status tasks alive and handles shutdown while waiting.
async fn wait_for_gps(mut readiness: impl FnMut() -> (bool, bool), grace: std::time::Duration) {
    let mut deadline = std::time::Instant::now() + grace;
    loop {
        let (healthy, timed) = readiness();
        if healthy && timed {
            return;
        }
        if std::time::Instant::now() >= deadline {
            eprintln!(
                "[gps] Position preserved, GPS not live or time not trusted \
                 (gps_healthy={} time_trusted={}); heartbeat/status remain active; \
                 operational publishing still gated. Check GPS connection and sky view.",
                healthy, timed
            );
            deadline = std::time::Instant::now() + grace;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Legacy signed-policy cryptographic pre-flight. Run as a
    // throwaway `verify-blue <file>` invocation (no capabilities, no NATS):
    // parse + Ed25519-verify the draft against the compile-pinned key, exit 0
    // if valid. The host updater refuses to pull/restart on a non-zero exit.
    let argv: Vec<String> = std::env::args().collect();
    if argv.get(1).map(String::as_str) == Some("renew-owner") {
        let cfg = EngineConfig::load_with_fallback(
            "/etc/brrdfeeder/config.yaml",
            "/etc/brrdfeeder/config.yaml",
        )?;
        let hostname = argv
            .get(2)
            .ok_or("renew-owner requires the installed hostname")?;
        credential_renewal::owner_recover(&cfg.backhaul.credentials_path, &cfg.node.id, hostname)
            .await?;
        return Ok(());
    }
    if argv.get(1).map(String::as_str) == Some("verify-blue") {
        std::process::exit(blue_policy::verify_blue_file(
            argv.get(2).map(String::as_str),
        ));
    }
    if argv.get(1).map(String::as_str) == Some("update-config") {
        let path = argv.get(2).ok_or("update-config requires a config file")?;
        let cfg = EngineConfig::load_with_fallback(path, path)?;
        println!(
            "{}",
            serde_json::json!({"node_id": cfg.node.id,
            "gps_required": cfg.sensors.gps.required, "status_file": cfg.node.status_file,
            "upward_enabled": cfg.upward.is_some(),
            "ring": cfg.node.channel.as_deref().unwrap_or("general")})
        );
        return Ok(());
    }
    println!("BRRDfeeder Engine container initializing…");

    // Wave 7.1 substrate-truth gate: refuse to start if the privileged
    // operations we're about to perform (nl80211 channel control, raw
    // monitor capture) would silently fail for lack of the required
    // Linux capabilities. Substrate-honest: better to fail loud at
    // startup than to run dark and miss drone overflights.
    if let Err(failure) = capabilities::check_required() {
        eprintln!("[-] Capability check failed:\n");
        eprintln!("{}", failure);
        std::process::exit(1);
    }
    println!("[+] Linux capabilities verified: cap_net_admin + cap_net_raw");

    let cfg = EngineConfig::load_with_fallback("config.yaml", "../config.yaml")?;
    let node = cfg.to_node();

    let running_identity = identity::RunningIdentity::at_start().await;
    running_identity.log_startup(std::io::stdout(), std::io::stderr())?;
    let running_build_seq = running_identity.verified_policy_floor();
    let policy_state_path = std::path::PathBuf::from("/var/lib/brrdfeeder/policy_state.json");
    // The host package health gate alone commits release watermarks.
    println!(
        "[+] Node identity locked: id={} version={} loc=({:.6},{:.6})",
        node.id, node.version, node.location.lat, node.location.lon
    );
    let capture_selector = capture_identity::Selector::parse(
        cfg.capture.interface.as_deref(),
        cfg.capture.adapter_usb_id.as_deref(),
    )?;
    let interface = capture_selector.label();
    // C5 — device boundary: the engine administers ONLY the designated
    // capture adapter, and only its channel in this slice. If that
    // adapter carries the default route it is the host uplink, not a
    // dedicated capture adapter: fail closed BEFORE any radio
    // administration. Never the built-in Wi-Fi/BT, routes, DNS, or
    // firewall.
    if let capture_identity::Selector::Interface(_) = &capture_selector {
        if let Err(e) = route_guard::ensure_capture_interface_is_not_default_route(&interface) {
            eprintln!("[route-guard] FAILING CLOSED: {e}");
            return Err(e.into());
        }
    }
    // Channel scheduler: resolve the schedule plan once (preset +
    // explicit overrides) and surface the effective schedule — this is
    // also the migration notice for pre-scheduler configs.
    let hunter_plan = schedule::HunterPlan::from_yaml(&cfg.capture.hunter);
    // Plan-level hygiene gate: an unsupported channel in the configured set
    // is a config error, not a runtime condition. Fail closed BEFORE any
    // radio administration (same boundary discipline as the route guard) —
    // the per-channel reason replaces opaque kernel refusals every cycle.
    if !hunter_plan.refused_channels.is_empty() {
        for refused in &hunter_plan.refused_channels {
            eprintln!(
                "[hunter-plan] refusing channel {}: {}",
                refused.channel, refused.reason
            );
        }
        eprintln!(
            "[hunter-plan] FAILING CLOSED: remove the refused channels from hunter.channel_set"
        );
        return Err("hunter channel_set contains refused channels".into());
    }
    if !hunter_plan.deduped_channels.is_empty() {
        println!(
            "[hunter] channel_set deduplicated: dropped duplicate channels {:?} \
             (each channel is visited once per supercycle)",
            hunter_plan.deduped_channels
        );
    }
    println!(
        "[hunter] plan: preset={:?} channels={:?} social={:?} dwell_social={}ms \
         dwell_other={}ms jitter=±{:.0}% parked={} lock_on={}ms explicit_overrides={:?}",
        hunter_plan.preset,
        hunter_plan.channel_set,
        hunter_plan.social_channels,
        hunter_plan.dwell_social_ms,
        hunter_plan.dwell_other_ms,
        hunter_plan.jitter_fraction * 100.0,
        hunter_plan.parked,
        hunter_plan.lock_on_duration_ms,
        hunter_plan.explicit_fields,
    );
    let dedup_window_ms = cfg.tuning.edge_processing.deduplication_window_ms;
    let heartbeat_interval = cfg.tuning.heartbeat.interval_secs;
    let broker_urls = cfg.backhaul.broker_urls.clone();
    if let Err(reason) = credential_renewal::prepare(&cfg.backhaul.credentials_path, &node.id) {
        credential_renewal::unavailable();
        eprintln!("[renewal] unavailable: {reason}");
    }
    let credentials_path = credential_renewal::active_path(&cfg.backhaul.credentials_path);

    let counters = DropCounters::new();
    let radio = RadioState::new();
    let (tx, rx) = mpsc::channel::<NormalizedTelemetry>(1024);

    // #178 (2026-06-17, the development team and reviewers) — the SINGLE multiplexed,
    // supervised NATS connection. Previously the engine opened five independent
    // clients (telemetry / heartbeat / audit / substrate-audit / green-tick) and
    // only telemetry carried the warm-capture armor; the heartbeat liveness nerve
    // rode a bare client that could silently wedge while telemetry pumped fine.
    // Now every publisher routes through this one supervised connection and
    // inherits flush-confirm delivery + wedge-detect + in-place reconnect +
    // disk spool. Each handle awaits durable disk custody; network waits never
    // stop the dedicated writer. Capture retains its bounded nonblocking handoff.
    // #185 Phase 3 Drop 1c — the E-CNP-001 verification membrane rides the same
    // supervised connection: a durable JetStream consumer on this node's control
    // subject that VERIFIES (does not yet execute) any signed Blue policy.
    let control = nats_publisher::ControlConfig {
        node_id: node.id.clone(),
        stream: "CYBRRD_CONTROL".to_string(),
        subject: format!("cybrrd.control.blue.policy.{}", node.id),
        state_path: policy_state_path.clone(),
        running_build_seq,
    };
    let nats = nats_publisher::start(
        broker_urls.clone(),
        credentials_path.clone(),
        counters.clone(),
        Some(control),
        &cfg.backhaul.outage_spool,
    )?;
    credential_renewal::listen_for_owner_rotation(
        nats.clone(),
        cfg.backhaul.credentials_path.clone(),
        node.id.clone(),
    )?;

    // Wave 7.1 Inc 8 — shared capture-liveness state. main.rs resolves
    // the initial ifindex once; from here on the capture loop and the
    // watchdog re-resolve it (the 2026-05-13 lesson: a cached ifindex
    // is a substrate lie waiting to happen). A failed initial resolve
    // is non-fatal — seed 0 and let the capture loop's outer iteration
    // re-resolve once the interface appears.
    let initial_ifindex = match &capture_selector {
        capture_identity::Selector::Usb(_) => 0,
        capture_identity::Selector::Interface(_) => match watchdog::iface_to_ifindex(&interface) {
            Ok(idx) => {
                println!(
                    "[+] Capture interface {} resolved to ifindex {} (initial)",
                    interface, idx
                );
                idx
            }
            Err(e) => {
                eprintln!(
                    "[!] Could not resolve initial ifindex for {}: {} — \
                 seeding 0; capture loop will re-resolve",
                    interface, e
                );
                0
            }
        },
    };
    let liveness = match capture_selector {
        capture_identity::Selector::Interface(_) => watchdog::CaptureLiveness::new(initial_ifindex),
        capture_identity::Selector::Usb(wanted) => {
            watchdog::CaptureLiveness::with_identity(capture_identity::Identity::new(wanted))
        }
    };

    // Audit emitter: 1 Hz drain of drop counters → audit subject. Publishes via
    // the shared multiplexed supervisor (#178); retain each audit window until
    // the disk writer confirms durable acceptance.
    let audit_counters = counters.clone();
    let audit_node_id = node.id.clone();
    let audit_nats = nats.clone();
    tokio::spawn(async move {
        let publisher = move |subject: String, bytes: Vec<u8>| {
            let nats = audit_nats.clone();
            async move { nats.publish_retained(subject, bytes).await }
        };
        audit::run_audit_emitter(audit_counters, audit_node_id, publisher).await;
    });

    // Wave 7.1 Hunter state — created here so heartbeat emitter and
    // Hunter task share the same Arc<HunterState> from the start.
    // When Hunter is disabled, the heartbeat emitter receives None
    // and omits the hunter block entirely (pre-Wave-7 compat).
    let hunter_state = hunter::HunterState::new();
    let (hb_hunter_state, hb_wifi_iface, hb_hunter_preset): (
        Option<std::sync::Arc<hunter::HunterState>>,
        Option<String>,
        Option<String>,
    ) = if cfg.capture.hunter.enabled {
        (
            Some(hunter_state.clone()),
            Some(interface.clone()),
            Some(format!("{:?}", hunter_plan.preset).to_lowercase()),
        )
    } else {
        (None, None, None)
    };

    // Heartbeat emitter spawn is intentionally delayed (Wave 7.3b
    // 2026-05-26): it needs the GPS sensor's health + latest-fix
    // handles to populate the Self-Diagnostic block, and those are
    // constructed by NmeaGps::start() further down. The spawn order
    // doesn't change runtime behavior (all tokio::spawned tasks run
    // concurrently); only the textual order shifts.

    // Per-frame telemetry pump: drains captured frames, serializes, and
    // publishes via the shared multiplexed supervisor (#178). The warm-capture
    // armor now lives in the supervisor, so this is a thin drain-and-forward.
    // One format or the other: with G2 there is nowhere for a G0 record to go.
    let sends_g2 = cfg.backhaul.remote_id_format == node_config::RemoteIdFormat::G2;
    let tx = (!sends_g2).then_some(tx);
    if !sends_g2 {
        let bk_counters = counters.clone();
        let bk_nats = nats.clone();
        tokio::spawn(async move {
            backhaul::run_telemetry_pump(rx, bk_nats, bk_counters).await;
        });
    }

    // Wave 7.1 Inc 7 + Inc 8 — substrate-audit channel. Now created
    // UNCONDITIONALLY: the Capture Liveness Watchdog (Inc 8) emits
    // capture_stall / capture_recovered / capture_recovery_failed
    // events whether or not the Hunter is doing channel rotation, and
    // the Hunter (Inc 7) emits tier_a_recovery / survey_failure when
    // it is enabled. Both ride this one channel through the substrate-
    // audit emitter to NATS audit subjects with full Kittler-lineage
    // provenance.
    let (substrate_audit_tx, substrate_audit_rx) =
        tokio::sync::mpsc::channel::<audit::SubstrateAuditEvent>(256);
    let sa_nats = nats.clone();
    tokio::spawn(async move {
        let publisher = move |subject: String, bytes: Vec<u8>| {
            let nats = sa_nats.clone();
            async move {
                let _ = nats.publish(subject, bytes).await;
            }
        };
        audit::run_substrate_audit_emitter(substrate_audit_rx, publisher).await;
    });

    // Wave 7.1 Inc 8 — Capture Liveness Watchdog. Spawned UNCONDITIONALLY:
    // capture can fall out of monitor mode (USB re-enumeration, driver
    // reset) regardless of whether the Hunter is rotating channels, so
    // the watchdog must witness liveness in every deployment. It owns
    // the Recovering→Up / Recovering→Error radio_status transitions.
    {
        let wd_iface = interface.clone();
        let wd_liveness = Arc::clone(&liveness);
        let wd_radio = radio.clone();
        let wd_node_id = node.id.clone();
        let wd_audit_tx = substrate_audit_tx.clone();
        tokio::spawn(async move {
            watchdog::run_watchdog(
                wd_iface,
                wd_liveness,
                wd_radio,
                wd_node_id,
                Some(wd_audit_tx),
            )
            .await;
        });
    }

    // Wave 7.1 Hunter (Kittler Substrate Defense): channel rotation
    // across the configured channel_set. Spawned only when explicitly
    // enabled in config.yaml — backward-compatible with pre-Wave-7
    // deployments that pre-lock the interface manually. Shares the
    // same Arc<HunterState> with the heartbeat emitter declared above,
    // and (Inc 8) the same Arc<CaptureLiveness> so it always targets
    // the live ifindex.
    let lock_on_duration_ms = hunter_plan.lock_on_duration_ms;
    let lock_on_min_ms = hunter_plan.lock_on_min_ms;
    if cfg.capture.hunter.enabled {
        let hunter_cfg = hunter::HunterConfig {
            plan: hunter_plan.clone(),
            lock_on_duration: std::time::Duration::from_millis(lock_on_duration_ms),
            lock_on_min: std::time::Duration::from_millis(lock_on_min_ms),
        };
        let hunter_iface = interface.clone();
        let hunter_state_for_task = hunter_state.clone();
        let hunter_node_id = node.id.clone();
        let hunter_audit_tx = substrate_audit_tx.clone();
        let hunter_liveness = Arc::clone(&liveness);
        tokio::spawn(async move {
            hunter::run_hunter(
                hunter_iface,
                hunter_cfg,
                hunter_state_for_task,
                hunter_node_id,
                Some(hunter_audit_tx),
                hunter_liveness,
            )
            .await;
        });
    } else {
        println!(
            "[hunter] disabled (capture.hunter.enabled=false); \
             interface remains on its pre-locked channel"
        );
    }

    // Wave 7.2 (2026-05-26) — NmeaGps spawn.
    //
    // First non-Wi-Fi producer in the Anastomotic Reticulum. This cut
    // populates a shared `Arc<ArcSwap<Option<GpsFix>>>` ("latest fix")
    // and logs each fix at INFO; it does NOT yet flow into the audit
    // envelope's NodeLocation stamper (that's the next cut, gated on
    // observing the sensor go Healthy on test-node-2).
    //
    // Device path is hardcoded to /dev/ttyACM1 for the MVP — matches
    // the u-blox 7 enumeration on test-node-2's Anker hub Port 1. Config-
    // driven selection (sensors.gps.device in config.yaml) is a small
    // follow-on cut once the integration shape stabilizes.
    let gps_cancel = CancellationToken::new();
    let gps_ctx = SensorContext {
        node_id: Arc::from(node.id.as_str()),
        cancel: gps_cancel.clone(),
        substrate_audit: substrate_audit_tx.clone(),
    };
    // Wave 7.4 — config-driven NmeaGps from cfg.sensors.gps.
    // The installer maps the configured host device onto a stable, narrow
    // container transport. Direct/native deployments retain their config path.
    let gps_device = std::env::var("BRRDFEEDER_GPS_TRANSPORT")
        .unwrap_or_else(|_| cfg.sensors.gps.device.clone());
    let mut gps = NmeaGps::new(gps_device);
    gps.baud = cfg.sensors.gps.baud;
    gps.stale_after = std::time::Duration::from_secs(cfg.sensors.gps.stale_after_secs);
    gps.init_sentences = cfg.sensors.gps.init.sentences();
    let mut gps_handle = gps.start(gps_ctx.clone());
    // Clone the health ArcSwap up-front so the heartbeat emitter
    // (declared further down) can capture it without re-borrowing
    // gps_handle (whose readings field gets moved into the
    // fix-keeper task below).
    let gps_handle_health = Arc::clone(&gps_handle.health);

    // #183 — GPS clock-discipline trust flag. The keeper (below) sets it once
    // the system clock is GPS-disciplined (stepped to GPS UTC, or confirmed
    // already NTP-correct). The startup gate blocks operational publishing until time
    // is trustworthy — closing the no-RTC silent-rejection seam where a
    // cold-booted feeder stamps frames with a stale clock that the Bohr Spool
    // drops as a causality violation.
    let time_trust = Arc::new(clock_discipline::TimeTrust::new());
    credential_renewal::start(
        cfg.backhaul.credentials_path.clone(),
        node.id.clone(),
        Arc::clone(&time_trust),
        nats.clone(),
    );

    // Latest-fix shared state + GPS keeper. Spawned BEFORE the startup gate so
    // fixes — and the clock discipline they carry — flow during the grace
    // window (the gate waits on what this task produces). Wave 7.3a consumer is
    // the capture loop's audit-envelope stamper; Wave 7.3b the heartbeat GPS
    // surface.
    let gps_latest: Arc<ArcSwap<Option<GpsFix>>> = Arc::new(ArcSwap::from_pointee(None));
    // Local files, sending, or both. Without files to write or G2 to send there is no recorder.
    let g2_records = if sends_g2 || cfg.capture.g2_records.is_some() {
        let place = g2_records::Place {
            settings: node.location.clone(),
            gps: Arc::clone(&gps_latest),
        };
        let files = cfg.capture.g2_records.clone();
        let sender =
            sends_g2.then(|| backhaul::G2Sender::new(nats.clone(), counters.clone(), &node.id));
        match g2_records::start(files, sender, &node.id, Arc::clone(&time_trust), place) {
            Ok(tap) => Some(tap),
            // An engine that receives but sends nothing would look healthy.
            Err(error) if sends_g2 => return Err(error.into()),
            Err(error) => {
                eprintln!("[g2-records] not started: {error}");
                None
            }
        }
    } else {
        None
    };
    let gps_latest_for_task = Arc::clone(&gps_latest);
    let keeper_time_trust = Arc::clone(&time_trust);
    let clock_policy = cfg.sensors.gps.clock.clone();
    tokio::spawn(async move {
        while let Some(fix) = gps_handle.readings.recv().await {
            gps_latest_for_task.store(Arc::new(Some(fix.clone())));
            // #183 — discipline the system clock from the receiver's UTC
            // (idempotent; no-op once trusted). Releases the publish gate.
            if let Some(gps_utc_ms) = fix.gps_utc_ms {
                clock_discipline::discipline_from_gps(
                    gps_utc_ms,
                    &keeper_time_trust,
                    &clock_policy,
                );
            }
            println!(
                "[gps] fix lat={:.6} lon={:.6} alt_m={:.1} sats={} hdop={:.2} q={}",
                fix.lat, fix.lon, fix.alt_m, fix.sat_count, fix.hdop, fix.fix_quality
            );
        }
        println!("[gps] readings channel closed; keeper task exiting");
    });

    // D32: health reporting starts after GPS handles exist but BEFORE the
    // operational startup gate. Pre-fix nodes report no current position and
    // retain the named D26 update refusal during the gate's grace period.
    let hb_node_id = node.id.clone();
    let hb_radio = radio.clone();
    let hb_nats = nats.clone();
    let hb_gps_health = Arc::clone(&gps_handle_health);
    let hb_gps_latest = Arc::clone(&gps_latest);
    // Starts before the required-GPS gate: distress must escape startup failure.
    // Separate connections/queues deliberately isolate these two upward lanes
    // from each other and from the multiplexed best-effort telemetry channel.
    let upward_cancel = CancellationToken::new();
    let upward_task = if let Some(config) = &cfg.upward {
        match upward::start(
            config,
            &node.id,
            broker_urls.clone(),
            credentials_path.clone(),
            counters.clone(),
        ) {
            Ok(handle) => Some(tokio::spawn(upward::monitor(
                handle,
                running_identity.clone(),
                radio.clone(),
                Arc::clone(&gps_handle_health),
                Arc::clone(&time_trust),
                cfg.sensors.gps.required,
                std::time::Duration::from_secs(upward::clamped_grace_s(config.red_boot_grace_s)),
                upward_cancel.clone(),
            ))),
            Err(reason) => {
                eprintln!(
                    "[upward] startup refused: {reason}; engine continues without upward delivery"
                );
                None
            }
        }
    } else {
        None
    };
    // D26: no stale environment fallback; Silver names the refusal each heartbeat.
    let hb_fleet = heartbeat::FleetProprioception {
        loss: Some(counters.clone()),
        identity: running_identity,
        silver: Some(cfg.silver_context()),
        channel: cfg
            .node
            .channel
            .clone()
            .unwrap_or_else(|| "general".to_string()),
        time_trust: Arc::clone(&time_trust),
    };
    let ble_inventory = Arc::new(arc_swap::ArcSwapOption::empty());
    let status_source = cfg.node.status_file.as_ref().map(|path| {
        status::StatusSource::new(
            path.clone(),
            interface.clone(),
            cfg.sensors.gps.device.clone(),
            Arc::clone(&ble_inventory),
            Arc::clone(&nats.status),
            Arc::clone(&liveness.frames),
            cfg.node.effective_status_interval_secs(heartbeat_interval),
        )
        .with_capture_identity(liveness.identity.clone())
    });

    let status_cleanup = status_source.clone();
    let heartbeat_task = tokio::spawn(async move {
        // #178: the heartbeat liveness nerve now rides the SHARED supervised
        // connection — the whole point of the multiplex. No bare client that can
        // silently wedge while telemetry pumps fine.
        let publisher = move |subject: String, bytes: Vec<u8>| {
            let nats = hb_nats.clone();
            async move {
                let _ = nats.publish(subject, bytes).await;
            }
        };
        heartbeat::run_heartbeat_emitter(
            hb_node_id,
            hb_radio,
            hb_hunter_state,
            hb_wifi_iface,
            // Channel scheduler: preset name for the hunter block.
            hb_hunter_preset,
            // Wave 7.3b: GPS health + latest-fix surfaces — Self-
            // Diagnostic block in the heartbeat payload.
            Some(hb_gps_health),
            Some(hb_gps_latest),
            hb_fleet,
            heartbeat_interval,
            status_source,
            publisher,
        )
        .await;
    });

    // Wave 7.4 + #183 — required-GPS + trusted-time startup gate. When
    // sensors.gps.required: true (default), the engine refuses to proceed past
    // this point until BOTH:
    //   (1) the GPS sensor reaches Healthy (first 3D fix) — position trust, and
    //   (2) the system clock is GPS-disciplined (#183) — TIME trust.
    // Position and time are separate trust dimensions; a node that knows WHERE
    // it is but not WHEN can still poison the lineage (every frame it ships in
    // the wrong-clock window is silently rejected by the Bohr Spool).
    //
    // Operators in dev/test environments without GPS hardware must explicitly
    // set `sensors.gps.required: false` in config.yaml, which bypasses this gate
    // AND stamps every emitted frame with `node_position_source: config_static`
    // (self-disclosing untrusted mode; downstream Reputation Gravity refuses
    // trust accumulation against such frames).
    if cfg.sensors.gps.required {
        let grace_secs = cfg.sensors.gps.startup_grace_secs;
        let grace = std::time::Duration::from_secs(grace_secs.max(60));
        let mut stop = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        let mut interrupt =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
        println!(
            "[gps] sensors.gps.required=true — waiting steadily for first 3D fix \
             AND GPS-disciplined system time (#183) before operational publishing",
        );
        let ready = tokio::select! {
            _ = wait_for_gps(|| (gps_handle_health.load().state == SensorState::Healthy,
                                time_trust.is_trusted()), grace) => true,
            _ = stop.recv() => false,
            _ = interrupt.recv() => false,
        };
        if !ready {
            gps_cancel.cancel();
            upward_cancel.cancel();
            heartbeat_task.abort();
            if let Some(source) = status_cleanup {
                let _ = tokio::time::timeout(std::time::Duration::from_secs(5), source.shutdown())
                    .await;
            }
            return Ok(());
        }
        println!("[+] required GPS Healthy + system time GPS-disciplined; engine proceeding");
    } else {
        println!(
            "[gps] sensors.gps.required=false (DEV MODE) — engine will start without GPS lock \
             or time discipline; ALL emitted frames will carry node_position_source: \
             config_static and are reputation-INELIGIBLE downstream"
        );
    }

    // The original substrate_audit_tx is no longer needed in main —
    // the watchdog, Hunter (optional), and NmeaGps (Wave 7.2) hold
    // their own clones. Drop it so the substrate-audit emitter's
    // channel closes cleanly if every producing task ever exits.
    // Capture now owns the final sender for forensic write-health events.

    // Capture loop (last; runs the radio thread inline). Wave 7.1
    // Inc 6 — passes the HunterState so per-frame protocol-neutral
    // drone-class detections can fire the lock-on signal. Inc 8 —
    // passes the shared CaptureLiveness so the loop can re-establish
    // monitor mode + re-open libpcap under watchdog direction.
    let capture_hunter_state = if cfg.capture.hunter.enabled {
        Some(hunter_state.clone())
    } else {
        None
    };

    // Wave 6.5 Green Protocol — 1 Hz AirspaceState tick publisher.
    // Design decision 2026-06-04 (the development team and reviewers). Gated on env
    // var BRRDFEEDER_ENABLE_AIRSPACE_PUBLISHER=true. Default-off so
    // this lands safely alongside the existing per-frame backhaul
    // path; flip the env var to cut over once the test-node-2-side
    // emission is validated against the Phase 2 globe-web consumer
    // (also default-off behind --enable-airspace-consumer).
    let airspace_publisher_enabled = std::env::var("BRRDFEEDER_ENABLE_AIRSPACE_PUBLISHER")
        .map(|v| v.eq_ignore_ascii_case("true") || v == "1")
        .unwrap_or(false);
    let observation_store = if airspace_publisher_enabled {
        println!(
            "[green-tick] airspace publisher ENABLED (env BRRDFEEDER_ENABLE_AIRSPACE_PUBLISHER=true)"
        );
        let store = tick_publisher::ObservationStore::new();
        // #178: the tick publisher now rides the SHARED supervised connection
        // rather than a dedicated client. The Green Protocol beacon path inherits
        // wedge detection, reconnect, and durable disk custody. The bounded
        // producer handoff waits for capacity; refused disk appends are counted.
        let tp_node_id: String = node.id.clone();
        let tp_static_loc = node.location.clone();
        let tp_store = Arc::clone(&store);
        let tp_gps = Arc::clone(&gps_latest);
        let tp_nats = nats.clone();
        tokio::spawn(async move {
            tick_publisher::run_tick_publisher(
                tp_node_id,
                tp_static_loc,
                tp_store,
                tp_gps,
                tp_nats,
                tokio_util::sync::CancellationToken::new(),
            )
            .await;
        });
        Some(store)
    } else {
        println!(
            "[green-tick] airspace publisher disabled (set BRRDFEEDER_ENABLE_AIRSPACE_PUBLISHER=true to enable)"
        );
        None
    };

    // REQ-BRRD-006: source emits raw AD; the shared host decoder owns ODID.
    // Start even when explicitly off so local status carries the disabled
    // intent/reason. The disabled sensor exits before inventory or HCI access.
    let mut ble_handle = rid_ble::RidBle(
        cfg.sensors.rid_ble.clone(),
        ble_inventory,
        Arc::clone(&liveness.frames),
        g2_records.clone(),
    )
    .start(gps_ctx);
    let ble_keeper = if cfg.sensors.rid_ble.enabled {
        let mut pipeline = capture::PostParse::new(
            capture::ForwardContext {
                tx: tx.clone(),
                node: node.clone(),
                counters: counters.clone(),
                hunter: capture_hunter_state.clone(),
                lock_on_duration_ms,
                gps: Arc::clone(&gps_latest),
                observation_store: observation_store.clone(),
            },
            dedup_window_ms,
        );
        let cancel = gps_cancel.clone();
        let ble_dropped = Arc::clone(&counters.rid_ble_unassociated_dropped);
        Some(tokio::spawn(async move {
            let mut decoder = cybrrd_rid_protocol::ble::BleDecoder::default();
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => {
                        // Wait for the sensor's bounded scan-disable and socket close.
                        while ble_handle.readings.recv().await.is_some() {}
                        break;
                    },
                    reading = ble_handle.readings.recv() => {
                        let Some(ad) = reading else { break; };
                        let keep_running = decoder.ingest(&ad.ad, ad.addr, ad.rssi, ad.meta)
                            .is_none_or(|data| pipeline.forward(data));
                        // Such a message is left out of G0 only, so with G2 it is not a loss.
                        let unassociated = decoder.take_unassociated_dropped();
                        if !sends_g2 {
                            ble_dropped.fetch_add(unassociated, std::sync::atomic::Ordering::Relaxed);
                        }
                        if !keep_running { break; }
                    }
                }
            }
            // Dropping the receiver also terminates a failed/closed sensor path.
        }))
    } else {
        None
    };

    // Race the capture loop against SIGTERM/SIGINT. Per ADR 0010 (Edge
    // Node Service Management), the engine MUST handle SIGTERM via a
    // bounded shutdown so systemd's Restart=always can cleanly recycle
    // us when the cleanup path would otherwise hang on a Drop-blocked
    // resource (the 2026-06-04 SIGTERM-survivor incident: a serial-port
    // task held /dev/ttyACM1 after ps -p showed the process gone).
    let capture_future = capture::start_capture_loop(
        tx,
        node,
        interface,
        dedup_window_ms,
        counters,
        radio,
        capture_hunter_state,
        lock_on_duration_ms,
        liveness,
        // Wave 7.3a: capture loop's audit-envelope stamper consumes the
        // GPS fix swap; when present + fresh, frame.node.location goes
        // dynamic. Falls back to config-static when GPS is cold/stale.
        Arc::clone(&gps_latest),
        // Wave 6.5 Green Protocol: per-drone observation cache for the
        // tick_publisher. None = legacy single-path mode.
        observation_store,
        cfg.capture.savefile.clone(),
        substrate_audit_tx,
        g2_records.clone(),
    );
    tokio::pin!(capture_future);

    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut sigint = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;

    let intentional_stop = tokio::select! {
        _ = &mut capture_future => {
            eprintln!("[shutdown] capture loop returned (unexpected); entering bounded cleanup");
            false
        }
        _ = sigterm.recv() => {
            eprintln!("[shutdown] SIGTERM received; entering bounded cleanup");
            true
        }
        _ = sigint.recv() => {
            eprintln!("[shutdown] SIGINT received; entering bounded cleanup");
            true
        }
    };

    gps_cancel.cancel(); // GPS and BLE share the engine shutdown token.
    upward_cancel.cancel();
    heartbeat_task.abort(); // stop scheduling; an in-flight blocking write may finish

    // Bounded cleanup: 5 second hard ceiling per ADR 0010. Tokio
    // software defense; systemd TimeoutStopSec=10 is the OS-level
    // failsafe. Explicit service stops must succeed even on the hard ceiling;
    // unexpected capture termination remains a failure. Restart= is unchanged.
    let exit_code = if intentional_stop { 0 } else { 1 };
    let mut cleanup_stage = "upward";
    match tokio::time::timeout(std::time::Duration::from_secs(5), async {
        eprintln!("[shutdown] waiting for upward reporting");
        if let Some(task) = upward_task {
            let _ = task.await;
        }
        cleanup_stage = "status";
        eprintln!("[shutdown] waiting for status unlink");
        if let Some(source) = status_cleanup {
            // Shares the writer lock: unlink cannot race a late rename.
            if let Err(e) = source.shutdown().await {
                eprintln!("[status] best-effort shutdown unlink failed: {e}");
            }
        }
        cleanup_stage = "ble";
        eprintln!("[shutdown] waiting for BLE keeper");
        if let Some(keeper) = ble_keeper {
            let _ = keeper.await;
        }
        // Give cancelled tasks a scheduling grace period. process::exit
        // below does not run stack destructors or await a NATS drain;
        // kernel process teardown releases any remaining descriptors.
        eprintln!("[shutdown] scheduler grace before process exit");
        cleanup_stage = "scheduler grace";
        tokio::task::yield_now().await;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        // Last, so that it covers what the receive loops handed over while stopping.
        if let Some(tap) = g2_records {
            cleanup_stage = "g2 records";
            let limit = std::time::Duration::from_secs(1);
            let _ = tokio::task::spawn_blocking(move || tap.finish(limit)).await;
        }
    })
    .await
    {
        Ok(_) => {
            eprintln!("[shutdown] cleanup complete; exit({exit_code})");
            std::process::exit(exit_code);
        }
        Err(_) => {
            eprintln!(
                "[shutdown] cleanup TIMEOUT at 5s stage={cleanup_stage}; intentional_stop={intentional_stop}; exit({exit_code})"
            );
            std::process::exit(exit_code);
        }
    }
}

#[cfg(test)]
mod gps_startup_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    #[tokio::test]
    async fn saved_position_wait_survives_grace_and_requires_both_trust_dimensions() {
        let healthy = Arc::new(AtomicBool::new(false));
        let timed = Arc::new(AtomicBool::new(false));
        let (h, t) = (healthy.clone(), timed.clone());
        let task = tokio::spawn(async move {
            wait_for_gps(
                || (h.load(Ordering::Relaxed), t.load(Ordering::Relaxed)),
                Duration::from_millis(10),
            )
            .await;
        });
        tokio::time::sleep(Duration::from_millis(550)).await;
        assert!(
            !task.is_finished(),
            "missing GPS must not terminate after grace"
        );
        healthy.store(true, Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(550)).await;
        assert!(
            !task.is_finished(),
            "GPS position must not bypass time trust"
        );
        timed.store(true, Ordering::Relaxed);
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
    }
}
