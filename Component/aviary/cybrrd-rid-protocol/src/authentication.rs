// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Joins the pages of an authentication message.
//!
//! Pages belong together only within one sender address, transport, message counter value and
//! authentication type, and only for [`HOLD_NS`] after the first of them. A counter comes round again
//! after 256 updates. Bluetooth sends at most one advertisement every 20 ms, so that takes longer than
//! the hold, and a sender seen at another counter value ends the set at once.
//!
//! This is joining, not checking: no signature is verified, and nothing is said about the sender.

use crate::record::Transport;
use cybrrd_rid_core::message::MESSAGE_LEN;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const HOLD_NS: u64 = 5_000_000_000;
/// Page sets held at once.
const SETS: usize = 128;
/// Bytes of data on page 0 come after its eight-byte head, on any other page after two bytes.
const PAGE_ZERO_HEAD: usize = 8;
const PAGE_HEAD: usize = 2;

type Page = [u8; MESSAGE_LEN];

/// Where pages must come from to be of one message, but for the counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Source {
    transport: Transport,
    sender: [u8; 6],
    auth_type: u8,
}

struct PageSet {
    source: Source,
    counter: u8,
    started_ns: u64,
    /// By page number, as first received.
    pages: BTreeMap<u8, Page>,
    /// Page numbers that came with different contents.
    conflicts: BTreeSet<u8>,
    /// The observations that gave the pages, in the order received.
    observations: Vec<String>,
}

/// What can be said of one message when a frame with some of its pages has arrived.
#[derive(Debug, Default)]
pub struct Joined {
    pub auth_type: u8,
    pub counter: u8,
    pub state: &'static str,
    pub held: Vec<u8>,
    pub missing: Vec<u8>,
    /// Pages of this frame that were already held.
    pub identical: Vec<u8>,
    pub conflicting: Vec<u8>,
    pub beyond_last: Vec<u8>,
    /// Last page index and Length, once page 0 is held.
    pub announced: Option<(u8, u8)>,
    pub data: Option<Vec<u8>>,
    pub additional_length: Option<u8>,
    pub additional: Option<Vec<u8>>,
    /// The earlier observations whose pages were held.
    pub earlier: Vec<String>,
}

#[derive(Default)]
pub struct Pages {
    /// Oldest first.
    sets: VecDeque<PageSet>,
    given_up: BTreeMap<(Transport, &'static str), u64>,
}

impl Pages {
    /// Give up the sets whose time is over.
    pub fn expire(&mut self, now_ns: u64) {
        for set in std::mem::take(&mut self.sets) {
            if now_ns.abs_diff(set.started_ns) < HOLD_NS {
                self.sets.push_back(set);
            } else {
                self.give_up(&set, "expired");
            }
        }
    }

    /// Take the authentication pages of one payload, in the order sent. Gives one result for each
    /// authentication type among them.
    pub fn join(
        &mut self,
        transport: Transport,
        sender: [u8; 6],
        counter: u8,
        pages: &[&Page],
        observation_id: &str,
        now_ns: u64,
    ) -> Vec<Joined> {
        let types: BTreeSet<u8> = pages.iter().map(|p| p[1] >> 4).collect();
        let sets = types.into_iter().map(|auth_type| {
            let mut own = PageSet {
                source: Source {
                    transport,
                    sender,
                    auth_type,
                },
                counter,
                started_ns: now_ns,
                pages: BTreeMap::new(),
                conflicts: BTreeSet::new(),
                observations: vec![observation_id.to_owned()],
            };
            let mut identical = BTreeSet::new();
            for page in pages.iter().filter(|p| p[1] >> 4 == auth_type) {
                own.add(page, &mut identical);
            }
            self.join_set(own, identical)
        });
        sets.collect()
    }

