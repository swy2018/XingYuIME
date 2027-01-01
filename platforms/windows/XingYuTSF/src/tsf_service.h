#pragma once
#include <windows.h>
#include <msctf.h>
#include <atomic>
#include <cstdint>
#include <deque>
#include <string>
#include "ipc_protocol.h"
#include "ui_elements.h"

namespace xingyu::tsf {

// Brand-new clean-room GUIDs exclusively for XingYu IME (zero overlap with Weasel or any 3rd-party IME)
// CLSID: {8B4C2A1E-7F93-4D6B-9E12-5A8C3F1D6B01}
inline constexpr GUID CLSID_XingYuTextService = {
    0x8b4c2a1e, 0x7f93, 0x4d6b, { 0x9e, 0x12, 0x5a, 0x8c, 0x3f, 0x1d, 0x6b, 0x01 }
};
// Language Profile GUID: {8B4C2A1E-7F93-4D6B-9E12-5A8C3F1D6B02}
inline constexpr GUID GUID_XingYuProfile = {
    0x8b4c2a1e, 0x7f93, 0x4d6b, { 0x9e, 0x12, 0x5a, 0x8c, 0x3f, 0x1d, 0x6b, 0x02 }
};

class XingYuTextService final
    : public ITfTextInputProcessorEx
    , public ITfKeyEventSink
    , public ITfKeyTraceEventSink
    , public ITfThreadMgrEventSink
    , public ITfCompositionSink {
public:
    explicit XingYuTextService(bool hosted_by_shim = false, uint32_t session_seq_override = 0);
    ~XingYuTextService();

    // Hot-swap support when hosted inside permanent XingYuTSF.dll Shim
    bool IsIdleForHotSwap() const;
    ITfLangBarItemButton* GetLangBarButtonAddRef();

    // IUnknown
    STDMETHODIMP QueryInterface(REFIID riid, void** ppvObj) override;
    STDMETHODIMP_(ULONG) AddRef() override;
    STDMETHODIMP_(ULONG) Release() override;

    // ITfTextInputProcessor / Ex
    STDMETHODIMP Activate(ITfThreadMgr* ptim, TfClientId tid) override;
    STDMETHODIMP ActivateEx(ITfThreadMgr* ptim, TfClientId tid, DWORD dwFlags) override;
    STDMETHODIMP Deactivate() override;

    // ITfKeyEventSink (OnTestKey* is strictly pure prediction; OnKey* executes 1-RTT IPC & TSF edits)
    STDMETHODIMP OnSetFocus(BOOL fForeground) override;
    STDMETHODIMP OnTestKeyDown(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) override;
    STDMETHODIMP OnTestKeyUp(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) override;
    STDMETHODIMP OnKeyDown(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) override;
    STDMETHODIMP OnKeyUp(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) override;
    STDMETHODIMP OnPreservedKey(ITfContext* pic, REFGUID rguid, BOOL* pfEaten) override;

    // ITfKeyTraceEventSink (receives raw KeyDown/KeyUp across Native TSF RichEdit/Chromium/Edge/Electron/UWP
    // even when OnTestKeyDown returns *pfEaten=FALSE, with zero WM_KEYUP interference!)
    STDMETHODIMP OnKeyTraceDown(WPARAM wParam, LPARAM lParam) override;
    STDMETHODIMP OnKeyTraceUp(WPARAM wParam, LPARAM lParam) override;

    // ITfThreadMgrEventSink
    STDMETHODIMP OnInitDocumentMgr(ITfDocumentMgr*) override { return S_OK; }
    STDMETHODIMP OnUninitDocumentMgr(ITfDocumentMgr*) override { return S_OK; }
    STDMETHODIMP OnSetFocus(ITfDocumentMgr* pdimFocus, ITfDocumentMgr* pdimPrevFocus) override;
    STDMETHODIMP OnPushContext(ITfContext* pic) override;
    STDMETHODIMP OnPopContext(ITfContext* pic) override;

    // ITfCompositionSink
    STDMETHODIMP OnCompositionTerminated(TfEditCookie ecWrite, ITfComposition* pComposition) override;

    // EditSession helpers (safe under both sync and async edit sessions via AddRef + doc_epoch/gen/seq guards)
    bool IsEpochCurrent(uint32_t expected_doc_epoch) const { return doc_epoch_ == expected_doc_epoch; }
    bool IsCompositionGenCurrent(uint32_t expected_doc_epoch, uint64_t expected_gen) const {
        return doc_epoch_ == expected_doc_epoch && comp_gen_ == expected_gen;
    }
    bool IsPreeditSeqCurrent(uint32_t expected_doc_epoch, uint64_t expected_gen, uint64_t expected_seq) const {
        return doc_epoch_ == expected_doc_epoch && comp_gen_ == expected_gen && preedit_seq_ == expected_seq;
    }
    bool ShouldSuppressInlinePreedit() const {
        return cached_no_inline_preedit_ &&
               ui_policy_ != xingyu::ipc::UiPolicy::HostDraw &&
               !host_silent_hostdraw_fallback_;
    }
    void OnAsyncHostDrawCompositionStarted(uint32_t expected_doc_epoch);
    void DispatchHostDrawUiRefresh(uint32_t expected_doc_epoch);
    void SetActiveComposition(ITfComposition* comp, ITfContext* ctx);
    void SetPendingEndComposition(ITfComposition* comp, ITfContext* ctx, bool needs_clear = false);
    void ClearPendingEndComposition(ITfComposition* expected);
    bool IsPendingEndComposition(ITfComposition* comp) const {
        return pending_end_comp_ && pending_end_comp_ == comp;
    }
    bool TryClearPendingEndComposition();
    void OnAsyncPendingEndCompleted(ITfComposition* target_comp, uint64_t async_id, bool succeeded);
    void OnAsyncPendingEndAbandoned(ITfComposition* target_comp, uint64_t async_id);
    ITfComposition* GetCompositionForContext(ITfContext* ctx) const {
        return (composition_ && composition_ctx_ == ctx) ? composition_ : nullptr;
    }
    void ClearCompositionRef(ITfComposition* expected);
    bool DetachActiveComposition(ITfContext* only_for_ctx, ITfComposition** out_comp, ITfContext** out_ctx);
    void OnAsyncCommitCompleted(
        ITfContext* ctx, uint32_t epoch, uint64_t commit_id, bool succeeded, const std::wstring& text,
        ITfComposition* retry_comp = nullptr, ITfContext* retry_comp_ctx = nullptr);
    void OnAsyncCommitAbandoned(
        ITfContext* ctx, uint32_t epoch, uint64_t commit_id, const std::wstring& text,
        ITfComposition* retry_comp = nullptr, ITfContext* retry_comp_ctx = nullptr);
    size_t TotalPendingCommitCount() const {
        return pending_commits_.size() + deferred_post_drain_commits_.size() + (commit_async_inflight_ ? 1 : 0);
    }
    void PumpPendingCommits();
    void DropPendingCommitsForOtherContext();

private:
    struct IpcReply {
        bool ok = false;
        bool write_sent = false;
        bool used_caret_payload = false;
        bool handled = false;
        bool is_composing = false;
        uint32_t state_flags = 0;
        uint32_t state_revision = 0;
        std::string commit_utf8;
        std::string preedit_utf8;
        std::string snapshot_json;
    };

    bool EnsurePipe();
    void TryLaunchServerThrottled();
    void ClosePipe();
    void EnsureSharedState();
    void CloseSharedState();
    void SyncSharedState();
    LONG ReadServerUiInteractSeq();
    bool PipeWriteExact(const void* buf, size_t len, ULONGLONG deadline_tick);
    bool PipeReadExact(void* buf, size_t len, ULONGLONG deadline_tick);
    IpcReply RoundTrip(xingyu::ipc::MsgType type, const void* payload, uint32_t payload_len, uint32_t extra_flags = 0);

    enum class ContextSensitivity {
        Normal,
        PasswordOrDisabled,
        Unverified,
    };

    void ClearPendingReplayKeys();
    bool HasInflightReplay() const {
        return !pending_replay_keys_.empty() ||
            (passthrough_injected_vk_ != 0 && GetTickCount64() <= passthrough_injected_until_);
    }
    bool ProcessSingleKeyIpc(
        ITfContext* pic, int32_t kc, int32_t mask, ContextSensitivity sens, bool is_fg,
        bool* out_handled, bool* out_write_sent = nullptr);
    void DrainPendingReplayKeys();

    ContextSensitivity QueryContextSensitivity(ITfContext* pic);
    void InvalidateSensCache();
    bool IsContextInFocusedDoc(ITfContext* pic) const;
    bool ShouldEatKeyDown(ITfContext* pic, WPARAM wParam, LPARAM lParam, const BYTE ks[256], bool is_test_phase, ContextSensitivity* out_sens = nullptr);
    bool TrySendOpenSettings();
    void ApplyStateFlags(uint32_t flags, bool composing, uint32_t revision);
    void SyncInputModeCompartments();
    bool HandleServerReply(ITfContext* pic, const IpcReply& reply, bool allow_commit_reserve = true, bool is_mouse_drain_reply = false);

    void BindLocalFocusDoc(ITfDocumentMgr* pdim);
    void BindLocalContext(ITfContext* pic);
    void SendFocusIn(ITfDocumentMgr* pdim);
    void SendFocusOut();
    bool QueryCaretRect(ITfContext* pic, RECT& out_rc, bool force_query, bool ignore_host_draw = false, bool allow_chat_fallback = false);
    void SendCaretRect(ITfContext* pic, bool ignore_host_draw = false, bool allow_chat_fallback = false);
    IpcReply SendUiPolicy(xingyu::ipc::UiPolicy policy, uint32_t revision);
    void ArmHostDrawVerifyTimer(uint32_t revision);
    void CancelHostDrawVerifyTimer();
    void ResetHostDrawProbes();
    void OnHostDrawVerifyTimer();
    void PromoteToHostDrawOnHostRead(uint32_t expected_doc_epoch);
    void WriteHostDrawDiag(const char* event_tag, HRESULT begin_hr, BOOL begin_show, DWORD cid, const RECT* caret_rc = nullptr) const;
    void SelectCandidateFromHost(UINT index, uint32_t expected_revision);
    void AbortCompositionFromHost();
    void ToggleModeFromLangBar(uint32_t mode_cmd = 0);
    void ShowTrayMenuFromLangBar(POINT pt);
    void OpenSettingsFromLangBar();

    void ArmMouseTapGuard();
    void DisarmMouseTapGuard();
    void CancelPendingModifierTaps();
    void InitKeyTraceSink();
    void UninitKeyTraceSink();
    ITfContext* ResolveLiveTapContext(ITfContext* pic);
    void TryArmShiftTap(ITfContext* pic, UINT sh, LPARAM lParam, bool from_key_trace);
    void TryArmCtrlTap(ITfContext* pic, UINT ct, LPARAM lParam, bool from_key_trace);
    void TryCompleteShiftTap(ITfContext* pic, UINT released_vk, bool from_key_trace);
    void TryCompleteCtrlTap(ITfContext* pic, UINT released_vk, bool from_key_trace);
    void SyncHotkeyTable();
    bool MatchesConfiguredHotkey(UINT vk, bool ctrl, bool shift, bool alt, bool caps_on) const;

    // TSF Composition & UIElement management (strictly called on STA thread)
    bool CommitText(ITfContext* pic, const std::string& utf8, bool allow_overflow_reserve = false);
    void UpdateCompositionText(ITfContext* pic, const std::wstring& text);
    void EndActiveComposition();
    void SyncUiElements(ITfContext* pic, bool is_composing, const std::wstring& preedit, const std::string& snapshot_json, uint32_t revision);
    void EndUiElements();

    // Lightweight STA window for HostDraw AI polling & instant W12 mouse-commit wakeup
    void EnsurePollWindow();
    void DestroyPollWindow();
    void UpdateAiPollTimer();
    void ScheduleCommitRetry();
    void ClearCommitRetry();
    void PollUiLessSnapshot();
    bool DrainServerMouseCommit();
    void FlushDeferredPostDrainCommits();
    static LRESULT CALLBACK PollWndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp);

