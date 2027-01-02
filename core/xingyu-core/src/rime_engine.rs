use crate::prefs::{CandidateItem, CandidatePrefStore};
use libloading::{Library, Symbol};
use serde::{Deserialize, Serialize};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;
use std::ptr;
use std::sync::{Mutex, Once};

static RIME_SETUP_ONCE: Once = Once::new();
static RIME_REFCOUNT: Mutex<usize> = Mutex::new(0);

#[repr(C)]
struct RimeTraits {
    data_size: c_int,
    shared_data_dir: *const c_char,
    user_data_dir: *const c_char,
    distribution_name: *const c_char,
    distribution_code_name: *const c_char,
    distribution_version: *const c_char,
    app_name: *const c_char,
    modules: *mut *const c_char,
    min_log_level: c_int,
    log_dir: *const c_char,
    prebuilt_data_dir: *const c_char,
    staging_dir: *const c_char,
}

#[repr(C)]
struct RimeCandidate {
    text: *const c_char,
    comment: *const c_char,
    reserved: *mut c_void,
}

#[repr(C)]
struct RimeMenu {
    page_size: c_int,
    page_no: c_int,
    is_last_page: c_int,
    highlighted_candidate_index: c_int,
    num_candidates: c_int,
    candidates: *const RimeCandidate,
    select_keys: *const c_char,
}

#[repr(C)]
struct RimeComposition {
    length: c_int,
    cursor_pos: c_int,
    sel_start: c_int,
    sel_end: c_int,
    preedit: *const c_char,
}

#[repr(C)]
struct RimeContext {
    data_size: c_int,
    composition: RimeComposition,
    menu: RimeMenu,
    commit_text_preview: *const c_char,
    select_labels: *const *const c_char,
}

#[repr(C)]
struct RimeCommit {
    data_size: c_int,
    text: *const c_char,
}

#[repr(C)]
struct RimeStatus {
    data_size: c_int,
    schema_id: *const c_char,
    schema_name: *const c_char,
    is_disabled: c_int,
    is_composing: c_int,
    is_ascii_mode: c_int,
    is_full_shape: c_int,
    is_simplified: c_int,
    is_traditional: c_int,
    is_ascii_punct: c_int,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandidateSource {
    Rime(usize),
    Ai(String),
    CustomPhrase(String),
    RawUrl(String),
    Accent(String),
    SpecialOverlay(String),
}

fn default_ja_active_clause() -> i32 {
    -1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompositionSnapshot {
    pub schema_id: String,
    pub mode_badge: String, // "中" | "英" | "繁" | "あ"
    pub is_composing: bool,
    pub is_ascii_mode: bool,
    pub is_ascii_punct: bool,
    #[serde(default)]
    pub is_full_shape: bool,
    pub is_traditional: bool,
    pub is_ja_mode: bool,
    #[serde(default)]
    pub is_en_composing: bool,
    #[serde(default)]
    pub en_autocorrect_armed: bool,
    #[serde(default)]
    pub ja_clauses: Vec<String>,
    #[serde(default = "default_ja_active_clause")]
    pub ja_active_clause: i32,
    #[serde(default)]
    pub chaifen_active: bool,
    pub preedit: String,
    pub raw_input: String,
    #[serde(default)]
    pub selected_prefix: String,
    pub cursor_pos: i32,
    pub page_size: i32,
    pub page_no: i32,
    pub is_last_page: bool,
    pub highlighted_index: i32,
    pub candidates: Vec<CandidateItem>,
    pub commit_text: Option<String>,
    pub ai_loading: bool,
    pub ai_status: String,
    /// B09C: 1-based global native rank for each displayed candidate (0 for AI/accent).
    #[serde(default)]
    pub candidate_native_ranks: Vec<u32>,
    /// B09C / AND03: Exact cross-page previous candidate word in the full merged list.
    #[serde(default)]
    pub candidate_prev_words: Vec<Option<String>>,
    /// B09C / AND03: Exact cross-page next candidate word in the full merged list.
    #[serde(default)]
    pub candidate_next_words: Vec<Option<String>>,
    /// Valid Mandarin syllables matching the current T9 digit prefix (for mobile 9-key sidebar).
    #[serde(default)]
    pub t9_syllables: Vec<String>,
    /// Contextual next-word predictions when idle after committing a word (mobile prediction strip).
    #[serde(default)]
    pub next_word_predictions: Vec<String>,
    /// Authoritative core gate: true when active buffer is a literal URL/email/domain/identifier passthrough.
    #[serde(default)]
    pub is_raw_passthrough: bool,
    #[serde(default)]
    pub digit_appends: bool,
    /// TSF02: Live indicator of whether librime is currently active for this snapshot.
    #[serde(default)]
    pub rime_active: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("Failed to load librime library: {0}")]
    LoadLibrary(String),
    #[error("Missing librime symbol: {0}")]
    MissingSymbol(String),
    #[error("Invalid path contains NUL byte")]
    InvalidPath,
    #[error("Failed to create Rime session")]
    SessionInit,
    #[error("Rime deploy/config error: {0}")]
    InitFailed(String),
}

type FnSetup = unsafe extern "C" fn(*mut RimeTraits);
type FnInitialize = unsafe extern "C" fn(*mut RimeTraits);
type FnFinalize = unsafe extern "C" fn();
type FnCreateSession = unsafe extern "C" fn() -> usize;
type FnDestroySession = unsafe extern "C" fn(usize) -> c_int;
type FnProcessKey = unsafe extern "C" fn(usize, c_int, c_int) -> c_int;
type FnGetContext = unsafe extern "C" fn(usize, *mut RimeContext) -> c_int;
type FnFreeContext = unsafe extern "C" fn(*mut RimeContext) -> c_int;
type FnGetCommit = unsafe extern "C" fn(usize, *mut RimeCommit) -> c_int;
type FnFreeCommit = unsafe extern "C" fn(*mut RimeCommit) -> c_int;
type FnGetStatus = unsafe extern "C" fn(usize, *mut RimeStatus) -> c_int;
type FnFreeStatus = unsafe extern "C" fn(*mut RimeStatus) -> c_int;
type FnSelectSchema = unsafe extern "C" fn(usize, *const c_char) -> c_int;
type FnSetOption = unsafe extern "C" fn(usize, *const c_char, c_int);
type FnGetOption = unsafe extern "C" fn(usize, *const c_char) -> c_int;
type FnClearComposition = unsafe extern "C" fn(usize);
type FnCommitComposition = unsafe extern "C" fn(usize) -> c_int;
type FnSelectOnPage = unsafe extern "C" fn(usize, usize) -> c_int;
type FnGetInput = unsafe extern "C" fn(usize) -> *const c_char;
type FnDeployerInit = unsafe extern "C" fn(*mut RimeTraits);
type FnDeployWorkspace = unsafe extern "C" fn() -> c_int;

pub struct RimeEngine {
    _lib: Library,
    fn_init: FnInitialize,
    fn_finalize: FnFinalize,
    fn_create_session: FnCreateSession,
    fn_destroy_session: FnDestroySession,
    fn_process_key: FnProcessKey,
    fn_get_context: FnGetContext,
    fn_free_context: FnFreeContext,
    fn_get_commit: FnGetCommit,
    fn_free_commit: FnFreeCommit,
    fn_get_status: FnGetStatus,
    fn_free_status: FnFreeStatus,
    fn_select_schema: FnSelectSchema,
    fn_set_option: FnSetOption,
    fn_get_option: FnGetOption,
    fn_clear_composition: FnClearComposition,
    fn_commit_composition: FnCommitComposition,
    fn_select_on_page: FnSelectOnPage,
    fn_get_input: Option<FnGetInput>,
    fn_deployer_init: Option<FnDeployerInit>,
    fn_deploy_workspace: Option<FnDeployWorkspace>,
    c_shared: CString,
    c_user: CString,
    c_log: CString,
    session_id: usize,
    raw_buffer: String,
    accent_mode: bool,
    accent_filter: Option<char>,
    accent_restore_ascii: bool,
    ephemeral_no_learn: bool,
    display_highlight: usize,
    overflow_subpage: usize,
    page0_overflow_pages: usize,
    select_keys_has_letter: std::cell::Cell<bool>,
}

unsafe fn load_sym<T: Copy>(lib: &Library, name: &[u8]) -> Result<T, EngineError> {
    let sym: Symbol<'_, T> = unsafe { lib.get(name) }
        .map_err(|e| EngineError::MissingSymbol(format!("{}: {e}", String::from_utf8_lossy(name))))?;
    Ok(*sym)
}

unsafe fn cstr_to_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
    }
}

