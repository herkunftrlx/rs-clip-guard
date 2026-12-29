use std::collections::VecDeque;
use std::time::{Duration, Instant};

use zeroize::{Zeroize, Zeroizing};

use crate::classify::SecretKind;

pub const DEFAULT_CAP: usize = 20;

pub struct Entry {
    pub id: u64,
    pub text: Zeroizing<String>,
    pub secret: Option<(SecretKind, Instant)>,
    pub clip_seq: Option<u32>,
}

pub struct History {
    cap: usize,
    next_id: u64,
    entries: VecDeque<Entry>,
}

impl History {
    pub fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            next_id: 1,
            entries: VecDeque::new(),
        }
    }

    /// Inserts a clipboard entry at the front, deduping consecutive identical items.
    pub fn push(
        &mut self,
        text: Zeroizing<String>,
        secret: Option<(SecretKind, Instant)>,
        clip_seq: Option<u32>,
    ) {
        if let Some(front) = self.entries.front_mut()
            && front.text.as_str() == text.as_str()
        {
            front.secret = secret;
            front.clip_seq = clip_seq;
            return;
        }

        let id = self.next_id;
        self.next_id += 1;
        self.entries.push_front(Entry {
            id,
            text,
            secret,
            clip_seq,
        });
        while self.entries.len() > self.cap {
            if let Some(mut evicted) = self.entries.pop_back() {
                evicted.text.zeroize();
            }
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn recent(&self, limit: usize) -> Vec<&Entry> {
        self.entries.iter().take(limit).collect()
    }

    pub fn get(&self, index: usize) -> Option<&Entry> {
        self.entries.get(index)
    }

    pub fn get_by_id(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// Refreshes a secret entry's expiry and sequence when re-copied from history.
    pub fn refresh_secret(&mut self, index: usize, expiry: Instant, clip_seq: u32) {
        if let Some(entry) = self.entries.get_mut(index)
            && let Some((kind, _)) = entry.secret
        {
            entry.secret = Some((kind, expiry));
            entry.clip_seq = Some(clip_seq);
        }
    }

    /// Refreshes a secret entry's expiry and sequence by stable entry ID.
    pub fn refresh_secret_by_id(&mut self, id: u64, expiry: Instant, clip_seq: u32) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id)
            && let Some((kind, _)) = entry.secret
        {
            entry.secret = Some((kind, expiry));
            entry.clip_seq = Some(clip_seq);
        }
    }

    /// Updates any entry tracking `old_seq` to `new_seq`, returning whether any entry changed.
    pub fn update_clip_seq(&mut self, old_seq: u32, new_seq: u32) -> bool {
        let mut updated = false;
        for entry in &mut self.entries {
            if entry.clip_seq == Some(old_seq) {
                entry.clip_seq = Some(new_seq);
                updated = true;
            }
        }
        updated
    }

    /// Zeroizes and removes all secret entries due at `now`, returning their clipboard sequences.
    pub fn expire(&mut self, now: Instant) -> Vec<u32> {
        let mut expired_seqs = Vec::new();
        let mut kept = VecDeque::with_capacity(self.entries.len());

        while let Some(mut entry) = self.entries.pop_front() {
            let due = entry.secret.is_some_and(|(_, expiry)| expiry <= now);
            if due {
                if let Some(seq) = entry.clip_seq {
                    expired_seqs.push(seq);
                }
                entry.text.zeroize();
                drop(entry);
            } else {
                kept.push_back(entry);
            }
        }

        self.entries = kept;
        expired_seqs
    }

    /// Returns the duration until the earliest armed secret expires, if any.
    pub fn next_expiry(&self, now: Instant) -> Option<Duration> {
        self.entries
            .iter()
            .filter_map(|e| e.secret.map(|(_, exp)| exp.saturating_duration_since(now)))
            .min()
    }

    pub fn has_secrets(&self) -> bool {
        self.entries.iter().any(|e| e.secret.is_some())
    }

    /// Explicitly zeroizes and discards every entry in memory.
    pub fn clear(&mut self) {
        while let Some(mut entry) = self.entries.pop_front() {
            entry.text.zeroize();
        }
    }
}

impl Default for History {
    fn default() -> Self {
        Self::new(DEFAULT_CAP)
    }
}

impl Drop for History {
    fn drop(&mut self) {
        self.clear();
    }
}

/// Formats a char-boundary-safe menu preview; secrets are masked with remaining seconds.
pub fn preview(entry: &Entry, now: Instant) -> String {
    if let Some((kind, expiry)) = entry.secret {
        let secs = expiry.saturating_duration_since(now).as_secs();
        return format!("•••• {} ({secs}s)", kind.as_str());
    }

    let mut out = String::new();
    let mut truncated = false;
    for (count, ch) in entry.text.chars().enumerate() {
        if count == 60 {
            truncated = true;
            break;
        }
        let display_ch = match ch {
            '\r' | '\n' | '\t' => ' ',
            other => other,
        };
        out.push(display_ch);
    }
    if truncated {
        out.push('…');
    }
    out
}