    std::atomic<ULONG> ref_count_{ 1 };
    bool hosted_by_shim_ = false;
    ITfThreadMgr* thread_mgr_ = nullptr;
    ITfUIElementMgr* ui_elem_mgr_ = nullptr;
    ITfLangBarItemMgr* langbar_mgr_ = nullptr;
    ITfDocumentMgr* active_doc_mgr_ = nullptr;
    ITfContext* active_ctx_ = nullptr;
    ITfComposition* composition_ = nullptr;
    ITfContext* composition_ctx_ = nullptr;
    // W07: Isolate committed-but-unended compositions so HostDraw preedit NEVER overwrites committed text!
    ITfComposition* pending_end_comp_ = nullptr;
    ITfContext* pending_end_ctx_ = nullptr;
    bool pending_end_needs_clear_ = false;
    bool pending_end_async_inflight_ = false;
    uint64_t pending_end_async_id_ = 0;
    uint32_t pending_end_retries_ = 0;
    // W08 / WIN02 / WIN04: Per-(ITfContext, epoch, bound_comp) serialized FIFO commit queue
    // so retries keep their exact original composition binding and never hijack subsequent preedits!
    struct PendingCommit {
        ITfContext* ctx = nullptr;
        uint32_t epoch = 0;
        std::wstring text;
        ITfComposition* bound_comp = nullptr;
        ITfContext* bound_comp_ctx = nullptr;
    };
    struct DeferredPostDrainCommit {
        ITfContext* ctx = nullptr;
        uint32_t epoch = 0;
        std::string utf8;
        ITfComposition* bound_comp = nullptr;
        ITfContext* bound_comp_ctx = nullptr;
    };
    struct PendingReplayKey {
        ITfContext* ctx = nullptr;
        uint32_t doc_epoch = 0;
        UINT vk = 0;
        int32_t kc = 0;
        int32_t mask = 0;
        ContextSensitivity sens = ContextSensitivity::Normal;
        bool is_fg = false;
        uint8_t retries = 0;
    };
    std::deque<PendingCommit> pending_commits_;
    std::deque<DeferredPostDrainCommit> deferred_post_drain_commits_;
    std::deque<PendingReplayKey> pending_replay_keys_;
    bool pumping_commits_ = false;
    bool replaying_keys_ = false;
    bool commit_async_inflight_ = false;
    ITfContext* commit_async_ctx_ = nullptr;
    uint32_t commit_async_epoch_ = 0;
    uint64_t commit_async_id_ = 0;
    uint64_t next_commit_async_id_ = 1;
    uint64_t last_acked_commit_seq_ = 0;
    DWORD last_pipe_server_pid_ = 0;
    bool pending_mouse_drain_ = false;
    bool in_host_show_ = false;
    bool in_host_verify_ = false;
    bool in_host_comp_refresh_ = false;
    int poll_wnd_depth_ = 0;
    bool host_verify_timer_armed_ = false;
    bool host_reads_candidates_ = false;
    bool host_silent_hostdraw_fallback_ = false;
    bool host_comp_reannounced_ = false;
    uint32_t host_verify_doc_epoch_ = 0;
    uint32_t host_verify_revision_ = 0;
    int host_verify_retries_ = 0;
    mutable int host_diag_opt_in_ = -1;
    mutable uint32_t host_diag_lines_ = 0;
    bool compartment_synced_ = false;
    bool in_compartment_sync_ = false;
    bool comp_sync_dirty_ = false;
    uint64_t comp_sync_gen_ = 1;
    uint64_t ui_sync_gen_ = 1;
    LONG last_open_close_ = -1;
    LONG last_conv_mode_ = -1;