/// SP_PRE01: When `super_comment_preedit.lua` expands a partial Shuangpin candidate as
/// `"<sp>   [<py>]"` and librime appends an unconsumed raw tail `<tail>` directly after `]`
/// (e.g. `"kd   [kai]zq"`), relocate `<tail>` onto the left side before `[<py>]`
/// (`"kd'zq   [kai]"`) so raw typed letters never appear stranded after the expanded pinyin bracket.
/// Preserves any trailing `librime` `segment.prompt` (`〔...〕`, including preceding spaces).
fn reformat_trailing_preedit_after_bracket(preedit: &str, cursor_pos: i32) -> (String, i32) {
    let Some(open_idx) = preedit.rfind("   [") else {
        return (preedit.to_string(), cursor_pos);
    };
    let after_open = &preedit[open_idx + 4..];
    let Some(close_rel) = after_open.find(']') else {
        return (preedit.to_string(), cursor_pos);
    };
    let py_inner = &after_open[..close_rel];
    let tail_start = open_idx + 4 + close_rel + 1;
    let after_close = &preedit[tail_start..];
    let (raw_tail, suffix) = match after_close.find('〔') {
        Some(prompt_idx) => {
            let cut = after_close[..prompt_idx].trim_end_matches(' ').len();
            (&after_close[..cut], &after_close[cut..])
        }
        None => {
            let trimmed = after_close.trim_end_matches(' ');
            (trimmed, &after_close[trimmed.len()..])
        }
    };
    if raw_tail.is_empty()
        || raw_tail.starts_with(' ')
        || !raw_tail.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'\'' | b' ' | b'\\' | b'/' | b'`' | b';')
        })
    {
        return (preedit.to_string(), cursor_pos);
    }
    let left = &preedit[..open_idx];
    let sep = if left.is_empty()
        || left.ends_with('\'')
        || raw_tail
            .as_bytes()
            .first()
            .is_some_and(|b| matches!(b, b'\'' | b'\\' | b'/' | b'`' | b';'))
    {
        ""
    } else {
        "'"
    };
    let tail_end = tail_start + raw_tail.len();
    let cur = cursor_pos.clamp(0, preedit.len() as i32) as usize;
    let new_cursor = if cur <= open_idx {
        cur
    } else if cur <= tail_start {
        cur + sep.len() + raw_tail.len()
    } else if cur <= tail_end {
        open_idx + sep.len() + (cur - tail_start)
    } else {
        cur + sep.len()
    } as i32;
    (format!("{left}{sep}{raw_tail}   [{py_inner}]{suffix}"), new_cursor)
}

impl RimeEngine {
    pub fn initialize(
        dll_path: &Path,
        shared_data_dir: &Path,
        user_data_dir: &Path,
        log_dir: &Path,
    ) -> Result<Self, EngineError> {
        let _ = std::fs::create_dir_all(user_data_dir);
        let _ = std::fs::create_dir_all(log_dir);

        let lib = unsafe { Library::new(dll_path) }
            .map_err(|e| EngineError::LoadLibrary(format!("{}: {e}", dll_path.display())))?;

        let fn_setup: FnSetup = unsafe { load_sym(&lib, b"RimeSetup\0")? };
        let fn_init: FnInitialize = unsafe { load_sym(&lib, b"RimeInitialize\0")? };
        let fn_finalize: FnFinalize = unsafe { load_sym(&lib, b"RimeFinalize\0")? };
        let fn_create: FnCreateSession = unsafe { load_sym(&lib, b"RimeCreateSession\0")? };
        let fn_destroy_session: FnDestroySession = unsafe { load_sym(&lib, b"RimeDestroySession\0")? };
        let fn_process_key: FnProcessKey = unsafe { load_sym(&lib, b"RimeProcessKey\0")? };
        let fn_get_context: FnGetContext = unsafe { load_sym(&lib, b"RimeGetContext\0")? };
        let fn_free_context: FnFreeContext = unsafe { load_sym(&lib, b"RimeFreeContext\0")? };
        let fn_get_commit: FnGetCommit = unsafe { load_sym(&lib, b"RimeGetCommit\0")? };
        let fn_free_commit: FnFreeCommit = unsafe { load_sym(&lib, b"RimeFreeCommit\0")? };
        let fn_get_status: FnGetStatus = unsafe { load_sym(&lib, b"RimeGetStatus\0")? };
        let fn_free_status: FnFreeStatus = unsafe { load_sym(&lib, b"RimeFreeStatus\0")? };
        let fn_select_schema: FnSelectSchema = unsafe { load_sym(&lib, b"RimeSelectSchema\0")? };
        let fn_set_option: FnSetOption = unsafe { load_sym(&lib, b"RimeSetOption\0")? };
        let fn_get_option: FnGetOption = unsafe { load_sym(&lib, b"RimeGetOption\0")? };
        let fn_clear_composition: FnClearComposition =
            unsafe { load_sym(&lib, b"RimeClearComposition\0")? };
        let fn_commit_composition: FnCommitComposition =
            unsafe { load_sym(&lib, b"RimeCommitComposition\0")? };
        let fn_select_on_page: FnSelectOnPage =
            unsafe { load_sym(&lib, b"RimeSelectCandidateOnCurrentPage\0")? };
        let mut fn_get_input: Option<FnGetInput> = unsafe { load_sym(&lib, b"RimeGetInput\0").ok() };
        // RAW03: On Windows librime DLLs, RimeGetInput is exposed via rime_get_api()->get_input (slot 70 in
        // official rime_api.h). Verify data_size + 4 exported C function-pointer anchors before binding!
        if fn_get_input.is_none() {
            type FnRimeGetApi = unsafe extern "C" fn() -> *const c_void;
            if let Ok(get_api) = unsafe { load_sym::<FnRimeGetApi>(&lib, b"rime_get_api\0") } {
                let api_ptr = unsafe { get_api() };
                if !api_ptr.is_null() {
                    let data_size = unsafe { *(api_ptr as *const c_int) } as usize;
                    let slot_size = std::mem::size_of::<usize>();
                    let min_bytes = 76 * slot_size;
                    if data_size.saturating_add(std::mem::size_of::<c_int>()) >= min_bytes {
                        let slots = api_ptr as *const usize;
                        let s1 = unsafe { *slots.add(1) };
                        let s19 = unsafe { *slots.add(19) };
                        let s24 = unsafe { *slots.add(24) };
                        let s75 = unsafe { *slots.add(75) };
                        let s70 = unsafe { *slots.add(70) };
                        if s1 == fn_setup as usize
                            && s19 == fn_process_key as usize
                            && s24 == fn_get_context as usize
                            && s75 == fn_select_on_page as usize
                            && s70 != 0
                        {
                            fn_get_input = Some(unsafe { std::mem::transmute::<usize, FnGetInput>(s70) });
                        }
                    }
                }
            }
        }
        let fn_deployer_init: Option<FnDeployerInit> =
            unsafe { load_sym(&lib, b"RimeDeployerInitialize\0").ok() };
        let fn_deploy_workspace: Option<FnDeployWorkspace> =
            unsafe { load_sym(&lib, b"RimeDeployWorkspace\0").ok() };

        let c_shared = CString::new(shared_data_dir.to_string_lossy().as_ref())
            .map_err(|_| EngineError::InvalidPath)?;
        let c_user = CString::new(user_data_dir.to_string_lossy().as_ref())
            .map_err(|_| EngineError::InvalidPath)?;
        let c_log = CString::new(log_dir.to_string_lossy().as_ref())
            .map_err(|_| EngineError::InvalidPath)?;
        let c_dist = CString::new("XingYu IME").map_err(|_| EngineError::InvalidPath)?;
        let c_code = CString::new("XingYu").map_err(|_| EngineError::InvalidPath)?;
        let c_ver = CString::new("0.1.0").map_err(|_| EngineError::InvalidPath)?;
        let c_app = CString::new("xingyu.core").map_err(|_| EngineError::InvalidPath)?;

        let mut traits = RimeTraits {
            data_size: (std::mem::size_of::<RimeTraits>() - std::mem::size_of::<c_int>()) as c_int,
            shared_data_dir: c_shared.as_ptr(),
            user_data_dir: c_user.as_ptr(),
            distribution_name: c_dist.as_ptr(),
            distribution_code_name: c_code.as_ptr(),
            distribution_version: c_ver.as_ptr(),
            app_name: c_app.as_ptr(),
            modules: ptr::null_mut(),
            min_log_level: 2,
            log_dir: c_log.as_ptr(),
            prebuilt_data_dir: ptr::null(),
            staging_dir: ptr::null(),
        };

        {
            let mut rc = RIME_REFCOUNT
                .lock()
                .map_err(|_| EngineError::SessionInit)?;
            RIME_SETUP_ONCE.call_once(|| unsafe {
                fn_setup(&mut traits);
            });
            if *rc == 0 {
                unsafe { fn_init(&mut traits) };
            }
            *rc += 1;
        }
        let session_id = unsafe { fn_create() };
        if session_id == 0 {
            if let Ok(mut rc) = RIME_REFCOUNT.lock() {
                *rc = rc.saturating_sub(1);
                if *rc == 0 {
                    unsafe { fn_finalize() };
                }
            }
            return Err(EngineError::SessionInit);
        }

        Ok(Self {
            _lib: lib,
            fn_init,
            fn_finalize,
            fn_create_session: fn_create,
            fn_destroy_session,
            fn_process_key,
            fn_get_context,
            fn_free_context,
            fn_get_commit,
            fn_free_commit,
            fn_get_status,
            fn_free_status,
            fn_select_schema,
            fn_set_option,
            fn_get_option,
            fn_clear_composition,
            fn_commit_composition,
            fn_select_on_page,
            fn_get_input,
            fn_deployer_init,
            fn_deploy_workspace,
            c_shared,
            c_user,
            c_log,
            session_id,
            raw_buffer: String::new(),
            accent_mode: false,
            accent_filter: None,
            accent_restore_ascii: false,
            ephemeral_no_learn: false,
            display_highlight: 0,
            overflow_subpage: 0,
            page0_overflow_pages: 0,
            select_keys_has_letter: std::cell::Cell::new(true),
        })
    }

