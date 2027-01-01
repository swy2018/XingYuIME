//! Compatibility facade re-exporting our zero-copy Google Mozc Japanese IME engine (`crate::ja_engine`).

pub use crate::ja_engine::{
    apply_ja_fkey_convert, build_ja_candidates, candidates_for_clause_reading, has_exact_ja_entry,
    hiragana_to_katakana, lookup_ja_context_preds, next_ja_romaji_key_weights,
    resize_bunsetsu_clause, romaji_to_hiragana_ex, segment_into_bunsetsu, to_halfwidth_katakana,
    toggle_kana_dakuten_small, JaClause, JaStore, JA_ROMAJI_TABLE,
};
