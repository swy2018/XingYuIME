#pragma once
#include <windows.h>
#include <cstdint>
#include <string>

namespace xingyu::ipc {

inline constexpr uint32_t kProtocolVersion = 2;
// Shared ceiling for commit/preedit/snapshot strings across PipeServer & XingYuTSF (IPC08)
inline constexpr uint32_t kMaxIpcPayloadBytes = 1024 * 1024;

// Per-session pipe name isolates multi-user / RDP sessions cleanly across UWP, Medium, and High IL
inline std::wstring GetSessionPipeName() {
    DWORD sid = 0;
    ProcessIdToSessionId(GetCurrentProcessId(), &sid);
    return L"\\\\.\\pipe\\XingYuIME_v1_S" + std::to_wstring(sid);
}

// Per-session read-only shared state page (written by XingYuServer via seqlock, read-only by XingYuTSF)
inline std::wstring GetSessionStateShmName() {
    DWORD sid = 0;
    ProcessIdToSessionId(GetCurrentProcessId(), &sid);
    return L"Local\\XingYuIME_State_v3_S" + std::to_wstring(sid);
}

// Legacy v2 shared state page mirrored by XingYuServer so in-memory pre-upgrade XingYuTSF.dll
// instances inside already-running apps stay synchronized without requiring app restarts/reboot.
inline std::wstring GetLegacySessionStateShmName() {
    DWORD sid = 0;
    ProcessIdToSessionId(GetCurrentProcessId(), &sid);
    return L"Local\\XingYuIME_State_v2_S" + std::to_wstring(sid);
}

// Per-session read-only TSF Core generation page (written by XingYuServer on startup/upgrade,
// read-only <5ns by permanent XingYuTSF.dll Shim to trigger zero-restart in-process Core hot-swap)
inline std::wstring GetSessionCoreGenShmName() {
    DWORD sid = 0;
    ProcessIdToSessionId(GetCurrentProcessId(), &sid);
    return L"Local\\XingYuIME_CoreGen_v1_S" + std::to_wstring(sid);
}

inline constexpr uint32_t kCoreGenShmVersion = 1;

struct SharedCoreGeneration {
    uint32_t version;           // kCoreGenShmVersion (1)
    volatile LONG seqlock;      // even = stable, odd = writing
    volatile LONG core_gen;     // monotonically bumped on server startup / core swap
    volatile LONG active_hash;  // FNV-1a 32-bit hash of active core DLL pointer files
};
static_assert(sizeof(SharedCoreGeneration) == 16, "SharedCoreGeneration ABI must match identically across x86 and x64");

// Per-session read-only customizable hotkey table (written by XingYuServer on startup & settings reload,
// read-only <5ns by XingYuTSFCore in ShouldEatKeyDown with zero IPC on the keystroke hot path)
inline std::wstring GetSessionHotkeysShmName() {
    DWORD sid = 0;
    ProcessIdToSessionId(GetCurrentProcessId(), &sid);
    return L"Local\\XingYuIME_Hotkeys_v1_S" + std::to_wstring(sid);
}

inline constexpr uint32_t kHotkeysShmVersion = 1;
inline constexpr uint32_t kMaxSharedHotkeys = 12;

inline constexpr uint32_t kHkVkMask = 0xFFFFu;
inline constexpr uint32_t kHkModCtrl = 1u << 16;
inline constexpr uint32_t kHkModShift = 1u << 17;
inline constexpr uint32_t kHkModAlt = 1u << 18;
inline constexpr uint32_t kHkScopeShift = 19;
inline constexpr uint32_t kHkScopeMask = 0x7u << kHkScopeShift;
inline constexpr uint32_t kHkScopeGlobal = 0u;
inline constexpr uint32_t kHkScopeComposing = 1u;
inline constexpr uint32_t kHkScopeIdleChinese = 2u;
inline constexpr uint32_t kHkScopeComposingChinese = 3u;
inline constexpr uint32_t kHkFlagAiTrigger = 1u << 22;

struct SharedHotkeyTable {
    uint32_t version;           // kHotkeysShmVersion (1)
    volatile LONG seqlock;      // even = stable, odd = writing
    volatile LONG count;        // 0..kMaxSharedHotkeys
    volatile LONG reserved;     // 0
    uint32_t entries[kMaxSharedHotkeys];
};
static_assert(sizeof(SharedHotkeyTable) == 64, "SharedHotkeyTable ABI must match identically across x86 and x64");

struct SharedImeStateV2 {
    uint32_t version;
    volatile LONG seqlock;          // even = stable, odd = write in progress (IPC02 seqlock)
    volatile LONG state_flags;      // kRespFlag*
    volatile LONG is_composing;
    volatile LONG state_revision;
    volatile LONG owner_session_id; // isolates composing state strictly to active owner TIP
};
static_assert(sizeof(SharedImeStateV2) == 24, "SharedImeStateV2 ABI must remain 24 bytes for legacy DLLs");

struct SharedImeState {
    uint32_t version;
    volatile LONG seqlock;          // even = stable, odd = write in progress (IPC02 seqlock)
    volatile LONG state_flags;      // kRespFlag*
    volatile LONG is_composing;
    volatile LONG state_revision;
    volatile LONG owner_session_id; // isolates composing state strictly to active owner TIP
    volatile LONG owner_pid;        // W04D: pairs with owner_session_id to eliminate cross-PID hash collisions
    volatile LONG ui_interact_seq;  // SHIFT05: bumped on FloatingBar/CandidateWindow mouse interaction
};
static_assert(sizeof(SharedImeState) == 32, "SharedImeState ABI must match identically across x86 and x64");

enum class MsgType : uint32_t {
    KeyDown = 1,
    KeyUp = 2,
    UpdateCaretRect = 3,
    FocusIn = 4,          // payload: UTF-8 process basename (e.g. "League of Legends.exe")
    FocusOut = 5,
    SelectCandidate = 6,  // payload: int32_t candidate_index (0-based on current page)
    ReloadSettings = 7,
    Ping = 8,
    ShowDemo = 9,
    SetUiPolicy = 10,     // header.ui_policy = ServerDraw | HostDraw; payload = uint32_t target_revision
    GetSnapshot = 11,     // returns latest atomic state_revision + state_flags + snapshot_bytes
    ToggleMode = 12,      // payload: uint32_t (0=cn/en, 1=tw, 2=ja, 3=punct, 4=accent, 5=full_shape)
    ShiftTap = 13,        // dedicated Shift tap CN/EN toggle (respects shift_commit_ascii)
    CancelComposition = 14,
    DrainPendingCommit = 15, // W12: owner TSF pulls mouse-selected commit into its ITfContext
    RegisterNotifyHwnd = 16, // W12: payload = uint64_t HWND for instant commit wake
    OpenSettings = 17,       // Opens XingYu Studio settings UI on desktop IL
    FlushUserFreq = 18,      // APP01-B: Synchronously flush unflushed user_freq & bigrams to disk
    GracefulShutdown = 19,   // WIN02-E: Flush user_freq & bigrams synchronously and request clean server exit
    ShowTrayMenu = 20,       // Right-click menu on Windows taskbar 中/英 LangBar icon (payload: PointPayload)
    CtrlTap = 21,            // A07: dedicated Ctrl tap CN/EN toggle (respects shift_commit_ascii)
    ReplaceUserFreq = 22,    // Replace in-memory user_freq/bigrams/evolution strictly from disk after Studio forget/clear
    MergeE2eeUserdb = 23,    // SYNC06: Atomically merge Studio E2EE stage file with live in-memory userdb under tx_mu
    ForgetOrClearLearned = 24, // R5-07: Single-tx forget(word payload) or clear(empty payload) inside XingYuServer tx_mu
    VoiceControl = 25,       // A22 + N14: Authoritative voice control in XingYuServer ("unload_caches" | "lan_relay_start" | "lan_relay_stop")
};

enum class UiPolicy : uint32_t {
    Unknown = 0,     // First frame before TIP calls BeginUIElement(&pbShow)
    ServerDraw = 1,  // Host returned pbShow=TRUE -> XingYuServer draws Direct2D
    HostDraw = 2,    // Host returned pbShow=FALSE (DX/game UI-Less) -> Host HUD draws
};

inline constexpr uint32_t kReqFlagSensitive = 1u << 0;
inline constexpr uint32_t kReqFlagWantSnapshot = 1u << 1;
inline constexpr uint32_t kReqFlagForegroundThread = 1u << 2;
inline constexpr uint32_t kReqFlagUnverifiedAiBlocked = 1u << 3;
inline constexpr uint32_t kReqFlagFgAware = 1u << 4; // Client explicitly probed foreground-thread status (distinguishes non-focused thread from pre-W01 DLLs)
inline constexpr uint32_t kReqFlagHasCaretRect = 1u << 5; // KeyDown carries piggybacked caret rect (KeyWithCaretPayload) to eliminate extra UpdateCaretRect RTT

inline constexpr uint32_t kRespFlagAsciiMode = 1u << 0;
inline constexpr uint32_t kRespFlagAiLoading = 1u << 1;
inline constexpr uint32_t kRespFlagModeTw = 1u << 2;
inline constexpr uint32_t kRespFlagModeJa = 1u << 3;
inline constexpr uint32_t kRespFlagAsciiPunct = 1u << 4;
inline constexpr uint32_t kRespFlagShiftSwitch = 1u << 5;
inline constexpr uint32_t kRespFlagPendingCommit = 1u << 6;
inline constexpr uint32_t kRespFlagShiftLeft = 1u << 7;
inline constexpr uint32_t kRespFlagShiftRight = 1u << 8;
inline constexpr uint32_t kRespFlagIsOwner = 1u << 9;
inline constexpr uint32_t kRespFlagCtrlSwitch = 1u << 10;
inline constexpr uint32_t kRespFlagFullShape = 1u << 11;
inline constexpr uint32_t kRespFlagCapGracefulFlush = 1u << 12; // WIN02-E: Ping advertises atomic FlushUserFreq+GracefulShutdown support
inline constexpr uint32_t kRespFlagCapKeyWithCaret = 1u << 13;  // F09: Server accepts 24-byte KeyWithCaretPayload on KeyDown
inline constexpr uint32_t kRespFlagNoInlinePreedit = 1u << 14;  // WIN01: Focused process is in app_compat.non_inline_apps -> disable host inline composition
inline constexpr uint32_t kRespFlagSmartPunctNum = 1u << 15;    // BUG-WIN-DIG: Pass half-width '.' / ':' straight through after idle digits
inline constexpr uint32_t kRespFlagMixedUpperStart = 1u << 16;  // BUG-MIX-01: Builtin engine accepts idle Shift+A..Z for mixed CN+EN / tech tokens
inline constexpr uint32_t kRespFlagRadicalMode = 1u << 17;      // R2-01: Active Radical overlay mode (allows non-plain-Shift toggle_radical to toggle off)
inline constexpr uint32_t kRespFlagExtraDictReloadFailed = 1u << 18; // R5-08: E2EE commit succeeded on disk, but extra-dict hot reload failed

struct KeyPayload {
    int32_t keycode; // X11/IBus keycode
    int32_t mask;    // Shift=1<<0, Lock=1<<1, Ctrl=1<<2, Alt=1<<3, Release=1<<30
};

struct KeyWithCaretPayload {
    int32_t keycode;
    int32_t mask;
    int32_t left;
    int32_t top;
    int32_t right;
    int32_t bottom;
};
static_assert(sizeof(KeyWithCaretPayload) == 24, "KeyWithCaretPayload ABI must be 24 bytes");

struct PointPayload {
    int32_t x;
    int32_t y;
};
static_assert(sizeof(PointPayload) == 8, "PointPayload ABI must be 8 bytes");

struct RectPayload {
    int32_t left;
    int32_t top;
    int32_t right;
    int32_t bottom;
};

struct SelectCandidatePayload {
    int32_t index;
    uint32_t expected_revision;
};

struct DrainCommitPayload {
    uint64_t ack_commit_seq;
};

struct RequestHeader {
    uint32_t version = kProtocolVersion;
    uint32_t type = 0;
    uint32_t session_id = 0;
    uint32_t context_epoch = 0;
    uint32_t seq = 0;
    uint32_t ui_policy = 0;
    uint32_t flags = 0;
    uint32_t payload_bytes = 0;
};
static_assert(sizeof(RequestHeader) == 32, "RequestHeader wire size must be 32 bytes");

struct ResponseHeader {
    uint32_t version = kProtocolVersion;
    uint32_t handled = 0;        // 1 if IME ate key
    uint32_t is_composing = 0;   // 1 if composition active
    uint32_t state_flags = 0;    // kRespFlag*
    uint32_t state_revision = 0; // monotonic state version
    uint32_t commit_bytes = 0;   // UTF-8 commit string following header
    uint32_t preedit_bytes = 0;  // UTF-8 preedit string following commit
    uint32_t snapshot_bytes = 0; // Optional UTF-8 JSON snapshot following preedit
};
static_assert(sizeof(ResponseHeader) == 32, "ResponseHeader wire size must be 32 bytes");

} // namespace xingyu::ipc