    pub fn has_valid_session(&self) -> bool {
        self.session_id != 0
    }

    pub fn select_keys_has_letter(&self) -> bool {
        self.select_keys_has_letter.get()
    }

    /// Lightweight composition check using ONLY RimeGetStatus (zero Lua filter / RimeGetContext overhead).
    pub fn is_composing_fast(&self) -> bool {
        if self.accent_mode {
            return true;
        }
        if self.session_id == 0 {
            return false;
        }
        let mut st = RimeStatus {
            data_size: (std::mem::size_of::<RimeStatus>() - std::mem::size_of::<c_int>()) as c_int,
            schema_id: ptr::null(),
            schema_name: ptr::null(),
            is_disabled: 0,
            is_composing: 0,
            is_ascii_mode: 0,
            is_full_shape: 0,
            is_simplified: 0,
            is_traditional: 0,
            is_ascii_punct: 0,
        };
        if unsafe { (self.fn_get_status)(self.session_id, &mut st) } == 0 {
            return false;
        }
        let composing = st.is_composing != 0;
        unsafe { (self.fn_free_status)(&mut st) };
        composing
    }

    pub fn set_ephemeral_no_learn(&mut self, no_learn: bool) {
        self.ephemeral_no_learn = no_learn;
    }

    pub fn overflow_subpage(&self) -> usize {
        self.overflow_subpage
    }

    pub fn reset_display_nav(&mut self) {
        self.display_highlight = 0;
        self.overflow_subpage = 0;
        self.page0_overflow_pages = 0;
    }

    /// JA04: Synchronously rewind librime's native page to page 0 and confirm `page_no == 0`
    /// JA04: Rewinds native Rime menu monotonically back to page 0 before installing an F6-F10 override.
    /// Returns `(reached_page0, page_changed)` so callers can invalidate stale mappings if partial rewind failed.
    pub fn reset_to_native_page0(&mut self) -> (bool, bool) {
        let read_page = |eng: &RimeEngine| -> Option<i32> {
            let mut ctx = RimeContext {
                data_size: std::mem::size_of::<RimeContext>() as c_int - std::mem::size_of::<c_int>() as c_int,
                composition: RimeComposition {
                    length: 0,
                    cursor_pos: 0,
                    sel_start: 0,
                    sel_end: 0,
                    preedit: ptr::null(),
                },
                menu: RimeMenu {
                    page_size: 0,
                    page_no: 0,
                    is_last_page: 0,
                    highlighted_candidate_index: 0,
                    num_candidates: 0,
                    candidates: ptr::null(),
                    select_keys: ptr::null(),
                },
                commit_text_preview: ptr::null(),
                select_labels: ptr::null(),
            };
            let ok = unsafe { (eng.fn_get_context)(eng.session_id, &mut ctx) != 0 };
            if !ok {
                return None;
            }
            let p = ctx.menu.page_no;
            unsafe { (eng.fn_free_context)(&mut ctx) };
            Some(p)
        };
        // JA07: Read native context FIRST before mutating display navigation, and include display-nav reset in page_changed!
        let initial_page = match read_page(self) {
            Some(p) => p,
            None => return (false, false),
        };
        let had_display_nav =
            self.display_highlight != 0 || self.overflow_subpage != 0 || self.page0_overflow_pages != 0;
        self.reset_display_nav();
        let mut page = initial_page;
        while page > 0 {
            let _ = unsafe { (self.fn_process_key)(self.session_id, 0xFF55, 0) };
            let next_page = match read_page(self) {
                Some(p) => p,
                None => return (false, true),
            };
            if next_page >= page {
                break;
            }
            page = next_page;
        }
        (page == 0, had_display_nav || page != initial_page)
    }

    /// RIME01 / RIME02 / RIME02B / RIME02C: Unified display-layer navigation & arbitrary-page
    /// overflow pagination so pinned/AI/custom items never cause arrow jumps, dropped tail items,
    /// skipped overflow pages when paging back from page 1, or swallowed commas on page 0.
    pub fn handle_display_nav(
        &mut self,
        keycode: i32,
        page_size: usize,
        cur_page_len: usize,
        overflow_pages: usize,
        native_page_no: i32,
        rime_is_last_page: bool,
        page_minus_equal: bool,
        page_comma_period: bool,
        page_brackets: bool,
        is_ja_mode: bool,
    ) -> bool {
        if native_page_no == 0 {
            self.page0_overflow_pages = overflow_pages;
            if self.overflow_subpage > overflow_pages {
                self.overflow_subpage = overflow_pages;
            }
        }
        let has_prev_display_page = self.overflow_subpage > 0 || native_page_no > 0;
        match keycode {
            0xFF51 | 0xFF52 => {
                // Left / Up
                if self.display_highlight > 0 {
                    self.display_highlight -= 1;
                    return true;
                }
                if self.overflow_subpage > 0 {
                    self.overflow_subpage -= 1;
                    self.display_highlight = page_size.saturating_sub(1);
                    return true;
                }
                if native_page_no > 0 {
                    let _ = unsafe { (self.fn_process_key)(self.session_id, 0xFF55, 0) };
                    if native_page_no == 1 && self.page0_overflow_pages > 0 {
                        self.overflow_subpage = self.page0_overflow_pages;
                    } else {
                        self.overflow_subpage = 0;
                    }
                    self.display_highlight = page_size.saturating_sub(1);
                    return true;
                }
                true
            }
            0xFF53 | 0xFF54 => {
                // Right / Down
                if self.display_highlight + 1 < cur_page_len {
                    self.display_highlight += 1;
                    return true;
                }
                if native_page_no == 0 && self.overflow_subpage < overflow_pages {
                    self.overflow_subpage += 1;
                    self.display_highlight = 0;
                    return true;
                }
                if !rime_is_last_page {
                    self.overflow_subpage = 0;
                    let _ = unsafe { (self.fn_process_key)(self.session_id, 0xFF56, 0) };
                    self.display_highlight = 0;
                }
                true
            }
            0xFF55 => {
                // PageUp
                if self.overflow_subpage > 0 {
                    self.overflow_subpage -= 1;
                    self.display_highlight = 0;
                    return true;
                }
                if native_page_no > 0 {
                    let _ = unsafe { (self.fn_process_key)(self.session_id, 0xFF55, 0) };
                    if native_page_no == 1 && self.page0_overflow_pages > 0 {
                        self.overflow_subpage = self.page0_overflow_pages;
                    } else {
                        self.overflow_subpage = 0;
                    }
                    self.display_highlight = 0;
                }
                true
            }
            0xFF56 => {
                // PageDown
                if native_page_no == 0 && self.overflow_subpage < overflow_pages {
                    self.overflow_subpage += 1;
                    self.display_highlight = 0;
                    return true;
                }
                if !rime_is_last_page {
                    self.overflow_subpage = 0;
                    let _ = unsafe { (self.fn_process_key)(self.session_id, 0xFF56, 0) };
                    self.display_highlight = 0;
                }
                true
            }
            k if page_minus_equal && ((k == b'-' as i32 && !is_ja_mode) || k == b'=' as i32) => {
                let nav = if k == b'-' as i32 { 0xFF55 } else { 0xFF56 };
                self.handle_display_nav(
                    nav,
                    page_size,
                    cur_page_len,
                    overflow_pages,
                    native_page_no,
                    rime_is_last_page,
                    false,
                    false,
                    false,
                    is_ja_mode,
                )
            }
            k if page_comma_period && (k == b',' as i32 || k == b'.' as i32) => {
                // RIME01: On display page 0, do NOT swallow comma so user can type Chinese comma normally!
                if k == b',' as i32 && !has_prev_display_page {
                    return false;
                }
                let nav = if k == b',' as i32 { 0xFF55 } else { 0xFF56 };
                self.handle_display_nav(
                    nav,
                    page_size,
                    cur_page_len,
                    overflow_pages,
                    native_page_no,
                    rime_is_last_page,
                    false,
                    false,
                    false,
                    is_ja_mode,
                )
            }
            k if page_brackets && (k == b'[' as i32 || k == b']' as i32) => {
                let nav = if k == b'[' as i32 { 0xFF55 } else { 0xFF56 };
                self.handle_display_nav(
                    nav,
                    page_size,
                    cur_page_len,
                    overflow_pages,
                    native_page_no,
                    rime_is_last_page,
                    false,
                    false,
                    false,
                    is_ja_mode,
                )
            }
            _ => false,
        }
    }