    XingYuCandidateUIElement* cand_elem_ = nullptr;
    XingYuReadingUIElement* reading_elem_ = nullptr;
    XingYuLangBarButton* langbar_btn_ = nullptr;
    DWORD cand_elem_id_ = TF_INVALID_UIELEMENTID;
    DWORD reading_elem_id_ = TF_INVALID_UIELEMENTID;

    TfClientId client_id_ = TF_CLIENTID_NULL;
    DWORD thread_mgr_sink_cookie_ = TF_INVALID_COOKIE;
    HANDLE pipe_ = INVALID_HANDLE_VALUE;
    HANDLE io_event_ = nullptr;
    HANDLE shm_handle_ = nullptr;
    const xingyu::ipc::SharedImeState* shm_view_ = nullptr;
    LONG last_shm_seq_ = 0;
    HANDLE hk_shm_handle_ = nullptr;
    const xingyu::ipc::SharedHotkeyTable* hk_shm_view_ = nullptr;
    LONG last_hk_shm_seq_ = 0;
    uint32_t cached_hotkeys_[xingyu::ipc::kMaxSharedHotkeys]{};
    uint32_t cached_hotkey_count_ = 0;
    DWORD key_trace_sink_cookie_ = TF_INVALID_COOKIE;

    HWND poll_hwnd_ = nullptr;
    bool ai_poll_running_ = false;
    int poll_fail_streak_ = 0;
    int shm_skip_streak_ = 0;
    int open_settings_retries_ = 0;
    int commit_retry_count_ = 0;
    bool commit_retry_armed_ = false;
    bool draining_mouse_commits_ = false;

