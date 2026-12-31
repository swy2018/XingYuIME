use crate::settings::{atomic_write_bytes, backup_corrupt_file};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

pub const MAX_PIN_SLOT: u16 = 999;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", content = "slot")]
pub enum PrefOp {
    /// Pin or position candidate at 1-based rank slot (1 = top, capped at MAX_PIN_SLOT)
    Pin(u16),
    /// Hide candidate across both userdb and system dictionaries
    Delete,
    /// Tombstone representing an explicit reset/undo so cloud sync propagates removals cleanly
    Cleared,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrefRecord {
    pub schema_id: String,
    pub code: String,
    pub word: String,
    pub op: PrefOp,
    pub updated_at_ms: i64,
    pub device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CandidateItem {
    pub text: String,
    pub comment: String,
    pub kind: String,
    pub is_pinned: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MergeStats {
    pub applied: usize,
    pub ignored: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CandidatePrefStore {
    /// Keyed by (schema_id, code, word) for O(log N) deterministic serialization and LWW CRDT merge
    records: BTreeMap<(String, String, String), PrefRecord>,
}

pub fn sanitize_pref_token(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n' | '\0'))
        .collect()
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

fn valid_op(op: &PrefOp) -> bool {
    match op {
        PrefOp::Pin(slot) => *slot >= 1 && *slot <= MAX_PIN_SLOT,
        PrefOp::Delete | PrefOp::Cleared => true,
    }
}

/// R27-23: Deterministic total-order tie-breaker for `PrefOp` matching Swift `XingYuSharedStorage`
/// so equal `(updated_at_ms, device_id)` records merge commutatively (`A+B == B+A`).
#[inline]
pub fn pref_op_lww_key(op: &PrefOp) -> (u8, u16) {
    match op {
        PrefOp::Cleared => (0, 0),
        PrefOp::Delete => (1, 0),
        PrefOp::Pin(slot) => (2, *slot),
    }
}

impl CandidatePrefStore {
    pub fn load_or_default(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(raw) => match serde_json::from_str::<Vec<PrefRecord>>(&raw) {
                Ok(list) => {
                    let mut store = Self::default();
                    for rec in list {
                        store.insert_lww(rec);
                    }
                    store
                }
                Err(_) => {
                    backup_corrupt_file(path);
                    Self::default()
                }
            },
            Err(_) => Self::default(),
        }
    }

    /// MIG03: Strictly load candidate preferences — ONLY `NotFound` yields empty store;
    /// I/O errors or corrupt JSON propagate as `Err` so migrations never clobber or drop data!
    pub fn load_strict(path: &Path) -> std::io::Result<Self> {
        match fs::read_to_string(path) {
            Ok(raw) => {
                let list: Vec<PrefRecord> = serde_json::from_str(&raw).map_err(|e| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("解析偏好文件 {} 失败: {e}", path.display()),
                    )
                })?;
                let mut store = Self::default();
                for rec in list {
                    let sc = sanitize_pref_token(&rec.schema_id);
                    let cd = sanitize_pref_token(&rec.code);
                    let wd = sanitize_pref_token(&rec.word);
                    if sc.is_empty()
                        || cd.is_empty()
                        || wd.is_empty()
                        || !valid_op(&rec.op)
                        || !(0..=crate::evolution::MAX_VALID_EPOCH_MS).contains(&rec.updated_at_ms)
                    {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            format!(
                                "偏好文件 {} 包含非法槽位、空字段或越界时间戳记录",
                                path.display()
                            ),
                        ));
                    }
                    store.insert_lww(rec);
                }
                Ok(store)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save_atomic(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let list: Vec<&PrefRecord> = self.records.values().collect();
        let data = serde_json::to_vec_pretty(&list)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        atomic_write_bytes(path, &data)
    }

    pub fn all_records(&self) -> Vec<PrefRecord> {
        self.records.values().cloned().collect()
    }

    pub fn active_records(&self) -> Vec<PrefRecord> {
        self.records
            .values()
            .filter(|r| !matches!(r.op, PrefOp::Cleared))
            .cloned()
            .collect()
    }

    pub fn is_deleted(&self, schema_id: &str, code: &str, word: &str) -> bool {
        let key = (
            sanitize_pref_token(schema_id),
            sanitize_pref_token(code),
            sanitize_pref_token(word),
        );
        matches!(self.records.get(&key), Some(r) if matches!(r.op, PrefOp::Delete))
    }

    pub fn records_since(&self, since_ms: i64) -> Vec<PrefRecord> {
        self.records
            .values()
            .filter(|r| r.updated_at_ms > since_ms)
            .cloned()
            .collect()
    }

    /// R27-24: Validate all preference timestamps stay within `0..=MAX_VALID_EPOCH_MS`.
    pub fn validate_timestamps(&self) -> Result<(), String> {
        for rec in self.records.values() {
            if !(0..=crate::evolution::MAX_VALID_EPOCH_MS).contains(&rec.updated_at_ms) {
                return Err(format!(
                    "候选偏好记录 {}({}) 时间戳 {} 超出合法范围",
                    rec.word, rec.code, rec.updated_at_ms
                ));
            }
        }
        Ok(())
    }

    fn next_local_ts(&self, sc: &str, cd: &str, word_opt: Option<&str>) -> Option<i64> {
        let mut max_existing = 0i64;
        if let Some(w) = word_opt {
            if let Some(rec) = self
                .records
                .get(&(sc.to_string(), cd.to_string(), w.to_string()))
            {
                max_existing = rec.updated_at_ms;
            }
        } else {
            let start = (sc.to_string(), cd.to_string(), String::new());
            for ((k_sc, k_cd, _), rec) in self.records.range(start..) {
                if k_sc != sc || k_cd != cd {
                    break;
                }
                max_existing = max_existing.max(rec.updated_at_ms);
            }
        }
        let min_next = max_existing
            .checked_add(1)
            .filter(|&v| v <= crate::evolution::MAX_VALID_EPOCH_MS)?;
        let wall = now_ms().clamp(1, crate::evolution::MAX_VALID_EPOCH_MS);
        Some(wall.max(min_next))
    }

    fn insert_lww(&mut self, mut rec: PrefRecord) -> bool {
        rec.schema_id = sanitize_pref_token(&rec.schema_id);
        rec.code = sanitize_pref_token(&rec.code);
        rec.word = sanitize_pref_token(&rec.word);
        rec.device_id = sanitize_pref_token(&rec.device_id);
        if rec.schema_id.is_empty()
            || rec.code.is_empty()
            || rec.word.is_empty()
            || !valid_op(&rec.op)
            || !(0..=crate::evolution::MAX_VALID_EPOCH_MS).contains(&rec.updated_at_ms)
        {
            return false;
        }
        let key = (rec.schema_id.clone(), rec.code.clone(), rec.word.clone());
        match self.records.get(&key) {
            Some(existing) => {
                // R27-23: Strict deterministic total order `(updated_at_ms, device_id, pref_op_lww_key)`!
                let cand_k = (
                    rec.updated_at_ms,
                    rec.device_id.as_bytes(),
                    pref_op_lww_key(&rec.op),
                );
                let ex_k = (
                    existing.updated_at_ms,
                    existing.device_id.as_bytes(),
                    pref_op_lww_key(&existing.op),
                );
                if cand_k > ex_k {
                    self.records.insert(key, rec);
                    true
                } else {
                    false
                }
            }
            None => {
                self.records.insert(key, rec);
                true
            }
        }
    }

    pub fn merge_remote(&mut self, remote: &[PrefRecord]) -> MergeStats {
        let mut stats = MergeStats::default();
        for rec in remote {
            if self.insert_lww(rec.clone()) {
                stats.applied += 1;
            } else {
                stats.ignored += 1;
            }
        }
        stats
    }

    fn try_set_pin_position(
        &mut self,
        schema_id: &str,
        code: &str,
        word: &str,
        new_pos: u16,
        swap_word: Option<&str>,
        from_pos: u16,
        device_id: &str,
    ) -> Result<(), String> {
        let sc = sanitize_pref_token(schema_id);
        let cd = sanitize_pref_token(code);
        let wd = sanitize_pref_token(word);
        if sc.is_empty() || cd.is_empty() || wd.is_empty() || new_pos == 0 {
            return Ok(());
        }
        let target_pos = new_pos.clamp(1, MAX_PIN_SLOT);
        let ts = self
            .next_local_ts(&sc, &cd, None)
            .ok_or_else(|| "候选偏好时间戳已达上限，无法继续修改".to_string())?;

        let start = (sc.clone(), cd.clone(), String::new());
        let mut active_pins: Vec<(String, u16)> = Vec::new();
        for ((k_sc, k_cd, _), r) in self.records.range(start..) {
            if k_sc != &sc || k_cd != &cd {
                break;
            }
            if r.word == wd {
                continue;
            }
            if let PrefOp::Pin(slot) = r.op {
                if (1..=MAX_PIN_SLOT).contains(&slot) {
                    active_pins.push((r.word.clone(), slot));
                }
            }
        }

        if let Some(sw) = swap_word
            .map(sanitize_pref_token)
            .filter(|s| !s.is_empty() && s != &wd)
        {
            if from_pos >= 1 {
                let clamped_from = from_pos.min(MAX_PIN_SLOT);
                for (w, slot) in &mut active_pins {
                    if *w == sw && *slot == target_pos {
                        *slot = clamped_from;
                        break;
                    }
                }
            }
        }

        // Resolve any position collisions deterministically with newly placed word taking priority
        let mut merged: Vec<(String, u16, bool)> = Vec::with_capacity(active_pins.len() + 1);
        merged.push((wd.clone(), target_pos, true));
        for (w, slot) in active_pins {
            merged.push((w, slot, false));
        }
        merged.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| b.2.cmp(&a.2)));

        let mut used: HashSet<u16> = HashSet::new();
        for (w, mut slot, _) in merged {
            while used.contains(&slot) && slot < MAX_PIN_SLOT {
                slot += 1;
            }
            if used.contains(&slot) {
                // Find lowest free slot if tail saturated
                if let Some(free) = (1..=MAX_PIN_SLOT).find(|s| !used.contains(s)) {
                    slot = free;
                } else {
                    break;
                }
            }
            used.insert(slot);
            self.records.insert(
                (sc.clone(), cd.clone(), w.clone()),
                PrefRecord {
                    schema_id: sc.clone(),
                    code: cd.clone(),
                    word: w,
                    op: PrefOp::Pin(slot),
                    updated_at_ms: ts,
                    device_id: sanitize_pref_token(device_id),
                },
            );
        }
        Ok(())
    }

    /// R28-21: Fallible preference mutation API propagating timestamp exhaustion cleanly.
    pub fn try_pin_top(
        &mut self,
        schema_id: &str,
        code: &str,
        word: &str,
        from_pos: u16,
        device_id: &str,
    ) -> Result<(), String> {
        self.try_set_pin_position(schema_id, code, word, 1, None, from_pos, device_id)
    }

    pub fn try_move_up(
        &mut self,
        schema_id: &str,
        code: &str,
        word: &str,
        from_pos: u16,
        prev_word: Option<&str>,
        device_id: &str,
    ) -> Result<(), String> {
        if from_pos <= 1 {
            return Ok(());
        }
        self.try_set_pin_position(
            schema_id,
            code,
            word,
            from_pos.saturating_sub(1),
            prev_word,
            from_pos,
            device_id,
        )
    }

    pub fn try_move_down(
        &mut self,
        schema_id: &str,
        code: &str,
        word: &str,
        from_pos: u16,
        next_word: Option<&str>,
        device_id: &str,
    ) -> Result<(), String> {
        if next_word.map(|s| s.is_empty()).unwrap_or(true) || from_pos >= MAX_PIN_SLOT {
            return Ok(());
        }
        self.try_set_pin_position(
            schema_id,
            code,
            word,
            from_pos.saturating_add(1).min(MAX_PIN_SLOT),
            next_word,
            from_pos,
            device_id,
        )
    }

    pub fn try_delete_word(
        &mut self,
        schema_id: &str,
        code: &str,
        word: &str,
        device_id: &str,
    ) -> Result<(), String> {
        let sc = sanitize_pref_token(schema_id);
        let cd = sanitize_pref_token(code);
        let wd = sanitize_pref_token(word);
        if sc.is_empty() || cd.is_empty() || wd.is_empty() {
            return Ok(());
        }
        let ts = self
            .next_local_ts(&sc, &cd, Some(&wd))
            .ok_or_else(|| "候选偏好时间戳已达上限，无法继续修改".to_string())?;
        self.records.insert(
            (sc.clone(), cd.clone(), wd.clone()),
            PrefRecord {
                schema_id: sc,
                code: cd,
                word: wd,
                op: PrefOp::Delete,
                updated_at_ms: ts,
                device_id: sanitize_pref_token(device_id),
            },
        );
        Ok(())
    }

    pub fn try_clear_word(
        &mut self,
        schema_id: &str,
        code: &str,
        word: &str,
        device_id: &str,
    ) -> Result<(), String> {
        let sc = sanitize_pref_token(schema_id);
        let cd = sanitize_pref_token(code);
        let wd = sanitize_pref_token(word);
        let key = (sc.clone(), cd.clone(), wd.clone());
        if !self.records.contains_key(&key) {
            return Ok(());
        }
        let ts = self
            .next_local_ts(&sc, &cd, Some(&wd))
            .ok_or_else(|| "候选偏好时间戳已达上限，无法继续修改".to_string())?;
        if let Some(rec) = self.records.get_mut(&key) {
            rec.op = PrefOp::Cleared;
            rec.updated_at_ms = ts;
            rec.device_id = sanitize_pref_token(device_id);
        }
        Ok(())
    }

    pub fn try_reset_code(
        &mut self,
        schema_id: &str,
        code: &str,
        device_id: &str,
    ) -> Result<usize, String> {
        let sc = sanitize_pref_token(schema_id);
        let cd = sanitize_pref_token(code);
        let has_active = self
            .records
            .values()
            .any(|rec| rec.schema_id == sc && rec.code == cd && !matches!(rec.op, PrefOp::Cleared));
        if !has_active {
            return Ok(0);
        }
        let ts = self
            .next_local_ts(&sc, &cd, None)
            .ok_or_else(|| "候选偏好时间戳已达上限，无法继续修改".to_string())?;
        let dev = sanitize_pref_token(device_id);
        let mut count = 0;
        for rec in self.records.values_mut() {
            if rec.schema_id == sc && rec.code == cd && !matches!(rec.op, PrefOp::Cleared) {
                rec.op = PrefOp::Cleared;
                rec.updated_at_ms = ts;
                rec.device_id = dev.clone();
                count += 1;
            }
        }
        Ok(count)
    }

    pub fn pin_top(&mut self, schema_id: &str, code: &str, word: &str, from_pos: u16, device_id: &str) {
        let _ = self.try_pin_top(schema_id, code, word, from_pos, device_id);
    }

    pub fn move_up(
        &mut self,
        schema_id: &str,
        code: &str,
        word: &str,
        from_pos: u16,
        prev_word: Option<&str>,
        device_id: &str,
    ) {
        let _ = self.try_move_up(schema_id, code, word, from_pos, prev_word, device_id);
    }

    pub fn move_down(
        &mut self,
        schema_id: &str,
        code: &str,
        word: &str,
        from_pos: u16,
        next_word: Option<&str>,
        device_id: &str,
    ) {
        let _ = self.try_move_down(schema_id, code, word, from_pos, next_word, device_id);
    }

    pub fn delete_word(&mut self, schema_id: &str, code: &str, word: &str, device_id: &str) {
        let _ = self.try_delete_word(schema_id, code, word, device_id);
    }

    pub fn clear_word(&mut self, schema_id: &str, code: &str, word: &str, device_id: &str) {
        let _ = self.try_clear_word(schema_id, code, word, device_id);
    }

    pub fn reset_code(&mut self, schema_id: &str, code: &str, device_id: &str) -> usize {
        self.try_reset_code(schema_id, code, device_id).unwrap_or(0)
    }

    /// Applies per-(schema, code) pin/reorder & delete rules deterministically,
    /// returning `(display_item, original_native_index)` pairs so selection stays 100% aligned.
    pub fn apply_to_candidates_mapped(
        &self,
        schema_id: &str,
        code: &str,
        raw: Vec<CandidateItem>,
    ) -> Vec<(CandidateItem, usize)> {
        if self.records.is_empty() {
            return raw.into_iter().enumerate().map(|(i, c)| (c, i)).collect();
        }
        let sc = sanitize_pref_token(schema_id);
        let cd = sanitize_pref_token(code);
        let mut deleted: HashSet<&str> = HashSet::new();
        let mut pins: Vec<(&str, u16)> = Vec::new();
        let start = (sc.clone(), cd.clone(), String::new());
        for ((k_sc, k_cd, _), rec) in self.records.range(start..) {
            if k_sc != &sc || k_cd != &cd {
                break;
            }
            match rec.op {
                PrefOp::Delete => {
                    deleted.insert(rec.word.as_str());
                }
                PrefOp::Pin(slot) if slot >= 1 && slot <= MAX_PIN_SLOT => {
                    pins.push((rec.word.as_str(), slot));
                }
                _ => {}
            }
        }
        if deleted.is_empty() && pins.is_empty() {
            return raw.into_iter().enumerate().map(|(i, c)| (c, i)).collect();
        }
        pins.sort_by_key(|&(_, slot)| slot);

        let want: HashMap<&str, u16> = pins.iter().copied().collect();
        let mut found_pinned: HashMap<String, (CandidateItem, usize)> = HashMap::new();
        let mut normals: Vec<(CandidateItem, usize)> = Vec::with_capacity(raw.len());

        for (orig_idx, mut item) in raw.into_iter().enumerate() {
            let clean_txt = sanitize_pref_token(&item.text);
            if deleted.contains(clean_txt.as_str()) {
                continue;
            }
            if want.contains_key(clean_txt.as_str()) && !found_pinned.contains_key(&clean_txt) {
                item.is_pinned = true;
                found_pinned.insert(clean_txt, (item, orig_idx));
            } else if !found_pinned.contains_key(&clean_txt) {
                normals.push((item, orig_idx));
            }
        }

        let total = found_pinned.len() + normals.len();
        if total == 0 {
            return Vec::new();
        }

        let mut slots: Vec<Option<(CandidateItem, usize)>> = vec![None; total];
        let mut placed: HashSet<&str> = HashSet::new();
        for (word, pos) in pins {
            if placed.contains(word) {
                continue;
            }
            if let Some(pair) = found_pinned.remove(word) {
                placed.insert(word);
                let mut idx = (pos as usize).saturating_sub(1).min(total - 1);
                while idx < slots.len() && slots[idx].is_some() {
                    idx += 1;
                }
                if idx >= slots.len() {
                    slots.push(Some(pair));
                } else {
                    slots[idx] = Some(pair);
                }
            }
        }

        let mut normal_iter = normals.into_iter();
        for slot in &mut slots {
            if slot.is_none() {
                *slot = normal_iter.next();
            }
        }
        for rem in normal_iter {
            slots.push(Some(rem));
        }

        slots.into_iter().flatten().collect()
    }

    pub fn apply_to_candidates(
        &self,
        schema_id: &str,
        code: &str,
        raw: Vec<CandidateItem>,
    ) -> Vec<CandidateItem> {
        self.apply_to_candidates_mapped(schema_id, code, raw)
            .into_iter()
            .map(|(item, _)| item)
            .collect()
    }

    /// APP01-F: Strict legacy Rime import that reads both files before mutating and surfaces I/O errors
    /// (treating missing files as empty, never silently returning partial success on read failure!).
    pub fn import_legacy_rime_files_strict(&mut self, rime_dir: &Path, device_id: &str) -> Result<usize, String> {
        let read_optional = |path: &Path| -> Result<Option<String>, String> {
            match fs::read_to_string(path) {
                Ok(s) => Ok(Some(s)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(format!("读取 {} 失败: {e}", path.display())),
            }
        };
        let pin_raw = read_optional(&rime_dir.join("user_pinned_words.txt"))?;
        let del_raw = read_optional(&rime_dir.join("user_deleted_words.txt"))?;
        let mut imported = 0;
        let ts = now_ms().clamp(1, crate::evolution::MAX_VALID_EPOCH_MS);
        if let Some(raw) = pin_raw {
            for line in raw.lines() {
                let parts: Vec<&str> = line.split('\t').collect();
                let (sc, cd, pos_str, wd) = match parts.as_slice() {
                    [sc, cd, p, w] => (*sc, *cd, *p, *w),
                    [cd, p, w] => ("wanxiang_pro", *cd, *p, *w),
                    _ => continue,
                };
                if let Ok(pos) = pos_str.parse::<u16>() {
                    if (1..=MAX_PIN_SLOT).contains(&pos) && !cd.is_empty() && !wd.is_empty() {
                        if self.insert_lww(PrefRecord {
                            schema_id: sc.to_string(),
                            code: cd.to_string(),
                            word: wd.to_string(),
                            op: PrefOp::Pin(pos),
                            updated_at_ms: ts,
                            device_id: device_id.to_string(),
                        }) {
                            imported += 1;
                        }
                    }
                }
            }
        }
        if let Some(raw) = del_raw {
            for line in raw.lines() {
                let parts: Vec<&str> = line.split('\t').collect();
                let (sc, cd, wd) = match parts.as_slice() {
                    [sc, cd, w] => (*sc, *cd, *w),
                    [cd, w] => ("wanxiang_pro", *cd, *w),
                    _ => continue,
                };
                if !cd.is_empty() && !wd.is_empty() {
                    if self.insert_lww(PrefRecord {
                        schema_id: sc.to_string(),
                        code: cd.to_string(),
                        word: wd.to_string(),
                        op: PrefOp::Delete,
                        updated_at_ms: ts,
                        device_id: device_id.to_string(),
                    }) {
                        imported += 1;
                    }
                }
            }
        }
        Ok(imported)
    }

    /// Migrates legacy Rime plain-text `user_pinned_words.txt` and `user_deleted_words.txt` into CRDT store.
    pub fn import_legacy_rime_files(&mut self, rime_dir: &Path, device_id: &str) -> usize {
        self.import_legacy_rime_files_strict(rime_dir, device_id).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cands(words: &[&str]) -> Vec<CandidateItem> {
        words
            .iter()
            .map(|w| CandidateItem {
                text: (*w).into(),
                comment: String::new(),
                kind: "phrase".into(),
                is_pinned: false,
            })
            .collect()
    }

    #[test]
    fn pin_move_delete_reset_and_index_mapping() {
        let mut s = CandidatePrefStore::default();
        let base = cands(&["我是", "我市", "卧室", "卧式", "我"]);

        s.pin_top("wanxiang_pro", "woui", "卧室", 3, "pc1");
        s.delete_word("wanxiang_pro", "woui", "我是", "pc1");

        let mapped = s.apply_to_candidates_mapped("wanxiang_pro", "woui", base.clone());
        let texts: Vec<&str> = mapped.iter().map(|(c, _)| c.text.as_str()).collect();
        let indices: Vec<usize> = mapped.iter().map(|(_, i)| *i).collect();
        assert_eq!(texts, vec!["卧室", "我市", "卧式", "我"]);
        // Display idx 0 ("卧室") maps to original native Rime idx 2!
        assert_eq!(indices, vec![2, 1, 3, 4]);

        // Schema isolation: jaroomaji unaffected
        let ja = s.apply_to_candidates("jaroomaji", "woui", base.clone());
        assert_eq!(ja[0].text, "我是");

        assert_eq!(s.reset_code("wanxiang_pro", "woui", "pc1"), 2);
        let after_reset: Vec<String> = s
            .apply_to_candidates("wanxiang_pro", "woui", base)
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert_eq!(after_reset, vec!["我是", "我市", "卧室", "卧式", "我"]);
    }

    #[test]
    fn rejects_u16_max_and_beats_forward_clock_skew() {
        let mut s = CandidatePrefStore::default();
        // Invalid slot > MAX_PIN_SLOT is ignored cleanly (no infinite loop)
        let stats = s.merge_remote(&[PrefRecord {
            schema_id: "wanxiang_pro".into(),
            code: "w".into(),
            word: "我".into(),
            op: PrefOp::Pin(u16::MAX),
            updated_at_ms: 1000,
            device_id: "bad".into(),
        }]);
        assert_eq!(stats.applied, 0);

        // Forward clock skew +1 hour on synced record is cleanly beaten by local clear/delete
        let future_ts = now_ms() + 3_600_000;
        s.merge_remote(&[PrefRecord {
            schema_id: "wanxiang_pro".into(),
            code: "w".into(),
            word: "我".into(),
            op: PrefOp::Pin(1),
            updated_at_ms: future_ts,
            device_id: "zzz_device".into(),
        }]);
        s.delete_word("wanxiang_pro", "w", "我", "aaa_device");
        let rec = &s.all_records()[0];
        assert_eq!(rec.op, PrefOp::Delete);
        assert!(rec.updated_at_ms > future_ts);
    }

    #[test]
    fn crdt_merge_is_commutative_and_propagates_tombstones() {
        let mut pc = CandidatePrefStore::default();
        let mut phone = CandidatePrefStore::default();

        pc.pin_top("wanxiang_pro", "w", "问", 3, "pc1");
        let mut older_del = pc.all_records()[0].clone();
        older_del.op = PrefOp::Delete;
        older_del.updated_at_ms -= 5000;
        older_del.device_id = "android1".into();
        phone.merge_remote(&[older_del]);

        phone.merge_remote(&pc.all_records());
        pc.merge_remote(&phone.all_records());
        assert_eq!(pc.all_records(), phone.all_records());
        assert!(matches!(phone.all_records()[0].op, PrefOp::Pin(1)));

        let mut reset_rec = phone.all_records()[0].clone();
        reset_rec.op = PrefOp::Cleared;
        reset_rec.updated_at_ms += 1000;
        reset_rec.device_id = "android1".into();
        phone.merge_remote(&[reset_rec]);
        pc.merge_remote(&phone.all_records());
        assert!(pc.active_records().is_empty());
    }
}