    pub fn select_schema(&mut self, schema_id: &str) -> bool {
        if self.session_id == 0 {
            return false;
        }
        self.select_keys_has_letter.set(true);
        if let Ok(cs) = CString::new(schema_id) {
            unsafe { (self.fn_select_schema)(self.session_id, cs.as_ptr()) != 0 }
        } else {
            false
        }
    }

    pub fn set_option(&mut self, name: &str, value: bool) {
        if self.session_id == 0 {
            return;
        }
        if let Ok(cs) = CString::new(name) {
            unsafe { (self.fn_set_option)(self.session_id, cs.as_ptr(), if value { 1 } else { 0 }) };
        }
    }

    pub fn get_option(&self, name: &str) -> bool {
        if self.session_id == 0 {
            return false;
        }
        if let Ok(cs) = CString::new(name) {
            unsafe { (self.fn_get_option)(self.session_id, cs.as_ptr()) != 0 }
        } else {
            false
        }
    }

    pub fn is_accent_mode(&self) -> bool {
        self.accent_mode
    }

    pub fn enter_accent_mode(&mut self) {
        self.accent_restore_ascii = self.get_option("ascii_mode");
        if self.accent_restore_ascii {
            self.set_option("ascii_mode", false);
        }
        self.accent_mode = true;
        self.accent_filter = None;
    }

    /// Fast <50ms reload of pre-compiled `build/` binaries (used on prism_cache hit for instant Quanpin <-> Shuangpin switch).
    pub fn reinit_session(&mut self) -> Result<(), String> {
        let c_dist = CString::new("XingYu IME").unwrap();
        let c_code = CString::new("XingYu").unwrap();
        let c_ver = CString::new("0.1.0").unwrap();
        let c_app = CString::new("xingyu.core").unwrap();
        let mut traits = RimeTraits {
            data_size: (std::mem::size_of::<RimeTraits>() - std::mem::size_of::<c_int>()) as c_int,
            shared_data_dir: self.c_shared.as_ptr(),
            user_data_dir: self.c_user.as_ptr(),
            distribution_name: c_dist.as_ptr(),
            distribution_code_name: c_code.as_ptr(),
            distribution_version: c_ver.as_ptr(),
            app_name: c_app.as_ptr(),
            modules: ptr::null_mut(),
            min_log_level: 2,
            log_dir: self.c_log.as_ptr(),
            prebuilt_data_dir: ptr::null(),
            staging_dir: ptr::null(),
        };
        unsafe {
            if self.session_id != 0 {
                (self.fn_destroy_session)(self.session_id);
                self.session_id = 0;
            }
            (self.fn_finalize)();
            (self.fn_init)(&mut traits);
            self.session_id = (self.fn_create_session)();
            self.raw_buffer.clear();
            self.select_keys_has_letter.set(true);
            if self.session_id == 0 {
                return Err("快速重载会话失败".into());
            }
            Ok(())
        }
    }

    pub fn deploy_workspace(&mut self, _full_check: bool) -> Result<(), String> {
        let (Some(deployer_init), Some(deploy)) = (self.fn_deployer_init, self.fn_deploy_workspace)
        else {
            return Err("librime 缺少 RimeDeployerInitialize/RimeDeployWorkspace 符号".into());
        };
        let c_dist = CString::new("XingYu IME").unwrap();
        let c_code = CString::new("XingYu").unwrap();
        let c_ver = CString::new("0.1.0").unwrap();
        let c_app = CString::new("xingyu.core").unwrap();
        let mut traits = RimeTraits {
            data_size: (std::mem::size_of::<RimeTraits>() - std::mem::size_of::<c_int>()) as c_int,
            shared_data_dir: self.c_shared.as_ptr(),
            user_data_dir: self.c_user.as_ptr(),
            distribution_name: c_dist.as_ptr(),
            distribution_code_name: c_code.as_ptr(),
            distribution_version: c_ver.as_ptr(),
            app_name: c_app.as_ptr(),
            modules: ptr::null_mut(),
            min_log_level: 2,
            log_dir: self.c_log.as_ptr(),
            prebuilt_data_dir: ptr::null(),
            staging_dir: ptr::null(),
        };
        unsafe {
            // Clean librime deploy sequence: close session -> finalize -> deployer_init -> deploy -> re-init -> create session
            if self.session_id != 0 {
                (self.fn_destroy_session)(self.session_id);
                self.session_id = 0;
            }
            (self.fn_finalize)();
            deployer_init(&mut traits);
            let deploy_ok = deploy() != 0;
            (self.fn_finalize)();
            (self.fn_init)(&mut traits);
            self.session_id = (self.fn_create_session)();
            if self.session_id == 0 {
                // One clean recovery retry to avoid leaving a dead zero session (RUST02)
                (self.fn_finalize)();
                (self.fn_init)(&mut traits);
                self.session_id = (self.fn_create_session)();
            }
            self.raw_buffer.clear();
            self.select_keys_has_letter.set(true);
            if self.session_id == 0 {
                return Err("部署后无法重建 librime 会话".into());
            }
            if !deploy_ok {
                return Err("RimeDeployWorkspace 返回失败".into());
            }
            Ok(())
        }
    }

    pub fn current_schema_id(&self) -> String {
        if self.session_id == 0 {
            return String::new();
        }
        let mut st = RimeStatus {
            data_size: (std::mem::size_of::<RimeStatus>() - std::mem::size_of::<c_int>()) as c_int,
            schema_id: ptr::null(),
            schema_name: ptr::null(),
            is_disabled: 0,
            is_composing: 0,
            is_ascii_mode: 0,
            is_full_shape: 0,
            is_simplified: 0,
            is_traditional: 0,
            is_ascii_punct: 0,
        };
        unsafe { (self.fn_get_status)(self.session_id, &mut st) };
        let id = unsafe { cstr_to_string(st.schema_id) };
        unsafe { (self.fn_free_status)(&mut st) };
        id
    }

    pub fn clear(&mut self) {
        self.raw_buffer.clear();
        self.exit_accent_mode();
        if self.session_id != 0 {
            unsafe { (self.fn_clear_composition)(self.session_id) };
        }
        self.display_highlight = 0;
        self.overflow_subpage = 0;
        self.page0_overflow_pages = 0;
    }

    pub fn commit(&mut self) -> bool {
        self.raw_buffer.clear();
        if self.session_id == 0 {
            return false;
        }
        unsafe { (self.fn_commit_composition)(self.session_id) != 0 }
    }

    pub fn raw_input(&self) -> String {
        if self.session_id == 0 {
            return String::new();
        }
        if let Some(fn_in) = self.fn_get_input {
            let ptr = unsafe { fn_in(self.session_id) };
            let s = unsafe { cstr_to_string(ptr) };
            if !s.is_empty() {
                return s;
            }
        }
        self.raw_buffer.clone()
    }

    pub fn exit_accent_mode(&mut self) {
        if self.accent_mode {
            self.accent_mode = false;
            self.accent_filter = None;
            if self.accent_restore_ascii {
                self.accent_restore_ascii = false;
                self.set_option("ascii_mode", true);
            }
        }
    }

    fn sync_raw_buffer_from_rime(&mut self) {
        if let Some(fn_in) = self.fn_get_input {
            let ptr = unsafe { fn_in(self.session_id) };
            self.raw_buffer = unsafe { cstr_to_string(ptr) };
            return;
        }
        let mut st = RimeStatus {
            data_size: (std::mem::size_of::<RimeStatus>() - std::mem::size_of::<c_int>()) as c_int,
            schema_id: ptr::null(),
            schema_name: ptr::null(),
            is_disabled: 0,
            is_composing: 0,
            is_ascii_mode: 0,
            is_full_shape: 0,
            is_simplified: 0,
            is_traditional: 0,
            is_ascii_punct: 0,
        };
        unsafe { (self.fn_get_status)(self.session_id, &mut st) };
        let composing = st.is_composing != 0;
        unsafe { (self.fn_free_status)(&mut st) };
        if !composing {
            self.raw_buffer.clear();
        }
    }

