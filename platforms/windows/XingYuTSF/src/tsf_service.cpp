#include "tsf_service.h"
#include <imm.h>
#include <inputscope.h>
#include <algorithm>
#include <cstdio>
#include <cstring>
#include <memory>
#include <new>
#include <vector>

namespace xingyu::tsf {

namespace {

constexpr DWORD kPipeTimeoutMs = 2500;
constexpr DWORD kPipePollTimeoutMs = 800;
constexpr ULONGLONG kPipeBackoffMs = 40;
constexpr ULONGLONG kPipeLaunchBackoffMs = 350;
constexpr uint32_t kMaxIpcStringBytes = xingyu::ipc::kMaxIpcPayloadBytes;
constexpr UINT_PTR kAiPollTimerId = 301;
constexpr UINT_PTR kOpenSettingsRetryTimerId = 302;
constexpr UINT_PTR kCommitRetryTimerId = 303;
constexpr UINT_PTR kHostDrawVerifyTimerId = 304;
constexpr UINT kWmHostDrawCompRefresh = WM_APP + 11;
constexpr UINT kWmPromoteHostDraw = WM_APP + 12;
constexpr UINT kHostDrawVerifyDelayMs = 65;
constexpr ULONGLONG kMaxShiftTapMs = 450;
constexpr int64_t kSensHandoffWindowUs = 250000; // 250ms intra-keystroke QPC window prevents double TF_ES_SYNC under frame lag

// Unique per-module WNDCLASS name prevents WndProc/class collisions if two Core DLLs briefly coexist during hot-swap
const wchar_t* GetPollWndClassName() {
    struct ClassNameBuf { wchar_t buf[64]{}; };
    static const ClassNameBuf s_cls = []() {
        ClassNameBuf b{};
        wsprintfW(b.buf, L"XingYuTsfAiPollV2_%p", static_cast<void*>(g_hinst));
        return b;
    }();
    return s_cls.buf;
}

// Clean inline preedit for the host App input box (keeps Candidate Window showing full preedit):
// - Skips virtual /ac accent picker & empty Name Mode prompts
// - Strips leading Name Mode tag ("〔人名〕 ") while keeping typed letters
// - Strips expanded full-pinyin brackets ("  [...]" / "   [...]") & trailing prompts ("〔...〕")
std::wstring ExtractInlinePreeditForEditor(const std::wstring& preedit) {
    if (preedit.empty() || preedit == L"/ac") return {};
    if (preedit.rfind(L"变音字母", 0) == 0 || preedit.rfind(L"〔人名模式〕", 0) == 0) return {};
    std::wstring s = preedit;
    if (s.rfind(L"〔人名〕 ", 0) == 0) {
        s.erase(0, 5);
    } else if (s.rfind(L"〔人名〕", 0) == 0) {
        s.erase(0, 4);
    }
    auto bpos = s.find(L"  [");
    if (bpos != std::wstring::npos) {
        s.resize(bpos);
    }
    auto ppos = s.find(L'〔');
    if (ppos != std::wstring::npos) {
        s.resize(ppos);
    }
    while (!s.empty() && s.back() == L' ') {
        s.pop_back();
    }
    while (!s.empty() && s.front() == L' ') {
        s.erase(s.begin());
    }
    return s;
}

int64_t NowMicros() {
    static const LARGE_INTEGER freq = []() {
        LARGE_INTEGER f{};
        QueryPerformanceFrequency(&f);
        return f;
    }();
    LARGE_INTEGER now{};
    QueryPerformanceCounter(&now);
    if (freq.QuadPart <= 0) {
        return static_cast<int64_t>(GetTickCount64()) * 1000LL;
    }
    return (now.QuadPart / freq.QuadPart) * 1000000LL +
           ((now.QuadPart % freq.QuadPart) * 1000000LL) / freq.QuadPart;
}

struct LaunchServerTask {
    HMODULE pinned_mod = nullptr;
    std::wstring dll_path;
};

bool IsInstallLockActive(const std::wstring& app_dir) {
    std::wstring lock_path = app_dir + L"\\.xingyu_install.lock";
    HANDLE hf = CreateFileW(lock_path.c_str(), GENERIC_READ,
                            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                            nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (hf == INVALID_HANDLE_VALUE) {
        return false;
    }
    LARGE_INTEGER fsize{};
    bool got_size = (GetFileSizeEx(hf, &fsize) != FALSE);
    char buf[256] = {};
    DWORD rd = 0;
    bool full_read_ok = got_size && fsize.QuadPart > 0 && fsize.QuadPart <= static_cast<LONGLONG>(sizeof(buf) - 1) &&
        (ReadFile(hf, buf, static_cast<DWORD>(fsize.QuadPart), &rd, nullptr) != FALSE) &&
        (rd == static_cast<DWORD>(fsize.QuadPart));
    FILETIME ft_write{};
    bool got_time = (GetFileTime(hf, nullptr, nullptr, &ft_write) != FALSE);
    CloseHandle(hf);

    // WIN01-B / WIN01-C: Prefer exact installer process-liveness verification (pid + creation time) so long
    // installs or error dialogs NEVER expire the lock while Setup is alive, yet crashed installs clear immediately!
    // Strictly validate numeric format, bounds, overflow, and exact field delimiters; distinguish confirmed exit
    // from query failure or access denied (falling through to bounded 5-minute TTL whenever unverifiable!).
    auto parse_strict_u32 = [](const std::string& s, size_t start, uint32_t& out, size_t& end_pos) -> bool {
        if (start >= s.size()) return false;
        uint64_t val = 0;
        size_t i = start;
        while (i < s.size()) {
            unsigned char ch = static_cast<unsigned char>(s[i]);
            if (ch < '0' || ch > '9') break;
            val = val * 10ULL + static_cast<uint64_t>(ch - '0');
            if (val > 0xFFFFFFFFULL) return false;
            ++i;
        }
        if (i == start) return false;
        out = static_cast<uint32_t>(val);
        end_pos = i;
        return true;
    };
    auto is_field_delim = [](const std::string& s, size_t pos) -> bool {
        return pos == s.size() || s[pos] == ';' || s[pos] == '\r' || s[pos] == '\n';
    };

    if (full_read_ok && rd > 0) {
        std::string payload(buf, rd);
        auto ppos = payload.find("pid=");
        if (ppos != std::string::npos && (ppos == 0 || payload[ppos - 1] == ';' || payload[ppos - 1] == '\n')) {
            uint32_t parsed_pid = 0;
            size_t pid_end = 0;
            if (parse_strict_u32(payload, ppos + 4, parsed_pid, pid_end) &&
                parsed_pid > 0 && is_field_delim(payload, pid_end)) {
                HANDLE hp = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, static_cast<DWORD>(parsed_pid));
                if (hp) {
                    DWORD ec = 0;
                    bool got_ec = (GetExitCodeProcess(hp, &ec) != FALSE);
                    if (got_ec && ec != STILL_ACTIVE) {
                        // Confirmed exited!
                        CloseHandle(hp);
                        return false;
                    }
                    bool ct_verified = false;
                    bool ct_match = false;
                    if (got_ec && ec == STILL_ACTIVE) {
                        auto cpos = payload.find("ct=");
                        if (cpos != std::string::npos && (cpos == 0 || payload[cpos - 1] == ';' || payload[cpos - 1] == '\n')) {
                            uint32_t hi = 0, lo = 0;
                            size_t hi_end = 0, lo_end = 0;
                            if (parse_strict_u32(payload, cpos + 3, hi, hi_end) &&
                                hi_end < payload.size() && payload[hi_end] == ':' &&
                                parse_strict_u32(payload, hi_end + 1, lo, lo_end) &&
                                is_field_delim(payload, lo_end)) {
                                FILETIME ct{}, ex{}, kr{}, us{};
                                if (GetProcessTimes(hp, &ct, &ex, &kr, &us)) {
                                    ct_verified = true;
                                    ct_match = (ct.dwHighDateTime == hi && ct.dwLowDateTime == lo);
                                }
                            }
                        }
                    }
                    CloseHandle(hp);
                    if (ct_verified) return ct_match;
                    // Query failed or ct missing/malformed -> fall through to bounded 5-minute TTL below!
                } else {
                    DWORD err = GetLastError();
                    if (err == ERROR_INVALID_PARAMETER) {
                        // Installer PID no longer exists.
                        return false;
                    }
                    // ERROR_ACCESS_DENIED or other error: cannot verify ct against PID reuse -> fall through to 5m TTL!
                }
            }
        }
    }

    // Fallback safety net if lock file had no/oversized/unverifiable PID payload:
    // valid ONLY for [now - 5m, now] (rejects ANY future timestamp so TTL can NEVER exceed 300s!).
    if (!got_time) return false;
    FILETIME now_ft{};
    GetSystemTimeAsFileTime(&now_ft);
    ULARGE_INTEGER now_u{}, mod_u{};
    now_u.LowPart = now_ft.dwLowDateTime;
    now_u.HighPart = now_ft.dwHighDateTime;
    mod_u.LowPart = ft_write.dwLowDateTime;
    mod_u.HighPart = ft_write.dwHighDateTime;
    if (mod_u.QuadPart > now_u.QuadPart) {
        return false;
    }
    if ((now_u.QuadPart - mod_u.QuadPart) > 300ULL * 10000000ULL) {
        return false;
    }
    return true;
}

DWORD WINAPI LaunchServerThreadProc(LPVOID param) {
    std::unique_ptr<LaunchServerTask> task(static_cast<LaunchServerTask*>(param));
    HMODULE mod = task ? task->pinned_mod : nullptr;
    if (task) {
        std::wstring dir = std::move(task->dll_path);
        auto slash = dir.find_last_of(L"\\/");
        if (slash != std::wstring::npos) {
            dir.resize(slash);
            std::wstring app_dir = dir;
            std::wstring exe = dir + L"\\XingYuServer.exe";
            if (GetFileAttributesW(exe.c_str()) == INVALID_FILE_ATTRIBUTES) {
                auto parent_slash = dir.find_last_of(L"\\/");
                if (parent_slash != std::wstring::npos) {
                    app_dir = dir.substr(0, parent_slash);
                    exe = app_dir + L"\\XingYuServer.exe";
                }
            }
            // WIN01 / WIN03: NEVER auto-spawn XingYuServer.exe while installer or rollback holds .xingyu_install.lock!
            if (!IsInstallLockActive(dir) && !IsInstallLockActive(app_dir) &&
                GetFileAttributesW(exe.c_str()) != INVALID_FILE_ATTRIBUTES) {
                STARTUPINFOW si{ sizeof(si) };
                PROCESS_INFORMATION pi{};
                if (CreateProcessW(exe.c_str(), nullptr, nullptr, nullptr, FALSE,
                                   DETACHED_PROCESS | CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi)) {
                    CloseHandle(pi.hThread);
                    CloseHandle(pi.hProcess);
                }
            }
        }
        task.reset();
    }
    --g_dll_ref_count;
    if (mod) {
        FreeLibraryAndExitThread(mod, 0);
    }
    return 0;
}
const UINT g_wm_drain_commit = RegisterWindowMessageW(L"XingYuIME_DrainPendingCommit_v1");
// Official Windows SDK GUID_PROP_INPUTSCOPE (InputScope.h)
constexpr GUID kGuidPropInputScope = {
    0x1713dd5a, 0x68e7, 0x4a5b, { 0x9a, 0xf6, 0x59, 0x2a, 0x59, 0x5c, 0x77, 0x8d }
};

std::atomic<uint32_t> g_session_seed{ 1 };
thread_local HHOOK g_tls_mouse_hook = nullptr;
thread_local bool g_tls_mouse_activity = false;

LRESULT CALLBACK ModTapMouseHookProc(int nCode, WPARAM wParam, LPARAM lParam) {
    if (nCode >= 0) {
        switch (wParam) {
        case WM_LBUTTONDOWN:
        case WM_RBUTTONDOWN:
        case WM_MBUTTONDOWN:
        case WM_XBUTTONDOWN:
        case WM_NCLBUTTONDOWN:
        case WM_NCRBUTTONDOWN:
        case WM_NCMBUTTONDOWN:
        case WM_NCXBUTTONDOWN:
        case WM_MOUSEWHEEL:
        case WM_MOUSEHWHEEL:
            g_tls_mouse_activity = true;
            break;
        default:
            break;
        }
    }
    return CallNextHookEx(g_tls_mouse_hook, nCode, wParam, lParam);
}

std::wstring Utf8ToWide(const std::string& s) {
    if (s.empty()) return {};
    int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
    if (n <= 0) return {};
    std::wstring w(n, L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), w.data(), n);
    return w;
}

std::string WideToUtf8(const std::wstring& s) {
    if (s.empty()) return {};
    int n = WideCharToMultiByte(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0, nullptr, nullptr);
    if (n <= 0) return {};
    std::string out(n, '\0');
    WideCharToMultiByte(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), n, nullptr, nullptr);
    return out;
}

std::string DetectCurrentProcessBasenameUtf8() {
    wchar_t path[1024]{};
    DWORD len = GetModuleFileNameW(nullptr, path, static_cast<DWORD>(std::size(path)));
    if (len == 0 || len >= std::size(path)) return {};
    std::wstring full(path, len);
    auto pos = full.find_last_of(L"\\/");
    std::wstring base = (pos == std::wstring::npos) ? full : full.substr(pos + 1);
    return WideToUtf8(base);
}

UINT NormalizeShiftVk(UINT vk, LPARAM lParam) {
    if (vk == VK_LSHIFT || vk == VK_RSHIFT) return vk;
    if (vk == VK_SHIFT) {
        UINT scan = static_cast<UINT>((lParam >> 16) & 0xFF);
        UINT mapped = MapVirtualKeyW(scan, MAPVK_VSC_TO_VK_EX);
        return (mapped == VK_RSHIFT) ? VK_RSHIFT : VK_LSHIFT;
    }
    return 0;
}

UINT NormalizeCtrlVk(UINT vk, LPARAM lParam) {
    if (vk == VK_LCONTROL || vk == VK_RCONTROL) return vk;
    if (vk == VK_CONTROL) {
        bool extended = (lParam & (1LL << 24)) != 0;
        return extended ? VK_RCONTROL : VK_LCONTROL;
    }
    return 0;
}

bool IsAnyMouseButtonDown() {
    return (GetAsyncKeyState(VK_LBUTTON) & 0x8000) != 0 ||
           (GetAsyncKeyState(VK_RBUTTON) & 0x8000) != 0 ||
           (GetAsyncKeyState(VK_MBUTTON) & 0x8000) != 0 ||
           (GetAsyncKeyState(VK_XBUTTON1) & 0x8000) != 0 ||
           (GetAsyncKeyState(VK_XBUTTON2) & 0x8000) != 0;
}

// Accurate foreground thread detection covering standard Win32, Chromium/Electron, UWP CoreWindow
// inside ApplicationFrameWindow, hosted WebView2, multi-thread child focus, and AppContainer sandboxes.
bool IsCurrentThreadForeground(bool allow_same_process_key_event) {
    DWORD cur_tid = GetCurrentThreadId();
    GUITHREADINFO gti{ sizeof(gti) };
    if (GetGUIThreadInfo(0, &gti)) {
        if (gti.hwndFocus) {
            DWORD focus_tid = GetWindowThreadProcessId(gti.hwndFocus, nullptr);
            if (focus_tid == cur_tid) return true;
            // W01E: When an explicit foreground hwndFocus thread exists, NEVER allow a non-focused
            // thread in the same process (e.g. parent thread owning hwndActive) to steal FocusIn!
            if (!allow_same_process_key_event && focus_tid != 0) {
                return false;
            }
        }
        if (!gti.hwndFocus && gti.hwndActive &&
            GetWindowThreadProcessId(gti.hwndActive, nullptr) == cur_tid) {
            return true;
        }
    }
    HWND fg = GetForegroundWindow();
    if (fg) {
        DWORD fg_pid = 0;
        DWORD fg_tid = GetWindowThreadProcessId(fg, &fg_pid);
        if (fg_tid != 0 && fg_tid == cur_tid) return true;
        // For live keyboard/user actions inside a multi-thread foreground process (e.g. DX games/Qt/child thread),
        // confirm the foreground window belongs to our own PID. Never use this weaker check for background FocusIn!
        if (allow_same_process_key_event && fg_pid != 0 && fg_pid == GetCurrentProcessId()) {
            return true;
        }
    }
    // FG01: Hosted UWP CoreWindow / WebView2 / AppContainer fallback:
    // check calling thread's own GUI focus and verify host relationship when fg is visible to this sandbox.
    GUITHREADINFO self_gti{ sizeof(self_gti) };
    if (GetGUIThreadInfo(cur_tid, &self_gti) && self_gti.hwndFocus != nullptr) {
        if (!fg) return true; // Strict AppContainer where GetForegroundWindow() returns NULL
        if (self_gti.hwndFocus == fg || IsChild(fg, self_gti.hwndFocus) ||
            GetAncestor(self_gti.hwndFocus, GA_ROOTOWNER) == fg) {
            return true;
        }
    }
    return false;
}

int32_t VkToX11Keycode(UINT vk, LPARAM lParam, const BYTE key_state[256], int32_t& out_mask, bool is_up) {
    out_mask = 0;
    if ((key_state[VK_LWIN] & 0x80) || (key_state[VK_RWIN] & 0x80) || vk == VK_LWIN || vk == VK_RWIN) {
        return 0;
    }
    if (key_state[VK_SHIFT] & 0x80) out_mask |= (1 << 0);
    if (key_state[VK_CAPITAL] & 0x01) out_mask |= (1 << 1);
    if (key_state[VK_CONTROL] & 0x80) out_mask |= (1 << 2);
    if (key_state[VK_MENU] & 0x80) out_mask |= (1 << 3);
    if (is_up) out_mask |= (1 << 30);

    UINT scan = static_cast<UINT>((lParam >> 16) & 0xFF);
    bool extended = (lParam & (1LL << 24)) != 0;

    if (vk == VK_SHIFT) {
        UINT mapped = MapVirtualKeyW(scan, MAPVK_VSC_TO_VK_EX);
        return (mapped == VK_RSHIFT) ? 0xFFE2 : 0xFFE1;
    }
    if (vk == VK_CONTROL) return extended ? 0xFFE4 : 0xFFE3;
    if (vk == VK_MENU) return extended ? 0xFFEA : 0xFFE9;

    switch (vk) {
    case VK_BACK: return 0xFF08;
    case VK_TAB: return 0xFF09;
    case VK_RETURN: return 0xFF0D;
    case VK_ESCAPE: return 0xFF1B;
    case VK_SPACE: return 0x20;
    case VK_PRIOR: return 0xFF55;
    case VK_NEXT: return 0xFF56;
    case VK_END: return 0xFF57;
    case VK_HOME: return 0xFF50;
    case VK_LEFT: return 0xFF51;
    case VK_UP: return 0xFF52;
    case VK_RIGHT: return 0xFF53;
    case VK_DOWN: return 0xFF54;
    case VK_DELETE: return 0xFFFF;
    case VK_LSHIFT: return 0xFFE1;
    case VK_RSHIFT: return 0xFFE2;
    case VK_LCONTROL: return 0xFFE3;
    case VK_RCONTROL: return 0xFFE4;
    case VK_LMENU: return 0xFFE9;
    case VK_RMENU: return 0xFFEA;
    default: break;
    }

    if (vk >= VK_F1 && vk <= VK_F12) {
        return 0xFFBE + static_cast<int32_t>(vk - VK_F1);
    }

    // NUMPAD01: Map active Numpad digits (when NumLock ON) and Numpad operators to canonical X11 keypad
    // keysyms BEFORE ToUnicodeEx so they enter active composition without colliding with top-row 1..9!
    bool has_ctrl_or_alt_early = (out_mask & ((1 << 2) | (1 << 3))) != 0;
    bool shift_early = (out_mask & (1 << 0)) != 0;
    if (!has_ctrl_or_alt_early && !shift_early) {
        if ((key_state[VK_NUMLOCK] & 0x01) != 0) {
            if (vk >= VK_NUMPAD0 && vk <= VK_NUMPAD9) {
                return 0xFFB0 + static_cast<int32_t>(vk - VK_NUMPAD0);
            }
            if (vk == VK_DECIMAL) {
                return 0xFFAE;
            }
        }
        switch (vk) {
        case VK_MULTIPLY: return 0xFFAA;
        case VK_ADD: return 0xFFAB;
        case VK_SUBTRACT: return 0xFFAD;
        case VK_DIVIDE: return 0xFFAF;
        default: break;
        }
    }

    BYTE clean_state[256];
    std::memcpy(clean_state, key_state, 256);
    clean_state[VK_CONTROL] = 0;
    clean_state[VK_LCONTROL] = 0;
    clean_state[VK_RCONTROL] = 0;
    clean_state[VK_MENU] = 0;
    clean_state[VK_LMENU] = 0;
    clean_state[VK_RMENU] = 0;

    WCHAR buf[4]{};
    HKL hkl = GetKeyboardLayout(0);
    // Flag 0x4 preserves host thread dead-key keyboard buffer state
    int rc = ToUnicodeEx(vk, scan, clean_state, buf, 4, 0x4, hkl);
    bool has_ctrl_or_alt = (out_mask & ((1 << 2) | (1 << 3))) != 0;
    // R2-07: On non-Latin layouts (Russian/Greek/Hebrew), fall through to physical VK ASCII fallback for Ctrl/Alt hotkeys
    if (rc == 1 && (!has_ctrl_or_alt || (buf[0] >= 0x20 && buf[0] <= 0x7E))) {
        return static_cast<int32_t>(buf[0]);
    }
    // Fallback for Ctrl/Alt shortcuts on dead-key or non-Latin layouts so custom hotkeys still resolve reliably
    if (has_ctrl_or_alt) {
        if (vk >= 'A' && vk <= 'Z') {
            bool sh = (out_mask & (1 << 0)) != 0;
            return static_cast<int32_t>(sh ? vk : (vk - 'A' + 'a'));
        }
        if (vk >= '0' && vk <= '9') return static_cast<int32_t>(vk);
        switch (vk) {
        case VK_OEM_1: return ';'; case VK_OEM_2: return '/'; case VK_OEM_3: return '`';
        case VK_OEM_4: return '['; case VK_OEM_5: return '\\'; case VK_OEM_6: return ']';
        case VK_OEM_7: return '\''; case VK_OEM_COMMA: return ','; case VK_OEM_PERIOD: return '.';
        case VK_OEM_MINUS: return '-'; case VK_OEM_PLUS: return '=';
        default: break;
        }
    }
    return 0;
}

bool IsActiveNumpadInputVk(UINT vk, const BYTE ks[256]) {
    if ((ks[VK_CONTROL] & 0x80) != 0 || (ks[VK_MENU] & 0x80) != 0 || (ks[VK_SHIFT] & 0x80) != 0) {
        return false;
    }
    if (vk == VK_ADD || vk == VK_SUBTRACT || vk == VK_MULTIPLY || vk == VK_DIVIDE) {
        return true;
    }
    if ((vk >= VK_NUMPAD0 && vk <= VK_NUMPAD9) || vk == VK_DECIMAL) {
        return (ks[VK_NUMLOCK] & 0x01) != 0;
    }
    return false;
}

bool IsChinesePunctVk(UINT vk, bool shift) {
    if (!shift) {
        return vk == VK_OEM_COMMA || vk == VK_OEM_PERIOD || vk == VK_OEM_1 ||
               vk == VK_OEM_2 || vk == VK_OEM_4 || vk == VK_OEM_6 ||
               vk == VK_OEM_7 || vk == VK_OEM_5;
    }
    return vk == '1' || vk == '4' || vk == '6' || vk == '9' || vk == '0' ||
           vk == VK_OEM_1 || vk == VK_OEM_2 || vk == VK_OEM_7 ||
           vk == VK_OEM_COMMA || vk == VK_OEM_PERIOD || vk == VK_OEM_MINUS;
}

enum class ScopeQueryResult {
    NonSensitive,
    Sensitive,
    Failed,
};

class CheckInputScopeEditSession final : public ITfEditSession {
public:
    explicit CheckInputScopeEditSession(ITfContext* ctx)
        : ctx_(ctx) {
        ++g_dll_ref_count;
        if (ctx_) ctx_->AddRef();
    }
    ~CheckInputScopeEditSession() {
        if (ctx_) ctx_->Release();
    }
    ScopeQueryResult Result() const { return res_; }
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_ITfEditSession)) {
            *ppv = static_cast<ITfEditSession*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++ref_; }
    STDMETHODIMP_(ULONG) Release() override {
        ULONG r = --ref_;
        if (r == 0) {
            delete this;
            --g_dll_ref_count;
        }
        return r;
    }
    STDMETHODIMP DoEditSession(TfEditCookie ec) override {
        if (!ctx_) { res_ = ScopeQueryResult::Failed; return S_OK; }
        TF_SELECTION sel{};
        ULONG fetched = 0;
        HRESULT hr_sel = ctx_->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &sel, &fetched);
        if (FAILED(hr_sel) || fetched != 1 || !sel.range) {
            res_ = ScopeQueryResult::Failed;
            return S_OK;
        }
        ITfReadOnlyProperty* prop = nullptr;
        HRESULT hr_prop = ctx_->GetAppProperty(kGuidPropInputScope, &prop);
        // W06: Missing or unsupported InputScope -> Failed (maps to ContextSensitivity::Unverified, blocking Tab AI!)
        if (FAILED(hr_prop) || hr_prop == S_FALSE || !prop) {
            res_ = ScopeQueryResult::Failed;
            sel.range->Release();
            return S_OK;
        }
        VARIANT var{};
        VariantInit(&var);
        HRESULT hr_val = prop->GetValue(ec, sel.range, &var);
        // W06: S_FALSE (non-uniform/mixed values across range) or VT_EMPTY (unset scope) -> Unverified
        if (hr_val == S_OK && var.vt == VT_UNKNOWN && var.punkVal) {
            ITfInputScope* scope = nullptr;
            if (SUCCEEDED(var.punkVal->QueryInterface(IID_ITfInputScope, reinterpret_cast<void**>(&scope))) && scope) {
                InputScope* scopes = nullptr;
                UINT count = 0;
                if (SUCCEEDED(scope->GetInputScopes(&scopes, &count)) && count > 0) {
                    bool is_sens = false;
                    for (UINT i = 0; i < count; ++i) {
                        InputScope sc = scopes[i];
                        // W06: Use real official Windows SDK PIN & password InputScope enum constants!
                        if (sc == IS_PASSWORD || sc == IS_PRIVATE || sc == IS_NUMERIC_PASSWORD ||
                            sc == IS_NUMERIC_PIN || sc == IS_ALPHANUMERIC_PIN || sc == IS_ALPHANUMERIC_PIN_SET) {
                            is_sens = true;
                            break;
                        }
                    }
                    if (scopes) CoTaskMemFree(scopes);
                    res_ = is_sens ? ScopeQueryResult::Sensitive : ScopeQueryResult::NonSensitive;
                } else {
                    if (scopes) CoTaskMemFree(scopes);
                    res_ = ScopeQueryResult::Failed;
                }
                scope->Release();
            } else {
                res_ = ScopeQueryResult::Failed;
            }
        } else {
            res_ = ScopeQueryResult::Failed;
        }
        VariantClear(&var);
        prop->Release();
        sel.range->Release();
        return S_OK;
    }

private:
    std::atomic<ULONG> ref_{ 1 };
    ITfContext* ctx_ = nullptr;
    ScopeQueryResult res_ = ScopeQueryResult::Failed;
};

// TSF03: Terminates a SPECIFIC AddRef'd ITfComposition regardless of subsequent epoch increments
// so async cleanup never abandons a zombie host composition.
class EndSpecificCompositionEditSession final : public ITfEditSession {
public:
    EndSpecificCompositionEditSession(
        XingYuTextService* svc, ITfContext* ctx, ITfComposition* target_comp,
        uint32_t expected_epoch, std::wstring text, bool skip_set_text = false,
        std::shared_ptr<bool> out_executed = nullptr, bool is_async = false, uint64_t async_id = 0,
        bool resume_pump_on_end = false, std::shared_ptr<bool> out_comp_ended = nullptr)
        : svc_(svc), ctx_(ctx), target_comp_(target_comp), expected_epoch_(expected_epoch),
          text_(std::move(text)), skip_set_text_(skip_set_text),
          out_executed_(std::move(out_executed)), out_comp_ended_(std::move(out_comp_ended)),
          is_async_(is_async), async_id_(async_id),
          resume_pump_on_end_(resume_pump_on_end) {
        ++g_dll_ref_count;
        if (svc_) svc_->AddRef();
        if (ctx_) ctx_->AddRef();
        if (target_comp_) target_comp_->AddRef();
    }
    ~EndSpecificCompositionEditSession() {
        // W07/W08-A/R2-03: If TSF destroyed/dropped the async session without invoking DoEditSession,
        // re-enqueue the pending commit cleanly on matching (active_ctx_, doc_epoch_) and unblock FIFO pump!
        if (resume_pump_on_end_ && async_id_ != 0 && !completed_ && svc_) {
            svc_->OnAsyncPendingEndAbandoned(target_comp_, async_id_);
        } else if (is_async_ && async_id_ != 0 && !completed_ && svc_) {
            svc_->OnAsyncCommitAbandoned(ctx_, expected_epoch_, async_id_, text_, target_comp_, ctx_);
        }
        if (target_comp_) target_comp_->Release();
        if (ctx_) ctx_->Release();
        if (svc_) svc_->Release();
    }
    void MarkCancelled() { completed_ = true; }
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_ITfEditSession)) {
            *ppv = static_cast<ITfEditSession*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++ref_; }
    STDMETHODIMP_(ULONG) Release() override {
        ULONG r = --ref_;
        if (r == 0) {
            delete this;
            --g_dll_ref_count;
        }
        return r;
    }
    STDMETHODIMP DoEditSession(TfEditCookie ec) override {
        if (!svc_ || !ctx_ || !target_comp_) return E_INVALIDARG;
        // W07 + WIN05: Dedicated path for pending-end cleanup (`skip_set_text_ == true`).
        // Always terminate the session's AddRef'd `target_comp_` even if Deactivate cleared pending_end_comp_!
        if (skip_set_text_) {
            bool was_tracked = svc_->IsPendingEndComposition(target_comp_);
            HRESULT hr_end = target_comp_->EndComposition(ec);
            if (SUCCEEDED(hr_end)) {
                svc_->ClearCompositionRef(target_comp_);
                svc_->ClearPendingEndComposition(target_comp_);
            }
            if (resume_pump_on_end_) {
                completed_ = true;
                svc_->OnAsyncPendingEndCompleted(target_comp_, async_id_, SUCCEEDED(hr_end) || !was_tracked);
            }
            return hr_end;
        }

        // W08-B: On stale async commit, ONLY call EndComposition after verifying GetRange & SetText(L"")
        // succeeded so uncommitted raw pinyin is never left behind as permanent body text!
        bool stale_async = is_async_ && !svc_->IsEpochCurrent(expected_epoch_);
        HRESULT hr_text = S_OK;
        bool stale_cleared = true;
        bool failed_raw_cleared = false;
        if (stale_async) {
            stale_cleared = false;
            ITfRange* range = nullptr;
            if (SUCCEEDED(target_comp_->GetRange(&range)) && range) {
                hr_text = range->SetText(ec, 0, L"", 0);
                stale_cleared = SUCCEEDED(hr_text);
                range->Release();
            } else {
                hr_text = E_FAIL;
            }
        } else {
            ITfRange* range = nullptr;
            if (SUCCEEDED(target_comp_->GetRange(&range)) && range) {
                hr_text = range->SetText(ec, 0, text_.c_str(), static_cast<LONG>(text_.size()));
                if (SUCCEEDED(hr_text)) {
                    range->Collapse(ec, TF_ANCHOR_END);
                    TF_SELECTION sel{};
                    sel.range = range;
                    sel.style.ase = TF_AE_NONE;
                    sel.style.fInterimChar = FALSE;
                    ctx_->SetSelection(ec, 1, &sel);
                } else if (!text_.empty()) {
                    // P1-02 + R3-01: Clear raw preedit on failed commit SetText; ONLY end composition if clearing succeeded!
                    failed_raw_cleared = SUCCEEDED(range->SetText(ec, 0, L"", 0));
                }
                range->Release();
            } else {
                hr_text = E_FAIL;
            }
        }
        HRESULT hr_end = E_FAIL;
        // X05: On cancel (`text_.empty()`), only end composition when `SetText(L"")` actually succeeded
        // so failed clearing never cements raw pinyin into the host document!
        bool can_end_comp = stale_async ? stale_cleared : (SUCCEEDED(hr_text) || failed_raw_cleared);
        if (can_end_comp) {
            hr_end = target_comp_->EndComposition(ec);
        }
        bool ok = !stale_async && SUCCEEDED(hr_text);
        ITfComposition* retry_comp = nullptr;
        ITfContext* retry_comp_ctx = nullptr;
        bool was_tracked_pending = svc_->IsPendingEndComposition(target_comp_);
        if (SUCCEEDED(hr_end)) {
            if (out_comp_ended_) *out_comp_ended_ = true;
            svc_->ClearCompositionRef(target_comp_);
            svc_->ClearPendingEndComposition(target_comp_);
        } else {
            svc_->ClearCompositionRef(target_comp_);
            // WIN02 + X05: Distinguish pure-end cleanup (SetText already succeeded) from needs-clear cleanup
            // (SetText(L"") failed on cancel -> retry MUST clear raw text before calling EndComposition!).
            if (ok || stale_async || text_.empty()) {
                bool needs_clear = (stale_async && !stale_cleared) || (text_.empty() && FAILED(hr_text));
                svc_->SetPendingEndComposition(target_comp_, ctx_, needs_clear);
            } else {
                retry_comp = target_comp_;
                retry_comp_ctx = ctx_;
            }
        }
        if (out_executed_) *out_executed_ = ok;
        if (resume_pump_on_end_) {
            completed_ = true;
            svc_->OnAsyncPendingEndCompleted(target_comp_, async_id_, SUCCEEDED(hr_end) || !was_tracked_pending);
        } else if (is_async_ && !text_.empty()) {
            completed_ = true;
            svc_->OnAsyncCommitCompleted(ctx_, expected_epoch_, async_id_, ok, text_, retry_comp, retry_comp_ctx);
        }
        return FAILED(hr_text) ? hr_text : hr_end;
    }

