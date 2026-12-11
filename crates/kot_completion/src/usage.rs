//! Local-only daily/weekly/all-time tab completion usage statistics
//! (SPEC-04 REQ-04.5 — exact parity with `vs-kot`'s `usage.ts`).
//!
//! Only numeric counters per calendar day are persisted locally. No source
//! code, suggestions, or file names are ever stored.

use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{Duration, Local, NaiveDate};
use serde::{Deserialize, Serialize};

const DAYS_KEPT: usize = 92;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageCounts {
    pub shown: u64,
    pub accepted: u64,
    pub lines: u64,
    pub characters: u64,
}

impl UsageCounts {
    pub fn add_assign(&mut self, other: &UsageCounts) {
        self.shown = self.shown.saturating_add(other.shown);
        self.accepted = self.accepted.saturating_add(other.accepted);
        self.lines = self.lines.saturating_add(other.lines);
        self.characters = self.characters.saturating_add(other.characters);
    }

    pub fn acceptance_rate_percent(&self) -> u32 {
        if self.shown == 0 {
            0
        } else {
            ((self.accepted.saturating_mul(100)) / self.shown).min(100) as u32
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageRecord {
    pub since: String,
    pub total: UsageCounts,
    pub days: BTreeMap<String, UsageCounts>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageReport {
    pub since: String,
    pub today: UsageCounts,
    pub week: UsageCounts,
    pub total: UsageCounts,
}

impl UsageRecord {
    pub fn new(today: NaiveDate) -> Self {
        Self {
            since: format_day(today),
            total: UsageCounts::default(),
            days: BTreeMap::new(),
        }
    }

    pub fn record(&mut self, day: NaiveDate, delta: UsageCounts) {
        let key = format_day(day);
        self.total.add_assign(&delta);
        self.days.entry(key).or_default().add_assign(&delta);

        while self.days.len() > DAYS_KEPT {
            if let Some(oldest) = self.days.keys().next().cloned() {
                self.days.remove(&oldest);
            } else {
                break;
            }
        }
    }

    pub fn summarize(&self, today: NaiveDate) -> UsageReport {
        let today_key = format_day(today);
        let today_counts = self.days.get(&today_key).copied().unwrap_or_default();
        let mut week = UsageCounts::default();
        for offset in 0..7 {
            let day = today - Duration::days(offset);
            if let Some(counts) = self.days.get(&format_day(day)) {
                week.add_assign(counts);
            }
        }
        UsageReport {
            since: self.since.clone(),
            today: today_counts,
            week,
            total: self.total,
        }
    }
}

fn format_day(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

pub fn count_accepted_text(text: &str) -> UsageCounts {
    let characters = text.chars().count() as u64;
    let lines = if text.is_empty() {
        0
    } else {
        text.lines().count().max(1) as u64
    };
    UsageCounts {
        shown: 0,
        accepted: 1,
        lines,
        characters,
    }
}

/// Persistent local store for tab completion usage counters.
pub struct UsageStore {
    path: PathBuf,
    record: UsageRecord,
}

impl UsageStore {
    pub fn load(path: PathBuf) -> Self {
        let today = Local::now().date_naive();
        let record = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<UsageRecord>(&raw).ok())
            .unwrap_or_else(|| UsageRecord::new(today));
        Self { path, record }
    }

    pub fn record_shown(&mut self) {
        let today = Local::now().date_naive();
        self.record.record(
            today,
            UsageCounts {
                shown: 1,
                ..Default::default()
            },
        );
        self.save();
    }

    pub fn record_accepted(&mut self, inserted_text: &str) {
        let today = Local::now().date_naive();
        self.record.record(today, count_accepted_text(inserted_text));
        self.save();
    }

    pub fn reset(&mut self) {
        let today = Local::now().date_naive();
        self.record = UsageRecord::new(today);
        self.save();
    }

    pub fn report(&self) -> UsageReport {
        self.record.summarize(Local::now().date_naive())
    }

    fn save(&self) {
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.record) {
            let _ = std::fs::write(&self.path, json);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarizes_today_seven_day_window_and_all_time_and_prunes_old_days() {
        let day0 = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        let mut record = UsageRecord::new(day0 - Duration::days(100));

        // 10 days ago: counted in total, excluded from 7-day week
        record.record(
            day0 - Duration::days(10),
            UsageCounts {
                shown: 10,
                accepted: 5,
                lines: 8,
                characters: 200,
            },
        );
        // 2 days ago: counted in week and total
        record.record(
            day0 - Duration::days(2),
            UsageCounts {
                shown: 4,
                accepted: 2,
                lines: 3,
                characters: 60,
            },
        );
        // Today: counted in today, week, and total
        record.record(
            day0,
            UsageCounts {
                shown: 2,
                accepted: 1,
                lines: 2,
                characters: 40,
            },
        );

        let report = record.summarize(day0);
        assert_eq!(report.today.accepted, 1);
        assert_eq!(report.week.accepted, 3);
        assert_eq!(report.total.accepted, 8);
        assert_eq!(report.total.acceptance_rate_percent(), 50);

        // Verify pruning keeps at most 92 day buckets
        for d in 0..110 {
            record.record(
                day0 - Duration::days(d),
                UsageCounts {
                    shown: 1,
                    ..Default::default()
                },
            );
        }
        assert!(record.days.len() <= DAYS_KEPT);
    }
}