    /// Process a key event (X11/IBus keycode & modifier mask). Returns (handled, optional_direct_commit).
    pub fn process_key(&mut self, keycode: i32, mask: i32) -> (bool, Option<String>) {
        let is_release = (mask & (1 << 30)) != 0;
        let ctrl = (mask & (1 << 2)) != 0;
        let _shift = (mask & (1 << 0)) != 0;
        let alt = (mask & (1 << 3)) != 0;

        // Accent picker hotkey is dispatched centrally by XingYuCore::process_key_mapped (settings.hotkeys.accent_picker)
        if self.accent_mode {
            if is_release {
                return (true, None);
            }
            // ACC01: Never swallow Ctrl/Alt shortcuts (Ctrl+C, Ctrl+V, etc.) while accent picker is open
            if ctrl || alt {
                return (false, None);
            }
            if keycode == 0xFF1B {
                self.exit_accent_mode();
                return (true, None);
            }
            if keycode == 0xFF08 {
                if self.accent_filter.is_some() {
                    self.accent_filter = None;
                } else {
                    self.exit_accent_mode();
                }
                return (true, None);
            }
            if (0x31..=0x39).contains(&keycode) && !ctrl && !alt {
                let idx = (keycode - 0x31) as usize;
                let list = accent_candidates(self.accent_filter);
                if let Some(chosen) = list.get(idx) {
                    let out = chosen.text.clone();
                    self.exit_accent_mode();
                    return (true, Some(out));
                }
                return (true, None);
            }
            if (0x21..=0x7E).contains(&keycode) && !ctrl && !alt {
                let ch = (keycode as u8) as char;
                if has_accent_group(ch) {
                    self.accent_filter = Some(ch);
                    return (true, None);
                }
            }
            return (true, None);
        }

        if self.session_id == 0 {
            return (false, None);
        }
        let prev_raw = self.raw_input();
        // A24: In ephemeral no-learn mode, never let librime auto-commit a composing phrase into its userdb on punctuation.
        if self.ephemeral_no_learn
            && !is_release
            && !ctrl
            && !alt
            && !prev_raw.is_empty()
            && (0x21..=0x7E).contains(&keycode)
        {
            let ch = (keycode as u8) as char;
            // AUX01D: Allow '/' in ephemeral mode so Xiaohe auxiliary code queries (`ui/o`) are not cut off
            if !ch.is_ascii_alphanumeric() && ch != '\'' && ch != '-' && ch != ';' && ch != '/' {
                if let Some(first_text) = self.read_native_candidate_text(0) {
                    self.clear();
                    return (true, Some(format!("{first_text}{ch}")));
                }
            }
        }
        let prev_preedit = if self.fn_get_input.is_none() {
            self.read_preedit_string()
        } else {
            String::new()
        };
        let handled = unsafe { (self.fn_process_key)(self.session_id, keycode, mask) != 0 };
        let commit = self.take_commit();

        if self.fn_get_input.is_some() {
            self.sync_raw_buffer_from_rime();
        } else if handled && !is_release && !ctrl && !alt {
            if commit.is_some() || keycode == 0xFF1B {
                self.raw_buffer.clear();
            } else if keycode == 0xFF08 {
                self.raw_buffer.pop();
            } else if (0x21..=0x7E).contains(&keycode) {
                let after_preedit = self.read_preedit_string();
                let ch = (keycode as u8) as char;
                if after_preedit != prev_preedit
                    && (ch.is_ascii_alphanumeric()
                        || matches!(
                            ch,
                            '@' | '.'
                                | '/'
                                | ':'
                                | '_'
                                | '-'
                                | '?'
                                | '='
                                | '&'
                                | '#'
                                | '%'
                                | '+'
                                | '~'
                                | ';'
                                | '\''
                                | '\\'
                                | '`'
                        ))
                {
                    self.raw_buffer.push(ch);
                }
            }
            self.sync_raw_buffer_from_rime();
        } else if commit.is_some() {
            self.raw_buffer.clear();
        }

        if commit.is_some() || self.raw_input() != prev_raw {
            self.display_highlight = 0;
            self.overflow_subpage = 0;
        self.page0_overflow_pages = 0;
        }

        (handled, commit)
    }

    pub fn has_native_candidates(&self) -> bool {
        if self.session_id == 0 {
            return false;
        }
        let mut ctx = RimeContext {
            data_size: (std::mem::size_of::<RimeContext>() - std::mem::size_of::<c_int>()) as c_int,
            composition: RimeComposition {
                length: 0,
                cursor_pos: 0,
                sel_start: 0,
                sel_end: 0,
                preedit: ptr::null(),
            },
            menu: RimeMenu {
                page_size: 9,
                page_no: 0,
                is_last_page: 1,
                highlighted_candidate_index: 0,
                num_candidates: 0,
                candidates: ptr::null(),
                select_keys: ptr::null(),
            },
            commit_text_preview: ptr::null(),
            select_labels: ptr::null(),
        };
        if unsafe { (self.fn_get_context)(self.session_id, &mut ctx) } == 0 {
            return false;
        }
        let has = ctx.menu.num_candidates > 0;
        unsafe { (self.fn_free_context)(&mut ctx) };
        has
    }

    fn read_preedit_string(&self) -> String {
        if self.session_id == 0 {
            return String::new();
        }
        let mut ctx = RimeContext {
            data_size: (std::mem::size_of::<RimeContext>() - std::mem::size_of::<c_int>()) as c_int,
            composition: RimeComposition {
                length: 0,
                cursor_pos: 0,
                sel_start: 0,
                sel_end: 0,
                preedit: ptr::null(),
            },
            menu: RimeMenu {
                page_size: 9,
                page_no: 0,
                is_last_page: 1,
                highlighted_candidate_index: 0,
                num_candidates: 0,
                candidates: ptr::null(),
                select_keys: ptr::null(),
            },
            commit_text_preview: ptr::null(),
            select_labels: ptr::null(),
        };
        if unsafe { (self.fn_get_context)(self.session_id, &mut ctx) } == 0 {
            return String::new();
        }
        let pre = unsafe { cstr_to_string(ctx.composition.preedit) };
        unsafe { (self.fn_free_context)(&mut ctx) };
        pre
    }

    fn read_native_candidate_text(&self, index: usize) -> Option<String> {
        if self.session_id == 0 {
            return None;
        }
        let mut ctx = RimeContext {
            data_size: (std::mem::size_of::<RimeContext>() - std::mem::size_of::<c_int>()) as c_int,
            composition: RimeComposition {
                length: 0,
                cursor_pos: 0,
                sel_start: 0,
                sel_end: 0,
                preedit: ptr::null(),
            },
            menu: RimeMenu {
                page_size: 9,
                page_no: 0,
                is_last_page: 1,
                highlighted_candidate_index: 0,
                num_candidates: 0,
                candidates: ptr::null(),
                select_keys: ptr::null(),
            },
            commit_text_preview: ptr::null(),
            select_labels: ptr::null(),
        };
        let has_ctx = unsafe { (self.fn_get_context)(self.session_id, &mut ctx) != 0 };
        if !has_ctx {
            return None;
        }
        let out = if !ctx.menu.candidates.is_null() && index < (ctx.menu.num_candidates.max(0) as usize) {
            let slice = unsafe {
                std::slice::from_raw_parts(ctx.menu.candidates, ctx.menu.num_candidates as usize)
            };
            Some(unsafe { cstr_to_string(slice[index].text) })
        } else {
            None
        };
        unsafe { (self.fn_free_context)(&mut ctx) };
        out.filter(|s| !s.is_empty())
    }

    pub fn select_candidate_on_page(&mut self, index: usize) -> Option<String> {
        if self.accent_mode {
            let list = accent_candidates(self.accent_filter);
            if let Some(chosen) = list.get(index) {
                let out = chosen.text.clone();
                self.exit_accent_mode();
                return Some(out);
            }
            return None;
        }
        if self.session_id == 0 {
            return None;
        }
        // A24: In ephemeral no-learn mode, read the candidate directly and clear composition
        // so librime never records the commit into its persistent LevelDB userdb.
        if self.ephemeral_no_learn {
            let picked = self.read_native_candidate_text(index);
            self.clear();
            return picked;
        }
        unsafe { (self.fn_select_on_page)(self.session_id, index) };
        let commit = self.take_commit();
        self.sync_raw_buffer_from_rime();
        self.display_highlight = 0;
        self.overflow_subpage = 0;
        self.page0_overflow_pages = 0;
        commit
    }

    fn take_commit(&self) -> Option<String> {
        let mut cm = RimeCommit {
            data_size: (std::mem::size_of::<RimeCommit>() - std::mem::size_of::<c_int>()) as c_int,
            text: ptr::null(),
        };
        let got = unsafe { (self.fn_get_commit)(self.session_id, &mut cm) != 0 };
        if !got {
            return None;
        }
        let s = unsafe { cstr_to_string(cm.text) };
        unsafe { (self.fn_free_commit)(&mut cm) };
        if s.is_empty() { None } else { Some(s) }
    }