private:
    std::atomic<ULONG> ref_{ 1 };
    XingYuTextService* svc_ = nullptr;
    ITfContext* ctx_ = nullptr;
    ITfComposition* target_comp_ = nullptr;
    uint32_t expected_epoch_ = 0;
    std::wstring text_;
    bool skip_set_text_ = false;
    std::shared_ptr<bool> out_executed_;
    std::shared_ptr<bool> out_comp_ended_;
    bool is_async_ = false;
    uint64_t async_id_ = 0;
    bool resume_pump_on_end_ = false;
    bool completed_ = false;
};

// Atomic TSF commit session: wraps text insertion in StartComposition -> SetText -> EndComposition
// so Chromium / Electron / WebView2 / Win11 Notepad / React ALWAYS commit text cleanly without dropping!
// W08: Bound strictly to (ctx, expected_epoch) with explicit out_executed tracking & serialized FIFO pumping.
class DirectCommitEditSession final : public ITfEditSession {
public:
    DirectCommitEditSession(
        XingYuTextService* svc, ITfContext* ctx, uint32_t expected_epoch, std::wstring text,
        std::shared_ptr<bool> out_executed = nullptr, bool is_async = false, uint64_t async_id = 0)
        : svc_(svc), ctx_(ctx), expected_epoch_(expected_epoch), text_(std::move(text)),
          out_executed_(std::move(out_executed)), is_async_(is_async), async_id_(async_id) {
        ++g_dll_ref_count;
        if (svc_) svc_->AddRef();
        if (ctx_) ctx_->AddRef();
    }
    ~DirectCommitEditSession() {
        if (is_async_ && async_id_ != 0 && !completed_ && svc_) {
            svc_->OnAsyncCommitAbandoned(ctx_, expected_epoch_, async_id_, text_, nullptr, nullptr);
        }
        if (ctx_) ctx_->Release();
        if (svc_) svc_->Release();
    }
    void MarkCancelled() { completed_ = true; }
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_ITfEditSession)) {
            *ppv = static_cast<ITfEditSession*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++ref_; }
    STDMETHODIMP_(ULONG) Release() override {
        ULONG r = --ref_;
        if (r == 0) {
            delete this;
            --g_dll_ref_count;
        }
        return r;
    }
    STDMETHODIMP DoEditSession(TfEditCookie ec) override {
        if (!svc_ || !ctx_ || text_.empty()) return S_OK;
        // W08: Reject stale async callback if context/epoch already changed (prevents box A leaking into box B!)
        if (is_async_ && !svc_->IsEpochCurrent(expected_epoch_)) {
            completed_ = true;
            svc_->OnAsyncCommitCompleted(ctx_, expected_epoch_, async_id_, false, L"");
            return S_OK;
        }
        bool text_inserted = false;
        ITfRange* target_range = nullptr;
        TF_SELECTION cur_sel{};
        ULONG fetched = 0;
        if (SUCCEEDED(ctx_->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &cur_sel, &fetched)) && fetched == 1 && cur_sel.range) {
            target_range = cur_sel.range; // owns ref
        }

        ITfInsertAtSelection* insert = nullptr;
        ctx_->QueryInterface(IID_ITfInsertAtSelection, reinterpret_cast<void**>(&insert));

        if (!target_range && insert) {
            insert->InsertTextAtSelection(ec, TF_IAS_QUERYONLY, L"", 0, &target_range);
        }

        ITfContextComposition* ctx_comp = nullptr;
        if (target_range && SUCCEEDED(ctx_->QueryInterface(IID_ITfContextComposition, reinterpret_cast<void**>(&ctx_comp))) && ctx_comp) {
            ITfComposition* temp_comp = nullptr;
            if (SUCCEEDED(ctx_comp->StartComposition(ec, target_range, static_cast<ITfCompositionSink*>(svc_), &temp_comp)) && temp_comp) {
                ITfRange* comp_range = nullptr;
                if (SUCCEEDED(temp_comp->GetRange(&comp_range)) && comp_range) {
                    if (SUCCEEDED(comp_range->SetText(ec, 0, text_.c_str(), static_cast<LONG>(text_.size())))) {
                        comp_range->Collapse(ec, TF_ANCHOR_END);
                        TF_SELECTION sel{};
                        sel.range = comp_range;
                        sel.style.ase = TF_AE_NONE;
                        sel.style.fInterimChar = FALSE;
                        ctx_->SetSelection(ec, 1, &sel);
                        text_inserted = true;
                    }
                    comp_range->Release();
                }
                HRESULT hr_end = temp_comp->EndComposition(ec);
                if (FAILED(hr_end) && text_inserted) {
                    // W07: Store unended committed composition in isolated pending_end_comp_ slot!
                    svc_->SetPendingEndComposition(temp_comp, ctx_);
                }
                temp_comp->Release();
            }
            ctx_comp->Release();
        }

        if (!text_inserted && insert) {
            ITfRange* range = nullptr;
            if (SUCCEEDED(insert->InsertTextAtSelection(ec, 0, text_.c_str(), static_cast<LONG>(text_.size()), &range)) && range) {
                range->Collapse(ec, TF_ANCHOR_END);
                TF_SELECTION sel{};
                sel.range = range;
                sel.style.ase = TF_AE_NONE;
                sel.style.fInterimChar = FALSE;
                ctx_->SetSelection(ec, 1, &sel);
                range->Release();
                text_inserted = true;
            }
        }

        if (!text_inserted && target_range) {
            if (SUCCEEDED(target_range->SetText(ec, 0, text_.c_str(), static_cast<LONG>(text_.size())))) {
                target_range->Collapse(ec, TF_ANCHOR_END);
                TF_SELECTION sel{};
                sel.range = target_range;
                sel.style.ase = TF_AE_NONE;
                sel.style.fInterimChar = FALSE;
                ctx_->SetSelection(ec, 1, &sel);
                text_inserted = true;
            }
        }

        if (target_range) target_range->Release();
        if (insert) insert->Release();
        if (out_executed_) *out_executed_ = text_inserted;
        if (is_async_) {
            completed_ = true;
            svc_->OnAsyncCommitCompleted(ctx_, expected_epoch_, async_id_, text_inserted, text_);
        }
        return text_inserted ? S_OK : E_FAIL;
    }

private:
    std::atomic<ULONG> ref_{ 1 };
    XingYuTextService* svc_ = nullptr;
    ITfContext* ctx_ = nullptr;
    uint32_t expected_epoch_ = 0;
    std::wstring text_;
    std::shared_ptr<bool> out_executed_;
    bool is_async_ = false;
    uint64_t async_id_ = 0;
    bool completed_ = false;
};

// TSF03B + W18: Guarded by epoch, comp_gen_, AND monotonic preedit_seq_ so older async preedits never overwrite newer sync ones!
class UpdateCompositionEditSession final : public ITfEditSession {
public:
    UpdateCompositionEditSession(
        XingYuTextService* svc, ITfContext* ctx, uint32_t expected_epoch,
        uint64_t expected_gen, uint64_t expected_seq, std::wstring text)
        : svc_(svc), ctx_(ctx), expected_epoch_(expected_epoch),
          expected_gen_(expected_gen), expected_seq_(expected_seq), text_(std::move(text)) {
        ++g_dll_ref_count;
        if (svc_) svc_->AddRef();
        if (ctx_) ctx_->AddRef();
    }
    void MarkAsync() { is_async_ = true; }
    ~UpdateCompositionEditSession() {
        if (ctx_) ctx_->Release();
        if (svc_) svc_->Release();
    }
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_ITfEditSession)) {
            *ppv = static_cast<ITfEditSession*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++ref_; }
    STDMETHODIMP_(ULONG) Release() override {
        ULONG r = --ref_;
        if (r == 0) {
            delete this;
            --g_dll_ref_count;
        }
        return r;
    }
    STDMETHODIMP DoEditSession(TfEditCookie ec) override {
        if (!svc_ || !ctx_ || !svc_->IsPreeditSeqCurrent(expected_epoch_, expected_gen_, expected_seq_)) return S_OK;
        if (svc_->ShouldSuppressInlinePreedit()) return S_OK;
        ITfComposition* comp = svc_->GetCompositionForContext(ctx_);
        bool started_new = false;
        if (!comp) {
            ITfInsertAtSelection* insert = nullptr;
            ITfContextComposition* ctx_comp = nullptr;
            if (SUCCEEDED(ctx_->QueryInterface(IID_ITfContextComposition, reinterpret_cast<void**>(&ctx_comp))) && ctx_comp) {
                ITfRange* range = nullptr;
                if (SUCCEEDED(ctx_->QueryInterface(IID_ITfInsertAtSelection, reinterpret_cast<void**>(&insert))) && insert) {
                    insert->InsertTextAtSelection(ec, TF_IAS_QUERYONLY, L"", 0, &range);
                }
                if (!range) {
                    TF_SELECTION sel{};
                    ULONG fetched = 0;
                    if (SUCCEEDED(ctx_->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &sel, &fetched)) && fetched > 0 && sel.range) {
                        range = sel.range;
                    }
                }
                if (range) {
                    ITfComposition* created = nullptr;
                    if (SUCCEEDED(ctx_comp->StartComposition(ec, range, static_cast<ITfCompositionSink*>(svc_), &created)) && created) {
                        svc_->SetActiveComposition(created, ctx_);
                        comp = created;
                        started_new = true;
                        created->Release();
                    }
                    range->Release();
                }
            }
            if (ctx_comp) ctx_comp->Release();
            if (insert) insert->Release();
        }
        if (comp) {
            comp->AddRef();
            ITfRange* range = nullptr;
            if (SUCCEEDED(comp->GetRange(&range)) && range) {
                if (SUCCEEDED(range->SetText(ec, 0, text_.c_str(), static_cast<LONG>(text_.size())))) {
                    range->Collapse(ec, TF_ANCHOR_END);
                    TF_SELECTION sel{};
                    sel.range = range;
                    sel.style.ase = TF_AE_NONE;
                    sel.style.fInterimChar = FALSE;
                    ctx_->SetSelection(ec, 1, &sel);
                }
                range->Release();
            }
            comp->Release();
            if (is_async_ && started_new) {
                svc_->OnAsyncHostDrawCompositionStarted(expected_epoch_);
            }
        }
        return S_OK;
    }

private:
    std::atomic<ULONG> ref_{ 1 };
    bool is_async_ = false;
    XingYuTextService* svc_ = nullptr;
    ITfContext* ctx_ = nullptr;
    uint32_t expected_epoch_ = 0;
    uint64_t expected_gen_ = 0;
    uint64_t expected_seq_ = 0;
    std::wstring text_;
};

class CaretRectEditSession final : public ITfEditSession {
public:
    explicit CaretRectEditSession(ITfContext* ctx, ITfComposition* comp = nullptr) : ctx_(ctx), comp_(comp) {
        ++g_dll_ref_count;
        if (ctx_) ctx_->AddRef();
        if (comp_) comp_->AddRef();
    }
    ~CaretRectEditSession() {
        if (comp_) comp_->Release();
        if (ctx_) ctx_->Release();
    }
    RECT Rect() const { return rc_; }
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_ITfEditSession)) {
            *ppv = static_cast<ITfEditSession*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++ref_; }
    STDMETHODIMP_(ULONG) Release() override {
        ULONG r = --ref_;
        if (r == 0) {
            delete this;
            --g_dll_ref_count;
        }
        return r;
    }
    STDMETHODIMP DoEditSession(TfEditCookie ec) override {
        if (!ctx_) return S_OK;
        ITfContextView* view = nullptr;
        if (SUCCEEDED(ctx_->GetActiveView(&view)) && view) {
            bool got = false;
            // Anchor candidate window stably at the START of active composition (like Sogou/MS-Pinyin)
            if (comp_) {
                ITfRange* comp_range = nullptr;
                if (SUCCEEDED(comp_->GetRange(&comp_range)) && comp_range) {
                    ITfRange* start_clone = nullptr;
                    if (SUCCEEDED(comp_range->Clone(&start_clone)) && start_clone) {
                        start_clone->Collapse(ec, TF_ANCHOR_START);
                        BOOL clipped = FALSE;
                        if (SUCCEEDED(view->GetTextExt(ec, start_clone, &rc_, &clipped)) &&
                            (rc_.left != 0 || rc_.top != 0 || rc_.right != 0 || rc_.bottom != 0)) {
                            got = true;
                        }
                        start_clone->Release();
                    }
                    comp_range->Release();
                }
            }
            if (!got) {
                TF_SELECTION sel{};
                ULONG fetched = 0;
                if (SUCCEEDED(ctx_->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &sel, &fetched)) && fetched == 1 && sel.range) {
                    BOOL clipped = FALSE;
                    view->GetTextExt(ec, sel.range, &rc_, &clipped);
                    sel.range->Release();
                }
            }
            view->Release();
        }
        return S_OK;
    }

private:
    std::atomic<ULONG> ref_{ 1 };
    ITfContext* ctx_ = nullptr;
    ITfComposition* comp_ = nullptr;
    RECT rc_{};
};

} // namespace

XingYuTextService::XingYuTextService(bool hosted_by_shim, uint32_t session_seq_override)
    : hosted_by_shim_(hosted_by_shim) {
    ++g_dll_ref_count;
    // W04B: 18-bit per-process monotonic sequence (262,144 unique instances without wrap) mixed with
    // 14-bit PID hash for SHM cross-process separation (server also kernel-verifies client_pid via pipe).
    uint32_t seq = (session_seq_override != 0) ? session_seq_override : g_session_seed.fetch_add(1);
    uint32_t pid_mix = (GetCurrentProcessId() * 2654435761u) & 0xFFFC0000u;
    session_id_ = pid_mix | (seq & 0x0003FFFFu);
    if (session_id_ == 0) session_id_ = 1;
    io_event_ = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    proc_basename_utf8_ = DetectCurrentProcessBasenameUtf8();
    // Seed default hotkey table so ShouldEatKeyDown works even before XingYuServer opens Hotkeys SHM
    auto pack = [](UINT vk, bool c, bool s, bool a, uint32_t scope) -> uint32_t {
        return (vk & xingyu::ipc::kHkVkMask) |
            (c ? xingyu::ipc::kHkModCtrl : 0u) |
            (s ? xingyu::ipc::kHkModShift : 0u) |
            (a ? xingyu::ipc::kHkModAlt : 0u) |
            ((scope << xingyu::ipc::kHkScopeShift) & xingyu::ipc::kHkScopeMask);
    };
    cached_hotkeys_[0] = pack('F', true, true, false, xingyu::ipc::kHkScopeGlobal);
    cached_hotkeys_[1] = pack('J', true, true, false, xingyu::ipc::kHkScopeGlobal);
    cached_hotkeys_[2] = pack(VK_OEM_7, true, true, false, xingyu::ipc::kHkScopeGlobal);
    cached_hotkeys_[3] = pack('R', true, true, false, xingyu::ipc::kHkScopeGlobal);
    cached_hotkeys_[4] = pack('E', true, true, false, xingyu::ipc::kHkScopeGlobal);
    cached_hotkeys_[5] = pack('U', false, true, false, xingyu::ipc::kHkScopeIdleChinese);
    cached_hotkeys_[6] = pack('C', true, false, false, xingyu::ipc::kHkScopeComposingChinese);
    cached_hotkeys_[7] = pack(VK_TAB, false, false, false, xingyu::ipc::kHkScopeComposing) | xingyu::ipc::kHkFlagAiTrigger;
    cached_hotkey_count_ = 8;
}

bool XingYuTextService::IsIdleForHotSwap() const {
    int64_t now_us = NowMicros();
    bool active_sens_handoff = false;
    if (sens_handoff_valid_) {
        int64_t age_us = now_us - sens_handoff_us_;
        active_sens_handoff = (age_us >= 0 && age_us <= kSensHandoffWindowUs);
    }
    bool pending_eaten_keydown = false;
    if (last_eaten_test_keydown_us_ != 0) {
        int64_t age_us = now_us - last_eaten_test_keydown_us_;
        pending_eaten_keydown = (age_us >= 0 && age_us <= kSensHandoffWindowUs);
    }
    return !cached_composing_ &&
           composition_ == nullptr &&
           pending_end_comp_ == nullptr &&
           !pending_end_async_inflight_ &&
           pending_commits_.empty() &&
           deferred_post_drain_commits_.empty() &&
           !HasInflightReplay() &&
           !pumping_commits_ &&
           !replaying_keys_ &&
           !commit_async_inflight_ &&
           !pending_mouse_drain_ &&
           !draining_mouse_commits_ &&
           !in_host_show_ &&
           !in_host_verify_ &&
           !in_host_comp_refresh_ &&
           poll_wnd_depth_ == 0 &&
           !host_verify_timer_armed_ &&
           !in_compartment_sync_ &&
           cand_elem_id_ == TF_INVALID_UIELEMENTID &&
           reading_elem_id_ == TF_INVALID_UIELEMENTID &&
           !ai_poll_running_ &&
           open_settings_retries_ == 0 &&
           !commit_retry_armed_ &&
           key_trace_depth_ == 0 &&
           shift_tap_vk_ == 0 &&
           ctrl_tap_vk_ == 0 &&
           !active_sens_handoff &&
           !pending_eaten_keydown &&
           g_tls_mouse_hook == nullptr;
}

ITfLangBarItemButton* XingYuTextService::GetLangBarButtonAddRef() {
    if (!langbar_btn_) return nullptr;
    langbar_btn_->AddRef();
    return langbar_btn_;
}

XingYuTextService::~XingYuTextService() {
    DisarmMouseTapGuard();
    if (cand_elem_) cand_elem_->ClearCallbacks();
    if (langbar_btn_) langbar_btn_->ClearCallbacks();
    DestroyPollWindow();
    EndUiElements();
    CloseSharedState();
    ClosePipe();
    if (composition_) { composition_->Release(); composition_ = nullptr; }
    if (composition_ctx_) { composition_ctx_->Release(); composition_ctx_ = nullptr; }
    if (pending_end_comp_) { pending_end_comp_->Release(); pending_end_comp_ = nullptr; }
    if (pending_end_ctx_) { pending_end_ctx_->Release(); pending_end_ctx_ = nullptr; }
    for (auto& pc : pending_commits_) {
        if (pc.bound_comp) pc.bound_comp->Release();
        if (pc.bound_comp_ctx) pc.bound_comp_ctx->Release();
        if (pc.ctx) pc.ctx->Release();
    }
    pending_commits_.clear();
    for (auto& dc : deferred_post_drain_commits_) {
        if (dc.bound_comp) dc.bound_comp->Release();
        if (dc.bound_comp_ctx) dc.bound_comp_ctx->Release();
        if (dc.ctx) dc.ctx->Release();
    }
    deferred_post_drain_commits_.clear();
    ClearPendingReplayKeys();
    if (active_ctx_) { active_ctx_->Release(); active_ctx_ = nullptr; }
    if (active_doc_mgr_) { active_doc_mgr_->Release(); active_doc_mgr_ = nullptr; }
    if (cand_elem_) { cand_elem_->Release(); cand_elem_ = nullptr; }
    if (reading_elem_) { reading_elem_->Release(); reading_elem_ = nullptr; }
    if (langbar_btn_) { langbar_btn_->Release(); langbar_btn_ = nullptr; }
    if (io_event_) { CloseHandle(io_event_); io_event_ = nullptr; }
}

void XingYuTextService::SetActiveComposition(ITfComposition* comp, ITfContext* ctx) {
    if (composition_) composition_->Release();
    if (composition_ctx_) composition_ctx_->Release();
    composition_ = comp;
    composition_ctx_ = ctx;
    if (composition_) composition_->AddRef();
    if (composition_ctx_) composition_ctx_->AddRef();
}

void XingYuTextService::SetPendingEndComposition(ITfComposition* comp, ITfContext* ctx, bool needs_clear) {
    if (pending_end_comp_ == comp && pending_end_ctx_ == ctx) {
        pending_end_needs_clear_ = pending_end_needs_clear_ || needs_clear;
        if (pending_end_needs_clear_) ScheduleCommitRetry();
        return;
    }
    if (pending_end_comp_) pending_end_comp_->Release();
    if (pending_end_ctx_) pending_end_ctx_->Release();
    pending_end_comp_ = comp;
    pending_end_ctx_ = ctx;
    pending_end_needs_clear_ = needs_clear;
    pending_end_async_inflight_ = false;
    pending_end_async_id_ = 0;
    pending_end_retries_ = 0;
    if (pending_end_comp_) pending_end_comp_->AddRef();
    if (pending_end_ctx_) pending_end_ctx_->AddRef();
    if (pending_end_needs_clear_) {
        ScheduleCommitRetry();
    }
}

void XingYuTextService::ClearPendingEndComposition(ITfComposition* expected) {
    if (pending_end_comp_ && (!expected || pending_end_comp_ == expected)) {
        pending_end_comp_->Release();
        pending_end_comp_ = nullptr;
        if (pending_end_ctx_) {
            pending_end_ctx_->Release();
            pending_end_ctx_ = nullptr;
        }
        pending_end_needs_clear_ = false;
        pending_end_async_inflight_ = false;
        pending_end_async_id_ = 0;
        pending_end_retries_ = 0;
    }
}

void XingYuTextService::OnAsyncPendingEndCompleted(
    ITfComposition* target_comp, uint64_t async_id, bool succeeded) {
    if (pending_end_async_inflight_ && pending_end_async_id_ == async_id) {
        pending_end_async_inflight_ = false;
        pending_end_async_id_ = 0;
    }
    if (!succeeded && pending_end_comp_ && pending_end_comp_ == target_comp) {
        ++pending_end_retries_;
        if (pending_end_retries_ >= 2 || pending_end_ctx_ != active_ctx_) {
            // Bounded retry exhausted or focus moved: release zombie ref so FIFO commits never wedge permanently.
            ClearPendingEndComposition(target_comp);
        }
    }
    PumpPendingCommits();
    // X03: Re-arm timer whenever deferred commits or queued replay keys still need draining!
    if (!deferred_post_drain_commits_.empty() || !pending_replay_keys_.empty()) {
        ScheduleCommitRetry();
    }
}

void XingYuTextService::OnAsyncPendingEndAbandoned(ITfComposition* target_comp, uint64_t async_id) {
    if (pending_end_async_inflight_ && pending_end_async_id_ == async_id) {
        pending_end_async_inflight_ = false;
        pending_end_async_id_ = 0;
        if (pending_end_comp_ && pending_end_comp_ == target_comp) {
            ClearPendingEndComposition(target_comp);
        }
        PumpPendingCommits();
        if (!deferred_post_drain_commits_.empty() || !pending_replay_keys_.empty()) {
            ScheduleCommitRetry();
        }
    }
}

bool XingYuTextService::TryClearPendingEndComposition() {
    if (!pending_end_comp_ || !pending_end_ctx_) return true;
    // Never let an un-endable composition from a previous unfocused context block the current active context.
    if (active_ctx_ && pending_end_ctx_ != active_ctx_) {
        ClearPendingEndComposition(nullptr);
        return true;
    }
    // W07: Deduplicate in-flight async end sessions for the same composition!
    if (pending_end_async_inflight_) {
        return false;
    }
    ITfComposition* pe = pending_end_comp_;
    ITfContext* pec = pending_end_ctx_;
    bool skip_clear = !pending_end_needs_clear_;
    pe->AddRef();
    pec->AddRef();
    // X05: When pending_end_needs_clear_ is true, retry clearing raw pinyin via SetText(L"") before EndComposition!
    auto* end_ses = new (std::nothrow) EndSpecificCompositionEditSession(this, pec, pe, doc_epoch_, L"", skip_clear);
    if (end_ses) {
        HRESULT hr_ses = S_OK;
        pec->RequestEditSession(client_id_, end_ses, TF_ES_SYNC | TF_ES_READWRITE, &hr_ses);
        end_ses->Release();
    }
    if (!pending_end_comp_ || pending_end_comp_ != pe) {
        pe->Release();
        pec->Release();
        return true;
    }
    // Still pending after sync attempt -> schedule ONE bounded async end session with HRESULT & abandon guards.
    if (pending_end_retries_ >= 2) {
        ClearPendingEndComposition(pe);
        pe->Release();
        pec->Release();
        return true;
    }
    uint64_t pid = ++next_commit_async_id_;
    skip_clear = !pending_end_needs_clear_;
    auto* async_end = new (std::nothrow) EndSpecificCompositionEditSession(
        this, pec, pe, doc_epoch_, L"", skip_clear, nullptr, false, pid, true);
    HRESULT hr_a = E_OUTOFMEMORY;
    HRESULT hr_ses = S_OK;
    if (async_end) {
        pending_end_async_inflight_ = true;
        pending_end_async_id_ = pid;
        hr_a = pec->RequestEditSession(client_id_, async_end, TF_ES_ASYNC | TF_ES_READWRITE, &hr_ses);
    }
    if (FAILED(hr_a) || FAILED(hr_ses)) {
        if (async_end) {
            async_end->MarkCancelled();
            async_end->Release();
        }
        if (pending_end_async_id_ == pid) {
            pending_end_async_inflight_ = false;
            pending_end_async_id_ = 0;
        }
        // TSF refused async scheduling on this context -> drop zombie ref so FIFO queue never deadlocks!
        ClearPendingEndComposition(pe);
        pe->Release();
        pec->Release();
        return true;
    }
    if (async_end) async_end->Release();
    pe->Release();
    pec->Release();
    return false;
}

void XingYuTextService::ClearCompositionRef(ITfComposition* expected) {
    if (composition_ && (!expected || composition_ == expected)) {
        composition_->Release();
        composition_ = nullptr;
        if (composition_ctx_) {
            composition_ctx_->Release();
            composition_ctx_ = nullptr;
        }
    }
}

bool XingYuTextService::DetachActiveComposition(
    ITfContext* only_for_ctx, ITfComposition** out_comp, ITfContext** out_ctx) {
    if (!out_comp || !out_ctx) return false;
    *out_comp = nullptr;
    *out_ctx = nullptr;
    if (!composition_ || !composition_ctx_) return false;
    if (only_for_ctx && composition_ctx_ != only_for_ctx) return false;
    *out_comp = composition_;
    *out_ctx = composition_ctx_;
    composition_ = nullptr;
    composition_ctx_ = nullptr;
    return true;
}

void XingYuTextService::DropPendingCommitsForOtherContext() {
    auto end_detached_comp = [&](ITfComposition* comp, ITfContext* comp_ctx) {
        if (!comp || !comp_ctx) return;
        // R3-02: Terminate detached bound composition on its original context before releasing so raw preedit never lingers!
        auto* ses = new (std::nothrow) EndSpecificCompositionEditSession(this, comp_ctx, comp, doc_epoch_, L"", false);
        if (ses) {
            HRESULT hr_ses = S_OK;
            HRESULT hr = comp_ctx->RequestEditSession(client_id_, ses, TF_ES_SYNC | TF_ES_READWRITE, &hr_ses);
            if (hr == TS_E_SYNCHRONOUS || hr_ses == TS_E_SYNCHRONOUS) {
                comp_ctx->RequestEditSession(client_id_, ses, TF_ES_ASYNCDONTCARE | TF_ES_READWRITE, &hr_ses);
            }
            ses->Release();
        }
    };
    while (!pending_commits_.empty()) {
        auto& f = pending_commits_.front();
        if (f.ctx != active_ctx_ || f.epoch != doc_epoch_) {
            ITfComposition* bc = f.bound_comp;
            ITfContext* bcc = f.bound_comp_ctx;
            ITfContext* fc = f.ctx;
            pending_commits_.pop_front();
            end_detached_comp(bc, bcc);
            if (bc) bc->Release();
            if (bcc) bcc->Release();
            if (fc) fc->Release();
        } else {
            break;
        }
    }
    while (!deferred_post_drain_commits_.empty()) {
        auto& d = deferred_post_drain_commits_.front();
        if (d.ctx != active_ctx_ || d.epoch != doc_epoch_) {
            ITfComposition* bc = d.bound_comp;
            ITfContext* bcc = d.bound_comp_ctx;
            ITfContext* dc = d.ctx;
            deferred_post_drain_commits_.pop_front();
            end_detached_comp(bc, bcc);
            if (bc) bc->Release();
            if (bcc) bcc->Release();
            if (dc) dc->Release();
        } else {
            break;
        }
    }
    while (!pending_replay_keys_.empty()) {
        auto& rk = pending_replay_keys_.front();
        if (rk.ctx != active_ctx_ || rk.doc_epoch != doc_epoch_) {
            ITfContext* rctx = rk.ctx;
            pending_replay_keys_.pop_front();
            if (rctx) rctx->Release();
        } else {
            break;
        }
    }
}

void XingYuTextService::ClearPendingReplayKeys() {
    for (auto& rk : pending_replay_keys_) {
        if (rk.ctx) rk.ctx->Release();
    }
    pending_replay_keys_.clear();
}

void XingYuTextService::OnAsyncCommitAbandoned(
    ITfContext* ctx, uint32_t epoch, uint64_t commit_id, const std::wstring& text,
    ITfComposition* retry_comp, ITfContext* retry_comp_ctx) {
    if (commit_async_inflight_ && commit_async_id_ == commit_id) {
        commit_async_inflight_ = false;
        commit_async_ctx_ = nullptr;
        commit_async_epoch_ = 0;
        commit_async_id_ = 0;
        // R2-03 + R2-04: Preserve commit on matching (active_ctx_, doc_epoch_) using reserve retry headroom (< 32)
        if (!text.empty() && ctx && ctx == active_ctx_ && epoch == doc_epoch_ && pending_commits_.size() < 32) {
            ctx->AddRef();
            if (retry_comp) retry_comp->AddRef();
            if (retry_comp_ctx) retry_comp_ctx->AddRef();
            pending_commits_.push_front({ ctx, epoch, text, retry_comp, retry_comp_ctx });
            ScheduleCommitRetry();
            return;
        }
        PumpPendingCommits();
    }
}

void XingYuTextService::OnAsyncCommitCompleted(
    ITfContext* ctx, uint32_t epoch, uint64_t commit_id, bool succeeded, const std::wstring& text,
    ITfComposition* retry_comp, ITfContext* retry_comp_ctx) {
    if (commit_async_inflight_ && commit_async_id_ == commit_id) {
        commit_async_inflight_ = false;
        commit_async_ctx_ = nullptr;
        commit_async_epoch_ = 0;
        commit_async_id_ = 0;
    }
    if (!succeeded && !text.empty() && ctx && ctx == active_ctx_ && epoch == doc_epoch_ && pending_commits_.size() < 32) {
        ctx->AddRef();
        if (retry_comp) retry_comp->AddRef();
        if (retry_comp_ctx) retry_comp_ctx->AddRef();
        pending_commits_.push_front({ ctx, epoch, text, retry_comp, retry_comp_ctx });
        ScheduleCommitRetry();
        return;
    }
    if (succeeded) {
        ClearCommitRetry();
    }
    PumpPendingCommits();
    if (!deferred_post_drain_commits_.empty() || !pending_replay_keys_.empty()) {
        ScheduleCommitRetry();
    }
}

void XingYuTextService::ScheduleCommitRetry() {
    bool has_work = !pending_commits_.empty() ||
        !deferred_post_drain_commits_.empty() ||
        HasInflightReplay() ||
        pending_mouse_drain_ ||
        pending_end_comp_ != nullptr;
    if (commit_retry_armed_ || !has_work) return;
    // R05b2: If waiting for pipe_backoff_until_ to expire before replaying keys, schedule right after
    // backoff expires WITHOUT burning commit_retry_count_ during the backoff wait!
    ULONGLONG now = GetTickCount64();
    bool waiting_backoff = !pending_replay_keys_.empty() && pipe_backoff_until_ > now;
    if (!waiting_backoff && commit_retry_count_ >= 3) return;
    UINT delay_ms = waiting_backoff
        ? static_cast<UINT>(std::min<ULONGLONG>(std::max<ULONGLONG>(30, (pipe_backoff_until_ - now) + 20), 1000))
        : 30;
    EnsurePollWindow();
    if (poll_hwnd_ && SetTimer(poll_hwnd_, kCommitRetryTimerId, delay_ms, nullptr) != 0) {
        commit_retry_armed_ = true;
        if (!waiting_backoff) {
            ++commit_retry_count_;
        }
    }
}

void XingYuTextService::ClearCommitRetry() {
    if (commit_retry_armed_ && poll_hwnd_) {
        KillTimer(poll_hwnd_, kCommitRetryTimerId);
    }
    commit_retry_armed_ = false;
    commit_retry_count_ = 0;
    // X05: Preserve pending_end_comp_ clear+end retry schedule across commit-queue/focus resets!
    if (pending_end_comp_ != nullptr && pending_end_needs_clear_) {
        ScheduleCommitRetry();
    }
}