    uint32_t session_id_ = 0;
    uint32_t context_epoch_ = 1; // IPC session epoch (bumped on context changes AND IPC failure recovery)
    uint32_t doc_epoch_ = 1;     // Local TSF document commit epoch (bumped ONLY on real focus/context changes)
    uint64_t comp_gen_ = 1;
    uint64_t preedit_seq_ = 0;
    uint32_t seq_ = 0;
    uint32_t last_revision_ = 0;
    uint32_t last_ui_revision_ = 0;
    ULONGLONG last_launch_tick_ = 0;
    ULONGLONG pipe_backoff_until_ = 0;
    ULONGLONG last_caret_query_tick_ = 0;
    RECT last_sent_caret_{};
    bool has_sent_caret_ = false;
    bool notify_hwnd_registered_ = false;
    xingyu::ipc::UiPolicy ui_policy_ = xingyu::ipc::UiPolicy::Unknown;

    // Pure-local key prediction cache (zero IPC in OnTestKey*; synced <5ns read-only from shared memory)
    bool cached_composing_ = false;
    bool cached_ascii_mode_ = false;
    bool cached_ascii_punct_ = false;
    bool cached_full_shape_ = false;
    bool cached_ja_mode_ = false;
    bool cached_radical_mode_ = false;
    bool cached_shift_switch_ = true;
    bool cached_lshift_switch_ = true;
    bool cached_rshift_switch_ = true;
    bool cached_ctrl_switch_ = false;
    bool cached_ai_loading_ = false;
    bool cached_no_inline_preedit_ = false;
    bool cached_smart_punct_num_ = true;
    bool cached_mixed_upper_start_ = true;
    bool last_idle_digit_ = false;
    bool server_supports_key_with_caret_ = false;
    bool focus_synced_ = false;