    pub fn snapshot_with_sources(
        &self,
        prefs: &CandidatePrefStore,
        ai_candidates: &[CandidateItem],
        custom_phrases: &[(usize, CandidateItem)],
        ai_loading: bool,
        ai_status: &str,
    ) -> (CompositionSnapshot, Vec<CandidateSource>, String) {
        if self.session_id == 0 {
            return (
                CompositionSnapshot {
                    schema_id: String::new(),
                    mode_badge: "中".into(),
                    is_composing: false,
                    is_ascii_mode: false,
                    is_ascii_punct: false,
                    is_full_shape: false,
                    is_traditional: false,
                    is_ja_mode: false,
                    is_en_composing: false,
                    en_autocorrect_armed: false,
                    ja_clauses: Vec::new(),
                    ja_active_clause: -1,
                    chaifen_active: false,
                    preedit: String::new(),
                    raw_input: String::new(),
                    selected_prefix: String::new(),
                    cursor_pos: 0,
                    page_size: 9,
                    page_no: 0,
                    is_last_page: true,
                    highlighted_index: 0,
                    candidates: Vec::new(),
                    commit_text: None,
                    ai_loading,
                    ai_status: ai_status.into(),
                    candidate_native_ranks: Vec::new(),
                    candidate_prev_words: Vec::new(),
                    candidate_next_words: Vec::new(),
                    t9_syllables: Vec::new(),
                    next_word_predictions: Vec::new(),
                    is_raw_passthrough: false,
                    digit_appends: false,
                    rime_active: true,
                },
                Vec::new(),
                "123456789".into(),
            );
        }
        let mut st = RimeStatus {
            data_size: (std::mem::size_of::<RimeStatus>() - std::mem::size_of::<c_int>()) as c_int,
            schema_id: ptr::null(),
            schema_name: ptr::null(),
            is_disabled: 0,
            is_composing: 0,
            is_ascii_mode: 0,
            is_full_shape: 0,
            is_simplified: 0,
            is_traditional: 0,
            is_ascii_punct: 0,
        };
        unsafe { (self.fn_get_status)(self.session_id, &mut st) };
        let schema_id = unsafe { cstr_to_string(st.schema_id) };
        let is_ascii_mode = st.is_ascii_mode != 0;
        let is_ascii_punct = st.is_ascii_punct != 0;
        let is_full_shape = st.is_full_shape != 0;
        let is_composing_rime = st.is_composing != 0;
        let is_traditional = schema_id == "wanxiang_pro_tw" || st.is_traditional != 0 || self.get_option("s2tw");
        let is_ja_mode = schema_id == "jaroomaji";
        unsafe { (self.fn_free_status)(&mut st) };

        let mode_badge = if is_ascii_mode {
            "英"
        } else if is_ja_mode {
            "あ"
        } else if is_traditional {
            "繁"
        } else {
            "中"
        }
        .to_string();

        if self.accent_mode {
            let filter_hint = self
                .accent_filter
                .map(|c| format!(" [{}]", c))
                .unwrap_or_default();
            let cands = accent_candidates(self.accent_filter);
            let sources = cands
                .iter()
                .map(|c| CandidateSource::Accent(c.text.clone()))
                .collect();
            return (
                CompositionSnapshot {
                    schema_id,
                    mode_badge,
                    is_composing: true,
                    is_ascii_mode: false,
                    is_ascii_punct,
                    is_full_shape,
                    is_traditional,
                    is_ja_mode,
                    is_en_composing: false,
                    en_autocorrect_armed: false,
                    ja_clauses: Vec::new(),
                    ja_active_clause: -1,
                    chaifen_active: false,
                    preedit: format!("变音字母{filter_hint}  (输字母筛选 / 1-9选字 / Esc取消)"),
                    raw_input: "/ac".into(),
                    selected_prefix: String::new(),
                    cursor_pos: 0,
                    page_size: 9,
                    page_no: 0,
                    is_last_page: true,
                    highlighted_index: 0,
                    candidates: cands,
                    commit_text: None,
                    ai_loading: false,
                    ai_status: String::new(),
                    candidate_native_ranks: Vec::new(),
                    candidate_prev_words: Vec::new(),
                    candidate_next_words: Vec::new(),
                    t9_syllables: Vec::new(),
                    next_word_predictions: Vec::new(),
                    is_raw_passthrough: false,
                    digit_appends: false,
                    rime_active: true,
                },
                sources,
                "123456789".to_string(),
            );
        }

        let mut ctx = RimeContext {
            data_size: (std::mem::size_of::<RimeContext>() - std::mem::size_of::<c_int>()) as c_int,
            composition: RimeComposition {
                length: 0,
                cursor_pos: 0,
                sel_start: 0,
                sel_end: 0,
                preedit: ptr::null(),
            },
            menu: RimeMenu {
                page_size: 9,
                page_no: 0,
                is_last_page: 1,
                highlighted_candidate_index: 0,
                num_candidates: 0,
                candidates: ptr::null(),
                select_keys: ptr::null(),
            },
            commit_text_preview: ptr::null(),
            select_labels: ptr::null(),
        };

        let has_ctx = is_composing_rime && unsafe { (self.fn_get_context)(self.session_id, &mut ctx) != 0 };
        let mut preedit = String::new();
        let mut raw_cands: Vec<CandidateItem> = Vec::new();
        let mut page_size = 9;
        let mut page_no = 0;
        let mut is_last_page = true;
        let mut highlighted_index = 0;
        let mut cursor_pos = 0;
        let mut select_keys = String::new();

        if has_ctx {
            let raw_preedit = unsafe { cstr_to_string(ctx.composition.preedit) };
            let (mapped_preedit, mapped_cursor) =
                reformat_trailing_preedit_after_bracket(&raw_preedit, ctx.composition.cursor_pos);
            preedit = mapped_preedit;
            cursor_pos = mapped_cursor;
            page_size = ctx.menu.page_size.max(1);
            page_no = ctx.menu.page_no;
            is_last_page = ctx.menu.is_last_page != 0;
            highlighted_index = ctx.menu.highlighted_candidate_index;
            select_keys = unsafe { cstr_to_string(ctx.menu.select_keys) };
            self.select_keys_has_letter
                .set(select_keys.bytes().any(|b| b.is_ascii_alphabetic()));
            if !ctx.menu.candidates.is_null() && ctx.menu.num_candidates > 0 {
                let slice = unsafe {
                    std::slice::from_raw_parts(ctx.menu.candidates, ctx.menu.num_candidates as usize)
                };
                for c in slice {
                    raw_cands.push(CandidateItem {
                        text: unsafe { cstr_to_string(c.text) },
                        comment: unsafe { cstr_to_string(c.comment) },
                        kind: "native".into(),
                        is_pinned: false,
                    });
                }
            }
            unsafe { (self.fn_free_context)(&mut ctx) };
        }

        let raw_code = self.raw_input();

        let (final_cands, final_sources) = Self::build_page_candidates(
            &schema_id,
            &raw_code,
            page_no,
            raw_cands,
            prefs,
            ai_candidates,
            custom_phrases,
            self.get_option("emoji"),
        );

        let max_items = (page_size as usize).max(1);
        let overflow_pages = if page_no == 0 {
            final_cands.len().div_ceil(max_items).saturating_sub(1)
        } else {
            0
        };
        let eff_subpage = if page_no == 0 {
            self.overflow_subpage.min(overflow_pages)
        } else {
            0
        };
        let slice_start = eff_subpage.saturating_mul(max_items);
        let slice_end = slice_start.saturating_add(max_items).min(final_cands.len());
        let displayed_cands: Vec<CandidateItem> = if slice_start < final_cands.len() {
            final_cands[slice_start..slice_end].to_vec()
        } else {
            Vec::new()
        };
        let displayed_sources: Vec<CandidateSource> = if slice_start < final_sources.len() {
            final_sources[slice_start..slice_end].to_vec()
        } else {
            Vec::new()
        };
        let displayed_page_no = if page_no == 0 {
            eff_subpage as i32
        } else {
            page_no + self.page0_overflow_pages as i32
        };
        let displayed_is_last_page = if page_no == 0 && eff_subpage < overflow_pages {
            false
        } else {
            is_last_page
        };

        // B09C / AND03: Compute exact 1-based global native rank and cross-page neighbors on full merged page list
        let mut all_native_ranks: Vec<u32> = Vec::with_capacity(final_sources.len());
        let mut native_seq = (page_no.max(0) as u32).saturating_mul(max_items as u32);
        for src in &final_sources {
            match src {
                CandidateSource::Rime(_) | CandidateSource::CustomPhrase(_) => {
                    native_seq += 1;
                    all_native_ranks.push(native_seq);
                }
                _ => all_native_ranks.push(0),
            }
        }
        let mut candidate_native_ranks = Vec::with_capacity(displayed_cands.len());
        let mut candidate_prev_words = Vec::with_capacity(displayed_cands.len());
        let mut candidate_next_words = Vec::with_capacity(displayed_cands.len());
        for abs_i in slice_start..slice_end {
            candidate_native_ranks.push(all_native_ranks[abs_i]);
            candidate_prev_words.push(if abs_i > 0 {
                Some(final_cands[abs_i - 1].text.clone())
            } else {
                None
            });
            candidate_next_words.push(final_cands.get(abs_i + 1).map(|c| c.text.clone()));
        }

        // RIME01: Independent display highlight clamped to displayed page; never jumps on pinned/AI items.
        let _ = highlighted_index;
        let mapped_hi = if displayed_cands.is_empty() {
            0
        } else {
            self.display_highlight.min(displayed_cands.len() - 1) as i32
        };

        let is_raw_passthrough = !raw_code.is_empty()
            && crate::is_active_url_email_or_ident(&raw_code.to_ascii_lowercase(), is_ja_mode);
        if is_raw_passthrough {
            let raw_low = raw_code.to_ascii_lowercase();
            let all_url = crate::builtin_engine::BuiltinEngine::build_url_email_candidates(
                &raw_code,
                &raw_low,
                raw_code.len(),
            );
            let max_items = (page_size as usize).max(1);
            let total_pages = all_url.len().div_ceil(max_items).max(1);
            let eff_page = self.overflow_subpage.min(total_pages - 1);
            let s0 = eff_page * max_items;
            let s1 = (s0 + max_items).min(all_url.len());
            let page_cands: Vec<CandidateItem> = all_url[s0..s1].iter().map(|(c, _)| c.clone()).collect();
            let page_srcs: Vec<CandidateSource> = page_cands
                .iter()
                .map(|c| CandidateSource::RawUrl(c.text.clone()))
                .collect();
            let mapped_hi = if page_cands.is_empty() {
                0
            } else {
                self.display_highlight.min(page_cands.len() - 1) as i32
            };
            let n = page_cands.len();
            return (
                CompositionSnapshot {
                    schema_id,
                    mode_badge,
                    is_composing: true,
                    is_ascii_mode,
                    is_ascii_punct,
                    is_full_shape,
                    is_traditional,
                    is_ja_mode,
                    is_en_composing: false,
                    en_autocorrect_armed: false,
                    ja_clauses: Vec::new(),
                    ja_active_clause: -1,
                    chaifen_active: self.get_option("chaifen_switch"),
                    preedit: raw_code.clone(),
                    raw_input: raw_code.clone(),
                    selected_prefix: String::new(),
                    cursor_pos: raw_code.len() as i32,
                    page_size,
                    page_no: eff_page as i32,
                    is_last_page: (eff_page + 1) >= total_pages,
                    highlighted_index: mapped_hi,
                    candidates: page_cands,
                    commit_text: None,
                    ai_loading: false,
                    ai_status: String::new(),
                    candidate_native_ranks: vec![0; n],
                    candidate_prev_words: vec![None; n],
                    candidate_next_words: vec![None; n],
                    t9_syllables: Vec::new(),
                    next_word_predictions: Vec::new(),
                    is_raw_passthrough: true,
                    digit_appends: true,
                    rime_active: true,
                },
                page_srcs,
                select_keys,
            );
        }
        (
            CompositionSnapshot {
                schema_id,
                mode_badge,
                is_composing: is_composing_rime || !displayed_cands.is_empty(),
                is_ascii_mode,
                is_ascii_punct,
                is_full_shape,
                is_traditional,
                is_ja_mode,
                is_en_composing: false,
                en_autocorrect_armed: false,
                ja_clauses: Vec::new(),
                ja_active_clause: -1,
                chaifen_active: self.get_option("chaifen_switch"),
                preedit,
                raw_input: raw_code,
                selected_prefix: String::new(),
                cursor_pos,
                page_size,
                page_no: displayed_page_no,
                is_last_page: displayed_is_last_page,
                highlighted_index: mapped_hi,
                candidates: displayed_cands,
                commit_text: None,
                ai_loading,
                ai_status: ai_status.to_string(),
                candidate_native_ranks,
                candidate_prev_words,
                candidate_next_words,
                t9_syllables: Vec::new(),
                next_word_predictions: Vec::new(),
                is_raw_passthrough,
                digit_appends: is_raw_passthrough,
                rime_active: true,
            },
            displayed_sources,
            select_keys,
        )
    }