void XingYuTextService::PumpPendingCommits() {
    // WIN03: Guard against synchronous re-entry from TryClearPendingEndComposition / RequestEditSession
    if (pumping_commits_) return;
    // W08-A: Never let an orphaned async session from a previous/destroyed context block a new context!
    if (commit_async_inflight_) {
        if (commit_async_ctx_ == active_ctx_ && commit_async_epoch_ == doc_epoch_) {
            return;
        }
        commit_async_inflight_ = false;
        commit_async_ctx_ = nullptr;
        commit_async_epoch_ = 0;
        commit_async_id_ = 0;
    }
    pumping_commits_ = true;
    struct PumpGuard {
        bool& flag;
        ~PumpGuard() { flag = false; }
    } guard{ pumping_commits_ };

    while (!pending_commits_.empty()) {
        auto& front = pending_commits_.front();
        if (!front.ctx || front.ctx != active_ctx_ || front.epoch != doc_epoch_ || front.text.empty()) {
            if (front.bound_comp) front.bound_comp->Release();
            if (front.bound_comp_ctx) front.bound_comp_ctx->Release();
            if (front.ctx) front.ctx->Release();
            pending_commits_.pop_front();
            continue;
        }
        // W07: Finish any pending committed-but-unended composition BEFORE popping the next queued commit;
        // WIN03: Re-validate queue, active_ctx_, and doc_epoch_ AFTER synchronous TryClearPendingEndComposition!
        if (!TryClearPendingEndComposition()) {
            return;
        }
        if (pending_commits_.empty()) break;
        {
            auto& recheck = pending_commits_.front();
            if (!recheck.ctx || recheck.ctx != active_ctx_ || recheck.epoch != doc_epoch_ || recheck.text.empty()) {
                continue;
            }
        }
        auto item = std::move(pending_commits_.front());
        pending_commits_.pop_front();
        ITfContext* pic = item.ctx;
        uint32_t ep = item.epoch;
        std::wstring wide = std::move(item.text);

        // WIN02 + WIN04: Use ONLY the composition originally bound when this commit was enqueued;
        // retries NEVER hijack a newly created composition in the same editor!
        ITfComposition* owned_comp = item.bound_comp;
        ITfContext* owned_ctx = item.bound_comp_ctx;
        if (owned_comp && owned_ctx) {
            auto exec_ok = std::make_shared<bool>(false);
            auto comp_ended = std::make_shared<bool>(false);
            auto* ses = new (std::nothrow) EndSpecificCompositionEditSession(
                this, owned_ctx, owned_comp, ep, wide, false, exec_ok, false, 0, false, comp_ended);
            if (!ses) {
                pending_commits_.push_front({ pic, ep, std::move(wide), owned_comp, owned_ctx });
                ScheduleCommitRetry();
                return;
            }
            HRESULT hr_ses = S_OK;
            HRESULT hr = owned_ctx->RequestEditSession(client_id_, ses, TF_ES_SYNC | TF_ES_READWRITE, &hr_ses);
            if (hr == TS_E_SYNCHRONOUS || hr_ses == TS_E_SYNCHRONOUS) {
                uint64_t cid = ++next_commit_async_id_;
                auto* async_ses = new (std::nothrow) EndSpecificCompositionEditSession(this, owned_ctx, owned_comp, ep, wide, false, nullptr, true, cid);
                HRESULT hr_a = E_OUTOFMEMORY;
                if (async_ses) {
                    commit_async_inflight_ = true;
                    commit_async_ctx_ = pic;
                    commit_async_epoch_ = ep;
                    commit_async_id_ = cid;
                    hr_a = owned_ctx->RequestEditSession(client_id_, async_ses, TF_ES_ASYNC | TF_ES_READWRITE, &hr_ses);
                }
                if (FAILED(hr_a) || FAILED(hr_ses)) {
                    // W08-A + WIN02: Keep owned_comp bound to the retried commit; do NOT move to pending_end_comp_!
                    if (async_ses) {
                        async_ses->MarkCancelled();
                        async_ses->Release();
                    }
                    if (commit_async_id_ == cid) {
                        commit_async_inflight_ = false;
                        commit_async_ctx_ = nullptr;
                        commit_async_epoch_ = 0;
                        commit_async_id_ = 0;
                    }
                    pending_commits_.push_front({ pic, ep, std::move(wide), owned_comp, owned_ctx });
                    ScheduleCommitRetry();
                    ses->Release();
                    return;
                }
                if (async_ses) async_ses->Release();
                ses->Release();
                owned_comp->Release();
                owned_ctx->Release();
                pic->Release();
                return; // Wait for async callback to pump next queued item in strict FIFO order!
            } else if (!(*exec_ok)) {
                // R2-02: If sync SetText failed AFTER EndComposition already succeeded, release the terminated
                // composition and retry as an unbound DirectCommitEditSession instead of failing forever!
                if (*comp_ended) {
                    owned_comp->Release();
                    owned_ctx->Release();
                    owned_comp = nullptr;
                    owned_ctx = nullptr;
                }
                pending_commits_.push_front({ pic, ep, std::move(wide), owned_comp, owned_ctx });
                ScheduleCommitRetry();
                ses->Release();
                return;
            }
            ses->Release();
            ClearCommitRetry();
            owned_comp->Release();
            owned_ctx->Release();
            pic->Release();
            continue;
        }
        if (owned_comp) owned_comp->Release();
        if (owned_ctx) owned_ctx->Release();

        auto exec_ok = std::make_shared<bool>(false);
        auto* ses = new (std::nothrow) DirectCommitEditSession(this, pic, ep, wide, exec_ok, false);
        if (!ses) {
            pending_commits_.push_front({ pic, ep, std::move(wide), nullptr, nullptr });
            ScheduleCommitRetry();
            return;
        }
        HRESULT hr_ses = S_OK;
        HRESULT hr = pic->RequestEditSession(client_id_, ses, TF_ES_SYNC | TF_ES_READWRITE, &hr_ses);
        if (hr == TS_E_SYNCHRONOUS || hr_ses == TS_E_SYNCHRONOUS) {
            uint64_t cid = ++next_commit_async_id_;
            auto* async_ses = new (std::nothrow) DirectCommitEditSession(this, pic, ep, wide, nullptr, true, cid);
            HRESULT hr_a = E_OUTOFMEMORY;
            if (async_ses) {
                commit_async_inflight_ = true;
                commit_async_ctx_ = pic;
                commit_async_epoch_ = ep;
                commit_async_id_ = cid;
                hr_a = pic->RequestEditSession(client_id_, async_ses, TF_ES_ASYNC | TF_ES_READWRITE, &hr_ses);
            }
            ses->Release();
            if (FAILED(hr_a) || FAILED(hr_ses)) {
                if (async_ses) {
                    async_ses->MarkCancelled();
                    async_ses->Release();
                }
                if (commit_async_id_ == cid) {
                    commit_async_inflight_ = false;
                    commit_async_ctx_ = nullptr;
                    commit_async_epoch_ = 0;
                    commit_async_id_ = 0;
                }
                pending_commits_.push_front({ pic, ep, std::move(wide), nullptr, nullptr });
                ScheduleCommitRetry();
                return;
            }
            if (async_ses) async_ses->Release();
            pic->Release();
            return; // Wait for async callback to pump next item in strict FIFO order!
        } else if (!(*exec_ok)) {
            ses->Release();
            pending_commits_.push_front({ pic, ep, std::move(wide), nullptr, nullptr });
            ScheduleCommitRetry();
            return;
        }
        ClearCommitRetry();
        ses->Release();
        pic->Release();
    }
}

STDMETHODIMP XingYuTextService::QueryInterface(REFIID riid, void** ppvObj) {
    if (!ppvObj) return E_INVALIDARG;
    *ppvObj = nullptr;
    if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_ITfTextInputProcessor) || IsEqualIID(riid, IID_ITfTextInputProcessorEx)) {
        *ppvObj = static_cast<ITfTextInputProcessorEx*>(this);
    } else if (IsEqualIID(riid, IID_ITfKeyEventSink)) {
        *ppvObj = static_cast<ITfKeyEventSink*>(this);
    } else if (IsEqualIID(riid, IID_ITfKeyTraceEventSink)) {
        *ppvObj = static_cast<ITfKeyTraceEventSink*>(this);
    } else if (IsEqualIID(riid, IID_ITfThreadMgrEventSink)) {
        *ppvObj = static_cast<ITfThreadMgrEventSink*>(this);
    } else if (IsEqualIID(riid, IID_ITfCompositionSink)) {
        *ppvObj = static_cast<ITfCompositionSink*>(this);
    } else {
        return E_NOINTERFACE;
    }
    AddRef();
    return S_OK;
}

STDMETHODIMP_(ULONG) XingYuTextService::AddRef() { return ++ref_count_; }

STDMETHODIMP_(ULONG) XingYuTextService::Release() {
    ULONG r = --ref_count_;
    if (r == 0) {
        delete this;
        --g_dll_ref_count;
    }
    return r;
}

STDMETHODIMP XingYuTextService::Activate(ITfThreadMgr* ptim, TfClientId tid) {
    return ActivateEx(ptim, tid, 0);
}

STDMETHODIMP XingYuTextService::ActivateEx(ITfThreadMgr* ptim, TfClientId tid, DWORD) {
    if (!ptim) return E_INVALIDARG;
    struct SelfRefPin {
        XingYuTextService* s;
        explicit SelfRefPin(XingYuTextService* p) : s(p) { s->AddRef(); }
        ~SelfRefPin() { s->Release(); }
    } self_pin(this);
    if (thread_mgr_) Deactivate();

    thread_mgr_ = ptim;
    thread_mgr_->AddRef();
    client_id_ = tid;

    HRESULT hr = S_OK;
    if (!hosted_by_shim_) {
        ITfKeystrokeMgr* km = nullptr;
        if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfKeystrokeMgr, reinterpret_cast<void**>(&km))) && km) {
            hr = km->AdviseKeyEventSink(client_id_, static_cast<ITfKeyEventSink*>(this), TRUE);
            km->Release();
        } else {
            hr = E_FAIL;
        }
        if (FAILED(hr)) { Deactivate(); return hr; }

        ITfSource* src = nullptr;
        if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfSource, reinterpret_cast<void**>(&src))) && src) {
            hr = src->AdviseSink(IID_ITfThreadMgrEventSink, static_cast<ITfThreadMgrEventSink*>(this), &thread_mgr_sink_cookie_);
            src->Release();
        } else {
            hr = E_FAIL;
        }
        if (FAILED(hr)) { Deactivate(); return hr; }
    }

    thread_mgr_->QueryInterface(IID_ITfUIElementMgr, reinterpret_cast<void**>(&ui_elem_mgr_));

    cand_elem_ = new (std::nothrow) XingYuCandidateUIElement();
    if (cand_elem_) {
        cand_elem_->on_finalize = [this](UINT idx, uint32_t rev) { SelectCandidateFromHost(idx, rev); };
        cand_elem_->on_abort = [this]() { AbortCompositionFromHost(); };
        cand_elem_->on_host_read_candidates = [this]() {
            // D8: Pin `this` before EnsurePollWindow() (CreateWindowExW can fire hooks -> Deactivate+Release).
            struct SelfRefPin {
                XingYuTextService* s;
                explicit SelfRefPin(XingYuTextService* p) : s(p) { s->AddRef(); }
                ~SelfRefPin() { s->Release(); }
            } self_pin(this);
            host_reads_candidates_ = true;
            CancelHostDrawVerifyTimer();
            if (host_silent_hostdraw_fallback_ && thread_mgr_ && cached_composing_) {
                EnsurePollWindow();
                if (thread_mgr_ && cached_composing_ && host_silent_hostdraw_fallback_ && poll_hwnd_) {
                    PostMessageW(poll_hwnd_, kWmPromoteHostDraw, static_cast<WPARAM>(doc_epoch_), 0);
                }
            }
        };
        cand_elem_->on_host_show = [this](BOOL bShow) {
            // R3-12 + B1: Pin `this` in an outer RAII guard BEFORE ShowGuard so ~ShowGuard runs before Release()!
            if (in_host_show_) return;
            struct SelfRefPin {
                XingYuTextService* s;
                explicit SelfRefPin(XingYuTextService* p) : s(p) { s->AddRef(); }
                ~SelfRefPin() { s->Release(); }
            } self_pin(this);
            in_host_show_ = true;
            struct ShowGuard { bool& f; ~ShowGuard() { f = false; } } sg{ in_host_show_ };

            // If a host previously proved silent on pbShow=FALSE without reading candidates, keep ServerDraw
            // active until the host actually reads candidate strings via GetString()!
            if (!bShow && host_silent_hostdraw_fallback_ &&
                (!cand_elem_ || cand_elem_->GetStringCalls() == 0)) {
                return;
            }
            if (!bShow && cand_elem_ && cand_elem_->GetStringCalls() > 0) {
                host_reads_candidates_ = true;
                host_silent_hostdraw_fallback_ = false;
            }
            if (bShow) {
                CancelHostDrawVerifyTimer();
                host_silent_hostdraw_fallback_ = false;
            }

            auto prev_policy = ui_policy_;
            auto next_policy = bShow ? xingyu::ipc::UiPolicy::ServerDraw : xingyu::ipc::UiPolicy::HostDraw;
            uint32_t show_ep_before = doc_epoch_;
            IpcReply pol_rep{};
            if (next_policy != prev_policy) {
                uint32_t req_rev = std::max(last_revision_, last_ui_revision_);
                pol_rep = SendUiPolicy(next_policy, req_rev);
                if (pol_rep.ok && pol_rep.handled && thread_mgr_ && doc_epoch_ == show_ep_before) {
                    last_revision_ = std::max(last_revision_, std::max(req_rev, pol_rep.state_revision));
                }
            }
            // B5: Symmetrically clean up HostDraw-only reading element & non-inline composition on HostDraw -> ServerDraw!
            if (bShow && prev_policy == xingyu::ipc::UiPolicy::HostDraw) {
                ++ui_sync_gen_;
                if (ui_elem_mgr_ && reading_elem_id_ != TF_INVALID_UIELEMENTID) {
                    ITfUIElementMgr* local_mgr = ui_elem_mgr_;
                    DWORD rid = reading_elem_id_;
                    reading_elem_id_ = TF_INVALID_UIELEMENTID;
                    local_mgr->AddRef();
                    local_mgr->EndUIElement(rid);
                    local_mgr->Release();
                }
                if (thread_mgr_ && ShouldSuppressInlinePreedit()) {
                    EndActiveComposition();
                }
                if (thread_mgr_) UpdateAiPollTimer();
                return;
            }
            // T1: If host synchronously called Show(FALSE) inside BeginUIElement (before cand_elem_id_ is committed),
            // apply any emoji-free snapshot returned by SetUiPolicy immediately so synchronous GetString() sees it too;
            // SyncUiElements will then complete the canonical HostDraw sequence once BeginUIElement returns.
            if (!bShow && next_policy != prev_policy && cached_composing_ &&
                cand_elem_id_ == TF_INVALID_UIELEMENTID && thread_mgr_ &&
                doc_epoch_ == show_ep_before && ui_policy_ == xingyu::ipc::UiPolicy::HostDraw &&
                pol_rep.ok && pol_rep.handled && !pol_rep.snapshot_json.empty()) {
                UiLessSnapshot updated{};
                if (ParseUiLessSnapshotJson(pol_rep.snapshot_json, updated)) {
                    uint32_t rev = std::max(last_revision_, pol_rep.state_revision);
                    if (cand_elem_) cand_elem_->UpdateSnapshot(updated, rev);
                    std::wstring pre = !updated.preedit.empty() ? updated.preedit : Utf8ToWide(pol_rep.preedit_utf8);
                    if (reading_elem_ && !pre.empty()) reading_elem_->UpdatePreedit(pre);
                }
            }
            // R2-10 + R3-11 + B5: Skip host-show refresh if BeginUIElement(cand) hasn't committed cand_elem_id_ yet
            // (let the in-progress SyncUiElements run the canonical HostDraw sequence!).
            if (!bShow && next_policy != prev_policy && cached_composing_ && active_ctx_ &&
                cand_elem_id_ != TF_INVALID_UIELEMENTID && thread_mgr_ &&
                doc_epoch_ == show_ep_before && ui_policy_ == xingyu::ipc::UiPolicy::HostDraw) {
                const uint64_t my_ui_gen = ++ui_sync_gen_;
                ITfContext* orig_ctx = active_ctx_;
                orig_ctx->AddRef();
                uint32_t orig_epoch = doc_epoch_;
                IpcReply sr = (pol_rep.ok && pol_rep.handled && !pol_rep.snapshot_json.empty())
                    ? std::move(pol_rep)
                    : RoundTrip(xingyu::ipc::MsgType::GetSnapshot, nullptr, 0, xingyu::ipc::kReqFlagWantSnapshot);
                UiLessSnapshot fetched{};
                if (sr.ok && sr.handled && thread_mgr_ && ui_sync_gen_ == my_ui_gen &&
                    doc_epoch_ == orig_epoch && active_ctx_ == orig_ctx &&
                    ui_policy_ == xingyu::ipc::UiPolicy::HostDraw &&
                    ParseUiLessSnapshotJson(sr.snapshot_json, fetched)) {
                    uint32_t rev = std::max(last_revision_, sr.state_revision);
                    last_revision_ = rev;
                    ApplyStateFlags(sr.state_flags, sr.is_composing, rev);
                    if (thread_mgr_ && sr.is_composing && ui_sync_gen_ == my_ui_gen &&
                        doc_epoch_ == orig_epoch && active_ctx_ == orig_ctx &&
                        ui_policy_ == xingyu::ipc::UiPolicy::HostDraw) {
                        if (cand_elem_) cand_elem_->UpdateSnapshot(fetched, rev);
                        std::wstring pre = !fetched.preedit.empty() ? fetched.preedit : Utf8ToWide(sr.preedit_utf8);
                        if (reading_elem_) reading_elem_->UpdatePreedit(pre);
                        // Update inline composition BEFORE notifying host UIElements so CUAS/UI-Less games
                        // (e.g. League of Legends / DXUT) receive WM_IME_STARTCOMPOSITION + GCS_COMPSTR first!
                        if (ui_sync_gen_ == my_ui_gen && doc_epoch_ == orig_epoch &&
                            active_ctx_ == orig_ctx && cached_composing_ &&
                            ui_policy_ == xingyu::ipc::UiPolicy::HostDraw) {
                            std::wstring inline_pre = ExtractInlinePreeditForEditor(pre);
                            if (!inline_pre.empty()) {
                                UpdateCompositionText(orig_ctx, inline_pre);
                            } else {
                                EndActiveComposition();
                            }
                        }
                        bool has_cands = (cand_elem_ && cand_elem_->HasCandidates());
                        if (has_cands && thread_mgr_ && ui_sync_gen_ == my_ui_gen && doc_epoch_ == orig_epoch &&
                            ui_elem_mgr_ && reading_elem_id_ != TF_INVALID_UIELEMENTID) {
                            ITfUIElementMgr* local_mgr = ui_elem_mgr_;
                            DWORD rid = reading_elem_id_;
                            reading_elem_id_ = TF_INVALID_UIELEMENTID;
                            local_mgr->AddRef();
                            local_mgr->EndUIElement(rid);
                            local_mgr->Release();
                        }
                        if (thread_mgr_ && ui_sync_gen_ == my_ui_gen && doc_epoch_ == orig_epoch &&
                            active_ctx_ == orig_ctx && cached_composing_ &&
                            ui_policy_ == xingyu::ipc::UiPolicy::HostDraw &&
                            ui_elem_mgr_ && cand_elem_id_ != TF_INVALID_UIELEMENTID) {
                            ITfUIElementMgr* local_mgr = ui_elem_mgr_;
                            DWORD cid = cand_elem_id_;
                            local_mgr->AddRef();
                            local_mgr->UpdateUIElement(cid);
                            local_mgr->Release();
                        }
                        // Only open ITfReadingInformationUIElement when there are NO candidates so it never
                        // clobbers a game's ITfCandidateListUIElement HUD!
                        if (!has_cands && !pre.empty() && thread_mgr_ && ui_sync_gen_ == my_ui_gen &&
                            doc_epoch_ == orig_epoch && active_ctx_ == orig_ctx && cached_composing_ &&
                            ui_policy_ == xingyu::ipc::UiPolicy::HostDraw &&
                            ui_elem_mgr_ && reading_elem_) {
                            if (reading_elem_id_ == TF_INVALID_UIELEMENTID) {
                                ITfUIElementMgr* local_mgr = ui_elem_mgr_;
                                XingYuReadingUIElement* local_reading = reading_elem_;
                                local_mgr->AddRef();
                                local_reading->AddRef();
                                BOOL rshow = FALSE;
                                DWORD new_rid = TF_INVALID_UIELEMENTID;
                                HRESULT hr_rb = local_mgr->BeginUIElement(local_reading, &rshow, &new_rid);
                                if (SUCCEEDED(hr_rb) && new_rid != TF_INVALID_UIELEMENTID) {
                                    if (thread_mgr_ && ui_sync_gen_ == my_ui_gen && doc_epoch_ == orig_epoch &&
                                        active_ctx_ == orig_ctx && cached_composing_ &&
                                        ui_policy_ == xingyu::ipc::UiPolicy::HostDraw &&
                                        reading_elem_id_ == TF_INVALID_UIELEMENTID &&
                                        ui_elem_mgr_ == local_mgr && reading_elem_ == local_reading) {
                                        reading_elem_id_ = new_rid;
                                        local_reading->SetShown(rshow);
                                        if (!rshow) {
                                            local_mgr->UpdateUIElement(new_rid);
                                        }
                                    } else {
                                        local_mgr->EndUIElement(new_rid);
                                    }
                                }
                                local_reading->Release();
                                local_mgr->Release();
                            } else {
                                ITfUIElementMgr* local_mgr = ui_elem_mgr_;
                                DWORD rid = reading_elem_id_;
                                local_mgr->AddRef();
                                local_mgr->UpdateUIElement(rid);
                                local_mgr->Release();
                            }
                        }
                        if (thread_mgr_ && ui_sync_gen_ == my_ui_gen && doc_epoch_ == orig_epoch &&
                            active_ctx_ == orig_ctx && cached_composing_ &&
                            ui_policy_ == xingyu::ipc::UiPolicy::HostDraw &&
                            cand_elem_ && cand_elem_->HasCandidates()) {
                            if (cand_elem_->GetStringCalls() > 0) {
                                host_reads_candidates_ = true;
                                CancelHostDrawVerifyTimer();
                            } else if (!host_reads_candidates_) {
                                ArmHostDrawVerifyTimer(rev);
                            }
                        }
                        if (thread_mgr_ && ui_sync_gen_ == my_ui_gen && doc_epoch_ == orig_epoch &&
                            active_ctx_ == orig_ctx && cached_composing_ && rev > 0) {
                            last_ui_revision_ = rev;
                        }
                    }
                }
                orig_ctx->Release();
            }
            if (thread_mgr_) {
                UpdateAiPollTimer();
            }
        };
    }
    reading_elem_ = new (std::nothrow) XingYuReadingUIElement();

    if (hosted_by_shim_) {
        langbar_btn_ = new (std::nothrow) XingYuLangBarButton(CLSID_XingYuTextService);
        if (langbar_btn_) {
            langbar_btn_->on_click = [this]() { ToggleModeFromLangBar(0); };
            langbar_btn_->on_right_click = [this](POINT pt) { ShowTrayMenuFromLangBar(pt); };
            langbar_btn_->on_toggle_mode = [this](uint32_t cmd) { ToggleModeFromLangBar(cmd); };
            langbar_btn_->on_open_settings = [this]() { OpenSettingsFromLangBar(); };
        }
    } else if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfLangBarItemMgr, reinterpret_cast<void**>(&langbar_mgr_))) && langbar_mgr_) {
        langbar_btn_ = new (std::nothrow) XingYuLangBarButton(CLSID_XingYuTextService);
        if (langbar_btn_) {
            langbar_btn_->on_click = [this]() { ToggleModeFromLangBar(0); };
            langbar_btn_->on_right_click = [this](POINT pt) { ShowTrayMenuFromLangBar(pt); };
            langbar_btn_->on_toggle_mode = [this](uint32_t cmd) { ToggleModeFromLangBar(cmd); };
            langbar_btn_->on_open_settings = [this]() { OpenSettingsFromLangBar(); };
            langbar_mgr_->AddItem(langbar_btn_);
        }
    }

    ++comp_sync_gen_;
    compartment_synced_ = false;
    last_open_close_ = -1;
    last_conv_mode_ = -1;
    EnsureSharedState();
    SyncSharedState();
    if (!thread_mgr_) return S_OK;
    SyncInputModeCompartments();
    if (!thread_mgr_) return S_OK;
    InitKeyTraceSink();

    // FG03: Always bind local focus DocumentMgr/Context in ActivateEx so cand_elem_->GetDocumentMgr()
    // never returns E_FAIL when foreground ownership is later acquired via KeyDown auto-takeover!
    // Only announce FocusIn to server when this thread is actually foreground.
    ITfDocumentMgr* focus_dim = nullptr;
    if (thread_mgr_ && SUCCEEDED(thread_mgr_->GetFocus(&focus_dim)) && focus_dim) {
        BindLocalFocusDoc(focus_dim);
        if (IsCurrentThreadForeground(false)) {
            SendFocusIn(focus_dim);
        }
        focus_dim->Release();
    }
    return S_OK;
}

STDMETHODIMP XingYuTextService::Deactivate() {
    DisarmMouseTapGuard();
    // TSF01: Sever all callbacks FIRST so lingering host COM refs can never touch `this` after Deactivate
    if (cand_elem_) cand_elem_->ClearCallbacks();
    if (langbar_btn_) langbar_btn_->ClearCallbacks();

    DestroyPollWindow();
    EndUiElements();
    ResetHostDrawProbes();
    ui_policy_ = xingyu::ipc::UiPolicy::Unknown;
    EndActiveComposition();
    ClearPendingEndComposition(nullptr);
    ClearCompositionRef(nullptr);
    for (auto& pc : pending_commits_) {
        if (pc.bound_comp) pc.bound_comp->Release();
        if (pc.bound_comp_ctx) pc.bound_comp_ctx->Release();
        if (pc.ctx) pc.ctx->Release();
    }
    pending_commits_.clear();
    for (auto& dc : deferred_post_drain_commits_) {
        if (dc.bound_comp) dc.bound_comp->Release();
        if (dc.bound_comp_ctx) dc.bound_comp_ctx->Release();
        if (dc.ctx) dc.ctx->Release();
    }
    deferred_post_drain_commits_.clear();
    ClearPendingReplayKeys();
    commit_async_inflight_ = false;
    commit_async_ctx_ = nullptr;
    commit_async_epoch_ = 0;
    commit_async_id_ = 0;
    pending_mouse_drain_ = false;
    ++comp_sync_gen_;
    compartment_synced_ = false;
    last_open_close_ = -1;
    last_conv_mode_ = -1;
    SendFocusOut();
    InvalidateSensCache();
    last_eaten_test_keydown_us_ = 0;
    CloseSharedState();
    ClosePipe();

    if (langbar_mgr_ && langbar_btn_) {
        langbar_mgr_->RemoveItem(langbar_btn_);
    }
    if (langbar_btn_) { langbar_btn_->Release(); langbar_btn_ = nullptr; }
    if (langbar_mgr_) { langbar_mgr_->Release(); langbar_mgr_ = nullptr; }
    if (cand_elem_) { cand_elem_->Release(); cand_elem_ = nullptr; }
    if (reading_elem_) { reading_elem_->Release(); reading_elem_ = nullptr; }
    if (ui_elem_mgr_) { ui_elem_mgr_->Release(); ui_elem_mgr_ = nullptr; }
    if (active_ctx_) { active_ctx_->Release(); active_ctx_ = nullptr; }
    if (active_doc_mgr_) { active_doc_mgr_->Release(); active_doc_mgr_ = nullptr; }

    if (thread_mgr_) {
        UninitKeyTraceSink();
        if (!hosted_by_shim_) {
            ITfKeystrokeMgr* km = nullptr;
            if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfKeystrokeMgr, reinterpret_cast<void**>(&km))) && km) {
                km->UnadviseKeyEventSink(client_id_);
                km->Release();
            }
            if (thread_mgr_sink_cookie_ != TF_INVALID_COOKIE) {
                ITfSource* src = nullptr;
                if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfSource, reinterpret_cast<void**>(&src))) && src) {
                    src->UnadviseSink(thread_mgr_sink_cookie_);
                    src->Release();
                }
                thread_mgr_sink_cookie_ = TF_INVALID_COOKIE;
            }
        }
        thread_mgr_->Release();
        thread_mgr_ = nullptr;
    }
    client_id_ = TF_CLIENTID_NULL;
    return S_OK;
}

void XingYuTextService::ArmMouseTapGuard() {
    g_tls_mouse_activity = false;
    mod_tap_ui_seq_ = ReadServerUiInteractSeq();
    mod_tap_fg_hwnd_ = GetForegroundWindow();
    // TSF03: Reset async key-press LSB for mouse buttons AND other modifiers so cross-thread quick clicks
    // and OS-swallowed modifier combos (Shift+Alt, Win+Shift+Arrow, RegisterHotKey) are detected on KeyUp!
    for (int mvk : { VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2,
                     VK_LSHIFT, VK_RSHIFT, VK_LCONTROL, VK_RCONTROL, VK_MENU, VK_LWIN, VK_RWIN }) {
        (void)GetAsyncKeyState(mvk);
    }
    if (!g_tls_mouse_hook) {
        g_tls_mouse_hook = SetWindowsHookExW(WH_MOUSE, ModTapMouseHookProc, nullptr, GetCurrentThreadId());
    }
}

LONG XingYuTextService::ReadServerUiInteractSeq() {
    if (!shm_view_) EnsureSharedState();
    if (!shm_view_ || shm_view_->version != xingyu::ipc::kProtocolVersion) return 0;
    return ReadAcquire(&shm_view_->ui_interact_seq);
}

void XingYuTextService::DisarmMouseTapGuard() {
    if (g_tls_mouse_hook) {
        UnhookWindowsHookEx(g_tls_mouse_hook);
        g_tls_mouse_hook = nullptr;
    }
    g_tls_mouse_activity = false;
}

void XingYuTextService::CancelPendingModifierTaps() {
    shift_tap_vk_ = 0;
    shift_cancelled_ = false;
    shift_rollover_vk_ = 0;
    shift_rollover_up_lp_ = 0;
    shift_rollover_up_tick_ = 0;
    ctrl_tap_vk_ = 0;
    ctrl_cancelled_ = false;
    ctrl_rollover_vk_ = 0;
    ctrl_rollover_up_lp_ = 0;
    ctrl_rollover_up_tick_ = 0;
    DisarmMouseTapGuard();
}

void XingYuTextService::InitKeyTraceSink() {
    if (!thread_mgr_ || key_trace_sink_cookie_ != TF_INVALID_COOKIE) return;
    ITfSource* src = nullptr;
    if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfSource, reinterpret_cast<void**>(&src))) && src) {
        DWORD cookie = TF_INVALID_COOKIE;
        if (SUCCEEDED(src->AdviseSink(IID_ITfKeyTraceEventSink, static_cast<ITfKeyTraceEventSink*>(this), &cookie))) {
            key_trace_sink_cookie_ = cookie;
        }
        src->Release();
    }
}

void XingYuTextService::UninitKeyTraceSink() {
    if (key_trace_sink_cookie_ == TF_INVALID_COOKIE) return;
    DWORD cookie = key_trace_sink_cookie_;
    key_trace_sink_cookie_ = TF_INVALID_COOKIE;
    if (!thread_mgr_) return;
    ITfSource* src = nullptr;
    if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfSource, reinterpret_cast<void**>(&src))) && src) {
        src->UnadviseSink(cookie);
        src->Release();
    }
}

void XingYuTextService::EnsureSharedState() {
    if (!shm_view_) {
        std::wstring name = xingyu::ipc::GetSessionStateShmName();
        shm_handle_ = OpenFileMappingW(FILE_MAP_READ, FALSE, name.c_str());
        if (shm_handle_) {
            shm_view_ = static_cast<const xingyu::ipc::SharedImeState*>(
                MapViewOfFile(shm_handle_, FILE_MAP_READ, 0, 0, sizeof(xingyu::ipc::SharedImeState)));
            if (!shm_view_) {
                CloseHandle(shm_handle_);
                shm_handle_ = nullptr;
            }
        }
    }
    if (!hk_shm_view_) {
        std::wstring hk_name = xingyu::ipc::GetSessionHotkeysShmName();
        hk_shm_handle_ = OpenFileMappingW(FILE_MAP_READ, FALSE, hk_name.c_str());
        if (hk_shm_handle_) {
            hk_shm_view_ = static_cast<const xingyu::ipc::SharedHotkeyTable*>(
                MapViewOfFile(hk_shm_handle_, FILE_MAP_READ, 0, 0, sizeof(xingyu::ipc::SharedHotkeyTable)));
            if (!hk_shm_view_) {
                CloseHandle(hk_shm_handle_);
                hk_shm_handle_ = nullptr;
            }
        }
    }
}

void XingYuTextService::CloseSharedState() {
    if (shm_view_) { UnmapViewOfFile(shm_view_); shm_view_ = nullptr; }
    if (shm_handle_) { CloseHandle(shm_handle_); shm_handle_ = nullptr; }
    last_shm_seq_ = 0;
    if (hk_shm_view_) { UnmapViewOfFile(hk_shm_view_); hk_shm_view_ = nullptr; }
    if (hk_shm_handle_) { CloseHandle(hk_shm_handle_); hk_shm_handle_ = nullptr; }
    last_hk_shm_seq_ = 0;
}