/// Doubles `&` so Win32 `AppendMenuW` renders literal ampersands instead of accelerators.
pub fn escape_menu_label(label: &str) -> String {
    label.replace('&', "&&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_is_utf8_safe_for_turkish_and_cyrillic() {
        let now = Instant::now();
        let tr = Entry {
            id: 1,
            text: Zeroizing::new("çğışöüÇĞİŞÖÜ".repeat(10)),
            secret: None,
            clip_seq: None,
        };
        let p_tr = preview(&tr, now);
        assert!(p_tr.ends_with('…'));
        assert!(p_tr.chars().count() <= 61);
        assert_eq!(p_tr.chars().take(60).count(), 60);

        let ru = Entry {
            id: 2,
            text: Zeroizing::new("ПриветМир".repeat(10)),
            secret: None,
            clip_seq: None,
        };
        let p_ru = preview(&ru, now);
        assert!(p_ru.ends_with('…'));
        assert!(p_ru.chars().count() <= 61);

        let secret = Entry {
            id: 3,
            text: Zeroizing::new(String::from("ghp_secretvalue")),
            secret: Some((SecretKind::GitHubToken, now + Duration::from_secs(12))),
            clip_seq: Some(42),
        };
        let p_sec = preview(&secret, now);
        assert!(p_sec.starts_with("•••• github_token ("));
        assert!(p_sec.ends_with("s)"));
        assert!(!p_sec.contains("ghp_secretvalue"));
    }

    #[test]
    fn history_dedupes_consecutive_and_caps_at_20() {
        let mut h = History::default();
        h.push(Zeroizing::new(String::from("same")), None, None);
        h.push(Zeroizing::new(String::from("same")), None, None);
        assert_eq!(h.len(), 1);

        for i in 0..25 {
            h.push(Zeroizing::new(format!("item-{i}")), None, None);
        }
        assert_eq!(h.len(), 20);
        assert_eq!(h.get(0).unwrap().text.as_str(), "item-24");
        assert_eq!(h.get(19).unwrap().text.as_str(), "item-5");
    }

    #[test]
    fn history_expires_due_secrets_and_returns_sequences() {
        let mut h = History::default();
        let now = Instant::now();
        h.push(
            Zeroizing::new(String::from("sec1")),
            Some((SecretKind::AwsKey, now + Duration::from_secs(5))),
            Some(101),
        );
        h.push(Zeroizing::new(String::from("plain")), None, Some(102));
        h.push(
            Zeroizing::new(String::from("sec2")),
            Some((SecretKind::GitHubToken, now + Duration::from_secs(15))),
            Some(103),
        );

        assert!(h.has_secrets());
        assert!(h.expire(now + Duration::from_secs(4)).is_empty());
        assert_eq!(h.len(), 3);

        let expired = h.expire(now + Duration::from_secs(5));
        assert_eq!(expired, vec![101]);
        assert_eq!(h.len(), 2);
        assert_eq!(h.get(0).unwrap().text.as_str(), "sec2");
        assert_eq!(h.get(1).unwrap().text.as_str(), "plain");

        let expired2 = h.expire(now + Duration::from_secs(20));
        assert_eq!(expired2, vec![103]);
        assert_eq!(h.len(), 1);
        assert!(!h.has_secrets());
    }

    #[test]
    fn update_clip_seq_tracks_rewritten_secret_sequence() {
        let mut h = History::default();
        let now = Instant::now();
        h.push(
            Zeroizing::new(String::from("sec")),
            Some((SecretKind::AwsKey, now + Duration::from_secs(5))),
            Some(10),
        );
        assert!(h.update_clip_seq(10, 11));
        assert!(!h.update_clip_seq(99, 100));
        let expired = h.expire(now + Duration::from_secs(6));
        assert_eq!(expired, vec![11]);
    }

    #[test]
    fn get_by_id_prevents_index_drift_after_expiry() {
        let mut h = History::default();
        let now = Instant::now();
        h.push(Zeroizing::new(String::from("plain")), None, Some(1));
        let plain_id = h.get(0).unwrap().id;
        h.push(
            Zeroizing::new(String::from("secret")),
            Some((SecretKind::GitHubToken, now + Duration::from_secs(5))),
            Some(2),
        );
        let secret_id = h.get(0).unwrap().id;
        assert_eq!(h.get(1).unwrap().id, plain_id);

        let expired = h.expire(now + Duration::from_secs(6));
        assert_eq!(expired, vec![2]);
        assert!(h.get_by_id(secret_id).is_none());
        assert_eq!(h.get_by_id(plain_id).unwrap().text.as_str(), "plain");
    }

    #[test]
    fn escape_menu_label_doubles_ampersands() {
        assert_eq!(
            escape_menu_label("https://a.test/?x=1&y=2"),
            "https://a.test/?x=1&&y=2"
        );
    }
}