    /// RIME02C: Single unified candidate filter/dedup/preference builder shared by BOTH
    /// `snapshot_with_sources` and `native_paging_meta` so pagination metadata can never diverge.
    fn build_page_candidates(
        schema_id: &str,
        raw_code: &str,
        page_no: i32,
        raw_cands: Vec<CandidateItem>,
        prefs: &CandidatePrefStore,
        ai_candidates: &[CandidateItem],
        custom_phrases: &[(usize, CandidateItem)],
        emoji_enabled: bool,
    ) -> (Vec<CandidateItem>, Vec<CandidateSource>) {
        let mut combined_items: Vec<CandidateItem> = Vec::with_capacity(raw_cands.len() + custom_phrases.len());
        let mut combined_sources: Vec<CandidateSource> = Vec::with_capacity(raw_cands.len() + custom_phrases.len());
        for (i, item) in raw_cands.into_iter().enumerate() {
            if !combined_items.iter().any(|c| c.text == item.text) {
                combined_sources.push(CandidateSource::Rime(i));
                combined_items.push(item);
            }
        }
        if !custom_phrases.is_empty() && page_no == 0 {
            for (rank, phrase_item) in custom_phrases {
                if !raw_code.is_empty() && prefs.is_deleted(schema_id, raw_code, &phrase_item.text) {
                    continue;
                }
                if let Some(pos) = combined_items.iter().position(|c| c.text == phrase_item.text) {
                    combined_items.remove(pos);
                    combined_sources.remove(pos);
                }
                let insert_at = rank.saturating_sub(1).min(combined_items.len());
                combined_items.insert(insert_at, phrase_item.clone());
                combined_sources.insert(insert_at, CandidateSource::CustomPhrase(phrase_item.text.clone()));
            }
        }

        let ordered_non_ai: Vec<(CandidateItem, CandidateSource)> = if !raw_code.is_empty() && page_no == 0 {
            prefs
                .apply_to_candidates_mapped(schema_id, raw_code, combined_items)
                .into_iter()
                .map(|(item, orig_idx)| (item, combined_sources[orig_idx].clone()))
                .collect()
        } else {
            combined_items.into_iter().zip(combined_sources).collect()
        };

        let mut final_cands: Vec<CandidateItem> = Vec::with_capacity(ordered_non_ai.len() + ai_candidates.len());
        let mut final_sources: Vec<CandidateSource> = Vec::with_capacity(ordered_non_ai.len() + ai_candidates.len());
        if !ai_candidates.is_empty() && page_no == 0 {
            for ai_item in ai_candidates {
                if !final_cands.iter().any(|c| c.text == ai_item.text) {
                    final_sources.push(CandidateSource::Ai(ai_item.text.clone()));
                    final_cands.push(ai_item.clone());
                }
            }
        }
        for (item, src) in ordered_non_ai {
            if !final_cands.iter().any(|c| c.text == item.text) {
                final_cands.push(item);
                final_sources.push(src);
            }
        }
        if !emoji_enabled {
            let mut keep_cands = Vec::with_capacity(final_cands.len());
            let mut keep_sources = Vec::with_capacity(final_sources.len());
            for (c, s) in final_cands.into_iter().zip(final_sources.into_iter()) {
                if !crate::contains_emoji(&c.text) {
                    keep_cands.push(c);
                    keep_sources.push(s);
                }
            }
            final_cands = keep_cands;
            final_sources = keep_sources;
        }
        (final_cands, final_sources)
    }

    pub fn native_paging_meta(&self, prefs: &CandidatePrefStore, ai_candidates: &[CandidateItem], custom_phrases: &[(usize, CandidateItem)]) -> (usize, usize, i32, bool) {
        if self.session_id == 0 {
            return (9, 0, 0, true);
        }
        let mut ctx = RimeContext {
            data_size: (std::mem::size_of::<RimeContext>() - std::mem::size_of::<c_int>()) as c_int,
            composition: RimeComposition {
                length: 0,
                cursor_pos: 0,
                sel_start: 0,
                sel_end: 0,
                preedit: ptr::null(),
            },
            menu: RimeMenu {
                page_size: 9,
                page_no: 0,
                is_last_page: 1,
                highlighted_candidate_index: 0,
                num_candidates: 0,
                candidates: ptr::null(),
                select_keys: ptr::null(),
            },
            commit_text_preview: ptr::null(),
            select_labels: ptr::null(),
        };
        let has_ctx = unsafe { (self.fn_get_context)(self.session_id, &mut ctx) != 0 };
        if !has_ctx {
            return (9, 0, 0, true);
        }
        let page_size = ctx.menu.page_size.max(1) as usize;
        let page_no = ctx.menu.page_no;
        let is_last_page = ctx.menu.is_last_page != 0;
        let num_cands = ctx.menu.num_candidates.max(0) as usize;
        let mut raw_cands: Vec<CandidateItem> = Vec::with_capacity(num_cands);
        if !ctx.menu.candidates.is_null() && num_cands > 0 {
            let slice = unsafe { std::slice::from_raw_parts(ctx.menu.candidates, num_cands) };
            for c in slice {
                raw_cands.push(CandidateItem {
                    text: unsafe { cstr_to_string(c.text) },
                    comment: unsafe { cstr_to_string(c.comment) },
                    kind: "native".into(),
                    is_pinned: false,
                });
            }
        }
        unsafe { (self.fn_free_context)(&mut ctx) };
        let schema_id = self.current_schema_id();
        let raw_code = self.raw_input();
        let (final_cands, _) = Self::build_page_candidates(
            &schema_id,
            &raw_code,
            page_no,
            raw_cands,
            prefs,
            ai_candidates,
            custom_phrases,
            self.get_option("emoji"),
        );
        let overflow_pages = if page_no == 0 {
            final_cands.len().div_ceil(page_size).saturating_sub(1)
        } else {
            0
        };
        (page_size, overflow_pages, page_no, is_last_page)
    }

    pub fn snapshot(
        &self,
        prefs: &CandidatePrefStore,
        ai_candidates: &[CandidateItem],
        custom_phrases: &[(usize, CandidateItem)],
        ai_loading: bool,
        ai_status: &str,
    ) -> CompositionSnapshot {
        self.snapshot_with_sources(prefs, ai_candidates, custom_phrases, ai_loading, ai_status)
            .0
    }
}