void XingYuTextService::SyncHotkeyTable() {
    if (!hk_shm_view_) EnsureSharedState();
    if (!hk_shm_view_ || hk_shm_view_->version != xingyu::ipc::kHotkeysShmVersion) return;
    for (int tries = 0; tries < 4; ++tries) {
        LONG s1 = ReadAcquire(&hk_shm_view_->seqlock);
        if ((s1 & 1) != 0) {
            YieldProcessor();
            continue;
        }
        if (s1 == last_hk_shm_seq_) return;
        LONG cnt = ReadNoFence(&hk_shm_view_->count);
        if (cnt < 0) cnt = 0;
        if (cnt > static_cast<LONG>(xingyu::ipc::kMaxSharedHotkeys)) {
            cnt = static_cast<LONG>(xingyu::ipc::kMaxSharedHotkeys);
        }
        uint32_t tmp[xingyu::ipc::kMaxSharedHotkeys]{};
        for (LONG i = 0; i < cnt; ++i) {
            tmp[i] = hk_shm_view_->entries[i];
        }
        MemoryBarrier();
        LONG s2 = ReadAcquire(&hk_shm_view_->seqlock);
        if (s1 == s2) {
            last_hk_shm_seq_ = s1;
            cached_hotkey_count_ = static_cast<uint32_t>(cnt);
            for (uint32_t i = 0; i < cached_hotkey_count_; ++i) {
                cached_hotkeys_[i] = tmp[i];
            }
            return;
        }
    }
}

bool XingYuTextService::MatchesConfiguredHotkey(UINT vk, bool ctrl, bool shift, bool alt, bool caps_on) const {
    bool composing = cached_composing_ || HasInflightReplay();
    for (uint32_t i = 0; i < cached_hotkey_count_ && i < xingyu::ipc::kMaxSharedHotkeys; ++i) {
        uint32_t e = cached_hotkeys_[i];
        if ((e & xingyu::ipc::kHkVkMask) != vk) continue;
        bool need_c = (e & xingyu::ipc::kHkModCtrl) != 0;
        bool need_s = (e & xingyu::ipc::kHkModShift) != 0;
        bool need_a = (e & xingyu::ipc::kHkModAlt) != 0;
        if (ctrl != need_c || shift != need_s || alt != need_a) continue;
        uint32_t scope = (e & xingyu::ipc::kHkScopeMask) >> xingyu::ipc::kHkScopeShift;
        if (scope == xingyu::ipc::kHkScopeGlobal) return true;
        if (scope == xingyu::ipc::kHkScopeComposing && composing) return true;
        if (scope == xingyu::ipc::kHkScopeComposingChinese && composing && !cached_ja_mode_) return true;
        if (scope == xingyu::ipc::kHkScopeIdleChinese) {
            bool plain_shift_alpha = (!need_c && !need_a && need_s && vk >= 'A' && vk <= 'Z');
            if (!composing && !cached_ascii_mode_ && !cached_ja_mode_) {
                if (!plain_shift_alpha || !caps_on) return true;
            } else if (composing && cached_radical_mode_ && !plain_shift_alpha) {
                // R2-01/R2-01b: Allow custom Ctrl/Alt/Fn toggle_radical hotkeys to toggle Radical mode OFF cleanly
                return true;
            }
        }
    }
    return false;
}

void XingYuTextService::SyncSharedState() {
    SyncHotkeyTable();
    if (!shm_view_) EnsureSharedState();
    if (!shm_view_ || shm_view_->version != xingyu::ipc::kProtocolVersion) return;
    // IPC02: Strictly READ-ONLY seqlock snapshot (NEVER use Interlocked* on FILE_MAP_READ!)
    for (int tries = 0; tries < 4; ++tries) {
        LONG s1 = ReadAcquire(&shm_view_->seqlock);
        if ((s1 & 1) != 0) {
            YieldProcessor();
            continue;
        }
        if (s1 == last_shm_seq_) return;
        uint32_t flags = static_cast<uint32_t>(ReadNoFence(&shm_view_->state_flags));
        bool raw_comp = ReadNoFence(&shm_view_->is_composing) != 0;
        uint32_t rev = static_cast<uint32_t>(ReadNoFence(&shm_view_->state_revision));
        LONG owner_sid = ReadNoFence(&shm_view_->owner_session_id);
        LONG owner_pid = ReadNoFence(&shm_view_->owner_pid);
        MemoryBarrier();
        LONG s2 = ReadAcquire(&shm_view_->seqlock);
        if (s1 == s2) {
            last_shm_seq_ = s1;
            // W04D: Require BOTH owner_pid and owner_session_id match to eliminate cross-PID hash collisions!
            bool is_owner = (owner_pid == static_cast<LONG>(GetCurrentProcessId()) &&
                             owner_sid == static_cast<LONG>(session_id_));
            // FG02 / FG04: Never promote focus_synced_ via SHM; when ownership is lost also invalidate
            // notify_hwnd_registered_ & has_sent_caret_ so re-acquiring ownership always re-registers!
            if (!is_owner) {
                focus_synced_ = false;
                notify_hwnd_registered_ = false;
                has_sent_caret_ = false;
            }
            // FG02: Require focus_synced_ so stale-epoch SHM never resurrects cached_composing_ after IPC recovery!
            bool comp = raw_comp && is_owner && focus_synced_;
            uint32_t ep_before = doc_epoch_;
            ApplyStateFlags(flags, comp, rev);
            if (!thread_mgr_) return;
            // F05 + R12 + B4: Re-check live !cached_composing_ & doc_epoch_ after ApplyStateFlags/SetValue re-entrancy!
            if (doc_epoch_ == ep_before && !cached_composing_ &&
                (composition_ != nullptr ||
                 cand_elem_id_ != TF_INVALID_UIELEMENTID ||
                 reading_elem_id_ != TF_INVALID_UIELEMENTID)) {
                uint32_t orig_doc_epoch = doc_epoch_;
                ITfComposition* orig_comp = composition_;
                ITfContext* orig_comp_ctx = composition_ctx_;
                EndUiElements();
                if (thread_mgr_ &&
                    doc_epoch_ == orig_doc_epoch &&
                    composition_ == orig_comp &&
                    composition_ctx_ == orig_comp_ctx) {
                    EndActiveComposition();
                }
                if (thread_mgr_) UpdateAiPollTimer();
            }
            return;
        }
    }
}

void XingYuTextService::TryLaunchServerThrottled() {
    ULONGLONG now = GetTickCount64();
    if (last_launch_tick_ != 0 && (now - last_launch_tick_) < 5000) return;
    last_launch_tick_ = now;

    // Never attempt spawning server from an AppContainer sandbox
    HANDLE tok = nullptr;
    if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &tok)) {
        DWORD is_ac = 0, len = 0;
        bool in_ac = GetTokenInformation(tok, TokenIsAppContainer, &is_ac, sizeof(is_ac), &len) && is_ac != 0;
        CloseHandle(tok);
        if (in_ac) return;
    }

    wchar_t dll_path[1024]{};
    DWORD n = GetModuleFileNameW(g_hinst, dll_path, static_cast<DWORD>(std::size(dll_path)));
    if (n == 0 || n >= std::size(dll_path)) return;

    // P0-04: Offload CreateProcessW + filesystem probes off the host UI thread with DLL lifetime pinning!
    HMODULE pinned = nullptr;
    if (!GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            reinterpret_cast<LPCWSTR>(&LaunchServerThreadProc),
            &pinned)) {
        return;
    }
    auto* task = new (std::nothrow) LaunchServerTask{ pinned, std::wstring(dll_path, n) };
    if (!task) {
        FreeLibrary(pinned);
        return;
    }
    ++g_dll_ref_count;
    HANDLE th = CreateThread(nullptr, 0, LaunchServerThreadProc, task, 0, nullptr);
    if (!th) {
        --g_dll_ref_count;
        delete task;
        FreeLibrary(pinned);
        return;
    }
    CloseHandle(th);
}

bool XingYuTextService::EnsurePipe() {
    if (pipe_ != INVALID_HANDLE_VALUE) return true;
    if (!io_event_) return false;
    ULONGLONG start_tick = GetTickCount64();
    if (pipe_backoff_until_ != 0 && start_tick < pipe_backoff_until_) {
        return false;
    }
    std::wstring pipe_name = xingyu::ipc::GetSessionPipeName();
    // PERF-01 + TSF01: Tolerate transient high-CPU scheduling jitter within a bounded 240ms total budget,
    // and compute the backoff deadline AFTER retries finish so backoff is never pre-expired!
    constexpr ULONGLONG kEnsurePipeBudgetMs = 240;
    for (int tries = 0; tries < 4; ++tries) {
        pipe_ = CreateFileW(
            pipe_name.c_str(),
            FILE_GENERIC_READ | FILE_WRITE_DATA | FILE_WRITE_ATTRIBUTES,
            0, nullptr, OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
            nullptr);
        if (pipe_ != INVALID_HANDLE_VALUE) break;
        DWORD err = GetLastError();
        if (err == ERROR_PIPE_BUSY && tries < 3) {
            ULONGLONG elapsed = GetTickCount64() - start_tick;
            if (elapsed < kEnsurePipeBudgetMs) {
                DWORD rem = static_cast<DWORD>(kEnsurePipeBudgetMs - elapsed);
                WaitNamedPipeW(pipe_name.c_str(), rem < 80 ? rem : 80);
                continue;
            }
        }
        ULONGLONG fail_now = GetTickCount64();
        if (err == ERROR_FILE_NOT_FOUND) {
            TryLaunchServerThrottled();
            pipe_backoff_until_ = fail_now + kPipeLaunchBackoffMs;
        } else {
            pipe_backoff_until_ = fail_now + kPipeBackoffMs;
        }
        return false;
    }
    pipe_backoff_until_ = 0;
    // R2-07: Only reset last_acked_commit_seq_ when the named pipe connects to a DIFFERENT server PID
    // (server restart); preserve ack cursor across transient pipe reconnects to the SAME server!
    DWORD srv_pid = 0;
    if (GetNamedPipeServerProcessId(pipe_, &srv_pid) && srv_pid != 0) {
        if (last_pipe_server_pid_ != 0 && last_pipe_server_pid_ != srv_pid) {
            last_acked_commit_seq_ = 0;
            server_supports_key_with_caret_ = false;
        }
        last_pipe_server_pid_ = srv_pid;
    }
    DWORD mode = PIPE_READMODE_BYTE;
    SetNamedPipeHandleState(pipe_, &mode, nullptr, nullptr);
    return true;
}

void XingYuTextService::ClosePipe() {
    if (pipe_ != INVALID_HANDLE_VALUE) {
        CancelIoEx(pipe_, nullptr);
        CloseHandle(pipe_);
        pipe_ = INVALID_HANDLE_VALUE;
    }
    has_sent_caret_ = false;
    // W12 + R06: Always re-register notification HWND & re-verify KeyWithCaret capability on every new pipe connection!
    notify_hwnd_registered_ = false;
    server_supports_key_with_caret_ = false;
}

bool XingYuTextService::PipeWriteExact(const void* buf, size_t len, ULONGLONG deadline_tick) {
    const auto* p = static_cast<const uint8_t*>(buf);
    size_t done = 0;
    while (done < len) {
        ULONGLONG now = GetTickCount64();
        if (now >= deadline_tick) { ClosePipe(); return false; }
        DWORD wait_ms = static_cast<DWORD>(deadline_tick - now);
        OVERLAPPED ov{};
        ov.hEvent = io_event_;
        ResetEvent(io_event_);
        DWORD written = 0;
        BOOL ok = WriteFile(pipe_, p + done, static_cast<DWORD>(len - done), &written, &ov);
        if (!ok) {
            if (GetLastError() != ERROR_IO_PENDING) { ClosePipe(); return false; }
            if (WaitForSingleObject(io_event_, wait_ms) != WAIT_OBJECT_0) {
                CancelIoEx(pipe_, &ov);
                DWORD dummy = 0;
                GetOverlappedResult(pipe_, &ov, &dummy, TRUE);
                ClosePipe();
                return false;
            }
            if (!GetOverlappedResult(pipe_, &ov, &written, FALSE)) { ClosePipe(); return false; }
        }
        if (written == 0) { ClosePipe(); return false; }
        done += written;
    }
    return true;
}

bool XingYuTextService::PipeReadExact(void* buf, size_t len, ULONGLONG deadline_tick) {
    auto* p = static_cast<uint8_t*>(buf);
    size_t done = 0;
    while (done < len) {
        ULONGLONG now = GetTickCount64();
        if (now >= deadline_tick) { ClosePipe(); return false; }
        DWORD wait_ms = static_cast<DWORD>(deadline_tick - now);
        OVERLAPPED ov{};
        ov.hEvent = io_event_;
        ResetEvent(io_event_);
        DWORD rd = 0;
        BOOL ok = ReadFile(pipe_, p + done, static_cast<DWORD>(len - done), &rd, &ov);
        if (!ok) {
            if (GetLastError() != ERROR_IO_PENDING) { ClosePipe(); return false; }
            if (WaitForSingleObject(io_event_, wait_ms) != WAIT_OBJECT_0) {
                CancelIoEx(pipe_, &ov);
                DWORD dummy = 0;
                GetOverlappedResult(pipe_, &ov, &dummy, TRUE);
                ClosePipe();
                return false;
            }
            if (!GetOverlappedResult(pipe_, &ov, &rd, FALSE)) { ClosePipe(); return false; }
        }
        if (rd == 0) { ClosePipe(); return false; }
        done += rd;
    }
    return true;
}

XingYuTextService::IpcReply XingYuTextService::RoundTrip(
    xingyu::ipc::MsgType type, const void* payload, uint32_t payload_len, uint32_t extra_flags) {
    IpcReply reply{};
    bool had_existing_pipe = (pipe_ != INVALID_HANDLE_VALUE);
    bool any_write_sent = false;

    xingyu::ipc::RequestHeader hdr{};
    hdr.version = xingyu::ipc::kProtocolVersion;
    hdr.type = static_cast<uint32_t>(type);
    hdr.session_id = session_id_;
    hdr.context_epoch = context_epoch_;
    hdr.seq = ++seq_;
    hdr.ui_policy = static_cast<uint32_t>(ui_policy_);
    hdr.flags = extra_flags;
    static_assert(offsetof(xingyu::ipc::KeyWithCaretPayload, keycode) == offsetof(xingyu::ipc::KeyPayload, keycode) &&
                  offsetof(xingyu::ipc::KeyWithCaretPayload, mask) == offsetof(xingyu::ipc::KeyPayload, mask),
                  "KeyWithCaretPayload prefix must match KeyPayload ABI");
    auto build_wire_buf = [&](bool downgrade_caret_payload) -> std::vector<uint8_t> {
        xingyu::ipc::RequestHeader req_hdr = hdr;
        uint32_t req_len = payload_len;
        if (downgrade_caret_payload &&
            type == xingyu::ipc::MsgType::KeyDown &&
            (req_hdr.flags & xingyu::ipc::kReqFlagHasCaretRect) != 0 &&
            req_len == sizeof(xingyu::ipc::KeyWithCaretPayload)) {
            req_hdr.flags &= ~xingyu::ipc::kReqFlagHasCaretRect;
            req_len = sizeof(xingyu::ipc::KeyPayload);
        }
        req_hdr.payload_bytes = req_len;
        std::vector<uint8_t> buf(sizeof(req_hdr) + req_len);
        std::memcpy(buf.data(), &req_hdr, sizeof(req_hdr));
        if (payload && req_len > 0) {
            std::memcpy(buf.data() + sizeof(req_hdr), payload, req_len);
        }
        return buf;
    };
    bool sent_caret_payload =
        (type == xingyu::ipc::MsgType::KeyDown &&
         (hdr.flags & xingyu::ipc::kReqFlagHasCaretRect) != 0 &&
         payload_len == sizeof(xingyu::ipc::KeyWithCaretPayload));
    std::vector<uint8_t> out = build_wire_buf(false);
    DWORD total_timeout_ms = (type == xingyu::ipc::MsgType::OpenSettings ||
                              type == xingyu::ipc::MsgType::FocusIn ||
                              type == xingyu::ipc::MsgType::FocusOut ||
                              type == xingyu::ipc::MsgType::UpdateCaretRect ||
                              type == xingyu::ipc::MsgType::GetSnapshot)
        ? kPipePollTimeoutMs
        : kPipeTimeoutMs;
    ULONGLONG deadline = GetTickCount64() + total_timeout_ms;
    auto has_time_left = [&]() -> bool {
        return GetTickCount64() < deadline;
    };
    auto make_failed = [&]() -> IpcReply {
        IpcReply f{};
        f.write_sent = any_write_sent;
        return f;
    };

    // W04: Allow 1 fresh-pipe retry with the SAME hdr.seq within remaining deadline on:
    // - Write failure on a previously-open handle, OR
    // - Read failure (header/body) on server-deduped / idempotent requests so committed text is never lost!
    bool can_retry_on_read_fail =
        type == xingyu::ipc::MsgType::KeyDown ||
        type == xingyu::ipc::MsgType::KeyUp ||
        type == xingyu::ipc::MsgType::GetSnapshot ||
        type == xingyu::ipc::MsgType::UpdateCaretRect ||
        type == xingyu::ipc::MsgType::RegisterNotifyHwnd ||
        type == xingyu::ipc::MsgType::SetUiPolicy ||
        type == xingyu::ipc::MsgType::CancelComposition ||
        type == xingyu::ipc::MsgType::FocusOut;

    bool is_non_critical_query = (type == xingyu::ipc::MsgType::UpdateCaretRect ||
                                  type == xingyu::ipc::MsgType::GetSnapshot);
    auto set_transient_backoff = [&]() {
        if (!is_non_critical_query) {
            pipe_backoff_until_ = GetTickCount64() + kPipeBackoffMs;
        }
    };

    for (int attempt = 0; attempt < 2; ++attempt) {
        reply = {};
        if (!EnsurePipe()) return make_failed();
        // R06 + R06a: After reconnect, rebuild payload without 24-byte KeyWithCaretPayload unless server re-confirmed capability!
        if (attempt > 0 && !server_supports_key_with_caret_) {
            out = build_wire_buf(true);
            sent_caret_payload = false;
        }
        if (!has_time_left()) {
            ClosePipe();
            set_transient_backoff();
            return make_failed();
        }
        if (!PipeWriteExact(out.data(), out.size(), deadline)) {
            ClosePipe();
            if (attempt == 0 && had_existing_pipe && has_time_left()) {
                had_existing_pipe = false;
                continue;
            }
            set_transient_backoff();
            return make_failed();
        }
        any_write_sent = true;
        reply.write_sent = true;

        xingyu::ipc::ResponseHeader rh{};
        if (!has_time_left() || !PipeReadExact(&rh, sizeof(rh), deadline)) {
            ClosePipe();
            if (attempt == 0 && can_retry_on_read_fail && has_time_left()) {
                had_existing_pipe = false;
                continue;
            }
            set_transient_backoff();
            return make_failed();
        }
        if (rh.version != xingyu::ipc::kProtocolVersion ||
            rh.commit_bytes > kMaxIpcStringBytes ||
            rh.preedit_bytes > kMaxIpcStringBytes ||
            rh.snapshot_bytes > kMaxIpcStringBytes) {
            ClosePipe();
            set_transient_backoff();
            return make_failed();
        }

        reply.used_caret_payload = sent_caret_payload;
        reply.handled = (rh.handled != 0);
        reply.is_composing = (rh.is_composing != 0);
        reply.state_flags = rh.state_flags;
        reply.state_revision = rh.state_revision;

        // W04 + R2-11: Unconditionally ClosePipe() on ANY timeout or partial read; share absolute deadline across chunks!
        bool body_ok = true;
        if (rh.commit_bytes > 0) {
            reply.commit_utf8.resize(rh.commit_bytes);
            if (!has_time_left() || !PipeReadExact(reply.commit_utf8.data(), rh.commit_bytes, deadline)) body_ok = false;
        }
        if (body_ok && rh.preedit_bytes > 0) {
            reply.preedit_utf8.resize(rh.preedit_bytes);
            if (!has_time_left() || !PipeReadExact(reply.preedit_utf8.data(), rh.preedit_bytes, deadline)) body_ok = false;
        }
        if (body_ok && rh.snapshot_bytes > 0) {
            reply.snapshot_json.resize(rh.snapshot_bytes);
            if (!has_time_left() || !PipeReadExact(reply.snapshot_json.data(), rh.snapshot_bytes, deadline)) body_ok = false;
        }
        if (!body_ok) {
            ClosePipe();
            if (attempt == 0 && can_retry_on_read_fail && has_time_left()) {
                had_existing_pipe = false;
                continue;
            }
            set_transient_backoff();
            return make_failed();
        }
        pipe_backoff_until_ = 0;
        reply.ok = true;
        return reply;
    }
    return make_failed();
}

void XingYuTextService::InvalidateSensCache() {
    sens_handoff_valid_ = false;
    sens_handoff_ctx_ = nullptr;
    sens_handoff_doc_epoch_ = 0;
    sens_handoff_wp_ = 0;
    sens_handoff_lp_ = 0;
    sens_handoff_us_ = 0;
    sens_handoff_val_ = ContextSensitivity::Unverified;
}

XingYuTextService::ContextSensitivity XingYuTextService::QueryContextSensitivity(ITfContext* pic) {
    if (!pic) return ContextSensitivity::Normal;
    ITfCompartmentMgr* cm = nullptr;
    bool disabled = false;
    if (SUCCEEDED(pic->QueryInterface(IID_ITfCompartmentMgr, reinterpret_cast<void**>(&cm))) && cm) {
        ITfCompartment* comp = nullptr;
        if (SUCCEEDED(cm->GetCompartment(GUID_COMPARTMENT_KEYBOARD_DISABLED, &comp)) && comp) {
            VARIANT v{};
            VariantInit(&v);
            if (SUCCEEDED(comp->GetValue(&v)) && v.vt == VT_I4 && v.lVal != 0) disabled = true;
            VariantClear(&v);
            comp->Release();
        }
        if (!disabled && SUCCEEDED(cm->GetCompartment(GUID_COMPARTMENT_EMPTYCONTEXT, &comp)) && comp) {
            VARIANT v{};
            VariantInit(&v);
            if (SUCCEEDED(comp->GetValue(&v)) && v.vt == VT_I4 && v.lVal != 0) disabled = true;
            VariantClear(&v);
            comp->Release();
        }
        cm->Release();
    }
    if (disabled) return ContextSensitivity::PasswordOrDisabled;
    // Separate confirmed PasswordOrDisabled (blocks IME) from busy/Unverified (blocks AI upload ONLY, never drops local typing!)
    ScopeQueryResult qres = ScopeQueryResult::Failed;
    auto* ses = new (std::nothrow) CheckInputScopeEditSession(pic);
    HRESULT hr = E_OUTOFMEMORY;
    HRESULT hr_ses = E_FAIL;
    if (ses) {
        hr = pic->RequestEditSession(client_id_, ses, TF_ES_SYNC | TF_ES_READ, &hr_ses);
        qres = ses->Result();
        ses->Release();
    }
    if (SUCCEEDED(hr) && SUCCEEDED(hr_ses)) {
        if (qres == ScopeQueryResult::Sensitive) return ContextSensitivity::PasswordOrDisabled;
        if (qres == ScopeQueryResult::NonSensitive) return ContextSensitivity::Normal;
    }
    return ContextSensitivity::Unverified;
}

bool XingYuTextService::IsContextInFocusedDoc(ITfContext* pic) const {
    if (!pic || !thread_mgr_) return false;
    ITfDocumentMgr* dm = nullptr;
    ITfDocumentMgr* focus_dm = nullptr;
    bool match = false;
    if (SUCCEEDED(pic->GetDocumentMgr(&dm)) && dm) {
        if (SUCCEEDED(thread_mgr_->GetFocus(&focus_dm)) && focus_dm) {
            match = (dm == focus_dm);
            focus_dm->Release();
        }
        dm->Release();
    }
    return match;
}

bool XingYuTextService::ShouldEatKeyDown(
    ITfContext* pic, WPARAM wParam, LPARAM lParam, const BYTE ks[256], bool is_test_phase, ContextSensitivity* out_sens) {
    SyncSharedState();
    if (!thread_mgr_) return false;
    // PERF-01: When idle and the IPC pipe is temporarily backed off (server restarting or saturated),
    // do NOT eat keys in OnTestKeyDown — let them pass straight through as native host input so typing never goes dead!
    if (!cached_composing_ && !HasInflightReplay() &&
        pipe_ == INVALID_HANDLE_VALUE && pipe_backoff_until_ != 0 &&
        GetTickCount64() < pipe_backoff_until_) {
        InvalidateSensCache();
        return false;
    }
    ContextSensitivity sens = ContextSensitivity::Unverified;
    if (!is_test_phase) {
        // SEC01 / P0-05 / PERF-01: Single-use intra-keystroke handoff using high-res QPC (250ms window) for exact tuple!
        // Include ContextSensitivity::Unverified too (still blocks AI via W06!) so apps without InputScope avoid double TF_ES_SYNC!
        int64_t now_us = NowMicros();
        bool hit = sens_handoff_valid_ &&
            sens_handoff_ctx_ == pic &&
            sens_handoff_doc_epoch_ == doc_epoch_ &&
            sens_handoff_wp_ == wParam &&
            sens_handoff_lp_ == lParam &&
            (now_us - sens_handoff_us_) >= 0 &&
            (now_us - sens_handoff_us_) <= kSensHandoffWindowUs;
        ContextSensitivity handed = sens_handoff_val_;
        InvalidateSensCache();
        sens = hit ? handed : QueryContextSensitivity(pic);
    } else {
        InvalidateSensCache();
        sens = QueryContextSensitivity(pic);
    }
    if (out_sens) *out_sens = sens;
    if (sens == ContextSensitivity::PasswordOrDisabled) return false;
    UINT vk = static_cast<UINT>(wParam);
    // R05b1: Let our own SendInput-replayed idle control/navigation key pass straight through to the host!
    if (passthrough_injected_vk_ != 0) {
        ULONGLONG now = GetTickCount64();
        if (now > passthrough_injected_until_) {
            passthrough_injected_vk_ = 0;
            passthrough_injected_until_ = 0;
        } else if (vk == passthrough_injected_vk_) {
            if (is_test_phase) {
                passthrough_injected_vk_ = 0;
                passthrough_injected_until_ = 0;
            }
            return false;
        }
    }
    if ((ks[VK_LWIN] & 0x80) || (ks[VK_RWIN] & 0x80) || vk == VK_LWIN || vk == VK_RWIN) return false;
    if (vk == VK_SHIFT || vk == VK_LSHIFT || vk == VK_RSHIFT) return false;
    if (vk == VK_CONTROL || vk == VK_LCONTROL || vk == VK_RCONTROL) return false;
    if (vk == VK_MENU || vk == VK_LMENU || vk == VK_RMENU) return false;
    if (vk == VK_CAPITAL) return false;

    bool ctrl = (ks[VK_CONTROL] & 0x80) != 0;
    bool shift = (ks[VK_SHIFT] & 0x80) != 0;
    bool alt = (ks[VK_MENU] & 0x80) != 0;
    bool caps_on = (ks[VK_CAPITAL] & 0x01) != 0;

    auto finish = [&](bool eat) -> bool {
        if (is_test_phase && eat) {
            sens_handoff_valid_ = true;
            sens_handoff_ctx_ = pic;
            sens_handoff_doc_epoch_ = doc_epoch_;
            sens_handoff_wp_ = wParam;
            sens_handoff_lp_ = lParam;
            sens_handoff_us_ = NowMicros();
            sens_handoff_val_ = sens;
        }
        return eat;
    };

    // User-customizable hotkeys (synced <5ns read-only from SharedHotkeyTable; supports Ctrl/Alt/Shift/F1-F12/Tab!)
    if (MatchesConfiguredHotkey(vk, ctrl, shift, alt, caps_on)) {
        return finish(true);
    }

    if (alt) return false;

    // R05b + R05b1-B: While queued replay keys or an in-flight self-injected nav/control key are active,
    // treat composition as potentially active so incoming keys stay ordered behind the replay queue!
    if (cached_composing_ || HasInflightReplay()) {
        if (ctrl) return false;
        if ((vk >= 'A' && vk <= 'Z') || (vk >= '0' && vk <= '9')) return finish(true);
        if (IsActiveNumpadInputVk(vk, ks)) return finish(true);
        switch (vk) {
        case VK_SPACE: case VK_RETURN: case VK_BACK: case VK_ESCAPE: case VK_TAB:
        case VK_LEFT: case VK_RIGHT: case VK_UP: case VK_DOWN:
        case VK_PRIOR: case VK_NEXT: case VK_HOME: case VK_END: case VK_DELETE:
        case VK_F2:
            return finish(true);
        case VK_F6: case VK_F7: case VK_F8: case VK_F9: case VK_F10:
            // TSF01: Eat Japanese script conversion keys ONLY in active Japanese composition with no modifiers!
            return finish(cached_ja_mode_ && !shift && !ctrl);
        case VK_OEM_1: case VK_OEM_2: case VK_OEM_3: case VK_OEM_4: case VK_OEM_5:
        case VK_OEM_6: case VK_OEM_7: case VK_OEM_COMMA: case VK_OEM_PERIOD:
        case VK_OEM_MINUS: case VK_OEM_PLUS:
            return finish(true);
        default:
            return false;
        }
    }

    if (ctrl) return false;
    // Caps Lock ON -> instant uppercase English pass-through when idle!
    if (caps_on) return false;
    // FG02: If FocusIn has not yet synced ownership for this window, let the first lowercase letter
    // enter OnKeyDown so server auto-takeover runs focus_app(this_app) instead of inheriting another app's ASCII mode!
    if (cached_ascii_mode_) {
        return finish(!focus_synced_ && !shift && vk >= 'A' && vk <= 'Z');
    }
    if (!shift && vk >= 'A' && vk <= 'Z') return finish(true);
    // BUG-MIX-01: When builtin engine is active, idle Shift+A..Z starts mixed CN+EN / tech token composition
    // (customizable toggle_radical hotkey was already matched above via MatchesConfiguredHotkey!).
    if (shift && !cached_ja_mode_ && cached_mixed_upper_start_ && vk >= 'A' && vk <= 'Z') return finish(true);
    // BUG-WIN-DIG: After typing an idle literal digit (0-9), let '.' or ':' pass through as half-width ASCII when smart_punct_after_number is on.
    if (last_idle_digit_ && cached_smart_punct_num_ && !cached_ja_mode_ && !cached_full_shape_ &&
        ((vk == VK_OEM_PERIOD && !shift) || (vk == VK_OEM_1 && shift))) {
        return false;
    }
    if (!cached_ascii_punct_ && IsChinesePunctVk(vk, shift)) return finish(true);
    if (cached_full_shape_) {
        // TSF02 + NUMPAD01: Route ALL printable ASCII/OEM/active-Numpad keys to full-width converter
        if ((vk >= '0' && vk <= '9') || vk == VK_SPACE || IsActiveNumpadInputVk(vk, ks) ||
            vk == VK_OEM_1 || vk == VK_OEM_2 || vk == VK_OEM_3 || vk == VK_OEM_4 ||
            vk == VK_OEM_5 || vk == VK_OEM_6 || vk == VK_OEM_7 || vk == VK_OEM_8 ||
            vk == VK_OEM_102 || vk == VK_OEM_COMMA || vk == VK_OEM_PERIOD ||
            vk == VK_OEM_MINUS || vk == VK_OEM_PLUS ||
            IsChinesePunctVk(vk, shift) || (shift && vk >= 'A' && vk <= 'Z')) {
            return finish(true);
        }
    }
    return false;
}

void XingYuTextService::ApplyStateFlags(uint32_t flags, bool composing, uint32_t revision) {
    cached_composing_ = composing;
    cached_ascii_mode_ = (flags & xingyu::ipc::kRespFlagAsciiMode) != 0;
    cached_ascii_punct_ = (flags & xingyu::ipc::kRespFlagAsciiPunct) != 0;
    cached_full_shape_ = (flags & xingyu::ipc::kRespFlagFullShape) != 0;
    cached_ja_mode_ = (flags & xingyu::ipc::kRespFlagModeJa) != 0;
    cached_radical_mode_ = composing && ((flags & xingyu::ipc::kRespFlagRadicalMode) != 0);
    cached_shift_switch_ = (flags & xingyu::ipc::kRespFlagShiftSwitch) != 0;
    bool has_side_bits = (flags & (xingyu::ipc::kRespFlagShiftLeft | xingyu::ipc::kRespFlagShiftRight)) != 0;
    cached_lshift_switch_ = has_side_bits
        ? ((flags & xingyu::ipc::kRespFlagShiftLeft) != 0)
        : cached_shift_switch_;
    cached_rshift_switch_ = has_side_bits
        ? ((flags & xingyu::ipc::kRespFlagShiftRight) != 0)
        : cached_shift_switch_;
    cached_ctrl_switch_ = (flags & xingyu::ipc::kRespFlagCtrlSwitch) != 0;
    cached_ai_loading_ = (flags & xingyu::ipc::kRespFlagAiLoading) != 0;
    cached_no_inline_preedit_ = (flags & xingyu::ipc::kRespFlagNoInlinePreedit) != 0;
    cached_smart_punct_num_ = (flags & xingyu::ipc::kRespFlagSmartPunctNum) != 0;
    cached_mixed_upper_start_ = (flags & xingyu::ipc::kRespFlagMixedUpperStart) != 0;
    server_supports_key_with_caret_ = (flags & xingyu::ipc::kRespFlagCapKeyWithCaret) != 0;
    if (revision > 0) last_revision_ = revision;

    if (langbar_btn_) {
        langbar_btn_->SetStateFlags(flags);
        if (cached_ascii_mode_) {
            langbar_btn_->SetModeBadge(L'英', L"星语输入法（英文 · 左键切换 / 右键菜单）");
        } else if (flags & xingyu::ipc::kRespFlagModeJa) {
            langbar_btn_->SetModeBadge(L'あ', L"星语输入法（日语 · 左键切换 / 右键菜单）");
        } else if (flags & xingyu::ipc::kRespFlagModeTw) {
            langbar_btn_->SetModeBadge(L'繁', L"星语输入法（台湾正体 · 左键切换 / 右键菜单）");
        } else {
            langbar_btn_->SetModeBadge(L'中', L"星语输入法（中文 · 左键切换 / 右键菜单）");
        }
    }
    SyncInputModeCompartments();
}