    /// `identical` are the pages the frame itself holds more than once.
    fn join_set(&mut self, own: PageSet, mut identical: BTreeSet<u8>) -> Joined {
        let at = self.sets.iter().position(|s| s.source == own.source);
        let held = at.and_then(|at| self.sets.remove(at).map(|set| (at, set)));
        let (at, mut held) = match held {
            Some((at, held)) if held.counter == own.counter => (at, held),
            other => {
                if let Some((_, held)) = other {
                    self.give_up(&held, "other_counter");
                }
                let joined = own.read(identical, &own.conflicts, Vec::new());
                self.hold(own);
                return joined;
            }
        };
        let earlier = held.observations.clone();
        let was_whole = held.is_whole();
        let pages_before = held.pages.len();
        for page in own.pages.values() {
            held.add(page, &mut identical);
        }
        if own.is_whole() {
            // This frame holds the whole message: nothing from before is needed, or let in.
            let conflicts: BTreeSet<u8> = own
                .pages
                .iter()
                .filter(|(number, page)| held.pages.get(number) != Some(page))
                .map(|(number, _)| *number)
                .collect();
            if !was_whole {
                // Its missing pages have now come, unless this is another message.
                self.give_up(&held, "conflicting");
            }
            let joined = own.read(identical, &conflicts, earlier);
            self.hold(own);
            return joined;
        }
        held.conflicts.extend(&own.conflicts);
        if held.pages.len() > pages_before {
            held.observations.extend(own.observations);
        }
        let joined = held.read(identical, &held.conflicts, earlier);
        self.sets.insert(at, held);
        joined
    }

    fn hold(&mut self, set: PageSet) {
        if self.sets.len() >= SETS {
            if let Some(oldest) = self.sets.pop_front() {
                self.give_up(&oldest, "memory");
            }
        }
        self.sets.push_back(set);
    }

    /// Count a set that ends before it is whole.
    fn give_up(&mut self, set: &PageSet, reason: &'static str) {
        if set.is_whole() {
            return;
        }
        let reason = if set.conflicts.is_empty() {
            reason
        } else {
            "conflicting"
        };
        *self
            .given_up
            .entry((set.source.transport, reason))
            .or_default() += 1;
    }

    /// The sets given up since the last call, by transport and reason.
    pub fn take_given_up(&mut self) -> BTreeMap<(Transport, &'static str), u64> {
        std::mem::take(&mut self.given_up)
    }
}

impl PageSet {
    fn add(&mut self, page: &Page, identical: &mut BTreeSet<u8>) {
        let number = page[1] & 0x0F;
        match self.pages.get(&number) {
            None => {
                self.pages.insert(number, *page);
            }
            Some(held) if held == page => {
                identical.insert(number);
            }
            Some(_) => {
                self.conflicts.insert(number);
            }
        }
    }

    /// Last page index and Length.
    fn announced(&self) -> Option<(u8, u8)> {
        self.pages.get(&0).map(|zero| (zero[2] & 0x0F, zero[3]))
    }

    fn missing(&self) -> Vec<u8> {
        // Until page 0 names the last page, only the highest one held shows that others exist.
        let highest = self.pages.keys().last().copied().unwrap_or_default();
        let last = self.announced().map_or(highest, |(last, _)| last);
        (0..=last).filter(|n| !self.pages.contains_key(n)).collect()
    }

    /// Is every page here, each with one content?
    fn is_whole(&self) -> bool {
        self.missing().is_empty() && self.conflicts.is_empty()
    }

    fn read(
        &self,
        identical: BTreeSet<u8>,
        conflicting: &BTreeSet<u8>,
        earlier: Vec<String>,
    ) -> Joined {
        let missing = self.missing();
        let mut joined = Joined {
            auth_type: self.source.auth_type,
            counter: self.counter,
            state: if !self.conflicts.is_empty() {
                "conflicting"
            } else if !missing.is_empty() {
                "incomplete"
            } else {
                "nonconforming"
            },
            held: self.pages.keys().copied().collect(),
            missing,
            identical: identical.into_iter().collect(),
            conflicting: conflicting.iter().copied().collect(),
            announced: self.announced(),
            earlier,
            ..Joined::default()
        };
        let Some((last, length)) = joined.announced else {
            return joined;
        };
        joined.beyond_last = self.pages.keys().copied().filter(|n| *n > last).collect();
        if !self.is_whole() {
            return joined;
        }
        let all: Vec<u8> = self
            .pages
            .range(..=last)
            .flat_map(|(number, page)| {
                let head = if *number == 0 {
                    PAGE_ZERO_HEAD
                } else {
                    PAGE_HEAD
                };
                page.iter().skip(head).copied()
            })
            .collect();
        let Some((data, rest)) = all.split_at_checked(usize::from(length)) else {
            return joined;
        };
        joined.data = Some(data.to_vec());
        // Additional data starts with its own length. Zero there, or no byte left, means none.
        joined.state = match rest.split_first() {
            Some((additional, rest)) if *additional > 0 => {
                joined.additional_length = Some(*additional);
                joined.additional = rest.get(..usize::from(*additional)).map(<[u8]>::to_vec);
                if joined.additional.is_some() {
                    "complete"
                } else {
                    "nonconforming"
                }
            }
            _ => "complete",
        };
        joined
    }
}