impl Drop for RimeEngine {
    fn drop(&mut self) {
        unsafe {
            (self.fn_destroy_session)(self.session_id);
        }
        if let Ok(mut rc) = RIME_REFCOUNT.lock() {
            *rc = rc.saturating_sub(1);
            if *rc == 0 {
                unsafe { (self.fn_finalize)() };
            }
        }
    }
}

fn has_accent_group(ch: char) -> bool {
    matches!(
        ch,
        'a' | 'A' | 'e' | 'E' | 'i' | 'I' | 'o' | 'O' | 'u' | 'U' | 'c' | 'C' | 'n' | 'N'
            | 's' | 'S' | 'y' | 'Y' | 'd' | 'D' | 'l' | 'L' | 'z' | 'Z' | 'r' | 'R' | 't' | 'T'
            | 'g' | 'G' | '<' | '>' | '?'
    )
}

pub fn accent_candidates(filter: Option<char>) -> Vec<CandidateItem> {
    let pairs: &[(&str, &str)] = match filter {
        None => &[
            ("é", "尖音"), ("è", "抑音"), ("ê", "小帽"), ("ç", "软音"), ("à", "抑音"),
            ("ù", "抑音"), ("ô", "小帽"), ("î", "小帽"), ("œ", "连字"),
        ],
        Some('e') => &[("é", "尖音"), ("è", "抑音"), ("ê", "小帽"), ("ë", "分音"), ("ē", "长音"), ("ě", "抑扬"), ("ę", "尾钩"), ("œ", "连字"), ("€", "欧元")],
        Some('E') => &[("É", "尖音"), ("È", "抑音"), ("Ê", "小帽"), ("Ë", "分音"), ("Ē", "长音"), ("Ě", "抑扬"), ("Œ", "连字")],
        Some('a') => &[("à", "抑音"), ("â", "小帽"), ("á", "尖音"), ("ä", "分音"), ("ã", "鼻音"), ("å", "圆环"), ("ā", "长音"), ("æ", "连字")],
        Some('A') => &[("À", "抑音"), ("Â", "小帽"), ("Á", "尖音"), ("Ä", "分音"), ("Ã", "鼻音"), ("Å", "圆环"), ("Æ", "连字")],
        Some('c') => &[("ç", "软音"), ("ć", "尖音"), ("č", "抑扬"), ("ĉ", "小帽"), ("¢", "分"), ("©", "版权")],
        Some('C') => &[("Ç", "软音"), ("Ć", "尖音"), ("Č", "抑扬"), ("Ĉ", "小帽")],
        Some('u') => &[("ù", "抑音"), ("û", "小帽"), ("ü", "分音"), ("ú", "尖音"), ("ū", "长音"), ("ů", "圆环"), ("ű", "双尖")],
        Some('U') => &[("Ù", "抑音"), ("Û", "小帽"), ("Ü", "分音"), ("Ú", "尖音"), ("Ū", "长音"), ("Ů", "圆环")],
        Some('i') => &[("î", "小帽"), ("ï", "分音"), ("í", "尖音"), ("ì", "抑音"), ("ī", "长音"), ("į", "尾钩")],
        Some('I') => &[("Î", "小帽"), ("Ï", "分音"), ("Í", "尖音"), ("Ì", "抑音"), ("Ī", "长音")],
        Some('o') => &[("ô", "小帽"), ("ö", "分音"), ("ó", "尖音"), ("ò", "抑音"), ("õ", "鼻音"), ("ø", "斜线"), ("ō", "长音"), ("œ", "连字")],
        Some('O') => &[("Ô", "小帽"), ("Ö", "分音"), ("Ó", "尖音"), ("Ò", "抑音"), ("Õ", "鼻音"), ("Ø", "斜线"), ("Œ", "连字")],
        Some('n') => &[("ñ", "波浪"), ("ń", "尖音"), ("ň", "抑扬"), ("ņ", "软音")],
        Some('N') => &[("Ñ", "波浪"), ("Ń", "尖音"), ("Ň", "抑扬")],
        Some('s') => &[("ß", "德语"), ("ś", "尖音"), ("š", "抑扬"), ("ş", "软音"), ("§", "章节")],
        Some('S') => &[("Ś", "尖音"), ("Š", "抑扬"), ("ẞ", "德语")],
        Some('y') => &[("ÿ", "分音"), ("ý", "尖音"), ("ŷ", "小帽"), ("¥", "日元")],
        Some('Y') => &[("Ÿ", "分音"), ("Ý", "尖音"), ("Ŷ", "小帽")],
        Some('d') => &[("ð", "冰岛"), ("đ", "斜杠"), ("ď", "抑扬")],
        Some('D') => &[("Ð", "冰岛"), ("Đ", "斜杠")],
        Some('l') => &[("ł", "斜杠"), ("ľ", "抑扬"), ("ĺ", "尖音")],
        Some('L') => &[("Ł", "斜杠"), ("Ľ", "抑扬")],
        Some('z') => &[("ž", "抑扬"), ("ź", "尖音"), ("ż", "上点")],
        Some('Z') => &[("Ž", "抑扬"), ("Ź", "尖音")],
        Some('r') => &[("ř", "抑扬"), ("ŕ", "尖音")],
        Some('R') => &[("Ř", "抑扬"), ("Ŕ", "尖音")],
        Some('t') => &[("ť", "抑扬"), ("ţ", "软音"), ("þ", "冰岛")],
        Some('T') => &[("Ť", "抑扬"), ("Ţ", "软音")],
        Some('g') => &[("ğ", "短音"), ("ĝ", "小帽")],
        Some('G') => &[("Ğ", "短音"), ("Ĝ", "小帽")],
        Some('<') => &[("«", "法左"), ("‹", "单左"), ("„", "德左")],
        Some('>') => &[("»", "法右"), ("›", "单右"), ("“", "左引"), ("”", "右引")],
        Some('?') => &[("¿", "西问"), ("¡", "西叹")],
        _ => &[("é", "尖音"), ("è", "抑音"), ("ê", "小帽"), ("ç", "软音")],
    };
    pairs
        .iter()
        .map(|(ch, label)| CandidateItem {
            text: (*ch).into(),
            comment: (*label).into(),
            kind: "accent".into(),
            is_pinned: false,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::reformat_trailing_preedit_after_bracket;

    #[test]
    fn reformat_trailing_preedit_relocates_unconsumed_tail_before_bracket() {
        let map = |s: &str| reformat_trailing_preedit_after_bracket(s, s.len() as i32).0;
        assert_eq!(map("kd   [kai]yrr"), "kd'yrr   [kai]");
        assert_eq!(map("ul   [shuang]p"), "ul'p   [shuang]");
        assert_eq!(map("do'an   [duo'an]ley"), "do'an'ley   [duo'an]");
        assert_eq!(map("gr'jm'c   [guan'jian'c]"), "gr'jm'c   [guan'jian'c]");
        assert_eq!(map("变音字母 [a]  (输字母筛选)"), "变音字母 [a]  (输字母筛选)");
        // F3: Preserve librime/super_tips prompts (`〔...〕`), handle multi-bracket, skip `'` before separators
        assert_eq!(map("``kd   [kai]〔开始造词〕"), "``kd   [kai]〔开始造词〕");
        assert_eq!(map("kd   [kai] 〔已超最大输入长度〕"), "kd   [kai] 〔已超最大输入长度〕");
        assert_eq!(map("kd   [kai]zq 〔提示〕"), "kd'zq   [kai] 〔提示〕");
        assert_eq!(map("kd   [kai]zq〔提示〕"), "kd'zq   [kai]〔提示〕");
        assert_eq!(map("ni   [ni] kd   [kai]zq"), "ni   [ni] kd'zq   [kai]");
        assert_eq!(map("kd   [kai]\\ab"), "kd\\ab   [kai]");
        assert_eq!(map("kd   [kai]/r"), "kd/r   [kai]");
        assert_eq!(map("kd   [kai]`x"), "kd`x   [kai]");
        assert_eq!(map("kd   [kai];a"), "kd;a   [kai]");
        assert_eq!(map("kd   [kai]   "), "kd   [kai]   ");
        assert_eq!(map("kd   [kai] 你好"), "kd   [kai] 你好");
        assert_eq!(map("kd   [kai]zq "), "kd'zq   [kai] ");
        assert_eq!(map("ni   [ni] zq"), "ni   [ni] zq");
        // R2: cursor_pos stays aligned across left, tail, end-of-tail, and suffix regions
        assert_eq!(reformat_trailing_preedit_after_bracket("kd   [kai]zq", 12), ("kd'zq   [kai]".into(), 5));
        assert_eq!(reformat_trailing_preedit_after_bracket("kd   [kai]zq", 11), ("kd'zq   [kai]".into(), 4));
        assert_eq!(reformat_trailing_preedit_after_bracket("kd   [kai]zq", 1), ("kd'zq   [kai]".into(), 1));
        assert_eq!(reformat_trailing_preedit_after_bracket("kd   [kai]zq ", 13), ("kd'zq   [kai] ".into(), 14));
    }
}