void XingYuTextService::SyncInputModeCompartments() {
    // Publish GUID_COMPARTMENT_KEYBOARD_OPENCLOSE & GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION
    // (advertised via GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT) so DirectX/DXUT UI-Less games recognize
    // the active IME state (IMEUI_STATE_ON vs English) while keeping OPENCLOSE=1 for CUAS hotkey routing.
    if (!thread_mgr_ || client_id_ == TF_CLIENTID_NULL) return;
    if (in_compartment_sync_) {
        // B2 + R2-2: Mark dirty so outer pass re-writes OPENCLOSE & CONVERSION instead of latching stale state!
        comp_sync_dirty_ = true;
        compartment_synced_ = false;
        return;
    }
    auto desired_conv = [this]() -> LONG {
        return cached_ascii_mode_
            ? TF_CONVERSIONMODE_ALPHANUMERIC
            : (TF_CONVERSIONMODE_NATIVE |
               (cached_full_shape_ ? TF_CONVERSIONMODE_FULLSHAPE : 0) |
               (!cached_ascii_punct_ ? TF_CONVERSIONMODE_SYMBOL : 0));
    };
    const LONG open_close = 1;
    if (compartment_synced_ && open_close == last_open_close_ && desired_conv() == last_conv_mode_) {
        return;
    }
    // B1: Pin `this` in an outer RAII guard BEFORE CompGuard so ~CompGuard runs BEFORE Release()!
    struct SelfRefPin {
        XingYuTextService* s;
        explicit SelfRefPin(XingYuTextService* p) : s(p) { s->AddRef(); }
        ~SelfRefPin() { s->Release(); }
    } self_pin(this);
    in_compartment_sync_ = true;
    struct CompGuard { bool& f; ~CompGuard() { f = false; } } cg{ in_compartment_sync_ };

    compartment_synced_ = false;
    comp_sync_dirty_ = false;
    const uint64_t my_gen = comp_sync_gen_;
    ITfThreadMgr* local_tm = thread_mgr_;
    TfClientId local_cid = client_id_;
    local_tm->AddRef();
    ITfCompartmentMgr* cm = nullptr;
    if (SUCCEEDED(local_tm->QueryInterface(IID_ITfCompartmentMgr, reinterpret_cast<void**>(&cm))) && cm) {
        auto write_i4 = [&](REFGUID guid, LONG val) -> bool {
            ITfCompartment* comp = nullptr;
            if (FAILED(cm->GetCompartment(guid, &comp)) || !comp) return false;
            VARIANT v{};
            VariantInit(&v);
            v.vt = VT_I4;
            v.lVal = val;
            HRESULT hr = comp->SetValue(local_cid, &v);
            VariantClear(&v);
            comp->Release();
            return SUCCEEDED(hr);
        };
        // B2 + R2-2: Bounded retry loop handles re-entrant mode flips & focus/HIMC switches during SetValue!
        bool open_written = false;
        for (int pass = 0; pass < 3; ++pass) {
            if (comp_sync_gen_ != my_gen || thread_mgr_ != local_tm || client_id_ != local_cid) break;
            comp_sync_dirty_ = false;
            const uint32_t pass_epoch = doc_epoch_;
            if (!open_written) {
                if (!write_i4(GUID_COMPARTMENT_KEYBOARD_OPENCLOSE, open_close)) break;
                open_written = true;
                if (comp_sync_gen_ != my_gen || thread_mgr_ != local_tm || client_id_ != local_cid) break;
                if (comp_sync_dirty_ || doc_epoch_ != pass_epoch) {
                    open_written = false;
                    continue;
                }
            }
            const LONG conv_mode = desired_conv();
            if (!write_i4(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION, conv_mode)) break;
            if (comp_sync_gen_ != my_gen || thread_mgr_ != local_tm || client_id_ != local_cid) break;
            if (comp_sync_dirty_ || doc_epoch_ != pass_epoch) {
                open_written = false;
                continue;
            }
            if (desired_conv() == conv_mode) {
                last_open_close_ = open_close;
                last_conv_mode_ = conv_mode;
                compartment_synced_ = true;
                break;
            }
        }
        cm->Release();
    }
    local_tm->Release();
}

void XingYuTextService::BindLocalFocusDoc(ITfDocumentMgr* pdim) {
    InvalidateSensCache();
    if (active_doc_mgr_ != pdim) {
        if (active_doc_mgr_) { active_doc_mgr_->Release(); active_doc_mgr_ = nullptr; }
        if (pdim) {
            active_doc_mgr_ = pdim;
            active_doc_mgr_->AddRef();
        }
    }
    if (active_ctx_) { active_ctx_->Release(); active_ctx_ = nullptr; }
    if (active_doc_mgr_) {
        active_doc_mgr_->GetTop(&active_ctx_);
    }
    if (cand_elem_) cand_elem_->SetDocumentMgr(active_doc_mgr_);
    if (reading_elem_) reading_elem_->SetContext(active_ctx_);
}

void XingYuTextService::BindLocalContext(ITfContext* pic) {
    if (!pic) return;
    if (pic != active_ctx_) {
        InvalidateSensCache();
        // FG03 / FG07: Advance epochs BEFORE sending CancelComposition so server advances active_owner_epoch
        // atomically and preserves synced ownership for the new context!
        if (active_ctx_ != nullptr) {
            EndUiElements();
            ResetHostDrawProbes();
            ui_policy_ = xingyu::ipc::UiPolicy::Unknown;
            EndActiveComposition();
            ++context_epoch_;
            ++doc_epoch_;
            last_acked_commit_seq_ = 0;
            pending_mouse_drain_ = false;
            cached_composing_ = false;
            cached_ai_loading_ = false;
            bool was_synced = focus_synced_ || pipe_ != INVALID_HANDLE_VALUE;
            focus_synced_ = false;
            has_sent_caret_ = false;
            CancelPendingModifierTaps();
            UpdateAiPollTimer();
            if (was_synced) {
                uint32_t cancel_flags = 0u;
                auto next_sens = QueryContextSensitivity(pic);
                if (next_sens == ContextSensitivity::PasswordOrDisabled) {
                    cancel_flags |= xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked;
                } else if (next_sens == ContextSensitivity::Unverified) {
                    cancel_flags |= xingyu::ipc::kReqFlagUnverifiedAiBlocked;
                }
                uint32_t ep_after_inc = doc_epoch_;
                auto reply = RoundTrip(xingyu::ipc::MsgType::CancelComposition, nullptr, 0, cancel_flags);
                if (reply.ok && (reply.state_flags & xingyu::ipc::kRespFlagIsOwner) != 0) {
                    focus_synced_ = true;
                    ApplyStateFlags(reply.state_flags, reply.is_composing, reply.state_revision);
                }
                // B4: Bail cleanly if re-entrant Deactivate or focus/epoch change occurred during ApplyStateFlags!
                if (!thread_mgr_ || doc_epoch_ != ep_after_inc) return;
            }
        } else if (composition_ctx_ && composition_ctx_ != pic) {
            EndActiveComposition();
        }
        if (active_ctx_) active_ctx_->Release();
        active_ctx_ = pic;
        active_ctx_->AddRef();
        DropPendingCommitsForOtherContext();
        if (reading_elem_) reading_elem_->SetContext(active_ctx_);
    }
    ITfDocumentMgr* dm = nullptr;
    if (SUCCEEDED(pic->GetDocumentMgr(&dm)) && dm) {
        if (active_doc_mgr_ != dm) {
            if (active_doc_mgr_) active_doc_mgr_->Release();
            active_doc_mgr_ = dm;
            active_doc_mgr_->AddRef();
        }
        if (cand_elem_) cand_elem_->SetDocumentMgr(active_doc_mgr_);
        dm->Release();
    }
}

void XingYuTextService::SendFocusIn(ITfDocumentMgr* pdim) {
    ++context_epoch_;
    ++doc_epoch_;
    ++comp_gen_;
    last_acked_commit_seq_ = 0;
    pending_mouse_drain_ = false;
    ResetHostDrawProbes();
    ui_policy_ = xingyu::ipc::UiPolicy::Unknown;
    last_ui_revision_ = 0;
    has_sent_caret_ = false;
    notify_hwnd_registered_ = false;
    // B6: Always refresh OPENCLOSE/CONVERSION on focus regain (games/CUAS apps may alter HIMC between chat boxes!)
    compartment_synced_ = false;
    CancelPendingModifierTaps();
    poll_fail_streak_ = 0;
    focus_synced_ = false;

    BindLocalFocusDoc(pdim);

    // W01 / W06: Tell server both foreground-thread verification AND initial context sensitivity!
    uint32_t focus_flags = xingyu::ipc::kReqFlagFgAware |
        (IsCurrentThreadForeground(false) ? xingyu::ipc::kReqFlagForegroundThread : 0u);
    if (active_ctx_) {
        auto sens = QueryContextSensitivity(active_ctx_);
        if (sens == ContextSensitivity::PasswordOrDisabled) {
            focus_flags |= xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked;
        } else if (sens == ContextSensitivity::Unverified) {
            focus_flags |= xingyu::ipc::kReqFlagUnverifiedAiBlocked;
        }
    } else {
        // R404: No active ITfContext means we cannot commit text or verify non-password status — block AI/voice!
        focus_flags |= xingyu::ipc::kReqFlagUnverifiedAiBlocked;
    }
    DropPendingCommitsForOtherContext();
    auto reply = RoundTrip(
        xingyu::ipc::MsgType::FocusIn,
        proc_basename_utf8_.data(),
        static_cast<uint32_t>(proc_basename_utf8_.size()),
        focus_flags);
    // FG02: Only adopt server state flags when FocusIn actually acquired ownership (handled == true);
    // never overwrite local cached_ascii_mode_ with another app's state when rejected!
    if (reply.ok && reply.handled) {
        uint32_t ep_focus = doc_epoch_;
        focus_synced_ = true;
        ApplyStateFlags(reply.state_flags, reply.is_composing, reply.state_revision);
        if (!thread_mgr_ || doc_epoch_ != ep_focus) return;
        UpdateAiPollTimer();
        // W12: Register STA message window with server for instant native-TSF mouse-click commits
        EnsurePollWindow();
        if (poll_hwnd_) {
            uint64_t raw_h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(poll_hwnd_));
            auto nr = RoundTrip(xingyu::ipc::MsgType::RegisterNotifyHwnd, &raw_h, sizeof(raw_h));
            if (nr.ok && nr.handled) notify_hwnd_registered_ = true;
        }
    }
}

void XingYuTextService::SendFocusOut() {
    InvalidateSensCache();
    last_eaten_test_keydown_us_ = 0;
    bool need_ipc = focus_synced_ || cached_composing_ || pipe_ != INVALID_HANDLE_VALUE;
    EndUiElements();
    ResetHostDrawProbes();
    ui_policy_ = xingyu::ipc::UiPolicy::Unknown;
    EndActiveComposition();
    ++context_epoch_;
    ++doc_epoch_;
    last_acked_commit_seq_ = 0;
    pending_mouse_drain_ = false;
    ClearCommitRetry();
    DropPendingCommitsForOtherContext();
    last_ui_revision_ = 0;
    cached_composing_ = false;
    cached_radical_mode_ = false;
    cached_ai_loading_ = false;
    focus_synced_ = false;
    last_idle_digit_ = false;
    CancelPendingModifierTaps();
    UpdateAiPollTimer();
    if (need_ipc) {
        RoundTrip(xingyu::ipc::MsgType::FocusOut, nullptr, 0);
    }
    // P0-01: Release pipe handle on FocusOut so background desktop apps never exhaust server client slots!
    ClosePipe();
}

bool XingYuTextService::QueryCaretRect(
    ITfContext* pic, RECT& out_rc, bool force_query, bool ignore_host_draw, bool allow_chat_fallback) {
    out_rc = {};
    if (!pic || (!ignore_host_draw && ui_policy_ == xingyu::ipc::UiPolicy::HostDraw)) return false;
    ULONGLONG now = GetTickCount64();
    // PERF-GAME + T1: Throttle normal caret polls to 120ms once anchored, and use a short 25ms retry gap
    // while !has_sent_caret_ so async-layout hosts (Chromium/Electron/Word TF_E_NOLAYOUT on key #1) recover on key #2
    // without spamming synchronous TF_ES_SYNC twice on the exact same keystroke in games!
    ULONGLONG min_gap_ms = has_sent_caret_ ? 120ULL : 25ULL;
    if (!force_query && cached_composing_ &&
        last_caret_query_tick_ != 0 && (now - last_caret_query_tick_) < min_gap_ms) {
        return false;
    }
    last_caret_query_tick_ = now;
    RECT rc{};
    auto* ses = new (std::nothrow) CaretRectEditSession(pic, GetCompositionForContext(pic));
    if (!ses) return false;
    HRESULT hr_ses = S_OK;
    pic->RequestEditSession(client_id_, ses, TF_ES_SYNC | TF_ES_READ, &hr_ses);
    rc = ses->Rect();
    ses->Release();
    GUITHREADINFO gti{ sizeof(gti) };
    bool have_gti = (GetGUIThreadInfo(GetCurrentThreadId(), &gti) != FALSE);
    if (rc.left == 0 && rc.top == 0 && rc.right == 0 && rc.bottom == 0) {
        if (have_gti && gti.hwndCaret &&
            (gti.rcCaret.left != 0 || gti.rcCaret.top != 0 || gti.rcCaret.right != 0 || gti.rcCaret.bottom != 0)) {
            POINT tl{ gti.rcCaret.left, gti.rcCaret.top };
            POINT br{ gti.rcCaret.right, gti.rcCaret.bottom };
            ClientToScreen(gti.hwndCaret, &tl);
            ClientToScreen(gti.hwndCaret, &br);
            rc = { tl.x, tl.y, br.x, br.y };
        }
    }
    if (rc.left == 0 && rc.top == 0 && rc.right == 0 && rc.bottom == 0) {
        const DWORD self_pid = GetCurrentProcessId();
        HWND fg = GetForegroundWindow();
        DWORD fg_pid = 0;
        if (!(fg && GetWindowThreadProcessId(fg, &fg_pid) != 0 && fg_pid == self_pid)) {
            fg = nullptr;
        }
        HWND focus_hw = nullptr;
        if (have_gti && gti.hwndFocus) {
            DWORD foc_pid = 0;
            if (GetWindowThreadProcessId(gti.hwndFocus, &foc_pid) != 0 && foc_pid == self_pid) {
                focus_hw = gti.hwndFocus;
            }
        }
        // D7: Probe IMM32 candidate/composition anchor on same-process hwndFocus first, then fg!
        // Cache imm32.dll entry points once so keystrokes never repeat GetProcAddress lookups.
        using PfnImmGetContext = HIMC(WINAPI*)(HWND);
        using PfnImmReleaseContext = BOOL(WINAPI*)(HWND, HIMC);
        using PfnImmGetCandidateWindow = BOOL(WINAPI*)(HIMC, DWORD, LPCANDIDATEFORM);
        using PfnImmGetCompositionWindow = BOOL(WINAPI*)(HIMC, LPCOMPOSITIONFORM);
        struct ImmProcs {
            PfnImmGetContext get_ctx = nullptr;
            PfnImmReleaseContext rel_ctx = nullptr;
            PfnImmGetCandidateWindow get_cand = nullptr;
            PfnImmGetCompositionWindow get_comp = nullptr;
        };
        static const ImmProcs s_imm = []() -> ImmProcs {
            ImmProcs p{};
            if (HMODULE imm = GetModuleHandleW(L"imm32.dll")) {
                p.get_ctx = reinterpret_cast<PfnImmGetContext>(GetProcAddress(imm, "ImmGetContext"));
                p.rel_ctx = reinterpret_cast<PfnImmReleaseContext>(GetProcAddress(imm, "ImmReleaseContext"));
                p.get_cand = reinterpret_cast<PfnImmGetCandidateWindow>(GetProcAddress(imm, "ImmGetCandidateWindow"));
                p.get_comp = reinterpret_cast<PfnImmGetCompositionWindow>(GetProcAddress(imm, "ImmGetCompositionWindow"));
            }
            return p;
        }();
        if (s_imm.get_ctx && s_imm.rel_ctx) {
            auto try_imm_hwnd = [&](HWND target) -> bool {
                if (!target) return false;
                HIMC himc = s_imm.get_ctx(target);
                if (!himc) return false;
                POINT pt{ 0, 0 };
                bool got_pt = false;
                if (s_imm.get_cand) {
                    CANDIDATEFORM cf{};
                    if (s_imm.get_cand(himc, 0, &cf) && cf.dwStyle != CFS_DEFAULT &&
                        (cf.ptCurrentPos.x != 0 || cf.ptCurrentPos.y != 0)) {
                        pt = cf.ptCurrentPos;
                        got_pt = true;
                    }
                }
                if (!got_pt && s_imm.get_comp) {
                    COMPOSITIONFORM cmf{};
                    if (s_imm.get_comp(himc, &cmf) && cmf.dwStyle != CFS_DEFAULT &&
                        (cmf.ptCurrentPos.x != 0 || cmf.ptCurrentPos.y != 0)) {
                        pt = cmf.ptCurrentPos;
                        got_pt = true;
                    }
                }
                s_imm.rel_ctx(target, himc);
                if (!got_pt || !ClientToScreen(target, &pt)) return false;
                RECT wrc{};
                if (GetWindowRect(target, &wrc)) {
                    if (pt.x < wrc.left || pt.x > wrc.right || pt.y < wrc.top || pt.y > wrc.bottom) {
                        return false;
                    }
                }
                rc = { pt.x, pt.y, pt.x + 2, pt.y + 24 };
                return true;
            };
            if (!try_imm_hwnd(focus_hw) && fg != focus_hw) {
                try_imm_hwnd(fg);
            }
        }
        // Only for silent-HostDraw game fallback when no OS/IMM32 caret exists: anchor cleanly in
        // lower-left chat zone of the game window so CandidateWindow never inherits a stale desktop rect!
        if (rc.left == 0 && rc.top == 0 && rc.right == 0 && rc.bottom == 0 &&
            (allow_chat_fallback || host_silent_hostdraw_fallback_) && fg) {
            RECT wrc{};
            if (GetWindowRect(fg, &wrc)) {
                LONG ww = wrc.right - wrc.left;
                LONG wh = wrc.bottom - wrc.top;
                if (ww >= 400 && wh >= 300) {
                    LONG ax = wrc.left + ww / 12;
                    LONG ay = wrc.top + (wh * 70) / 100;
                    rc = { ax, ay, ax + 2, ay + 24 };
                }
            }
        }
    }
    if (rc.left == 0 && rc.top == 0 && rc.right == 0 && rc.bottom == 0) return false;
    out_rc = rc;
    return true;
}

void XingYuTextService::SendCaretRect(ITfContext* pic, bool ignore_host_draw, bool allow_chat_fallback) {
    RECT rc{};
    if (!QueryCaretRect(pic, rc, true, ignore_host_draw, allow_chat_fallback)) return;
    if (cached_composing_ && has_sent_caret_ &&
        rc.left == last_sent_caret_.left && rc.top == last_sent_caret_.top &&
        rc.right == last_sent_caret_.right && rc.bottom == last_sent_caret_.bottom) {
        return; // Skip redundant UpdateCaretRect RTT when caret hasn't moved
    }
    xingyu::ipc::RectPayload rp{ rc.left, rc.top, rc.right, rc.bottom };
    auto reply = RoundTrip(xingyu::ipc::MsgType::UpdateCaretRect, &rp, sizeof(rp));
    // W17: Cache caret rect ONLY when server accepted ownership and handled the update!
    if (reply.ok && reply.handled) {
        last_sent_caret_ = rc;
        has_sent_caret_ = true;
    }
}

XingYuTextService::IpcReply XingYuTextService::SendUiPolicy(xingyu::ipc::UiPolicy policy, uint32_t revision) {
    auto prev = ui_policy_;
    ui_policy_ = policy;
    uint32_t rev_payload = revision;
    auto rep = RoundTrip(xingyu::ipc::MsgType::SetUiPolicy, &rev_payload, sizeof(rev_payload));
    if (!(rep.ok && rep.handled) && ui_policy_ == policy) {
        ui_policy_ = prev;
    }
    return rep;
}

void XingYuTextService::ArmHostDrawVerifyTimer(uint32_t revision) {
    if (host_reads_candidates_ || host_silent_hostdraw_fallback_ || !thread_mgr_ || !cached_composing_) return;
    host_verify_doc_epoch_ = doc_epoch_;
    host_verify_revision_ = (revision > 0) ? revision : last_revision_;
    if (host_verify_timer_armed_) return;
    EnsurePollWindow();
    if (poll_hwnd_ && SetTimer(poll_hwnd_, kHostDrawVerifyTimerId, kHostDrawVerifyDelayMs, nullptr) != 0) {
        host_verify_timer_armed_ = true;
    }
}

void XingYuTextService::CancelHostDrawVerifyTimer() {
    if (host_verify_timer_armed_ && poll_hwnd_) {
        KillTimer(poll_hwnd_, kHostDrawVerifyTimerId);
    }
    host_verify_timer_armed_ = false;
    host_verify_doc_epoch_ = 0;
    host_verify_revision_ = 0;
}

void XingYuTextService::ResetHostDrawProbes() {
    CancelHostDrawVerifyTimer();
    host_reads_candidates_ = false;
    host_silent_hostdraw_fallback_ = false;
    host_comp_reannounced_ = false;
    host_verify_retries_ = 0;
}