    // R05b1: Track self-injected SendInput nav/control VK so ShouldEatKeyDown passes it through cleanly
    UINT passthrough_injected_vk_ = 0;
    ULONGLONG passthrough_injected_until_ = 0;

    // Independent left/right Shift & Ctrl tap state machines (balanced KeyDown/KeyUp, zero stuck modifiers in games!)
    int key_trace_depth_ = 0; // W1: blocks re-entrant hot-swap while OnKeyTrace*/TryArm*/TryComplete* is on stack
    UINT shift_tap_vk_ = 0;
    ULONGLONG shift_press_tick_ = 0;
    bool shift_cancelled_ = false;
    UINT shift_rollover_vk_ = 0;
    LPARAM shift_rollover_up_lp_ = 0;
    ULONGLONG shift_rollover_up_tick_ = 0;
    UINT last_nonmod_down_vk_ = 0;
    ULONGLONG last_nonmod_down_tick_ = 0;
    UINT ctrl_tap_vk_ = 0;
    ULONGLONG ctrl_press_tick_ = 0;
    bool ctrl_cancelled_ = false;
    UINT ctrl_rollover_vk_ = 0;
    LPARAM ctrl_rollover_up_lp_ = 0;
    ULONGLONG ctrl_rollover_up_tick_ = 0;
    LONG mod_tap_ui_seq_ = 0;
    HWND mod_tap_fg_hwnd_ = nullptr;

    // SEC01: Single-use intra-keystroke sensitivity handoff strictly from OnTestKeyDown -> OnKeyDown
    // for the exact (ITfContext*, doc_epoch_, wParam, lParam) tuple; NEVER cached across keystrokes!
    bool sens_handoff_valid_ = false;
    ITfContext* sens_handoff_ctx_ = nullptr;
    uint32_t sens_handoff_doc_epoch_ = 0;
    WPARAM sens_handoff_wp_ = 0;
    LPARAM sens_handoff_lp_ = 0;
    int64_t sens_handoff_us_ = 0;
    ContextSensitivity sens_handoff_val_ = ContextSensitivity::Unverified;
    int64_t last_eaten_test_keydown_us_ = 0; // B4: blocks hot-swap between eaten OnTestKeyDown & paired OnKeyDown even when Unverified

    std::string proc_basename_utf8_;
};

extern std::atomic<long> g_dll_ref_count;
extern HINSTANCE g_hinst;

} // namespace xingyu::tsf