void XingYuTextService::WriteHostDrawDiag(
    const char* event_tag, HRESULT begin_hr, BOOL begin_show, DWORD cid, const RECT* caret_rc) const {
    // D1 + D2: Strictly opt-in via admin-owned marker beside the DLL (<app_dir>\.xingyu_hostdraw_diag),
    // bounded per-instance, non-PII, safe std::snprintf, and reparse/hardlink-verified in-place file I/O!
    if (host_diag_lines_ >= 24) return;
    if (host_diag_opt_in_ < 0) {
        host_diag_opt_in_ = 0;
        wchar_t dll_path[1024]{};
        DWORD dn = GetModuleFileNameW(g_hinst, dll_path, static_cast<DWORD>(std::size(dll_path)));
        if (dn > 0 && dn < std::size(dll_path)) {
            std::wstring dir(dll_path, dn);
            auto slash = dir.find_last_of(L"\\/");
            if (slash != std::wstring::npos) {
                dir.resize(slash);
                auto check_marker = [](const std::wstring& d) -> bool {
                    std::wstring m = d + L"\\.xingyu_hostdraw_diag";
                    DWORD a = GetFileAttributesW(m.c_str());
                    return a != INVALID_FILE_ATTRIBUTES &&
                           (a & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) == 0;
                };
                bool enabled = check_marker(dir);
                if (!enabled) {
                    auto pslash = dir.find_last_of(L"\\/");
                    if (pslash != std::wstring::npos) {
                        enabled = check_marker(dir.substr(0, pslash));
                    }
                }
                host_diag_opt_in_ = enabled ? 1 : 0;
            }
        }
    }
    if (host_diag_opt_in_ != 1) return;

    wchar_t lad[MAX_PATH]{};
    DWORD n = GetEnvironmentVariableW(L"LOCALAPPDATA", lad, MAX_PATH);
    if (n == 0 || n >= MAX_PATH - 48) return;
    std::wstring base(lad, n);
    std::wstring app_dir = base + L"\\XingYuIME";
    std::wstring log_dir = app_dir + L"\\logs";
    auto is_safe_dir = [](const std::wstring& p) -> bool {
        DWORD a = GetFileAttributesW(p.c_str());
        return a != INVALID_FILE_ATTRIBUTES &&
               (a & FILE_ATTRIBUTE_DIRECTORY) != 0 &&
               (a & FILE_ATTRIBUTE_REPARSE_POINT) == 0;
    };
    if (!is_safe_dir(base)) return;
    CreateDirectoryW(app_dir.c_str(), nullptr);
    if (!is_safe_dir(app_dir)) return;
    CreateDirectoryW(log_dir.c_str(), nullptr);
    if (!is_safe_dir(log_dir)) return;
    std::wstring path = log_dir + L"\\tsf_hostdraw_diag.log";

    HANDLE hf = CreateFileW(
        path.c_str(), GENERIC_READ | GENERIC_WRITE,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
    if (hf == INVALID_HANDLE_VALUE) return;

    BY_HANDLE_FILE_INFORMATION fi{};
    if (!GetFileInformationByHandle(hf, &fi) ||
        (fi.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0 ||
        fi.nNumberOfLinks > 1) {
        CloseHandle(hf);
        return;
    }

    char unknown_iid[48] = "none";
    if (cand_elem_ && cand_elem_->HasUnknownQi()) {
        const GUID& g = cand_elem_->LastUnknownQi();
        std::snprintf(unknown_iid, sizeof(unknown_iid), "%08lX-%04X-%04X-%02X%02X",
            static_cast<unsigned long>(g.Data1), g.Data2, g.Data3, g.Data4[0], g.Data4[1]);
    }
    RECT rc{};
    if (caret_rc) rc = *caret_rc;
    char line[512]{};
    int len = std::snprintf(line, sizeof(line),
        "tick=%lu pid=%lu proc=%.64s ev=%.32s hr=0x%08lX show=%d cid=%lu pol=%u comp=%d cands=%u "
        "qi=0x%X uqi=%s cnt=%u sel=%u str=%u pg=%u doc=%u flg=%u rd=%d fb=%d caret=%ld,%ld,%ld,%ld\r\n",
        static_cast<unsigned long>(GetTickCount()),
        static_cast<unsigned long>(GetCurrentProcessId()),
        proc_basename_utf8_.empty() ? "?" : proc_basename_utf8_.c_str(),
        event_tag ? event_tag : "?",
        static_cast<unsigned long>(begin_hr),
        begin_show ? 1 : 0,
        static_cast<unsigned long>(cid),
        static_cast<unsigned>(ui_policy_),
        composition_ != nullptr ? 1 : 0,
        cand_elem_ ? cand_elem_->CandidateCount() : 0u,
        cand_elem_ ? cand_elem_->QiMask() : 0u,
        unknown_iid,
        cand_elem_ ? cand_elem_->GetCountCalls() : 0u,
        cand_elem_ ? cand_elem_->GetSelectionCalls() : 0u,
        cand_elem_ ? cand_elem_->GetStringCalls() : 0u,
        cand_elem_ ? cand_elem_->GetPageIndexCalls() : 0u,
        cand_elem_ ? cand_elem_->GetDocMgrCalls() : 0u,
        cand_elem_ ? cand_elem_->GetFlagsCalls() : 0u,
        host_reads_candidates_ ? 1 : 0,
        host_silent_hostdraw_fallback_ ? 1 : 0,
        rc.left, rc.top, rc.right, rc.bottom);
    if (len > 0) {
        size_t to_write = std::min<size_t>(static_cast<size_t>(len), sizeof(line) - 1);
        OVERLAPPED ov{};
        if (LockFileEx(hf, LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY, 0, 0xFFFFFFFFu, 0xFFFFFFFFu, &ov)) {
            LARGE_INTEGER fsize{};
            LARGE_INTEGER zero{};
            if (GetFileSizeEx(hf, &fsize) && fsize.QuadPart > 32768) {
                SetFilePointerEx(hf, zero, nullptr, FILE_BEGIN);
                SetEndOfFile(hf);
            } else {
                SetFilePointerEx(hf, zero, nullptr, FILE_END);
            }
            DWORD written = 0;
            WriteFile(hf, line, static_cast<DWORD>(to_write), &written, nullptr);
            UnlockFileEx(hf, 0, 0xFFFFFFFFu, 0xFFFFFFFFu, &ov);
            ++host_diag_lines_;
        }
    }
    CloseHandle(hf);
}

void XingYuTextService::OnHostDrawVerifyTimer() {
    if (in_host_verify_) return;
    struct SelfRefPin {
        XingYuTextService* s;
        explicit SelfRefPin(XingYuTextService* p) : s(p) { s->AddRef(); }
        ~SelfRefPin() { s->Release(); }
    } self_pin(this);
    in_host_verify_ = true;
    struct VerifyGuard { bool& f; ~VerifyGuard() { f = false; } } vg{ in_host_verify_ };

    const uint32_t expected_ep = host_verify_doc_epoch_;
    const uint32_t target_rev = (host_verify_revision_ > 0) ? host_verify_revision_ : last_revision_;
    CancelHostDrawVerifyTimer();

    if (!thread_mgr_ || !cached_composing_ || doc_epoch_ != expected_ep ||
        ui_policy_ != xingyu::ipc::UiPolicy::HostDraw || !cand_elem_ || !cand_elem_->HasCandidates()) {
        return;
    }
    if (cand_elem_->GetStringCalls() > 0 || host_reads_candidates_) {
        host_reads_candidates_ = true;
        host_silent_hostdraw_fallback_ = false;
        WriteHostDrawDiag("verify_host_read_ok", S_OK, FALSE, cand_elem_id_);
        return;
    }
    // D3(a): Compute caret with explicit allow_chat_fallback=true BEFORE latching host_silent_hostdraw_fallback_=true
    // so an early bail after re-entrant QueryCaretRect/UpdateCaretRect never leaves fallback latched!
    RECT fallback_rc{};
    if (active_ctx_ && QueryCaretRect(active_ctx_, fallback_rc, true, /*ignore_host_draw=*/true, /*allow_chat_fallback=*/true)) {
        xingyu::ipc::RectPayload rp{ fallback_rc.left, fallback_rc.top, fallback_rc.right, fallback_rc.bottom };
        auto cr = RoundTrip(xingyu::ipc::MsgType::UpdateCaretRect, &rp, sizeof(rp));
        if (cr.ok && cr.handled) {
            last_sent_caret_ = fallback_rc;
            has_sent_caret_ = true;
        }
    }
    if (!thread_mgr_ || !cached_composing_ || doc_epoch_ != expected_ep ||
        ui_policy_ != xingyu::ipc::UiPolicy::HostDraw || host_reads_candidates_ ||
        !cand_elem_ || cand_elem_->GetStringCalls() > 0) {
        return;
    }
    // HD05 + HD06: Confirm SetUiPolicy(ServerDraw) succeeded BEFORE latching host_silent_hostdraw_fallback_,
    // sync the refreshed snapshot/revision into cand_elem_ (so late host GetString/Finalize matches revision),
    // and retry boundedly (up to 3x) if IPC transiently failed instead of wedging candidate visibility!
    uint32_t req_rev = std::max(target_rev, std::max(last_revision_, last_ui_revision_));
    auto rep = SendUiPolicy(xingyu::ipc::UiPolicy::ServerDraw, req_rev);
    if (!thread_mgr_ || doc_epoch_ != expected_ep) {
        return;
    }
    if (rep.ok && rep.handled && ui_policy_ == xingyu::ipc::UiPolicy::ServerDraw) {
        host_silent_hostdraw_fallback_ = true;
        host_verify_retries_ = 0;
        uint32_t rev = std::max(last_revision_, std::max(req_rev, rep.state_revision));
        last_revision_ = rev;
        UiLessSnapshot updated{};
        if (!rep.snapshot_json.empty() && ParseUiLessSnapshotJson(rep.snapshot_json, updated)) {
            if (cand_elem_) cand_elem_->UpdateSnapshot(updated, rev);
            if (reading_elem_ && !updated.preedit.empty()) {
                reading_elem_->UpdatePreedit(updated.preedit);
            }
            last_ui_revision_ = std::max(last_ui_revision_, rev);
        }
        WriteHostDrawDiag("fallback_server_draw", S_OK, FALSE, cand_elem_id_, &fallback_rc);
        UpdateAiPollTimer();
    } else if (cached_composing_ && !host_reads_candidates_ && host_verify_retries_ < 3) {
        ++host_verify_retries_;
        ArmHostDrawVerifyTimer(req_rev);
    }
}

void XingYuTextService::PromoteToHostDrawOnHostRead(uint32_t expected_doc_epoch) {
    // D3(b): Always clear host_silent_hostdraw_fallback_ when host_reads_candidates_ is confirmed for this epoch,
    // even if Word #1 already ended before the posted kWmPromoteHostDraw arrived!
    if (!thread_mgr_ || doc_epoch_ != expected_doc_epoch || !host_reads_candidates_) {
        return;
    }
    if (!host_silent_hostdraw_fallback_) {
        return;
    }
    struct SelfRefPin {
        XingYuTextService* s;
        explicit SelfRefPin(XingYuTextService* p) : s(p) { s->AddRef(); }
        ~SelfRefPin() { s->Release(); }
    } self_pin(this);
    host_silent_hostdraw_fallback_ = false;
    CancelHostDrawVerifyTimer();
    if (cached_composing_) {
        const uint64_t my_ui_gen = ++ui_sync_gen_;
        if (ui_policy_ != xingyu::ipc::UiPolicy::HostDraw) {
            uint32_t req_rev = std::max(last_revision_, last_ui_revision_);
            auto rep = SendUiPolicy(xingyu::ipc::UiPolicy::HostDraw, req_rev);
            if (rep.ok && rep.handled && thread_mgr_ && doc_epoch_ == expected_doc_epoch &&
                ui_sync_gen_ == my_ui_gen && cached_composing_ &&
                ui_policy_ == xingyu::ipc::UiPolicy::HostDraw) {
                uint32_t rev = std::max(last_revision_, std::max(req_rev, rep.state_revision));
                last_revision_ = rev;
                UiLessSnapshot updated{};
                if (!rep.snapshot_json.empty() && ParseUiLessSnapshotJson(rep.snapshot_json, updated)) {
                    if (cand_elem_) cand_elem_->UpdateSnapshot(updated, rev);
                    if (reading_elem_ && !updated.preedit.empty()) {
                        reading_elem_->UpdatePreedit(updated.preedit);
                    }
                    last_ui_revision_ = std::max(last_ui_revision_, rev);
                    if (ui_elem_mgr_ && cand_elem_id_ != TF_INVALID_UIELEMENTID) {
                        ITfUIElementMgr* local_mgr = ui_elem_mgr_;
                        DWORD cid = cand_elem_id_;
                        local_mgr->AddRef();
                        local_mgr->UpdateUIElement(cid);
                        local_mgr->Release();
                    }
                }
            }
        }
        if (thread_mgr_ && doc_epoch_ == expected_doc_epoch) {
            WriteHostDrawDiag("promote_host_draw", S_OK, FALSE, cand_elem_id_);
            UpdateAiPollTimer();
        }
    } else if (ui_policy_ == xingyu::ipc::UiPolicy::ServerDraw) {
        ui_policy_ = xingyu::ipc::UiPolicy::Unknown;
    }
}

bool XingYuTextService::CommitText(ITfContext* pic, const std::string& utf8, bool allow_overflow_reserve) {
    if (!pic) return false;
    std::wstring wide = Utf8ToWide(utf8);
    if (wide.empty()) {
        if (!pending_commits_.empty()) PumpPendingCommits();
        return true;
    }
    const size_t cap = allow_overflow_reserve ? 32 : 16;
    if (TotalPendingCommitCount() >= cap) {
        PumpPendingCommits();
        if (TotalPendingCommitCount() >= cap) return false;
    }
    ++comp_gen_; // TSF03B: Invalidate any queued async preedit before committing
    // WIN02 + WIN04: Detach active composition at enqueue time so retries keep exact binding
    ITfComposition* bound_comp = nullptr;
    ITfContext* bound_comp_ctx = nullptr;
    DetachActiveComposition(pic, &bound_comp, &bound_comp_ctx);
    pic->AddRef();
    pending_commits_.push_back({ pic, doc_epoch_, std::move(wide), bound_comp, bound_comp_ctx });
    PumpPendingCommits();
    return true;
}

void XingYuTextService::UpdateCompositionText(ITfContext* pic, const std::wstring& text) {
    if (!pic) return;
    // WIN01: Honor app_compat.non_inline_apps in normal ServerDraw mode (where our external CandidateWindow is visible).
    // In HostDraw (TSF UI-Less games like League of Legends) or silent-HostDraw fallback, we MUST maintain ITfComposition
    // so Windows CUAS delivers WM_IME_STARTCOMPOSITION + GCS_COMPSTR to the game's chat box & IME HUD!
    if (ShouldSuppressInlinePreedit()) {
        EndActiveComposition();
        return;
    }
    // W18: Bump monotonic preedit_seq_ so an earlier queued async session can NEVER overwrite a newer sync preedit!
    uint64_t seq = ++preedit_seq_;
    auto* ses = new (std::nothrow) UpdateCompositionEditSession(this, pic, doc_epoch_, comp_gen_, seq, text);
    if (!ses) return;
    HRESULT hr_ses = S_OK;
    HRESULT hr = pic->RequestEditSession(client_id_, ses, TF_ES_SYNC | TF_ES_READWRITE, &hr_ses);
    if (hr == TS_E_SYNCHRONOUS || hr_ses == TS_E_SYNCHRONOUS) {
        ses->MarkAsync();
        // R2-1: Use strict TF_ES_ASYNC when MarkAsync() is set so DoEditSession never runs synchronously
        // mid-SyncUiElements and double-fires UpdateUIElement!
        pic->RequestEditSession(client_id_, ses, TF_ES_ASYNC | TF_ES_READWRITE, &hr_ses);
    }
    ses->Release();
}

void XingYuTextService::OnAsyncHostDrawCompositionStarted(uint32_t expected_doc_epoch) {
    // B7 + R2-1: Defer UpdateUIElement via STA PostMessage so DoEditSession + ITfTextEditSink::OnEndEdit
    // (which emits CUAS WM_IME_STARTCOMPOSITION/GCS_COMPSTR) finish and release the TSF RW lock FIRST!
    if (!thread_mgr_ || !cached_composing_ || doc_epoch_ != expected_doc_epoch ||
        ui_policy_ != xingyu::ipc::UiPolicy::HostDraw) {
        return;
    }
    EnsurePollWindow();
    if (poll_hwnd_) {
        PostMessageW(poll_hwnd_, kWmHostDrawCompRefresh, static_cast<WPARAM>(expected_doc_epoch), 0);
    }
}

void XingYuTextService::DispatchHostDrawUiRefresh(uint32_t expected_doc_epoch) {
    // D4: Guard against re-entry and hot-swap unloading while EndUIElement/BeginUIElement/UpdateUIElement run.
    if (in_host_comp_refresh_ || !thread_mgr_ || !cached_composing_ || doc_epoch_ != expected_doc_epoch ||
        ui_policy_ != xingyu::ipc::UiPolicy::HostDraw) {
        return;
    }
    struct SelfRefPin {
        XingYuTextService* s;
        explicit SelfRefPin(XingYuTextService* p) : s(p) { s->AddRef(); }
        ~SelfRefPin() { s->Release(); }
    } self_pin(this);
    in_host_comp_refresh_ = true;
    struct RefreshGuard { bool& f; ~RefreshGuard() { f = false; } } rg{ in_host_comp_refresh_ };
    const uint64_t my_ui_gen = ui_sync_gen_;
    // If host didn't read candidates when BeginUIElement ran before async StartComposition,
    // re-announce cand_elem_ once AFTER WM_IME_STARTCOMPOSITION + GCS_COMPSTR have landed!
    if (ui_elem_mgr_ && cand_elem_ && cand_elem_id_ != TF_INVALID_UIELEMENTID &&
        !host_comp_reannounced_ && cand_elem_->HasCandidates() && cand_elem_->GetStringCalls() == 0) {
        host_comp_reannounced_ = true;
        ITfUIElementMgr* local_mgr = ui_elem_mgr_;
        XingYuCandidateUIElement* local_cand = cand_elem_;
        DWORD old_cid = cand_elem_id_;
        cand_elem_id_ = TF_INVALID_UIELEMENTID;
        local_mgr->AddRef();
        local_cand->AddRef();
        local_mgr->EndUIElement(old_cid);
        bool still_valid = (thread_mgr_ != nullptr && ui_sync_gen_ == my_ui_gen &&
                            doc_epoch_ == expected_doc_epoch && cached_composing_ &&
                            ui_policy_ == xingyu::ipc::UiPolicy::HostDraw &&
                            cand_elem_id_ == TF_INVALID_UIELEMENTID &&
                            ui_elem_mgr_ == local_mgr && cand_elem_ == local_cand);
        if (still_valid) {
            BOOL show2 = TRUE;
            DWORD new_cid2 = TF_INVALID_UIELEMENTID;
            HRESULT hr2 = local_mgr->BeginUIElement(local_cand, &show2, &new_cid2);
            still_valid = (thread_mgr_ != nullptr && ui_sync_gen_ == my_ui_gen &&
                           doc_epoch_ == expected_doc_epoch && cached_composing_ &&
                           ui_policy_ == xingyu::ipc::UiPolicy::HostDraw &&
                           cand_elem_id_ == TF_INVALID_UIELEMENTID &&
                           ui_elem_mgr_ == local_mgr && cand_elem_ == local_cand);
            if (SUCCEEDED(hr2) && new_cid2 != TF_INVALID_UIELEMENTID) {
                if (!still_valid) {
                    local_mgr->EndUIElement(new_cid2);
                } else {
                    cand_elem_id_ = new_cid2;
                    local_cand->SetShown(show2);
                    if (show2) {
                        // D6: Symmetric HostDraw -> ServerDraw cleanup (caret, reading elem, non-inline comp, AI poll).
                        host_silent_hostdraw_fallback_ = false;
                        CancelHostDrawVerifyTimer();
                        if (reading_elem_id_ != TF_INVALID_UIELEMENTID) {
                            DWORD rid = reading_elem_id_;
                            reading_elem_id_ = TF_INVALID_UIELEMENTID;
                            local_mgr->EndUIElement(rid);
                        }
                        if (thread_mgr_ && doc_epoch_ == expected_doc_epoch && ui_sync_gen_ == my_ui_gen) {
                            if (active_ctx_ && !has_sent_caret_) {
                                SendCaretRect(active_ctx_, /*ignore_host_draw=*/true);
                            }
                            if (thread_mgr_ && doc_epoch_ == expected_doc_epoch && ui_sync_gen_ == my_ui_gen) {
                                uint32_t req_rev = std::max(last_revision_, last_ui_revision_);
                                auto rep = SendUiPolicy(xingyu::ipc::UiPolicy::ServerDraw, req_rev);
                                if (rep.ok && rep.handled && thread_mgr_ && doc_epoch_ == expected_doc_epoch) {
                                    last_revision_ = std::max(last_revision_, std::max(req_rev, rep.state_revision));
                                }
                                if (thread_mgr_ && ShouldSuppressInlinePreedit()) {
                                    EndActiveComposition();
                                }
                                if (thread_mgr_) UpdateAiPollTimer();
                            }
                        }
                    } else {
                        local_mgr->UpdateUIElement(new_cid2);
                        // D4: Re-verify lifetime/state after re-entrant UpdateUIElement!
                        if (thread_mgr_ && ui_sync_gen_ == my_ui_gen && doc_epoch_ == expected_doc_epoch &&
                            cand_elem_ == local_cand && local_cand->GetStringCalls() > 0) {
                            host_reads_candidates_ = true;
                            host_silent_hostdraw_fallback_ = false;
                            CancelHostDrawVerifyTimer();
                        }
                    }
                    if (thread_mgr_ && doc_epoch_ == expected_doc_epoch && cand_elem_ == local_cand) {
                        WriteHostDrawDiag("rebegin_async_comp", hr2, show2, new_cid2);
                    }
                }
            }
        }
        local_cand->Release();
        local_mgr->Release();
        return;
    }
    if (ui_elem_mgr_ && cand_elem_id_ != TF_INVALID_UIELEMENTID) {
        ITfUIElementMgr* local_mgr = ui_elem_mgr_;
        DWORD cid = cand_elem_id_;
        local_mgr->AddRef();
        local_mgr->UpdateUIElement(cid);
        local_mgr->Release();
    }
    bool has_cands = (cand_elem_ && cand_elem_->HasCandidates());
    if (!has_cands && thread_mgr_ && cached_composing_ && doc_epoch_ == expected_doc_epoch &&
        ui_sync_gen_ == my_ui_gen && ui_policy_ == xingyu::ipc::UiPolicy::HostDraw &&
        ui_elem_mgr_ && reading_elem_id_ != TF_INVALID_UIELEMENTID) {
        ITfUIElementMgr* local_mgr = ui_elem_mgr_;
        DWORD rid = reading_elem_id_;
        local_mgr->AddRef();
        local_mgr->UpdateUIElement(rid);
        local_mgr->Release();
    }
}

void XingYuTextService::EndActiveComposition() {
    // TSF03B: ALWAYS bump comp_gen_ even if composition_ is null to cancel queued async preedits!
    ++comp_gen_;
    // W07: Finish any pending committed-but-unended composition via the unified deduplicated handler!
    TryClearPendingEndComposition();
    ITfComposition* owned_comp = nullptr;
    ITfContext* owned_ctx = nullptr;
    if (!DetachActiveComposition(nullptr, &owned_comp, &owned_ctx)) return;
    auto* ses = new (std::nothrow) EndSpecificCompositionEditSession(this, owned_ctx, owned_comp, doc_epoch_, L"", false);
    if (ses) {
        HRESULT hr_ses = S_OK;
        HRESULT hr = owned_ctx->RequestEditSession(client_id_, ses, TF_ES_SYNC | TF_ES_READWRITE, &hr_ses);
        if (hr == TS_E_SYNCHRONOUS || hr_ses == TS_E_SYNCHRONOUS) {
            owned_ctx->RequestEditSession(client_id_, ses, TF_ES_ASYNCDONTCARE | TF_ES_READWRITE, &hr_ses);
        }
        ses->Release();
    }
    owned_comp->Release();
    owned_ctx->Release();
    if (pending_end_comp_ != nullptr) {
        ScheduleCommitRetry();
    }
}

void XingYuTextService::SyncUiElements(
    ITfContext* pic, bool is_composing, const std::wstring& preedit,
    const std::string& snapshot_json, uint32_t revision) {
    if (!is_composing) {
        EndUiElements();
        EndActiveComposition();
        return;
    }

    if (pic && (pic != active_ctx_ || !active_doc_mgr_)) {
        BindLocalContext(pic);
    }

    UiLessSnapshot snap{};
    bool has_snap = ParseUiLessSnapshotJson(snapshot_json, snap);
    if (!has_snap && !preedit.empty()) {
        snap.preedit = preedit;
    }
    if (cand_elem_ && has_snap) {
        cand_elem_->UpdateSnapshot(snap, revision);
    }
    if (reading_elem_) {
        reading_elem_->UpdatePreedit(has_snap && !snap.preedit.empty() ? snap.preedit : preedit);
    }

    const uint64_t my_ui_gen = ++ui_sync_gen_;
    uint32_t ui_ep_before = doc_epoch_;
    bool cand_just_began = false;
    if (ui_elem_mgr_ && cand_elem_) {
        if (cand_elem_id_ == TF_INVALID_UIELEMENTID) {
            // R2-08 + B3: Pin AddRef'd COM refs across re-entrant BeginUIElement and validate post-call ownership/epoch/gen!
            ITfUIElementMgr* local_mgr = ui_elem_mgr_;
            XingYuCandidateUIElement* local_cand = cand_elem_;
            local_mgr->AddRef();
            local_cand->AddRef();
            auto policy_before_begin = ui_policy_;
            BOOL show = TRUE;
            DWORD new_cid = TF_INVALID_UIELEMENTID;
            HRESULT hr_begin = local_mgr->BeginUIElement(local_cand, &show, &new_cid);
            bool still_valid = (thread_mgr_ != nullptr && ui_sync_gen_ == my_ui_gen &&
                                doc_epoch_ == ui_ep_before && cached_composing_ &&
                                cand_elem_id_ == TF_INVALID_UIELEMENTID &&
                                ui_elem_mgr_ == local_mgr && cand_elem_ == local_cand);
            if (SUCCEEDED(hr_begin) && new_cid != TF_INVALID_UIELEMENTID) {
                if (!still_valid) {
                    local_mgr->EndUIElement(new_cid);
                    local_cand->Release();
                    local_mgr->Release();
                    return;
                }
                cand_elem_id_ = new_cid;
                cand_just_began = true;
                local_cand->SetShown(show);
                if (show) {
                    // D3(c): Host explicitly chose ServerDraw -> clear any prior silent-HostDraw fallback latch!
                    host_silent_hostdraw_fallback_ = false;
                    CancelHostDrawVerifyTimer();
                } else if (local_cand->GetStringCalls() > 0) {
                    host_reads_candidates_ = true;
                    host_silent_hostdraw_fallback_ = false;
                }
                auto next_policy = show
                    ? xingyu::ipc::UiPolicy::ServerDraw
                    : (host_silent_hostdraw_fallback_ ? xingyu::ipc::UiPolicy::ServerDraw : xingyu::ipc::UiPolicy::HostDraw);
                bool flipped_into_hostdraw = (next_policy == xingyu::ipc::UiPolicy::HostDraw &&
                                              policy_before_begin != xingyu::ipc::UiPolicy::HostDraw);
                bool got_hostdraw_snap = false;
                IpcReply pol_rep{};
                uint32_t pol_req_rev = std::max(revision, std::max(last_revision_, last_ui_revision_));
                if (ui_policy_ != next_policy) {
                    pol_rep = SendUiPolicy(next_policy, pol_req_rev);
                    if (pol_rep.ok && pol_rep.handled && thread_mgr_ && ui_sync_gen_ == my_ui_gen &&
                        doc_epoch_ == ui_ep_before && cand_elem_ == local_cand &&
                        ui_elem_mgr_ == local_mgr && cand_elem_id_ == new_cid) {
                        last_revision_ = std::max(last_revision_, std::max(pol_req_rev, pol_rep.state_revision));
                        if (pol_rep.state_revision > 0) {
                            revision = std::max(revision, pol_rep.state_revision);
                        }
                        if (next_policy == xingyu::ipc::UiPolicy::HostDraw &&
                            ui_policy_ == xingyu::ipc::UiPolicy::HostDraw &&
                            !pol_rep.snapshot_json.empty()) {
                            UiLessSnapshot updated{};
                            if (ParseUiLessSnapshotJson(pol_rep.snapshot_json, updated)) {
                                snap = std::move(updated);
                                has_snap = true;
                                got_hostdraw_snap = true;
                                local_cand->UpdateSnapshot(snap, revision);
                                if (reading_elem_ && !snap.preedit.empty()) {
                                    reading_elem_->UpdatePreedit(snap.preedit);
                                }
                            }
                        }
                    }
                }
                // WIN08 + T1: Pull fresh snapshot when (a) sticky ServerDraw skipped initial snapshot, OR
                // (b) policy flipped into HostDraw (including synchronously inside BeginUIElement::Show(FALSE)
                // or if SetUiPolicy did not return a refreshed emoji-free snapshot).
                if (next_policy == xingyu::ipc::UiPolicy::HostDraw &&
                    (!has_snap || (flipped_into_hostdraw && !got_hostdraw_snap)) &&
                    thread_mgr_ && ui_sync_gen_ == my_ui_gen && doc_epoch_ == ui_ep_before &&
                    cand_elem_ == local_cand && ui_elem_mgr_ == local_mgr &&
                    cand_elem_id_ == new_cid && ui_policy_ == xingyu::ipc::UiPolicy::HostDraw) {
                    auto sr = RoundTrip(xingyu::ipc::MsgType::GetSnapshot, nullptr, 0, xingyu::ipc::kReqFlagWantSnapshot);
                    UiLessSnapshot fetched{};
                    if (sr.ok && sr.handled && thread_mgr_ && ui_sync_gen_ == my_ui_gen &&
                        doc_epoch_ == ui_ep_before && cand_elem_ == local_cand &&
                        ui_elem_mgr_ == local_mgr && cand_elem_id_ == new_cid &&
                        ui_policy_ == xingyu::ipc::UiPolicy::HostDraw &&
                        ParseUiLessSnapshotJson(sr.snapshot_json, fetched)) {
                        snap = std::move(fetched);
                        has_snap = true;
                        if (sr.state_revision > 0) {
                            revision = std::max(revision, sr.state_revision);
                            last_revision_ = std::max(last_revision_, sr.state_revision);
                        }
                        local_cand->UpdateSnapshot(snap, revision);
                        if (reading_elem_ && !snap.preedit.empty()) {
                            reading_elem_->UpdatePreedit(snap.preedit);
                        }
                    }
                }
                if (!show && thread_mgr_ && ui_sync_gen_ == my_ui_gen && doc_epoch_ == ui_ep_before) {
                    WriteHostDrawDiag("begin_cand", hr_begin, show, new_cid);
                }
            } else if (still_valid && ui_policy_ == xingyu::ipc::UiPolicy::Unknown) {
                uint32_t req_rev = std::max(revision, std::max(last_revision_, last_ui_revision_));
                auto rep = SendUiPolicy(xingyu::ipc::UiPolicy::ServerDraw, req_rev);
                if (rep.ok && rep.handled && thread_mgr_ && ui_sync_gen_ == my_ui_gen && doc_epoch_ == ui_ep_before) {
                    last_revision_ = std::max(last_revision_, std::max(req_rev, rep.state_revision));
                }
            }
            local_cand->Release();
            local_mgr->Release();
            if (!still_valid) return;
        }
    } else if (ui_policy_ == xingyu::ipc::UiPolicy::Unknown) {
        uint32_t req_rev = std::max(revision, std::max(last_revision_, last_ui_revision_));
        auto rep = SendUiPolicy(xingyu::ipc::UiPolicy::ServerDraw, req_rev);
        if (rep.ok && rep.handled && thread_mgr_ && ui_sync_gen_ == my_ui_gen && doc_epoch_ == ui_ep_before) {
            last_revision_ = std::max(last_revision_, std::max(req_rev, rep.state_revision));
        }
    }

    if (ui_sync_gen_ != my_ui_gen || doc_epoch_ != ui_ep_before || !thread_mgr_ || !cached_composing_) return;

    // Cross-platform parity: show inline composing letters simultaneously in the host App input box
    // AND in the IME candidate box. In ServerDraw, honor non_inline_apps (WIN01); in HostDraw (UI-Less
    // games) and silent-HostDraw fallback, run UpdateCompositionText BEFORE UpdateUIElement so
    // WM_IME_STARTCOMPOSITION + GCS_COMPSTR arrive before the game refreshes its candidate HUD!
    bool had_comp_before = (pic && GetCompositionForContext(pic) != nullptr);
    if (active_ctx_ == pic) {
        std::wstring inline_pre = ShouldSuppressInlinePreedit()
            ? std::wstring{}
            : ExtractInlinePreeditForEditor(has_snap && !snap.preedit.empty() ? snap.preedit : preedit);
        if (!inline_pre.empty()) {
            UpdateCompositionText(pic, inline_pre);
        } else {
            EndActiveComposition();
        }
    }

    if (ui_sync_gen_ != my_ui_gen || doc_epoch_ != ui_ep_before || !thread_mgr_ || !cached_composing_) return;
    // If StartComposition just ran synchronously AFTER frame-1 BeginUIElement(cand) and the host did NOT
    // read candidates during the pre-composition BeginUIElement, cycle EndUIElement -> BeginUIElement once
    // strictly AFTER WM_IME_STARTCOMPOSITION + GCS_COMPSTR so Scaleform/DXUT sinks open their candidate HUD!
    bool comp_started_sync = (!had_comp_before && pic && GetCompositionForContext(pic) != nullptr);
    if (ui_policy_ == xingyu::ipc::UiPolicy::HostDraw && cand_just_began && comp_started_sync &&
        !host_comp_reannounced_ && ui_elem_mgr_ && cand_elem_ && cand_elem_id_ != TF_INVALID_UIELEMENTID &&
        cand_elem_->HasCandidates() && cand_elem_->GetStringCalls() == 0) {
        host_comp_reannounced_ = true;
        ITfUIElementMgr* local_mgr = ui_elem_mgr_;
        XingYuCandidateUIElement* local_cand = cand_elem_;
        DWORD old_cid = cand_elem_id_;
        cand_elem_id_ = TF_INVALID_UIELEMENTID;
        local_mgr->AddRef();
        local_cand->AddRef();
        local_mgr->EndUIElement(old_cid);
        bool still_valid = (thread_mgr_ != nullptr && ui_sync_gen_ == my_ui_gen &&
                            doc_epoch_ == ui_ep_before && cached_composing_ &&
                            ui_policy_ == xingyu::ipc::UiPolicy::HostDraw &&
                            cand_elem_id_ == TF_INVALID_UIELEMENTID &&
                            ui_elem_mgr_ == local_mgr && cand_elem_ == local_cand);
        if (still_valid) {
            BOOL show2 = TRUE;
            DWORD new_cid2 = TF_INVALID_UIELEMENTID;
            HRESULT hr2 = local_mgr->BeginUIElement(local_cand, &show2, &new_cid2);
            still_valid = (thread_mgr_ != nullptr && ui_sync_gen_ == my_ui_gen &&
                           doc_epoch_ == ui_ep_before && cached_composing_ &&
                           ui_policy_ == xingyu::ipc::UiPolicy::HostDraw &&
                           cand_elem_id_ == TF_INVALID_UIELEMENTID &&
                           ui_elem_mgr_ == local_mgr && cand_elem_ == local_cand);
            if (SUCCEEDED(hr2) && new_cid2 != TF_INVALID_UIELEMENTID) {
                if (!still_valid) {
                    local_mgr->EndUIElement(new_cid2);
                } else {
                    cand_elem_id_ = new_cid2;
                    local_cand->SetShown(show2);
                    if (show2) {
                        // D6: Symmetric HostDraw -> ServerDraw cleanup when host flips to ServerDraw on rebegin!
                        host_silent_hostdraw_fallback_ = false;
                        CancelHostDrawVerifyTimer();
                        if (reading_elem_id_ != TF_INVALID_UIELEMENTID) {
                            DWORD rid = reading_elem_id_;
                            reading_elem_id_ = TF_INVALID_UIELEMENTID;
                            local_mgr->EndUIElement(rid);
                        }
                        if (thread_mgr_ && ui_sync_gen_ == my_ui_gen && doc_epoch_ == ui_ep_before) {
                            if (active_ctx_ && !has_sent_caret_) {
                                SendCaretRect(active_ctx_, /*ignore_host_draw=*/true);
                            }
                            if (thread_mgr_ && ui_sync_gen_ == my_ui_gen && doc_epoch_ == ui_ep_before) {
                                uint32_t req_rev = std::max(revision, std::max(last_revision_, last_ui_revision_));
                                auto rep = SendUiPolicy(xingyu::ipc::UiPolicy::ServerDraw, req_rev);
                                if (rep.ok && rep.handled && thread_mgr_ && ui_sync_gen_ == my_ui_gen && doc_epoch_ == ui_ep_before) {
                                    last_revision_ = std::max(last_revision_, std::max(req_rev, rep.state_revision));
                                }
                                if (thread_mgr_ && ShouldSuppressInlinePreedit()) {
                                    EndActiveComposition();
                                }
                                if (thread_mgr_) UpdateAiPollTimer();
                            }
                        }
                    } else if (local_cand->GetStringCalls() > 0) {
                        host_reads_candidates_ = true;
                        host_silent_hostdraw_fallback_ = false;
                        CancelHostDrawVerifyTimer();
                    }
                    if (thread_mgr_ && doc_epoch_ == ui_ep_before && cand_elem_ == local_cand) {
                        WriteHostDrawDiag("rebegin_after_comp", hr2, show2, new_cid2);
                    }
                }
            }
        }
        local_cand->Release();
        local_mgr->Release();
        if (!still_valid) return;
    }

    if (ui_sync_gen_ != my_ui_gen || doc_epoch_ != ui_ep_before || !thread_mgr_ || !cached_composing_) return;
    bool has_cands = (cand_elem_ && cand_elem_->HasCandidates());
    // End any open ITfReadingInformationUIElement BEFORE updating candidates so reading HUD never
    // clobbers or hides the game's ITfCandidateListUIElement HUD!
    if (has_cands && ui_elem_mgr_ && reading_elem_id_ != TF_INVALID_UIELEMENTID) {
        ITfUIElementMgr* local_mgr = ui_elem_mgr_;
        DWORD rid = reading_elem_id_;
        reading_elem_id_ = TF_INVALID_UIELEMENTID;
        local_mgr->AddRef();
        local_mgr->EndUIElement(rid);
        local_mgr->Release();
    }

    if (ui_sync_gen_ != my_ui_gen || doc_epoch_ != ui_ep_before || !thread_mgr_ || !cached_composing_) return;
    // Notify candidate UIElement: on subsequent keystrokes (always) AND on frame 1 in HostDraw or
    // silent-HostDraw fallback (D5) so UpdateUIElement-only sinks can still read GetString and promote!
    if (ui_elem_mgr_ && cand_elem_id_ != TF_INVALID_UIELEMENTID &&
        (!cand_just_began || ui_policy_ == xingyu::ipc::UiPolicy::HostDraw || host_silent_hostdraw_fallback_)) {
        ITfUIElementMgr* local_mgr = ui_elem_mgr_;
        DWORD cid = cand_elem_id_;
        local_mgr->AddRef();
        local_mgr->UpdateUIElement(cid);
        local_mgr->Release();
    }

    if (ui_sync_gen_ != my_ui_gen || doc_epoch_ != ui_ep_before || !thread_mgr_ || !cached_composing_) return;
    if (ui_policy_ == xingyu::ipc::UiPolicy::HostDraw) {
        if (cand_elem_ && cand_elem_->HasCandidates()) {
            if (cand_elem_->GetStringCalls() > 0) {
                host_reads_candidates_ = true;
                CancelHostDrawVerifyTimer();
            } else if (!host_reads_candidates_) {
                ArmHostDrawVerifyTimer(revision);
            }
        } else if (ui_elem_mgr_ && reading_elem_) {
            // Only open ITfReadingInformationUIElement when there are NO candidates (avoids clobbering candidate HUD)
            if (reading_elem_id_ == TF_INVALID_UIELEMENTID) {
                ITfUIElementMgr* local_mgr = ui_elem_mgr_;
                XingYuReadingUIElement* local_reading = reading_elem_;
                local_mgr->AddRef();
                local_reading->AddRef();
                BOOL rshow = FALSE;
                DWORD new_rid = TF_INVALID_UIELEMENTID;
                HRESULT hr_rb = local_mgr->BeginUIElement(local_reading, &rshow, &new_rid);
                bool still_valid = (thread_mgr_ != nullptr && ui_sync_gen_ == my_ui_gen &&
                                    doc_epoch_ == ui_ep_before && cached_composing_ &&
                                    ui_policy_ == xingyu::ipc::UiPolicy::HostDraw &&
                                    reading_elem_id_ == TF_INVALID_UIELEMENTID &&
                                    ui_elem_mgr_ == local_mgr && reading_elem_ == local_reading);
                if (SUCCEEDED(hr_rb) && new_rid != TF_INVALID_UIELEMENTID) {
                    if (!still_valid) {
                        local_mgr->EndUIElement(new_rid);
                        local_reading->Release();
                        local_mgr->Release();
                        return;
                    }
                    reading_elem_id_ = new_rid;
                    local_reading->SetShown(rshow);
                    if (!rshow) {
                        local_mgr->UpdateUIElement(new_rid);
                    }
                }
                local_reading->Release();
                local_mgr->Release();
                if (!still_valid) return;
            } else {
                ITfUIElementMgr* local_mgr = ui_elem_mgr_;
                DWORD rid = reading_elem_id_;
                local_mgr->AddRef();
                local_mgr->UpdateUIElement(rid);
                local_mgr->Release();
            }
        }
    }
    // IPC06 + B3: Advance last_ui_revision_ ONLY if no nested SyncUiElements/EndUiElements superseded us!
    if (ui_sync_gen_ == my_ui_gen && doc_epoch_ == ui_ep_before && thread_mgr_ && cached_composing_ && revision > 0) {
        last_ui_revision_ = revision;
    }
}

void XingYuTextService::EndUiElements() {
    ++ui_sync_gen_;
    CancelHostDrawVerifyTimer();
    host_reads_candidates_ = false;
    host_comp_reannounced_ = false;
    // R3-13: Detach IDs & AddRef local_mgr BEFORE calling EndUIElement so synchronous re-entrancy cannot double-end!
    if (ui_elem_mgr_) {
        ITfUIElementMgr* local_mgr = ui_elem_mgr_;
        DWORD cid = cand_elem_id_;
        DWORD rid = reading_elem_id_;
        cand_elem_id_ = TF_INVALID_UIELEMENTID;
        reading_elem_id_ = TF_INVALID_UIELEMENTID;
        if (cid != TF_INVALID_UIELEMENTID || rid != TF_INVALID_UIELEMENTID) {
            local_mgr->AddRef();
            if (cid != TF_INVALID_UIELEMENTID) {
                local_mgr->EndUIElement(cid);
            }
            if (rid != TF_INVALID_UIELEMENTID) {
                local_mgr->EndUIElement(rid);
            }
            local_mgr->Release();
        }
    } else {
        cand_elem_id_ = TF_INVALID_UIELEMENTID;
        reading_elem_id_ = TF_INVALID_UIELEMENTID;
    }
    // IPC03 / P0-05: Clear stale snapshot; reset HostDraw -> Unknown so next word renegotiates,
    // while keeping ServerDraw sticky across consecutive words in the same editor (eliminates SetUiPolicy RTT per word!)
    if (cand_elem_) cand_elem_->ClearSnapshot();
    if (reading_elem_) reading_elem_->UpdatePreedit(L"");
    if (ui_policy_ == xingyu::ipc::UiPolicy::HostDraw) {
        ui_policy_ = xingyu::ipc::UiPolicy::Unknown;
    }
    last_ui_revision_ = 0;
}

bool XingYuTextService::HandleServerReply(
    ITfContext* pic, const IpcReply& reply, bool allow_commit_reserve, bool is_mouse_drain_reply) {
    if (!reply.ok) return false;
    // P0-07: Pin COM lifetimes of `this` and `pic` across synchronous edit sessions that can re-enter OnSetFocus/OnPopContext!
    AddRef();
    if (pic) pic->AddRef();
    uint32_t epoch_before = doc_epoch_;

    // FG06: Unify ownership confirmation across KeyDown, ShiftTap, ToggleMode, and SelectCandidate!
    if ((reply.state_flags & xingyu::ipc::kRespFlagIsOwner) != 0) {
        focus_synced_ = true;
    }
    if (reply.is_composing && !notify_hwnd_registered_) {
        EnsurePollWindow();
        if (poll_hwnd_) {
            uint64_t raw_h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(poll_hwnd_));
            auto nr = RoundTrip(xingyu::ipc::MsgType::RegisterNotifyHwnd, &raw_h, sizeof(raw_h));
            if (nr.ok && nr.handled) notify_hwnd_registered_ = true;
        }
    }
    // WIN06 + R2-06 + R3-07: Explicitly distinguish mouse-drain replies from ordinary replies so re-entrant
    // keyboard commits during DrainServerMouseCommit STILL defer behind earlier mouse commits!
    bool must_defer_commit = false;
    if (!is_mouse_drain_reply) {
        if (draining_mouse_commits_) {
            must_defer_commit = true;
        } else {
            bool has_pending_flag = (reply.state_flags & xingyu::ipc::kRespFlagPendingCommit) != 0;
            if (doc_epoch_ == epoch_before &&
                (has_pending_flag || pending_mouse_drain_ || !deferred_post_drain_commits_.empty())) {
                bool drained_all = DrainServerMouseCommit();
                must_defer_commit = !drained_all || !deferred_post_drain_commits_.empty();
            } else {
                must_defer_commit = !deferred_post_drain_commits_.empty();
            }
        }
    }
    ApplyStateFlags(reply.state_flags, reply.is_composing, reply.state_revision);
    bool commit_accepted = true;
    if (thread_mgr_ && doc_epoch_ == epoch_before && !reply.commit_utf8.empty()) {
        if (must_defer_commit) {
            if (pic && TotalPendingCommitCount() < 32) {
                // R3-08: Preserve original composition binding at defer time so flushing never hijacks a later preedit!
                ITfComposition* bound_comp = nullptr;
                ITfContext* bound_comp_ctx = nullptr;
                DetachActiveComposition(pic, &bound_comp, &bound_comp_ctx);
                pic->AddRef();
                deferred_post_drain_commits_.push_back({ pic, doc_epoch_, reply.commit_utf8, bound_comp, bound_comp_ctx });
                ScheduleCommitRetry();
                commit_accepted = true;
            } else {
                commit_accepted = false;
            }
        } else {
            commit_accepted = CommitText(pic, reply.commit_utf8, allow_commit_reserve);
        }
    }
    if (thread_mgr_ && doc_epoch_ == epoch_before) {
        SyncUiElements(pic, reply.is_composing, Utf8ToWide(reply.preedit_utf8), reply.snapshot_json, reply.state_revision);
    }
    // IPC06: Re-evaluate AI poll timer AFTER UI policy negotiation has settled
    UpdateAiPollTimer();

    if (pic) pic->Release();
    Release();
    return commit_accepted;
}

void XingYuTextService::SelectCandidateFromHost(UINT index, uint32_t expected_revision) {
    xingyu::ipc::SelectCandidatePayload sp{ static_cast<int32_t>(index), expected_revision };
    uint32_t fl = xingyu::ipc::kReqFlagWantSnapshot | xingyu::ipc::kReqFlagFgAware |
        (IsCurrentThreadForeground(true) ? xingyu::ipc::kReqFlagForegroundThread : 0u);
    auto reply = RoundTrip(xingyu::ipc::MsgType::SelectCandidate, &sp, sizeof(sp), fl);
    HandleServerReply(active_ctx_, reply);
}

void XingYuTextService::AbortCompositionFromHost() {
    auto reply = RoundTrip(xingyu::ipc::MsgType::CancelComposition, nullptr, 0);
    HandleServerReply(active_ctx_, reply);
}

void XingYuTextService::ToggleModeFromLangBar(uint32_t mode_cmd) {
    uint32_t fl = xingyu::ipc::kReqFlagFgAware |
        (IsCurrentThreadForeground(true) ? xingyu::ipc::kReqFlagForegroundThread : 0u);
    auto reply = RoundTrip(xingyu::ipc::MsgType::ToggleMode, &mode_cmd, sizeof(mode_cmd), fl);
    HandleServerReply(active_ctx_, reply);
}

void XingYuTextService::ShowTrayMenuFromLangBar(POINT pt) {
    xingyu::ipc::PointPayload pp{ pt.x, pt.y };
    uint32_t fl = xingyu::ipc::kReqFlagFgAware |
        (IsCurrentThreadForeground(true) ? xingyu::ipc::kReqFlagForegroundThread : 0u);
    auto reply = RoundTrip(xingyu::ipc::MsgType::ShowTrayMenu, &pp, sizeof(pp), fl);
    if (!reply.ok || !reply.handled) {
        // Fallback if server is older or rejected ShowTrayMenu
        OpenSettingsFromLangBar();
    }
}

bool XingYuTextService::TrySendOpenSettings() {
    uint32_t fl = xingyu::ipc::kReqFlagFgAware |
        (IsCurrentThreadForeground(true) ? xingyu::ipc::kReqFlagForegroundThread : 0u);
    auto reply = RoundTrip(xingyu::ipc::MsgType::OpenSettings, nullptr, 0, fl);
    // Stop retrying once server replied (accepted OR intentionally rejected); retry ONLY on transport failure (!ok)
    return reply.ok;
}

void XingYuTextService::OpenSettingsFromLangBar() {
    // IPC01 + WIN11: Schedule first retry AFTER pipe_backoff_until_ expires so retries actually attempt connection!
    if (TrySendOpenSettings()) {
        open_settings_retries_ = 0;
        if (poll_hwnd_) KillTimer(poll_hwnd_, kOpenSettingsRetryTimerId);
        return;
    }
    EnsurePollWindow();
    if (poll_hwnd_) {
        open_settings_retries_ = 4;
        ULONGLONG now = GetTickCount64();
        UINT delay_ms = 600;
        if (pipe_backoff_until_ > now) {
            ULONGLONG wait_until = (pipe_backoff_until_ - now) + 50;
            delay_ms = static_cast<UINT>(std::min<ULONGLONG>(std::max<ULONGLONG>(600, wait_until), 2500));
        }
        SetTimer(poll_hwnd_, kOpenSettingsRetryTimerId, delay_ms, nullptr);
    }
}

namespace {
SRWLOCK g_poll_class_lock = SRWLOCK_INIT;
int g_poll_wnd_live_count = 0;
} // namespace

void XingYuTextService::EnsurePollWindow() {
    if (poll_hwnd_) return;
    const wchar_t* cls_name = GetPollWndClassName();
    // R2-09: Hold g_poll_class_lock ONLY to register class & reserve live count; release BEFORE CreateWindowExW!
    AcquireSRWLockExclusive(&g_poll_class_lock);
    if (g_poll_wnd_live_count == 0) {
        WNDCLASSEXW wc{ sizeof(wc) };
        wc.lpfnWndProc = PollWndProc;
        wc.hInstance = g_hinst;
        wc.lpszClassName = cls_name;
        RegisterClassExW(&wc);
    }
    ++g_poll_wnd_live_count;
    ReleaseSRWLockExclusive(&g_poll_class_lock);

    HWND created = CreateWindowExW(0, cls_name, L"", 0, 0, 0, 0, 0, HWND_MESSAGE, nullptr, g_hinst, this);
    if (!created) {
        AcquireSRWLockExclusive(&g_poll_class_lock);
        if (g_poll_wnd_live_count > 0 && --g_poll_wnd_live_count == 0) {
            UnregisterClassW(cls_name, g_hinst);
        }
        ReleaseSRWLockExclusive(&g_poll_class_lock);
        return;
    }
    poll_hwnd_ = created;
    if (g_wm_drain_commit != 0) {
        ChangeWindowMessageFilterEx(poll_hwnd_, g_wm_drain_commit, MSGFLT_ALLOW, nullptr);
    }
}

void XingYuTextService::FlushDeferredPostDrainCommits() {
    while (!deferred_post_drain_commits_.empty()) {
        auto& front = deferred_post_drain_commits_.front();
        if (!front.ctx || front.ctx != active_ctx_ || front.epoch != doc_epoch_) {
            if (front.bound_comp) front.bound_comp->Release();
            if (front.bound_comp_ctx) front.bound_comp_ctx->Release();
            if (front.ctx) front.ctx->Release();
            deferred_post_drain_commits_.pop_front();
            continue;
        }
        auto item = std::move(front);
        deferred_post_drain_commits_.pop_front();
        std::wstring wide = Utf8ToWide(item.utf8);
        if (wide.empty()) {
            if (item.bound_comp) item.bound_comp->Release();
            if (item.bound_comp_ctx) item.bound_comp_ctx->Release();
            item.ctx->Release();
            continue;
        }
        if (TotalPendingCommitCount() >= 32) {
            deferred_post_drain_commits_.push_front(std::move(item));
            ScheduleCommitRetry();
            return;
        }
        // R3-08: Enqueue directly with its original saved composition binding (never detach a newer preedit)!
        pending_commits_.push_back({ item.ctx, item.epoch, std::move(wide), item.bound_comp, item.bound_comp_ctx });
        PumpPendingCommits();
    }
}

bool XingYuTextService::DrainServerMouseCommit() {
    if (!active_ctx_ || draining_mouse_commits_) return false;
    draining_mouse_commits_ = true;
    AddRef();
    bool drained_all = false;
    // W12 + WIN07 + R2-06 + R3-06: Track pending_mouse_drain_ explicitly so timer retries resume pure mouse drains too!
    for (int guard = 0; guard < 18 && active_ctx_; ++guard) {
        xingyu::ipc::DrainCommitPayload dp{ last_acked_commit_seq_ };
        auto reply = RoundTrip(xingyu::ipc::MsgType::DrainPendingCommit, &dp, sizeof(dp));
        if (!reply.ok || !active_ctx_) break;
        if (!reply.handled) {
            drained_all = true;
            break;
        }
        uint64_t seq = 0;
        auto pos = reply.snapshot_json.find("\"commit_seq\":");
        if (pos != std::string::npos) {
            seq = std::strtoull(reply.snapshot_json.c_str() + pos + 13, nullptr, 10);
        }
        if (seq > 0 && seq <= last_acked_commit_seq_) {
            // Already committed locally; send one more ack to ensure server pops it and check if empty
            xingyu::ipc::DrainCommitPayload ack{ last_acked_commit_seq_ };
            auto ack_rep = RoundTrip(xingyu::ipc::MsgType::DrainPendingCommit, &ack, sizeof(ack));
            if (ack_rep.ok && !ack_rep.handled) drained_all = true;
            break;
        }
        ITfContext* ctx = active_ctx_;
        ctx->AddRef();
        bool accepted = HandleServerReply(ctx, reply, /*allow_commit_reserve=*/false, /*is_mouse_drain_reply=*/true);
        ctx->Release();
        if (!accepted) {
            pending_mouse_drain_ = true;
            ScheduleCommitRetry();
            break;
        }
        if (seq > last_acked_commit_seq_) {
            last_acked_commit_seq_ = seq;
        } else {
            break;
        }
    }
    draining_mouse_commits_ = false;
    if (drained_all) {
        pending_mouse_drain_ = false;
        if (!deferred_post_drain_commits_.empty()) {
            FlushDeferredPostDrainCommits();
        }
    } else if (active_ctx_) {
        pending_mouse_drain_ = true;
        ScheduleCommitRetry();
    }
    Release();
    return drained_all && deferred_post_drain_commits_.empty();
}

void XingYuTextService::DestroyPollWindow() {
    if (poll_hwnd_) {
        KillTimer(poll_hwnd_, kAiPollTimerId);
        KillTimer(poll_hwnd_, kOpenSettingsRetryTimerId);
        KillTimer(poll_hwnd_, kCommitRetryTimerId);
        KillTimer(poll_hwnd_, kHostDrawVerifyTimerId);
        DestroyWindow(poll_hwnd_);
        poll_hwnd_ = nullptr;
        // WIN12: Synchronously unregister window class outside DllMain once the last poll window is destroyed!
        AcquireSRWLockExclusive(&g_poll_class_lock);
        if (g_poll_wnd_live_count > 0 && --g_poll_wnd_live_count == 0) {
            UnregisterClassW(GetPollWndClassName(), g_hinst);
        }
        ReleaseSRWLockExclusive(&g_poll_class_lock);
    }
    ai_poll_running_ = false;
    poll_fail_streak_ = 0;
    shm_skip_streak_ = 0;
    open_settings_retries_ = 0;
    commit_retry_armed_ = false;
    commit_retry_count_ = 0;
    host_verify_timer_armed_ = false;
    host_verify_doc_epoch_ = 0;
    host_verify_revision_ = 0;
}

void XingYuTextService::UpdateAiPollTimer() {
    bool want_poll = (ui_policy_ == xingyu::ipc::UiPolicy::HostDraw) && cached_ai_loading_ && cached_composing_;
    if (want_poll && !ai_poll_running_) {
        EnsurePollWindow();
        if (poll_hwnd_ && SetTimer(poll_hwnd_, kAiPollTimerId, 45, nullptr) != 0) {
            ai_poll_running_ = true;
            poll_fail_streak_ = 0;
            shm_skip_streak_ = 0;
        }
    } else if (!want_poll && ai_poll_running_) {
        if (poll_hwnd_) KillTimer(poll_hwnd_, kAiPollTimerId);
        ai_poll_running_ = false;
        poll_fail_streak_ = 0;
        shm_skip_streak_ = 0;
    }
}

void XingYuTextService::PollUiLessSnapshot() {
    if (ui_policy_ != xingyu::ipc::UiPolicy::HostDraw || !cached_composing_) {
        UpdateAiPollTimer();
        return;
    }
    // P1-07 + WIN10: Skip redundant GetSnapshot pipe RTT while SHM revision is unchanged,
    // but periodically probe server liveness (every 12 ticks ~540ms) so a dead server never pins polling forever!
    uint32_t ep_poll = doc_epoch_;
    SyncSharedState();
    if (!thread_mgr_ || doc_epoch_ != ep_poll) return;
    if (shm_view_ && last_revision_ == last_ui_revision_ && cached_ai_loading_ && ++shm_skip_streak_ < 12) {
        return;
    }
    shm_skip_streak_ = 0;
    auto reply = RoundTrip(xingyu::ipc::MsgType::GetSnapshot, nullptr, 0, xingyu::ipc::kReqFlagWantSnapshot);
    // W05: Require reply.ok && reply.handled (ownership confirmed) before accepting poll snapshot
    if (!reply.ok || !reply.handled) {
        if (++poll_fail_streak_ >= 5) {
            cached_ai_loading_ = false;
            UpdateAiPollTimer();
        }
        return;
    }
    poll_fail_streak_ = 0;
    // IPC06: Compare against last_ui_revision_ (NOT shm-synced last_revision_) so HostDraw never misses AI updates!
    bool rev_changed = (reply.state_revision != last_ui_revision_);
    ApplyStateFlags(reply.state_flags, reply.is_composing, reply.state_revision);
    if (!thread_mgr_ || doc_epoch_ != ep_poll) return;
    if (rev_changed) {
        SyncUiElements(active_ctx_, reply.is_composing, Utf8ToWide(reply.preedit_utf8), reply.snapshot_json, reply.state_revision);
    }
    if (thread_mgr_) UpdateAiPollTimer();
}

LRESULT CALLBACK XingYuTextService::PollWndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* self = reinterpret_cast<XingYuTextService*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(cs->lpCreateParams));
        return TRUE;
    }
    if (!self) return DefWindowProcW(hwnd, msg, wp, lp);
    // D4: Track PollWndProc stack depth in IsIdleForHotSwap() and pin COM lifetime across all handlers!
    struct PollWndGuard {
        XingYuTextService* s;
        explicit PollWndGuard(XingYuTextService* p) : s(p) {
            s->AddRef();
            ++s->poll_wnd_depth_;
        }
        ~PollWndGuard() {
            --s->poll_wnd_depth_;
            s->Release();
        }
    };
    if (msg == WM_TIMER && wp == kAiPollTimerId) {
        PollWndGuard g(self);
        self->PollUiLessSnapshot();
        return 0;
    }
    if (msg == WM_TIMER && wp == kOpenSettingsRetryTimerId) {
        PollWndGuard g(self);
        if (self->open_settings_retries_ <= 0 || self->TrySendOpenSettings() || --self->open_settings_retries_ <= 0) {
            KillTimer(hwnd, kOpenSettingsRetryTimerId);
            self->open_settings_retries_ = 0;
        } else {
            ULONGLONG now = GetTickCount64();
            UINT next_ms = 600;
            if (self->pipe_backoff_until_ > now) {
                next_ms = static_cast<UINT>(std::min<ULONGLONG>(std::max<ULONGLONG>(600, (self->pipe_backoff_until_ - now) + 50), 2500));
            }
            SetTimer(hwnd, kOpenSettingsRetryTimerId, next_ms, nullptr);
        }
        return 0;
    }
    if (msg == WM_TIMER && wp == kCommitRetryTimerId) {
        KillTimer(hwnd, kCommitRetryTimerId);
        self->commit_retry_armed_ = false;
        PollWndGuard g(self);
        bool had_pending_end = (self->pending_end_comp_ != nullptr);
        size_t before_total = self->TotalPendingCommitCount() + self->pending_replay_keys_.size();
        // X05: Independently retry pending_end_comp_ clear+end even when pending_commits_ is empty!
        if (had_pending_end) {
            self->TryClearPendingEndComposition();
        }
        self->PumpPendingCommits();
        if ((self->pending_mouse_drain_ || !self->deferred_post_drain_commits_.empty()) && self->TotalPendingCommitCount() < 16) {
            self->DrainServerMouseCommit();
        }
        if (!self->pending_replay_keys_.empty() && self->TotalPendingCommitCount() < 16) {
            self->DrainPendingReplayKeys();
        }
        size_t after_total = self->TotalPendingCommitCount() + self->pending_replay_keys_.size();
        bool cleared_pending_end = had_pending_end && (self->pending_end_comp_ == nullptr);
        if (after_total < before_total || cleared_pending_end) {
            self->commit_retry_count_ = 0;
        }
        if (after_total > 0 || self->pending_mouse_drain_ || self->HasInflightReplay() || self->pending_end_comp_ != nullptr) {
            self->ScheduleCommitRetry();
        }
        return 0;
    }
    if (msg == WM_TIMER && wp == kHostDrawVerifyTimerId) {
        PollWndGuard g(self);
        self->OnHostDrawVerifyTimer();
        return 0;
    }
    if (msg == kWmHostDrawCompRefresh) {
        PollWndGuard g(self);
        self->DispatchHostDrawUiRefresh(static_cast<uint32_t>(wp));
        return 0;
    }
    if (msg == kWmPromoteHostDraw) {
        PollWndGuard g(self);
        self->PromoteToHostDrawOnHostRead(static_cast<uint32_t>(wp));
        return 0;
    }
    if (g_wm_drain_commit != 0 && msg == g_wm_drain_commit) {
        PollWndGuard g(self);
        if (static_cast<uint32_t>(wp) == self->session_id_ &&
            static_cast<uint32_t>(lp) == self->context_epoch_) {
            self->DrainServerMouseCommit();
        }
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

// ---------- ITfThreadMgrEventSink & ITfCompositionSink ----------

STDMETHODIMP XingYuTextService::OnSetFocus(BOOL fForeground) {
    if (!fForeground) {
        SendFocusOut();
    } else if (thread_mgr_) {
        // TSF05: Restore focus cleanly when host regains foreground
        ITfDocumentMgr* focus_dim = nullptr;
        if (SUCCEEDED(thread_mgr_->GetFocus(&focus_dim)) && focus_dim) {
            SendFocusIn(focus_dim);
            focus_dim->Release();
        }
    }
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnSetFocus(ITfDocumentMgr* pdimFocus, ITfDocumentMgr* pdimPrevFocus) {
    if (pdimFocus != pdimPrevFocus) {
        SendFocusOut();
        if (pdimFocus) {
            BindLocalFocusDoc(pdimFocus);
            // P0-01: Only open server IPC pipe on focus when this thread is actually foreground!
            if (IsCurrentThreadForeground(false)) {
                SendFocusIn(pdimFocus);
            }
        } else {
            // W4: Clear stale active_ctx_/active_doc_mgr_ when focus moves to a null-focus / ES_PASSWORD control
            BindLocalFocusDoc(nullptr);
        }
    }
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnPushContext(ITfContext* pic) {
    // TSF04 / FG07: Advance epochs BEFORE CancelComposition so server advances active_owner_epoch
    // cleanly and preserves ownership sync for subsequent FloatingBar actions!
    if (!pic || !IsContextInFocusedDoc(pic)) return S_OK;
    if (pic != active_ctx_) {
        InvalidateSensCache();
        bool need_ipc = focus_synced_ || cached_composing_ || pipe_ != INVALID_HANDLE_VALUE;
        EndUiElements();
        ResetHostDrawProbes();
        ui_policy_ = xingyu::ipc::UiPolicy::Unknown;
        EndActiveComposition();
        ++context_epoch_;
        ++doc_epoch_;
        last_acked_commit_seq_ = 0;
        pending_mouse_drain_ = false;
        ClearCommitRetry();
        DropPendingCommitsForOtherContext();
        cached_composing_ = false;
        cached_ai_loading_ = false;
        focus_synced_ = false;
        has_sent_caret_ = false;
        CancelPendingModifierTaps();
        UpdateAiPollTimer();
        if (active_ctx_) active_ctx_->Release();
        active_ctx_ = pic;
        active_ctx_->AddRef();
        if (reading_elem_) reading_elem_->SetContext(active_ctx_);
        if (need_ipc) {
            uint32_t cancel_flags = 0u;
            if (active_ctx_) {
                auto next_sens = QueryContextSensitivity(active_ctx_);
                if (next_sens == ContextSensitivity::PasswordOrDisabled) {
                    cancel_flags |= xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked;
                } else if (next_sens == ContextSensitivity::Unverified) {
                    cancel_flags |= xingyu::ipc::kReqFlagUnverifiedAiBlocked;
                }
            } else {
                // R404: No active ITfContext after pop — block AI/voice until an editable context is active!
                cancel_flags |= xingyu::ipc::kReqFlagUnverifiedAiBlocked;
            }
            auto reply = RoundTrip(xingyu::ipc::MsgType::CancelComposition, nullptr, 0, cancel_flags);
            if (reply.ok && (reply.state_flags & xingyu::ipc::kRespFlagIsOwner) != 0) {
                focus_synced_ = true;
                ApplyStateFlags(reply.state_flags, reply.is_composing, reply.state_revision);
            }
        }
    }
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnPopContext(ITfContext* pic) {
    if (!pic) return S_OK;
    if (pic == composition_ctx_ || pic == active_ctx_ || IsContextInFocusedDoc(pic)) {
        InvalidateSensCache();
        bool need_ipc = focus_synced_ || cached_composing_ || pipe_ != INVALID_HANDLE_VALUE;
        EndUiElements();
        ResetHostDrawProbes();
        ui_policy_ = xingyu::ipc::UiPolicy::Unknown;
        EndActiveComposition();
        ++context_epoch_;
        ++doc_epoch_;
        last_acked_commit_seq_ = 0;
        pending_mouse_drain_ = false;
        ClearCommitRetry();
        DropPendingCommitsForOtherContext();
        cached_composing_ = false;
        cached_ai_loading_ = false;
        focus_synced_ = false;
        has_sent_caret_ = false;
        CancelPendingModifierTaps();
        UpdateAiPollTimer();
        if (active_ctx_ == pic) {
            active_ctx_->Release();
            active_ctx_ = nullptr;
            if (active_doc_mgr_) active_doc_mgr_->GetTop(&active_ctx_);
            if (reading_elem_) reading_elem_->SetContext(active_ctx_);
        }
        if (need_ipc) {
            uint32_t cancel_flags = 0u;
            if (active_ctx_) {
                auto next_sens = QueryContextSensitivity(active_ctx_);
                if (next_sens == ContextSensitivity::PasswordOrDisabled) {
                    cancel_flags |= xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked;
                } else if (next_sens == ContextSensitivity::Unverified) {
                    cancel_flags |= xingyu::ipc::kReqFlagUnverifiedAiBlocked;
                }
            } else {
                // R404: No active ITfContext after pop — block AI/voice until an editable context is active!
                cancel_flags |= xingyu::ipc::kReqFlagUnverifiedAiBlocked;
            }
            auto reply = RoundTrip(xingyu::ipc::MsgType::CancelComposition, nullptr, 0, cancel_flags);
            if (reply.ok && (reply.state_flags & xingyu::ipc::kRespFlagIsOwner) != 0) {
                focus_synced_ = true;
                ApplyStateFlags(reply.state_flags, reply.is_composing, reply.state_revision);
            }
        }
    }
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnCompositionTerminated(TfEditCookie, ITfComposition* pComposition) {
    // TSF05: Only handle termination of the CURRENT active composition
    if (!composition_ || (pComposition && pComposition != composition_)) {
        return S_OK;
    }
    ++comp_gen_;
    ClearCompositionRef(composition_);
    EndUiElements();
    cached_composing_ = false;
    cached_radical_mode_ = false;
    cached_ai_loading_ = false;
    focus_synced_ = false;
    last_idle_digit_ = false;
    CancelPendingModifierTaps();
    UpdateAiPollTimer();
    auto reply = RoundTrip(xingyu::ipc::MsgType::CancelComposition, nullptr, 0);
    // FG05: If server confirmed ownership is still active on CancelComposition, restore focus_synced_
    // so subsequent FloatingBar actions (e.g. opening accent picker) receive synced SHM composing state!
    if (reply.ok && (reply.state_flags & xingyu::ipc::kRespFlagIsOwner) != 0) {
        focus_synced_ = true;
        ApplyStateFlags(reply.state_flags, reply.is_composing, reply.state_revision);
    }
    return S_OK;
}

// ---------- ITfKeyEventSink (Pure Passive Modifier Tap Observation + Single-Execution KeyDown) ----------

namespace {
bool IsKeyHeldAsync(int vk) {
    return (GetAsyncKeyState(vk) & 0x8000) != 0;
}

bool AnyNonModKeyHeld(UINT ignore_vk = 0) {
    // Check live physical hardware state across real typing/nav/function/OEM keys only
    // (avoids stale GetKeyboardState() queue latches in Electron/Chromium and pseudo VKs like VK_PROCESSKEY/IME).
    auto check_key = [ignore_vk](UINT k) -> bool {
        return (ignore_vk == 0 || k != ignore_vk) && IsKeyHeldAsync(static_cast<int>(k));
    };
    auto check_range = [&](UINT lo, UINT hi) -> bool {
        for (UINT k = lo; k <= hi; ++k) {
            if (check_key(k)) return true;
        }
        return false;
    };
    return check_key(VK_BACK) || check_key(VK_TAB) ||
           check_key(VK_RETURN) || check_key(VK_ESCAPE) ||
           check_range(VK_SPACE, VK_HELP) ||
           check_range('0', '9') ||
           check_range('A', 'Z') ||
           check_range(VK_NUMPAD0, VK_F24) ||
           check_range(VK_OEM_1, VK_OEM_3) ||
           check_range(VK_OEM_4, VK_OEM_8) ||
           check_key(VK_OEM_102);
}
} // namespace

namespace {
struct KeyTraceGuard {
    XingYuTextService* svc;
    int& depth;
    KeyTraceGuard(XingYuTextService* s, int& d) : svc(s), depth(d) {
        svc->AddRef();
        ++depth;
    }
    ~KeyTraceGuard() {
        --depth;
        svc->Release();
    }
};
} // namespace

ITfContext* XingYuTextService::ResolveLiveTapContext(ITfContext* pic) {
    if (pic) {
        pic->AddRef();
        return pic;
    }
    if (thread_mgr_) {
        ITfDocumentMgr* dm = nullptr;
        if (SUCCEEDED(thread_mgr_->GetFocus(&dm)) && dm) {
            ITfContext* top = nullptr;
            dm->GetTop(&top); // already AddRef'd
            dm->Release();
            if (top) return top;
        }
    }
    if (cached_composing_ && composition_ctx_) {
        composition_ctx_->AddRef();
        return composition_ctx_;
    }
    return nullptr;
}

void XingYuTextService::TryArmShiftTap(ITfContext* pic, UINT sh, LPARAM lParam, bool from_key_trace) {
    KeyTraceGuard ktg(this, key_trace_depth_);
    if (!thread_mgr_) return;
    if (ctrl_tap_vk_ != 0) {
        CancelPendingModifierTaps();
        ctrl_cancelled_ = true;
    } else {
        ctrl_cancelled_ = true;
    }
    ULONGLONG now = GetTickCount64();
    SyncSharedState();
    if (!thread_mgr_) return;
    bool is_repeat = (lParam & (1LL << 30)) != 0;
    bool other_mod = IsKeyHeldAsync(VK_CONTROL) || IsKeyHeldAsync(VK_MENU) ||
                     IsKeyHeldAsync(VK_LWIN) || IsKeyHeldAsync(VK_RWIN);
    bool other_shift = (sh == VK_LSHIFT && IsKeyHeldAsync(VK_RSHIFT)) ||
                       (sh == VK_RSHIFT && IsKeyHeldAsync(VK_LSHIFT));
    bool mouse_down = IsAnyMouseButtonDown();
    // Allow single just-typed composing key rollover (pressing Shift within 250ms while finger lifts off last letter)
    UINT rollover_vk = (cached_composing_ && last_nonmod_down_vk_ != 0 &&
                        (now - last_nonmod_down_tick_) <= 250) ? last_nonmod_down_vk_ : 0;
    bool non_mod_held = AnyNonModKeyHeld(rollover_vk);
    bool shift_side_allowed = (sh == VK_LSHIFT) ? cached_lshift_switch_ : (sh == VK_RSHIFT && cached_rshift_switch_);
    if (!shift_side_allowed || is_repeat || other_mod || other_shift || mouse_down || non_mod_held) {
        CancelPendingModifierTaps();
        shift_cancelled_ = true;
        return;
    }
    // TSF03: Preserve active non-stale arming on duplicate OnTestKeyDown/OnKeyTraceDown or synthetic repeats lacking bit 30
    // (avoids wiping mouse/modifier LSBs or resetting deadline), while cleanly re-arming if prior KeyUp was dropped!
    if (shift_tap_vk_ == sh && !shift_cancelled_ &&
        mod_tap_fg_hwnd_ == GetForegroundWindow() &&
        (now - shift_press_tick_) <= kMaxShiftTapMs) {
        return;
    }
    uint32_t ep = doc_epoch_;
    ITfContext* ctx = ResolveLiveTapContext(pic);
    if ((from_key_trace && !ctx) ||
        QueryContextSensitivity(ctx) == ContextSensitivity::PasswordOrDisabled ||
        !thread_mgr_ || doc_epoch_ != ep) {
        CancelPendingModifierTaps();
        shift_cancelled_ = true;
        if (ctx) ctx->Release();
        return;
    }
    ArmMouseTapGuard();
    shift_tap_vk_ = sh;
    shift_press_tick_ = now;
    shift_cancelled_ = false;
    shift_rollover_vk_ = rollover_vk;
    shift_rollover_up_lp_ = 0;
    shift_rollover_up_tick_ = 0;
    if (ctx) ctx->Release();
}

void XingYuTextService::TryArmCtrlTap(ITfContext* pic, UINT ct, LPARAM lParam, bool from_key_trace) {
    KeyTraceGuard ktg(this, key_trace_depth_);
    if (!thread_mgr_) return;
    if (shift_tap_vk_ != 0) {
        CancelPendingModifierTaps();
        shift_cancelled_ = true;
    } else {
        shift_cancelled_ = true;
    }
    SyncSharedState();
    if (!thread_mgr_) return;
    if (!cached_ctrl_switch_) {
        CancelPendingModifierTaps();
        ctrl_cancelled_ = true;
        return;
    }
    ULONGLONG now = GetTickCount64();
    bool is_repeat = (lParam & (1LL << 30)) != 0;
    bool other_mod = IsKeyHeldAsync(VK_SHIFT) || IsKeyHeldAsync(VK_MENU) ||
                     IsKeyHeldAsync(VK_LWIN) || IsKeyHeldAsync(VK_RWIN);
    bool other_ctrl = (ct == VK_LCONTROL && IsKeyHeldAsync(VK_RCONTROL)) ||
                      (ct == VK_RCONTROL && IsKeyHeldAsync(VK_LCONTROL));
    bool mouse_down = IsAnyMouseButtonDown();
    // A07: Mirror Shift tap 250ms composing rollover grace so rapid letter->Ctrl tap never misfires!
    UINT rollover_vk = (cached_composing_ && last_nonmod_down_vk_ != 0 &&
                        (now - last_nonmod_down_tick_) <= 250) ? last_nonmod_down_vk_ : 0;
    bool non_mod_held = AnyNonModKeyHeld(rollover_vk);
    if (is_repeat || other_mod || other_ctrl || mouse_down || non_mod_held) {
        CancelPendingModifierTaps();
        ctrl_cancelled_ = true;
        return;
    }
    if (ctrl_tap_vk_ == ct && !ctrl_cancelled_ &&
        mod_tap_fg_hwnd_ == GetForegroundWindow() &&
        (now - ctrl_press_tick_) <= kMaxShiftTapMs) {
        return;
    }
    uint32_t ep = doc_epoch_;
    ITfContext* ctx = ResolveLiveTapContext(pic);
    if ((from_key_trace && !ctx) ||
        QueryContextSensitivity(ctx) == ContextSensitivity::PasswordOrDisabled ||
        !thread_mgr_ || doc_epoch_ != ep) {
        CancelPendingModifierTaps();
        ctrl_cancelled_ = true;
        if (ctx) ctx->Release();
        return;
    }
    ArmMouseTapGuard();
    ctrl_tap_vk_ = ct;
    ctrl_press_tick_ = now;
    ctrl_cancelled_ = false;
    ctrl_rollover_vk_ = rollover_vk;
    ctrl_rollover_up_lp_ = 0;
    ctrl_rollover_up_tick_ = 0;
    if (ctx) ctx->Release();
}

STDMETHODIMP XingYuTextService::OnTestKeyDown(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    InvalidateSensCache();
    UINT vk = static_cast<UINT>(wParam);
    BYTE ks[256]{};
    GetKeyboardState(ks);

    // KEY02 / SHIFT-FIX: NEVER return *pfEaten = TRUE for Shift or Ctrl in OnTestKeyDown!
    // Returning TRUE in OnTestKeyDown causes Windows CtfImmProcessKey to rewrite WM_KEYDOWN(VK_SHIFT/VK_CONTROL)
    // into VK_PROCESSKEY (0xE5) BEFORE the host app sees it — breaking Shift+Delete on Desktop, Shift+Click,
    // accelerators, and games even if OnKeyDown returns FALSE! Observe passively and receive KeyDown/KeyUp
    // reliably via ITfKeyTraceEventSink (OnKeyTraceDown/OnKeyTraceUp) + OnTestKeyUp across BOTH Native TSF
    // (RichEdit/Chromium/Edge/Electron/Win11 Notepad/UWP) and IMM32 apps.
    UINT sh = NormalizeShiftVk(vk, lParam);
    if (sh != 0) {
        *pfEaten = FALSE;
        TryArmShiftTap(pic, sh, lParam, false);
        return S_OK;
    }

    UINT ct = NormalizeCtrlVk(vk, lParam);
    if (ct != 0) {
        *pfEaten = FALSE;
        TryArmCtrlTap(pic, ct, lParam, false);
        return S_OK;
    }

    bool shift_down_now = (ks[VK_SHIFT] & 0x80) != 0 || IsKeyHeldAsync(VK_SHIFT);
    bool ctrl_down_now = (ks[VK_CONTROL] & 0x80) != 0 || IsKeyHeldAsync(VK_CONTROL);
    if (shift_tap_vk_ != 0 || ctrl_tap_vk_ != 0 || shift_down_now || ctrl_down_now) {
        CancelPendingModifierTaps();
        if (shift_down_now) shift_cancelled_ = true;
        if (ctrl_down_now) ctrl_cancelled_ = true;
    } else if (vk != VK_MENU && vk != VK_LMENU && vk != VK_RMENU && vk != VK_LWIN && vk != VK_RWIN) {
        last_nonmod_down_vk_ = vk;
        last_nonmod_down_tick_ = GetTickCount64();
    }
    bool eat = ShouldEatKeyDown(pic, wParam, lParam, ks, true);
    bool ctrl_held = (ks[VK_CONTROL] & 0x80) != 0;
    bool shift_held = (ks[VK_SHIFT] & 0x80) != 0;
    bool alt_held = (ks[VK_MENU] & 0x80) != 0;
    bool win_held = (ks[VK_LWIN] & 0x80) != 0 || (ks[VK_RWIN] & 0x80) != 0;
    if (!eat && !cached_composing_ && !cached_ascii_mode_ && !cached_full_shape_ &&
        !ctrl_held && !shift_held && !alt_held && !win_held &&
        ((vk >= '0' && vk <= '9') ||
         (((ks[VK_NUMLOCK] & 0x01) != 0) && (vk >= VK_NUMPAD0 && vk <= VK_NUMPAD9)))) {
        last_idle_digit_ = true;
    } else {
        last_idle_digit_ = false;
    }
    last_eaten_test_keydown_us_ = eat ? NowMicros() : 0;
    *pfEaten = eat ? TRUE : FALSE;
    return S_OK;
}

bool XingYuTextService::ProcessSingleKeyIpc(
    ITfContext* pic, int32_t kc, int32_t mask, ContextSensitivity sens, bool is_fg,
    bool* out_handled, bool* out_write_sent) {
    // R06 + F09: EnsurePipe() BEFORE deciding piggyback so reconnects to a different/older server PID
    // never construct a 24-byte KeyWithCaretPayload until the server advertises kRespFlagCapKeyWithCaret!
    bool pipe_ready = EnsurePipe();
    bool was_composing_before = cached_composing_;
    bool had_sent_caret_before = has_sent_caret_;
    // PERF-GAME: Skip synchronous TF_ES_SYNC CaretRectEditSession + ImmGetContext on commit/cancel/nav/backspace
    // keys while already composing so Space/1-9/Enter commit lands on screen immediately without stalling the game UI thread!
    bool skip_caret_query = was_composing_before &&
        (kc == 0x20 || kc == 0xFF0D || kc == 0xFF1B || kc == 0xFF08 ||
         (kc >= '1' && kc <= '9') || (kc >= 0xFF51 && kc <= 0xFF56));
    RECT caret_rc{};
    bool queried_caret = !skip_caret_query && QueryCaretRect(pic, caret_rc, !was_composing_before);
    bool attach_caret = queried_caret && (!was_composing_before || !has_sent_caret_ ||
        caret_rc.left != last_sent_caret_.left || caret_rc.top != last_sent_caret_.top ||
        caret_rc.right != last_sent_caret_.right || caret_rc.bottom != last_sent_caret_.bottom);
    bool use_piggyback = pipe_ready && attach_caret && server_supports_key_with_caret_;
    if (attach_caret && !use_piggyback) {
        SendCaretRect(pic);
    }
    // W06: Do NOT early-return for Unverified Tab; forward kReqFlagUnverifiedAiBlocked to server so
    // server latches owner_ai_allowed=false (blocking FloatingBar AI too) and returns handled=false for Tab!
    uint32_t flags = xingyu::ipc::kReqFlagFgAware |
        (is_fg ? xingyu::ipc::kReqFlagForegroundThread : 0u);
    if (host_silent_hostdraw_fallback_) {
        flags |= xingyu::ipc::kReqFlagWantSnapshot;
    }
    if (use_piggyback) {
        flags |= xingyu::ipc::kReqFlagHasCaretRect;
    }
    if (sens == ContextSensitivity::PasswordOrDisabled) {
        flags |= xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked;
    } else if (sens == ContextSensitivity::Unverified) {
        flags |= xingyu::ipc::kReqFlagUnverifiedAiBlocked;
    }
    IpcReply reply{};
    if (use_piggyback) {
        xingyu::ipc::KeyWithCaretPayload kcp{ kc, mask, caret_rc.left, caret_rc.top, caret_rc.right, caret_rc.bottom };
        reply = RoundTrip(xingyu::ipc::MsgType::KeyDown, &kcp, sizeof(kcp), flags);
    } else {
        xingyu::ipc::KeyPayload kp{ kc, mask };
        reply = RoundTrip(xingyu::ipc::MsgType::KeyDown, &kp, sizeof(kp), flags);
    }
    if (out_write_sent) *out_write_sent = reply.write_sent;
    if (!reply.ok) {
        // W04 + WIN01: Distinguish unsent key (pipe connect/backoff failed -> pass key through to host app!)
        // from sent-but-unknown reply (read timed out -> eat if composing & reset epoch to avoid duplicate char).
        bool was_composing = cached_composing_;
        if (was_composing) {
            EndUiElements();
            EndActiveComposition();
            cached_composing_ = false;
            cached_ai_loading_ = false;
            UpdateAiPollTimer();
        }
        ++context_epoch_;
        focus_synced_ = false;
        if (out_handled) *out_handled = (was_composing && reply.write_sent);
        return false;
    }

    if (out_handled) *out_handled = reply.handled;
    // FG02 + R06a: Confirm focus_synced_ strictly from server ownership bit (or handled=true), and ONLY
    // cache last_sent_caret_ when the server actually received the 24-byte KeyWithCaretPayload (not downgraded)!
    if ((reply.state_flags & xingyu::ipc::kRespFlagIsOwner) != 0 || reply.handled) {
        focus_synced_ = true;
        if (reply.used_caret_payload) {
            last_sent_caret_ = caret_rc;
            has_sent_caret_ = true;
        }
    }
    HandleServerReply(pic, reply);
    // FG02 + R06a + PERF-GAME:
    // 1. If a piggybacked KeyWithCaretPayload downgraded to KeyPayload on mid-composition reconnect,
    //    forward the already-queried `caret_rc` directly via UpdateCaretRect (0 extra TF_ES_SYNC!).
    // 2. Otherwise, if no caret rect was available before composition started (e.g. RichEdit needs an active
    //    composition range), query once strictly on the false->true transition in non-HostDraw apps.
    if (!has_sent_caret_ && ui_policy_ != xingyu::ipc::UiPolicy::HostDraw &&
        reply.ok && reply.handled && reply.is_composing) {
        if (queried_caret && !reply.used_caret_payload &&
            (caret_rc.left != 0 || caret_rc.top != 0 || caret_rc.right != 0 || caret_rc.bottom != 0)) {
            xingyu::ipc::RectPayload rp{ caret_rc.left, caret_rc.top, caret_rc.right, caret_rc.bottom };
            auto cr = RoundTrip(xingyu::ipc::MsgType::UpdateCaretRect, &rp, sizeof(rp));
            if (cr.ok && cr.handled) {
                last_sent_caret_ = caret_rc;
                has_sent_caret_ = true;
            }
        } else if (!was_composing_before || had_sent_caret_before) {
            SendCaretRect(pic);
        }
    }
    SyncSharedState();
    return true;
}

void XingYuTextService::DrainPendingReplayKeys() {
    if (replaying_keys_) return;
    replaying_keys_ = true;
    auto is_nav_or_ctrl_vk = [](UINT vk) -> bool {
        switch (vk) {
        case VK_BACK: case VK_RETURN: case VK_TAB: case VK_ESCAPE:
        case VK_LEFT: case VK_RIGHT: case VK_UP: case VK_DOWN:
        case VK_PRIOR: case VK_NEXT: case VK_HOME: case VK_END: case VK_DELETE:
            return true;
        default:
            return false;
        }
    };
    while (!pending_replay_keys_.empty() && TotalPendingCommitCount() < 16) {
        // R05b1: Wait for any self-injected SendInput control/nav key to be delivered to host before replaying next key!
        if (passthrough_injected_vk_ != 0) {
            if (GetTickCount64() <= passthrough_injected_until_) {
                ScheduleCommitRetry();
                break;
            }
            passthrough_injected_vk_ = 0;
            passthrough_injected_until_ = 0;
        }
        auto item = pending_replay_keys_.front();
        if (!item.ctx || item.ctx != active_ctx_ || item.doc_epoch != doc_epoch_) {
            pending_replay_keys_.pop_front();
            if (item.ctx) item.ctx->Release();
            continue;
        }
        // R05b1: For idle control/navigation keys, wait for all pending async commits to drain first
        // so SendInput never races ahead of uncommitted Chinese text!
        bool is_ctrl_nav = is_nav_or_ctrl_vk(item.vk);
        if (is_ctrl_nav && !cached_composing_ && TotalPendingCommitCount() > 0) {
            ScheduleCommitRetry();
            break;
        }
        // R05b2: Short-circuit BEFORE popping or calling ProcessSingleKeyIpc while pipe_backoff_until_ is active
        // (avoids useless QueryCaretRect during backoff and ensures every attempted failure counts toward item.retries!).
        if (pipe_backoff_until_ > GetTickCount64()) {
            ScheduleCommitRetry();
            break;
        }
        pending_replay_keys_.pop_front();
        bool handled = false;
        bool write_sent = false;
        bool ok = ProcessSingleKeyIpc(item.ctx, item.kc, item.mask, item.sens, item.is_fg, &handled, &write_sent);
        if (!ok) {
            if (!write_sent && item.retries < 3 &&
                item.ctx == active_ctx_ && item.doc_epoch == doc_epoch_) {
                ++item.retries;
                pending_replay_keys_.push_front(item);
                ScheduleCommitRetry();
            } else {
                item.ctx->Release();
                if (!pending_replay_keys_.empty()) {
                    commit_retry_count_ = 0;
                    ScheduleCommitRetry();
                }
            }
            break;
        }
        if (!handled) {
            // R05b1-A + R7-28: Never degrade Ctrl/Alt shortcuts into literal text; handle plain ASCII AND
            // X11 keypad keysyms (0xFFB0..0xFFBD, after a queued Space ended composition!) via CommitText,
            // and ALL idle eaten navigation/control keys via marked self-injected SendInput preserving Shift!
            constexpr int32_t kCtrlAltMask = (1 << 2) | (1 << 3);
            char kp_ascii = 0;
            if (item.kc >= 0xFFB0 && item.kc <= 0xFFB9) {
                kp_ascii = static_cast<char>('0' + (item.kc - 0xFFB0));
            } else if (item.kc == 0xFFAE) {
                kp_ascii = '.';
            } else if (item.kc == 0xFFAA) {
                kp_ascii = '*';
            } else if (item.kc == 0xFFAB) {
                kp_ascii = '+';
            } else if (item.kc == 0xFFAD) {
                kp_ascii = '-';
            } else if (item.kc == 0xFFAF) {
                kp_ascii = '/';
            } else if (item.kc == 0xFFBD) {
                kp_ascii = '=';
            }
            if ((item.mask & kCtrlAltMask) == 0 && item.kc >= 0x20 && item.kc <= 0x7E) {
                std::string ch(1, static_cast<char>(item.kc));
                CommitText(item.ctx, ch, true);
            } else if ((item.mask & kCtrlAltMask) == 0 && kp_ascii != 0) {
                std::string ch(1, kp_ascii);
                CommitText(item.ctx, ch, true);
            } else if ((item.mask & kCtrlAltMask) == 0 && !cached_composing_ && is_ctrl_nav &&
                       IsCurrentThreadForeground(true)) {
                if (TotalPendingCommitCount() > 0) {
                    if (item.retries < 3) {
                        ++item.retries;
                        pending_replay_keys_.push_front(item);
                        ScheduleCommitRetry();
                        break;
                    }
                } else {
                    bool want_shift = (item.mask & (1 << 0)) != 0;
                    bool shift_already_down = (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
                    bool synth_shift = want_shift && !shift_already_down;
                    INPUT inputs[4]{};
                    UINT cnt = 0;
                    if (synth_shift) {
                        inputs[cnt].type = INPUT_KEYBOARD;
                        inputs[cnt].ki.wVk = VK_SHIFT;
                        ++cnt;
                    }
                    inputs[cnt].type = INPUT_KEYBOARD;
                    inputs[cnt].ki.wVk = static_cast<WORD>(item.vk);
                    ++cnt;
                    inputs[cnt].type = INPUT_KEYBOARD;
                    inputs[cnt].ki.wVk = static_cast<WORD>(item.vk);
                    inputs[cnt].ki.dwFlags = KEYEVENTF_KEYUP;
                    ++cnt;
                    if (synth_shift) {
                        inputs[cnt].type = INPUT_KEYBOARD;
                        inputs[cnt].ki.wVk = VK_SHIFT;
                        inputs[cnt].ki.dwFlags = KEYEVENTF_KEYUP;
                        ++cnt;
                    }
                    passthrough_injected_vk_ = item.vk;
                    passthrough_injected_until_ = GetTickCount64() + 250;
                    UINT sent = SendInput(cnt, inputs, sizeof(INPUT));
                    if (sent != cnt) {
                        passthrough_injected_vk_ = 0;
                        passthrough_injected_until_ = 0;
                    }
                    item.ctx->Release();
                    if (HasInflightReplay()) {
                        ScheduleCommitRetry();
                    }
                    break;
                }
            }
        }
        item.ctx->Release();
    }
    replaying_keys_ = false;
}

STDMETHODIMP XingYuTextService::OnKeyDown(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    last_eaten_test_keydown_us_ = 0;
    UINT vk = static_cast<UINT>(wParam);
    BYTE ks[256]{};
    GetKeyboardState(ks);

    // Defensive pass-through: Shift/Ctrl are observed passively in OnTestKeyDown/OnTestKeyUp and never eaten.
    if (NormalizeShiftVk(vk, lParam) != 0 || NormalizeCtrlVk(vk, lParam) != 0) {
        InvalidateSensCache();
        *pfEaten = FALSE;
        return S_OK;
    }

    // Any other key pressed cancels Shift & Ctrl taps and disarms mouse hook
    CancelPendingModifierTaps();
    if ((ks[VK_SHIFT] & 0x80) != 0 || IsKeyHeldAsync(VK_SHIFT)) shift_cancelled_ = true;
    if ((ks[VK_CONTROL] & 0x80) != 0 || IsKeyHeldAsync(VK_CONTROL)) ctrl_cancelled_ = true;

    ContextSensitivity sens = ContextSensitivity::Normal;
    if (!ShouldEatKeyDown(pic, wParam, lParam, ks, false, &sens)) {
        *pfEaten = FALSE;
        return S_OK;
    }

    int32_t mask = 0;
    int32_t kc = VkToX11Keycode(vk, lParam, ks, mask, false);
    if (kc == 0) {
        *pfEaten = FALSE;
        return S_OK;
    }

    // FG03: Ensure local DocumentMgr/Context binding is populated even on direct KeyDown auto-takeover
    if (pic && (pic != active_ctx_ || !active_doc_mgr_)) {
        BindLocalContext(pic);
    }

    // R2-05 + R05 + R05b1-B: Under heavy commit backpressure (>=16) OR any queued/in-flight replay key,
    // drain pending commits & earlier replayed keys first, and buffer overflow keystrokes in FIFO order!
    if (TotalPendingCommitCount() >= 16 || HasInflightReplay()) {
        PumpPendingCommits();
        if (!deferred_post_drain_commits_.empty() && TotalPendingCommitCount() < 16) {
            DrainServerMouseCommit();
        }
        if (!pending_replay_keys_.empty() && TotalPendingCommitCount() < 16) {
            DrainPendingReplayKeys();
        }
        if (TotalPendingCommitCount() >= 16 || HasInflightReplay()) {
            if (pic && pending_replay_keys_.size() < 32) {
                pic->AddRef();
                pending_replay_keys_.push_back({
                    pic, doc_epoch_, vk, kc, mask, sens, IsCurrentThreadForeground(true)
                });
                ScheduleCommitRetry();
                *pfEaten = TRUE;
                return S_OK;
            }
            ScheduleCommitRetry();
            *pfEaten = cached_composing_ ? TRUE : FALSE;
            return S_OK;
        }
    }

    bool was_composing_before = cached_composing_;
    bool handled = false;
    bool write_sent = false;
    bool ipc_ok = ProcessSingleKeyIpc(pic, kc, mask, sens, IsCurrentThreadForeground(true), &handled, &write_sent);
    // PERF-01: If OnTestKeyDown already ate an idle plain printable/numpad key and IPC failed BEFORE writing
    // (transient pipe/backoff under heavy PC load), commit the literal character instead of dropping the key!
    if (!ipc_ok && !was_composing_before && !write_sent && pic) {
        constexpr int32_t kCtrlAltMask = (1 << 2) | (1 << 3);
        char fallback_ch = 0;
        if ((mask & kCtrlAltMask) == 0) {
            if (kc >= 0x20 && kc <= 0x7E) {
                fallback_ch = static_cast<char>(kc);
            } else if (kc >= 0xFFB0 && kc <= 0xFFB9) {
                fallback_ch = static_cast<char>('0' + (kc - 0xFFB0));
            } else if (kc == 0xFFAE) {
                fallback_ch = '.';
            } else if (kc == 0xFFAA) {
                fallback_ch = '*';
            } else if (kc == 0xFFAB) {
                fallback_ch = '+';
            } else if (kc == 0xFFAD) {
                fallback_ch = '-';
            } else if (kc == 0xFFAF) {
                fallback_ch = '/';
            }
        }
        if (fallback_ch != 0) {
            std::string literal(1, fallback_ch);
            if (CommitText(pic, literal, true)) {
                handled = true;
            }
        }
    }
    *pfEaten = handled ? TRUE : FALSE;
    return S_OK;
}

void XingYuTextService::TryCompleteShiftTap(ITfContext* pic, UINT released_vk, bool from_key_trace) {
    KeyTraceGuard ktg(this, key_trace_depth_);
    if (ctrl_tap_vk_ != 0) {
        CancelPendingModifierTaps();
        ctrl_cancelled_ = true;
        shift_cancelled_ = false;
        return;
    }
    if (shift_tap_vk_ == 0) {
        shift_cancelled_ = false;
        shift_rollover_vk_ = 0;
        shift_rollover_up_lp_ = 0;
        shift_rollover_up_tick_ = 0;
        return;
    }
    UINT armed = shift_tap_vk_;
    if (released_vk == 0 && IsKeyHeldAsync(static_cast<int>(armed))) {
        CancelPendingModifierTaps();
        shift_cancelled_ = true;
        return;
    }
    UINT sh = (released_vk != 0) ? released_vk : armed;
    bool cancelled = shift_cancelled_;
    bool async_mouse_clicked = false;
    for (int mvk : { VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2 }) {
        if ((GetAsyncKeyState(mvk) & 0x8001) != 0) {
            async_mouse_clicked = true;
        }
    }
    bool fg_changed = (mod_tap_fg_hwnd_ != nullptr && GetForegroundWindow() != mod_tap_fg_hwnd_);
    bool mouse_used = g_tls_mouse_activity || async_mouse_clicked || fg_changed ||
                      (ReadServerUiInteractSeq() != mod_tap_ui_seq_);
    ULONGLONG elapsed = GetTickCount64() - shift_press_tick_;
    shift_tap_vk_ = 0;
    shift_cancelled_ = false;
    shift_rollover_vk_ = 0;
    shift_rollover_up_lp_ = 0;
    shift_rollover_up_tick_ = 0;
    mod_tap_fg_hwnd_ = nullptr;
    DisarmMouseTapGuard();

    int opp_shift = (sh == VK_LSHIFT) ? VK_RSHIFT : VK_LSHIFT;
    bool other_mod = false;
    for (int om : { opp_shift, VK_LCONTROL, VK_RCONTROL, VK_MENU, VK_LWIN, VK_RWIN }) {
        if ((GetAsyncKeyState(om) & 0x8001) != 0) {
            other_mod = true;
        }
    }
    bool mouse_down = mouse_used || IsAnyMouseButtonDown();
    if (!thread_mgr_) return;
    uint32_t ep = doc_epoch_;
    SyncSharedState();
    if (!thread_mgr_ || doc_epoch_ != ep) return;
    bool shift_side_allowed = (sh == VK_LSHIFT) ? cached_lshift_switch_ : (sh == VK_RSHIFT && cached_rshift_switch_);
    ITfContext* ctx = ResolveLiveTapContext(pic);
    if (sh == armed && !cancelled && !other_mod && !mouse_down &&
        elapsed <= kMaxShiftTapMs && shift_side_allowed &&
        (!from_key_trace || ctx != nullptr) &&
        doc_epoch_ == ep && thread_mgr_ != nullptr &&
        QueryContextSensitivity(ctx) != ContextSensitivity::PasswordOrDisabled &&
        doc_epoch_ == ep && thread_mgr_ != nullptr) {
        if (ctx && (ctx != active_ctx_ || !active_doc_mgr_)) {
            BindLocalContext(ctx);
            if (!thread_mgr_ || active_ctx_ != ctx) {
                ctx->Release();
                return;
            }
            // W3: Refresh ep after BindLocalContext(ctx) advances doc_epoch_ so HandleServerReply is not skipped!
            ep = doc_epoch_;
        }
        if (thread_mgr_ != nullptr) {
            uint32_t sh_flags = xingyu::ipc::kReqFlagFgAware |
                (IsCurrentThreadForeground(true) ? xingyu::ipc::kReqFlagForegroundThread : 0u);
            auto reply = RoundTrip(xingyu::ipc::MsgType::ShiftTap, nullptr, 0, sh_flags);
            if (thread_mgr_ != nullptr && doc_epoch_ == ep) {
                HandleServerReply(ctx, reply);
                if (thread_mgr_ != nullptr && doc_epoch_ == ep) {
                    SyncSharedState();
                }
            }
        }
    }
    if (ctx) ctx->Release();
}

void XingYuTextService::TryCompleteCtrlTap(ITfContext* pic, UINT released_vk, bool from_key_trace) {
    KeyTraceGuard ktg(this, key_trace_depth_);
    if (shift_tap_vk_ != 0) {
        CancelPendingModifierTaps();
        shift_cancelled_ = true;
        ctrl_cancelled_ = false;
        return;
    }
    if (ctrl_tap_vk_ == 0) {
        ctrl_cancelled_ = false;
        ctrl_rollover_vk_ = 0;
        ctrl_rollover_up_lp_ = 0;
        ctrl_rollover_up_tick_ = 0;
        return;
    }
    UINT armed = ctrl_tap_vk_;
    if (released_vk == 0 && IsKeyHeldAsync(static_cast<int>(armed))) {
        CancelPendingModifierTaps();
        ctrl_cancelled_ = true;
        return;
    }
    UINT ct = (released_vk != 0) ? released_vk : armed;
    bool cancelled = ctrl_cancelled_;
    bool async_mouse_clicked = false;
    for (int mvk : { VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2 }) {
        if ((GetAsyncKeyState(mvk) & 0x8001) != 0) {
            async_mouse_clicked = true;
        }
    }
    bool fg_changed = (mod_tap_fg_hwnd_ != nullptr && GetForegroundWindow() != mod_tap_fg_hwnd_);
    bool mouse_used = g_tls_mouse_activity || async_mouse_clicked || fg_changed ||
                      (ReadServerUiInteractSeq() != mod_tap_ui_seq_);
    ULONGLONG elapsed = GetTickCount64() - ctrl_press_tick_;
    ctrl_tap_vk_ = 0;
    ctrl_cancelled_ = false;
    ctrl_rollover_vk_ = 0;
    ctrl_rollover_up_lp_ = 0;
    ctrl_rollover_up_tick_ = 0;
    mod_tap_fg_hwnd_ = nullptr;
    DisarmMouseTapGuard();

    int opp_ctrl = (ct == VK_LCONTROL) ? VK_RCONTROL : VK_LCONTROL;
    bool other_mod = false;
    for (int om : { opp_ctrl, VK_LSHIFT, VK_RSHIFT, VK_MENU, VK_LWIN, VK_RWIN }) {
        if ((GetAsyncKeyState(om) & 0x8001) != 0) {
            other_mod = true;
        }
    }
    bool mouse_down = mouse_used || IsAnyMouseButtonDown();
    if (!thread_mgr_) return;
    uint32_t ep = doc_epoch_;
    SyncSharedState();
    if (!thread_mgr_ || doc_epoch_ != ep) return;
    ITfContext* ctx = ResolveLiveTapContext(pic);
    if (ct == armed && !cancelled && !other_mod && !mouse_down &&
        elapsed <= kMaxShiftTapMs && cached_ctrl_switch_ &&
        (!from_key_trace || ctx != nullptr) &&
        doc_epoch_ == ep && thread_mgr_ != nullptr &&
        QueryContextSensitivity(ctx) != ContextSensitivity::PasswordOrDisabled &&
        doc_epoch_ == ep && thread_mgr_ != nullptr) {
        if (ctx && (ctx != active_ctx_ || !active_doc_mgr_)) {
            BindLocalContext(ctx);
            if (!thread_mgr_ || active_ctx_ != ctx) {
                ctx->Release();
                return;
            }
            ep = doc_epoch_;
        }
        if (thread_mgr_ != nullptr) {
            uint32_t ct_flags = xingyu::ipc::kReqFlagFgAware |
                (IsCurrentThreadForeground(true) ? xingyu::ipc::kReqFlagForegroundThread : 0u);
            // A07: Route Ctrl tap through MsgType::CtrlTap so shift_commit_ascii commits active composing text!
            auto reply = RoundTrip(xingyu::ipc::MsgType::CtrlTap, nullptr, 0, ct_flags);
            if (thread_mgr_ != nullptr && doc_epoch_ == ep) {
                HandleServerReply(ctx, reply);
                if (thread_mgr_ != nullptr && doc_epoch_ == ep) {
                    SyncSharedState();
                }
            }
        }
    }
    if (ctx) ctx->Release();
}

STDMETHODIMP XingYuTextService::OnTestKeyUp(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    InvalidateSensCache();
    last_eaten_test_keydown_us_ = 0;
    // KEY02 / SHIFT-FIX: ALWAYS pass Shift/Ctrl KeyUp through untouched (*pfEaten = FALSE) so apps, Explorer,
    // and games ALWAYS see balanced Shift/Ctrl keyups with zero VK_PROCESSKEY conversion!
    *pfEaten = FALSE;

    UINT vk = static_cast<UINT>(wParam);
    UINT sh = NormalizeShiftVk(vk, lParam);
    if (sh != 0) {
        TryCompleteShiftTap(pic, sh, false);
        return S_OK;
    }

    UINT ct = NormalizeCtrlVk(vk, lParam);
    if (ct != 0) {
        TryCompleteCtrlTap(pic, ct, false);
        return S_OK;
    }

    // W2 + A07: Allow twin (OnKeyTraceUp, OnTestKeyUp) delivery of exact pre-Shift/Ctrl composing rollover key release
    if (shift_tap_vk_ != 0 && shift_rollover_vk_ != 0 && vk == shift_rollover_vk_) {
        ULONGLONG now = GetTickCount64();
        if (shift_rollover_up_tick_ == 0) {
            shift_rollover_up_lp_ = lParam;
            shift_rollover_up_tick_ = now;
            return S_OK;
        }
        if (lParam == shift_rollover_up_lp_ && (now - shift_rollover_up_tick_) <= 50) {
            shift_rollover_vk_ = 0;
            shift_rollover_up_lp_ = 0;
            shift_rollover_up_tick_ = 0;
            return S_OK;
        }
    }
    if (ctrl_tap_vk_ != 0 && ctrl_rollover_vk_ != 0 && vk == ctrl_rollover_vk_) {
        ULONGLONG now = GetTickCount64();
        if (ctrl_rollover_up_tick_ == 0) {
            ctrl_rollover_up_lp_ = lParam;
            ctrl_rollover_up_tick_ = now;
            return S_OK;
        }
        if (lParam == ctrl_rollover_up_lp_ && (now - ctrl_rollover_up_tick_) <= 50) {
            ctrl_rollover_vk_ = 0;
            ctrl_rollover_up_lp_ = 0;
            ctrl_rollover_up_tick_ = 0;
            return S_OK;
        }
    }

    // Cancel armed Shift/Ctrl taps if a non-modifier KeyUp arrives while armed (e.g. RegisterHotKey swallowed KeyDown!)
    if (shift_tap_vk_ != 0 || ctrl_tap_vk_ != 0) {
        CancelPendingModifierTaps();
        if (IsKeyHeldAsync(VK_SHIFT)) shift_cancelled_ = true;
        if (IsKeyHeldAsync(VK_CONTROL)) ctrl_cancelled_ = true;
    }
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnKeyUp(ITfContext*, WPARAM, LPARAM, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    InvalidateSensCache();
    last_eaten_test_keydown_us_ = 0;
    *pfEaten = FALSE;
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnPreservedKey(ITfContext*, REFGUID, BOOL* pfEaten) {
    if (pfEaten) *pfEaten = FALSE;
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnKeyTraceDown(WPARAM wParam, LPARAM lParam) {
    KeyTraceGuard ktg(this, key_trace_depth_);
    if (!thread_mgr_) return S_OK;
    UINT vk = static_cast<UINT>(wParam);
    UINT sh = NormalizeShiftVk(vk, lParam);
    if (sh != 0) {
        TryArmShiftTap(nullptr, sh, lParam, true);
        return S_OK;
    }
    UINT ct = NormalizeCtrlVk(vk, lParam);
    if (ct != 0) {
        TryArmCtrlTap(nullptr, ct, lParam, true);
        return S_OK;
    }
    // Any non-Shift/non-Ctrl key pressed while Shift/Ctrl is armed or held cancels solo tap
    bool shift_down_now = IsKeyHeldAsync(VK_SHIFT);
    bool ctrl_down_now = IsKeyHeldAsync(VK_CONTROL);
    if (shift_tap_vk_ != 0 || ctrl_tap_vk_ != 0 || shift_down_now || ctrl_down_now) {
        CancelPendingModifierTaps();
        if (shift_down_now) shift_cancelled_ = true;
        if (ctrl_down_now) ctrl_cancelled_ = true;
    } else if (vk != VK_MENU && vk != VK_LMENU && vk != VK_RMENU && vk != VK_LWIN && vk != VK_RWIN) {
        last_nonmod_down_vk_ = vk;
        last_nonmod_down_tick_ = GetTickCount64();
    }
    return S_OK;
}

STDMETHODIMP XingYuTextService::OnKeyTraceUp(WPARAM wParam, LPARAM lParam) {
    KeyTraceGuard ktg(this, key_trace_depth_);
    if (!thread_mgr_) return S_OK;
    UINT vk = static_cast<UINT>(wParam);
    UINT sh = NormalizeShiftVk(vk, lParam);
    if (sh != 0) {
        InvalidateSensCache();
        TryCompleteShiftTap(nullptr, sh, true);
        return S_OK;
    }
    UINT ct = NormalizeCtrlVk(vk, lParam);
    if (ct != 0) {
        InvalidateSensCache();
        TryCompleteCtrlTap(nullptr, ct, true);
        return S_OK;
    }
    if (shift_tap_vk_ == 0 && ctrl_tap_vk_ == 0) return S_OK;
    // W2 + A07: Allow twin (OnKeyTraceUp, OnTestKeyUp) delivery of exact pre-Shift/Ctrl composing rollover key release
    if (shift_tap_vk_ != 0 && shift_rollover_vk_ != 0 && vk == shift_rollover_vk_) {
        ULONGLONG now = GetTickCount64();
        if (shift_rollover_up_tick_ == 0) {
            shift_rollover_up_lp_ = lParam;
            shift_rollover_up_tick_ = now;
            return S_OK;
        }
        if (lParam == shift_rollover_up_lp_ && (now - shift_rollover_up_tick_) <= 50) {
            shift_rollover_vk_ = 0;
            shift_rollover_up_lp_ = 0;
            shift_rollover_up_tick_ = 0;
            return S_OK;
        }
    }
    if (ctrl_tap_vk_ != 0 && ctrl_rollover_vk_ != 0 && vk == ctrl_rollover_vk_) {
        ULONGLONG now = GetTickCount64();
        if (ctrl_rollover_up_tick_ == 0) {
            ctrl_rollover_up_lp_ = lParam;
            ctrl_rollover_up_tick_ = now;
            return S_OK;
        }
        if (lParam == ctrl_rollover_up_lp_ && (now - ctrl_rollover_up_tick_) <= 50) {
            ctrl_rollover_vk_ = 0;
            ctrl_rollover_up_lp_ = 0;
            ctrl_rollover_up_tick_ = 0;
            return S_OK;
        }
    }
    CancelPendingModifierTaps();
    if (IsKeyHeldAsync(VK_SHIFT)) shift_cancelled_ = true;
    if (IsKeyHeldAsync(VK_CONTROL)) ctrl_cancelled_ = true;
    return S_OK;
}

} // namespace xingyu::tsf
