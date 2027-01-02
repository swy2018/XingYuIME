#include "candidate_window.h"
#include "floating_bar.h"
#include "pipe_server.h"
#include "xingyu_core.h"
#include <windows.h>
#include <exdisp.h>
#include <oleauto.h>
#include <sddl.h>
#include <shellapi.h>
#include <shldisp.h>
#include <shlobj.h>
#include <userenv.h>
#include <algorithm>
#include <atomic>
#include <cctype>
#include <condition_variable>
#include <cstring>
#include <deque>
#include <filesystem>
#include <map>
#include <mutex>
#include <string>
#include <thread>
#include <variant>
#include <vector>

namespace {

constexpr UINT WM_XINGYU_UPDATE_UI = WM_APP + 2;
constexpr UINT WM_XINGYU_RELOAD_SETTINGS = WM_APP + 3;
constexpr UINT WM_XINGYU_SHOW_DEMO = WM_APP + 4;
constexpr UINT WM_XINGYU_AI_WAKE = WM_APP + 5;
constexpr UINT WM_XINGYU_UPDATE_BAR = WM_APP + 6;
constexpr UINT WM_XINGYU_ARM_GRACE = WM_APP + 7;
constexpr UINT WM_XINGYU_DISARM_GRACE = WM_APP + 8;
constexpr UINT WM_XINGYU_OPEN_SETTINGS = WM_APP + 9;
constexpr UINT WM_XINGYU_BAR_MAYBE_HIDE = WM_APP + 10;
constexpr UINT WM_XINGYU_SHOW_TRAY_MENU = WM_APP + 11;
constexpr UINT WM_XINGYU_VOICE_DONE = WM_APP + 12;
constexpr UINT WM_XINGYU_VOICE_STARTED = WM_APP + 13;
constexpr UINT WM_XINGYU_VOICE_CANCEL = WM_APP + 14;
constexpr UINT_PTR kDisconnectGraceTimerId = 502;
constexpr UINT_PTR kUiRetryTimerId = 503;
constexpr UINT_PTR kBarInactiveTimerId = 504;
constexpr UINT_PTR kVoiceHudPollTimerId = 505;
constexpr UINT_PTR kVoiceHudAutoHideTimerId = 506;
constexpr int kVoiceBaseHotkeyId = 101;
constexpr int kVoiceAiHotkeyId = 102;
constexpr int kVoiceEscHotkeyId = 103;
constexpr ULONGLONG kReconnectGraceMs = 1500;
constexpr UINT kBarInactiveHideDelayMs = 300;
const UINT g_wm_drain_commit = RegisterWindowMessageW(L"XingYuIME_DrainPendingCommit_v1");

// Dynamic FFI loader so XingYuServer works cleanly when xingyu_ffi.dll sits beside the exe
struct FfiApi {
    HMODULE mod = nullptr;
    decltype(&xingyu_free_string) free_string = nullptr;
    decltype(&xingyu_open) open = nullptr;
    decltype(&xingyu_close) close = nullptr;
    decltype(&xingyu_warmup_static_models) warmup_static_models = nullptr;
    decltype(&xingyu_attach_rime) attach_rime = nullptr;
    decltype(&xingyu_reload_settings) reload_settings = nullptr;
    decltype(&xingyu_flush_user_freq) flush_user_freq = nullptr;
    decltype(&xingyu_clear_composition) clear_composition = nullptr;
    decltype(&xingyu_set_wake_callback) set_wake_callback = nullptr;
    decltype(&xingyu_get_state_revision) get_state_revision = nullptr;
    decltype(&xingyu_focus_app) focus_app = nullptr;
    decltype(&xingyu_set_host_draw_mode) set_host_draw_mode = nullptr;
    decltype(&xingyu_shift_tap) shift_tap = nullptr;
    decltype(&xingyu_ctrl_tap) ctrl_tap = nullptr;
    decltype(&xingyu_toggle_mode) toggle_mode = nullptr;
    decltype(&xingyu_process_key) process_key = nullptr;
    decltype(&xingyu_process_key_ex) process_key_ex = nullptr;
    decltype(&xingyu_select_candidate) select_candidate = nullptr;
    decltype(&xingyu_select_candidate_rev) select_candidate_rev = nullptr;
    decltype(&xingyu_get_snapshot_json) get_snapshot_json = nullptr;
    decltype(&xingyu_trigger_ai) trigger_ai = nullptr;
    decltype(&xingyu_candidate_action) candidate_action = nullptr;
    decltype(&xingyu_get_settings_json) get_settings_json = nullptr;
    decltype(&xingyu_update_settings_json) update_settings_json = nullptr;
    decltype(&xingyu_get_resolved_skin_json) get_resolved_skin_json = nullptr;
    decltype(&xingyu_get_resolved_skin_for_mode_json) get_resolved_skin_for_mode_json = nullptr;
    decltype(&xingyu_sync_now) sync_now = nullptr;
    decltype(&xingyu_voice_start_capture_json) voice_start_capture_json = nullptr;
    decltype(&xingyu_voice_stop_server_json) voice_stop_server_json = nullptr;
    decltype(&xingyu_voice_stop_and_transcribe_json) voice_stop_and_transcribe_json = nullptr;
    decltype(&xingyu_voice_stop_and_transcribe_capture_json) voice_stop_and_transcribe_capture_json = nullptr;
    decltype(&xingyu_voice_cancel_capture_for_handle) voice_cancel_capture_for_handle = nullptr;
    decltype(&xingyu_voice_cancel_capture) voice_cancel_capture = nullptr;
    decltype(&xingyu_voice_poll_hud_json) voice_poll_hud_json = nullptr;
    decltype(&xingyu_voice_set_variant_override_json) voice_set_variant_override_json = nullptr;
    decltype(&xingyu_voice_start_lan_relay_json) voice_start_lan_relay_json = nullptr;
    decltype(&xingyu_voice_stop_lan_relay_json) voice_stop_lan_relay_json = nullptr;
    decltype(&xingyu_auto_update_status_json) auto_update_status_json = nullptr;
    decltype(&xingyu_check_windows_update_if_due_json) check_windows_update_if_due_json = nullptr;
    decltype(&xingyu_update_installed_extra_dicts_json) update_installed_extra_dicts_json = nullptr;
    decltype(&xingyu_update_installed_models_json) update_installed_models_json = nullptr;

    bool Load(const std::wstring& dll_path) {
        mod = LoadLibraryW(dll_path.c_str());
        if (!mod) return false;
        free_string = reinterpret_cast<decltype(free_string)>(GetProcAddress(mod, "xingyu_free_string"));
        open = reinterpret_cast<decltype(open)>(GetProcAddress(mod, "xingyu_open"));
        close = reinterpret_cast<decltype(close)>(GetProcAddress(mod, "xingyu_close"));
        warmup_static_models = reinterpret_cast<decltype(warmup_static_models)>(GetProcAddress(mod, "xingyu_warmup_static_models"));
        attach_rime = reinterpret_cast<decltype(attach_rime)>(GetProcAddress(mod, "xingyu_attach_rime"));
        reload_settings = reinterpret_cast<decltype(reload_settings)>(GetProcAddress(mod, "xingyu_reload_settings"));
        flush_user_freq = reinterpret_cast<decltype(flush_user_freq)>(GetProcAddress(mod, "xingyu_flush_user_freq"));
        clear_composition = reinterpret_cast<decltype(clear_composition)>(GetProcAddress(mod, "xingyu_clear_composition"));
        set_wake_callback = reinterpret_cast<decltype(set_wake_callback)>(GetProcAddress(mod, "xingyu_set_wake_callback"));
        get_state_revision = reinterpret_cast<decltype(get_state_revision)>(GetProcAddress(mod, "xingyu_get_state_revision"));
        focus_app = reinterpret_cast<decltype(focus_app)>(GetProcAddress(mod, "xingyu_focus_app"));
        set_host_draw_mode = reinterpret_cast<decltype(set_host_draw_mode)>(GetProcAddress(mod, "xingyu_set_host_draw_mode"));
        shift_tap = reinterpret_cast<decltype(shift_tap)>(GetProcAddress(mod, "xingyu_shift_tap"));
        ctrl_tap = reinterpret_cast<decltype(ctrl_tap)>(GetProcAddress(mod, "xingyu_ctrl_tap"));
        toggle_mode = reinterpret_cast<decltype(toggle_mode)>(GetProcAddress(mod, "xingyu_toggle_mode"));
        process_key = reinterpret_cast<decltype(process_key)>(GetProcAddress(mod, "xingyu_process_key"));
        process_key_ex = reinterpret_cast<decltype(process_key_ex)>(GetProcAddress(mod, "xingyu_process_key_ex"));
        select_candidate = reinterpret_cast<decltype(select_candidate)>(GetProcAddress(mod, "xingyu_select_candidate"));
        select_candidate_rev = reinterpret_cast<decltype(select_candidate_rev)>(GetProcAddress(mod, "xingyu_select_candidate_rev"));
        get_snapshot_json = reinterpret_cast<decltype(get_snapshot_json)>(GetProcAddress(mod, "xingyu_get_snapshot_json"));
        trigger_ai = reinterpret_cast<decltype(trigger_ai)>(GetProcAddress(mod, "xingyu_trigger_ai"));
        candidate_action = reinterpret_cast<decltype(candidate_action)>(GetProcAddress(mod, "xingyu_candidate_action"));
        get_settings_json = reinterpret_cast<decltype(get_settings_json)>(GetProcAddress(mod, "xingyu_get_settings_json"));
        update_settings_json = reinterpret_cast<decltype(update_settings_json)>(GetProcAddress(mod, "xingyu_update_settings_json"));
        get_resolved_skin_json = reinterpret_cast<decltype(get_resolved_skin_json)>(GetProcAddress(mod, "xingyu_get_resolved_skin_json"));
        get_resolved_skin_for_mode_json = reinterpret_cast<decltype(get_resolved_skin_for_mode_json)>(GetProcAddress(mod, "xingyu_get_resolved_skin_for_mode_json"));
        sync_now = reinterpret_cast<decltype(sync_now)>(GetProcAddress(mod, "xingyu_sync_now"));
        voice_start_capture_json = reinterpret_cast<decltype(voice_start_capture_json)>(GetProcAddress(mod, "xingyu_voice_start_capture_json"));
        voice_stop_server_json = reinterpret_cast<decltype(voice_stop_server_json)>(GetProcAddress(mod, "xingyu_voice_stop_server_json"));
        voice_stop_and_transcribe_json = reinterpret_cast<decltype(voice_stop_and_transcribe_json)>(GetProcAddress(mod, "xingyu_voice_stop_and_transcribe_json"));
        voice_stop_and_transcribe_capture_json = reinterpret_cast<decltype(voice_stop_and_transcribe_capture_json)>(GetProcAddress(mod, "xingyu_voice_stop_and_transcribe_capture_json"));
        voice_cancel_capture_for_handle = reinterpret_cast<decltype(voice_cancel_capture_for_handle)>(GetProcAddress(mod, "xingyu_voice_cancel_capture_for_handle"));
        voice_cancel_capture = reinterpret_cast<decltype(voice_cancel_capture)>(GetProcAddress(mod, "xingyu_voice_cancel_capture"));
        voice_poll_hud_json = reinterpret_cast<decltype(voice_poll_hud_json)>(GetProcAddress(mod, "xingyu_voice_poll_hud_json"));
        voice_set_variant_override_json = reinterpret_cast<decltype(voice_set_variant_override_json)>(GetProcAddress(mod, "xingyu_voice_set_variant_override_json"));
        auto_update_status_json = reinterpret_cast<decltype(auto_update_status_json)>(GetProcAddress(mod, "xingyu_auto_update_status_json"));
        check_windows_update_if_due_json = reinterpret_cast<decltype(check_windows_update_if_due_json)>(GetProcAddress(mod, "xingyu_check_windows_update_if_due_json"));
        update_installed_extra_dicts_json = reinterpret_cast<decltype(update_installed_extra_dicts_json)>(GetProcAddress(mod, "xingyu_update_installed_extra_dicts_json"));
        update_installed_models_json = reinterpret_cast<decltype(update_installed_models_json)>(GetProcAddress(mod, "xingyu_update_installed_models_json"));
        voice_start_lan_relay_json = reinterpret_cast<decltype(voice_start_lan_relay_json)>(GetProcAddress(mod, "xingyu_voice_start_lan_relay_json"));
        voice_stop_lan_relay_json = reinterpret_cast<decltype(voice_stop_lan_relay_json)>(GetProcAddress(mod, "xingyu_voice_stop_lan_relay_json"));
        return free_string && open && close && process_key && candidate_action;
    }
};

bool IsWindowsAppsDarkTheme() {
    DWORD val = 1;
    DWORD sz = sizeof(val);
    if (RegGetValueW(
            HKEY_CURRENT_USER,
            L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
            L"AppsUseLightTheme",
            RRF_RT_REG_DWORD,
            nullptr,
            &val,
            &sz) == ERROR_SUCCESS) {
        return val == 0;
    }
    return false;
}

std::wstring GetCurrentUserSidString() {
    HANDLE tok = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &tok)) return {};
    DWORD needed = 0;
    GetTokenInformation(tok, TokenUser, nullptr, 0, &needed);
    std::vector<uint8_t> buf(needed);
    std::wstring owner_sid;
    if (needed > 0 && GetTokenInformation(tok, TokenUser, buf.data(), needed, &needed)) {
        auto* tu = reinterpret_cast<TOKEN_USER*>(buf.data());
        LPWSTR raw = nullptr;
        if (ConvertSidToStringSidW(tu->User.Sid, &raw) && raw) {
            owner_sid.assign(raw);
            LocalFree(raw);
        }
    }
    CloseHandle(tok);
    return owner_sid;
}

bool IsCurrentProcessElevated() {
    HANDLE tok = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &tok)) return false;
    TOKEN_ELEVATION elev{};
    DWORD ret = 0;
    bool ok = (GetTokenInformation(tok, TokenElevation, &elev, sizeof(elev), &ret) != FALSE) &&
        (elev.TokenIsElevated != 0);
    CloseHandle(tok);
    return ok;
}

// WIN04: Mirror TSF install-lock verification at XingYuServer entry so even pre-v1.1 TSF DLLs loaded in
// long-running apps cannot auto-spawn XingYuServer mid-install or mid-rollback. Permits launch only when
// no active lock exists OR when Setup explicitly authorizes elevated launch via `allow_elevated=1`.
bool ShouldYieldToInstallLock(const std::wstring& app_dir) {
    std::wstring lock_path = app_dir + L"\\.xingyu_install.lock";
    HANDLE hf = INVALID_HANDLE_VALUE;
    DWORD open_err = 0;
    for (int attempt = 0; attempt < 5; ++attempt) {
        hf = CreateFileW(lock_path.c_str(), GENERIC_READ,
                         FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                         nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (hf != INVALID_HANDLE_VALUE) {
            break;
        }
        open_err = GetLastError();
        if (open_err == ERROR_FILE_NOT_FOUND || open_err == ERROR_PATH_NOT_FOUND) {
            return false;
        }
        if (open_err == ERROR_SHARING_VIOLATION) {
            Sleep(10);
            continue;
        }
        // A6: Fail closed on persistent sharing/access errors so concurrent installer lock updates never bypass yield!
        return true;
    }
    if (hf == INVALID_HANDLE_VALUE) {
        return true;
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

    std::string payload = (full_read_ok && rd > 0) ? std::string(buf, rd) : std::string();
    bool lock_active = false;
    bool liveness_decided = false;

    if (!payload.empty()) {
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
                    if (ct_verified) {
                        lock_active = ct_match;
                        liveness_decided = true;
                    }
                } else if (GetLastError() == ERROR_INVALID_PARAMETER) {
                    return false;
                }
            }
        }
    }

    if (!liveness_decided) {
        if (!got_time) return false;
        FILETIME now_ft{};
        GetSystemTimeAsFileTime(&now_ft);
        ULARGE_INTEGER now_u{}, mod_u{};
        now_u.LowPart = now_ft.dwLowDateTime;
        now_u.HighPart = now_ft.dwHighDateTime;
        mod_u.LowPart = ft_write.dwLowDateTime;
        mod_u.HighPart = ft_write.dwHighDateTime;
        if (mod_u.QuadPart > now_u.QuadPart) return false;
        if ((now_u.QuadPart - mod_u.QuadPart) > 300ULL * 10000000ULL) return false;
        lock_active = true;
    }

    if (!lock_active) return false;

    auto apos = payload.find("allow_elevated=1");
    bool allow_elev = (apos != std::string::npos) &&
        (apos == 0 || payload[apos - 1] == ';' || payload[apos - 1] == '\n') &&
        is_field_delim(payload, apos + 16);
    if (allow_elev && IsCurrentProcessElevated()) {
        return false;
    }
    return true;
}

std::wstring Utf8ToWide(const std::string& s) {
    if (s.empty()) return {};
    int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
    if (n <= 0) return {};
    std::wstring out(n, L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), n);
    return out;
}

std::string WideToUtf8(const std::wstring& s) {
    if (s.empty()) return {};
    int n = WideCharToMultiByte(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0, nullptr, nullptr);
    if (n <= 0) return {};
    std::string out(n, '\0');
    WideCharToMultiByte(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), n, nullptr, nullptr);
    return out;
}

std::wstring GetExeDir() {
    wchar_t buf[MAX_PATH]{};
    DWORD len = GetModuleFileNameW(nullptr, buf, MAX_PATH);
    if (len == 0 || len >= MAX_PATH) return L".";
    std::wstring p(buf, len);
    auto pos = p.find_last_of(L"\\/");
    return pos == std::wstring::npos ? L"." : p.substr(0, pos);
}

std::wstring GetLocalDataDirW() {
    PWSTR appdata = nullptr;
    std::wstring dir = L".\\data";
    if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_LocalAppData, 0, nullptr, &appdata))) {
        dir = std::wstring(appdata) + L"\\XingYuIME";
        CoTaskMemFree(appdata);
    }
    return dir;
}

std::wstring ResolveBundledFile(const std::wstring& exe_dir, const std::vector<std::wstring>& rel_candidates) {
    namespace fs = std::filesystem;
    fs::path base(exe_dir);
    for (const auto& rel : rel_candidates) {
        fs::path direct = base / rel;
        if (fs::is_regular_file(direct)) return direct.wstring();
    }
#ifdef _DEBUG
    fs::path cur = base;
    for (int i = 0; i < 4 && cur.has_parent_path(); ++i) {
        cur = cur.parent_path();
        for (const auto& rel : rel_candidates) {
            fs::path cand = cur / rel;
            if (fs::is_regular_file(cand)) return cand.wstring();
        }
    }
#endif
    return {};
}

bool SendPipeSignalToExistingInstance(xingyu::ipc::MsgType mtype) {
    std::wstring pipe_name = xingyu::ipc::GetSessionPipeName();
    HANDLE pipe = CreateFileW(
        pipe_name.c_str(),
        FILE_GENERIC_READ | FILE_WRITE_DATA | FILE_WRITE_ATTRIBUTES,
        0,
        nullptr,
        OPEN_EXISTING,
        SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
        nullptr);
    if (pipe == INVALID_HANDLE_VALUE) return false;
    xingyu::ipc::RequestHeader hdr{};
    hdr.type = static_cast<uint32_t>(mtype);
    DWORD wr = 0, rd = 0;
    xingyu::ipc::ResponseHeader rh{};
    bool ok = WriteFile(pipe, &hdr, sizeof(hdr), &wr, nullptr) && wr == sizeof(hdr) &&
              ReadFile(pipe, &rh, sizeof(rh), &rd, nullptr) && rd == sizeof(rh);
    CloseHandle(pipe);
    return ok;
}

// Self-contained RFC 8259 JSON parser (handles escaped strings, \uXXXX + surrogates, nested objects/arrays, null)
struct JsonValue;
using JsonObject = std::map<std::string, JsonValue>;
using JsonArray = std::vector<JsonValue>;

struct JsonValue {
    std::variant<std::nullptr_t, bool, double, std::string, JsonArray, JsonObject> data = nullptr;

    bool IsNull() const { return std::holds_alternative<std::nullptr_t>(data); }
    bool IsObject() const { return std::holds_alternative<JsonObject>(data); }
    bool IsArray() const { return std::holds_alternative<JsonArray>(data); }

    const JsonValue* Get(const std::string& k) const {
        if (auto* obj = std::get_if<JsonObject>(&data)) {
            auto it = obj->find(k);
            if (it != obj->end()) return &it->second;
        }
        return nullptr;
    }

    std::string AsString(const std::string& def = {}) const {
        if (auto* s = std::get_if<std::string>(&data)) return *s;
        return def;
    }

    bool AsBool(bool def = false) const {
        if (auto* b = std::get_if<bool>(&data)) return *b;
        return def;
    }

    double AsNumber(double def = 0.0) const {
        if (auto* n = std::get_if<double>(&data)) return *n;
        return def;
    }
};

class JsonParser {
public:
    explicit JsonParser(const std::string& src) : s_(src) {}

    bool Parse(JsonValue& out) {
        SkipWs();
        return ParseValue(out, 0);
    }

private:
    const std::string& s_;
    size_t i_ = 0;

    void SkipWs() {
        while (i_ < s_.size() && std::isspace(static_cast<unsigned char>(s_[i_]))) ++i_;
    }

    static void AppendUtf8(std::string& out, uint32_t cp) {
        if (cp <= 0x7F) {
            out.push_back(static_cast<char>(cp));
        } else if (cp <= 0x7FF) {
            out.push_back(static_cast<char>(0xC0 | (cp >> 6)));
            out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
        } else if (cp <= 0xFFFF) {
            out.push_back(static_cast<char>(0xE0 | (cp >> 12)));
            out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
            out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
        } else if (cp <= 0x10FFFF) {
            out.push_back(static_cast<char>(0xF0 | (cp >> 18)));
            out.push_back(static_cast<char>(0x80 | ((cp >> 12) & 0x3F)));
            out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
            out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
        }
    }

    bool ParseHex4(uint32_t& out) {
        if (i_ + 4 > s_.size()) return false;
        out = 0;
        for (int k = 0; k < 4; ++k) {
            char c = s_[i_++];
            out <<= 4;
            if (c >= '0' && c <= '9') out |= static_cast<uint32_t>(c - '0');
            else if (c >= 'a' && c <= 'f') out |= static_cast<uint32_t>(c - 'a' + 10);
            else if (c >= 'A' && c <= 'F') out |= static_cast<uint32_t>(c - 'A' + 10);
            else return false;
        }
        return true;
    }

    bool ParseString(std::string& out) {
        if (i_ >= s_.size() || s_[i_] != '"') return false;
        ++i_;
        out.clear();
        while (i_ < s_.size()) {
            char c = s_[i_++];
            if (c == '"') return true;
            if (c == '\\') {
                if (i_ >= s_.size()) return false;
                char esc = s_[i_++];
                switch (esc) {
                case '"': out.push_back('"'); break;
                case '\\': out.push_back('\\'); break;
                case '/': out.push_back('/'); break;
                case 'b': out.push_back('\b'); break;
                case 'f': out.push_back('\f'); break;
                case 'n': out.push_back('\n'); break;
                case 'r': out.push_back('\r'); break;
                case 't': out.push_back('\t'); break;
                case 'u': {
                    uint32_t u1 = 0;
                    if (!ParseHex4(u1)) return false;
                    if (u1 >= 0xD800 && u1 <= 0xDBFF && i_ + 2 <= s_.size() && s_[i_] == '\\' && s_[i_ + 1] == 'u') {
                        i_ += 2;
                        uint32_t u2 = 0;
                        if (!ParseHex4(u2)) return false;
                        if (u2 >= 0xDC00 && u2 <= 0xDFFF) {
                            uint32_t cp = 0x10000 + (((u1 - 0xD800) << 10) | (u2 - 0xDC00));
                            AppendUtf8(out, cp);
                            break;
                        }
                    }
                    AppendUtf8(out, u1);
                    break;
                }
                default: out.push_back(esc); break;
                }
            } else {
                out.push_back(c);
            }
        }
        return false;
    }

    bool ParseValue(JsonValue& out, int depth) {
        if (depth > 32) return false;
        SkipWs();
        if (i_ >= s_.size()) return false;
        char c = s_[i_];
        if (c == '"') {
            std::string str;
            if (!ParseString(str)) return false;
            out.data = std::move(str);
            return true;
        }
        if (c == '{') {
            ++i_;
            JsonObject obj;
            SkipWs();
            if (i_ < s_.size() && s_[i_] == '}') {
                ++i_;
                out.data = std::move(obj);
                return true;
            }
            while (i_ < s_.size()) {
                SkipWs();
                std::string k;
                if (!ParseString(k)) return false;
                SkipWs();
                if (i_ >= s_.size() || s_[i_] != ':') return false;
                ++i_;
                JsonValue v;
                if (!ParseValue(v, depth + 1)) return false;
                obj.emplace(std::move(k), std::move(v));
                SkipWs();
                if (i_ < s_.size() && s_[i_] == ',') { ++i_; continue; }
                if (i_ < s_.size() && s_[i_] == '}') { ++i_; out.data = std::move(obj); return true; }
                return false;
            }
            return false;
        }
        if (c == '[') {
            ++i_;
            JsonArray arr;
            SkipWs();
            if (i_ < s_.size() && s_[i_] == ']') {
                ++i_;
                out.data = std::move(arr);
                return true;
            }
            while (i_ < s_.size()) {
                JsonValue v;
                if (!ParseValue(v, depth + 1)) return false;
                arr.push_back(std::move(v));
                SkipWs();
                if (i_ < s_.size() && s_[i_] == ',') { ++i_; continue; }
                if (i_ < s_.size() && s_[i_] == ']') { ++i_; out.data = std::move(arr); return true; }
                return false;
            }
            return false;
        }
        if (s_.compare(i_, 4, "true") == 0) { i_ += 4; out.data = true; return true; }
        if (s_.compare(i_, 5, "false") == 0) { i_ += 5; out.data = false; return true; }
        if (s_.compare(i_, 4, "null") == 0) { i_ += 4; out.data = nullptr; return true; }
        if (c == '-' || std::isdigit(static_cast<unsigned char>(c))) {
            size_t start = i_;
            if (s_[i_] == '-') ++i_;
            while (i_ < s_.size() && (std::isdigit(static_cast<unsigned char>(s_[i_])) || s_[i_] == '.' || s_[i_] == 'e' || s_[i_] == 'E' || s_[i_] == '+' || s_[i_] == '-')) {
                ++i_;
            }
            try {
                out.data = std::stod(s_.substr(start, i_ - start));
                return true;
            } catch (...) {
                return false;
            }
        }
        return false;
    }
};

xingyu::ui::RenderState ParseSnapshotObj(const JsonValue* snap, bool parse_candidates = true) {
    xingyu::ui::RenderState st;
    if (!snap || !snap->IsObject()) return st;

    if (auto* v = snap->Get("is_composing")) st.is_composing = v->AsBool(false);
    if (auto* v = snap->Get("schema_id")) st.schema_id = v->AsString();
    if (auto* v = snap->Get("mode_badge")) {
        auto b = v->AsString();
        if (!b.empty()) st.mode_badge = Utf8ToWide(b);
    }
    if (!st.is_composing) {
        return st;
    }
    if (auto* v = snap->Get("raw_input")) st.raw_input = v->AsString();
    if (auto* v = snap->Get("preedit")) st.preedit = Utf8ToWide(v->AsString());
    if (auto* v = snap->Get("chaifen_active")) st.chaifen_active = v->AsBool(false);
    if (auto* v = snap->Get("highlighted_index")) st.highlighted_index = static_cast<int>(v->AsNumber(0));
    if (auto* v = snap->Get("ai_loading")) st.ai_loading = v->AsBool(false);
    if (auto* v = snap->Get("ai_status")) st.ai_status = Utf8ToWide(v->AsString());
    if (auto* v = snap->Get("ja_active_clause")) st.ja_active_clause = static_cast<int>(v->AsNumber(-1));
    if (auto* arr_val = snap->Get("ja_clauses"); arr_val && arr_val->IsArray()) {
        for (const auto& c : std::get<JsonArray>(arr_val->data)) {
            st.ja_clauses.push_back(Utf8ToWide(c.AsString()));
        }
    }

    if (parse_candidates) {
    if (auto* arr_val = snap->Get("candidates"); arr_val && arr_val->IsArray()) {
        const auto& arr = std::get<JsonArray>(arr_val->data);
        const JsonArray* ranks_arr = nullptr;
        const JsonArray* prevs_arr = nullptr;
        const JsonArray* nexts_arr = nullptr;
        if (auto* r = snap->Get("candidate_native_ranks"); r && r->IsArray()) ranks_arr = &std::get<JsonArray>(r->data);
        if (auto* p = snap->Get("candidate_prev_words"); p && p->IsArray()) prevs_arr = &std::get<JsonArray>(p->data);
        if (auto* n = snap->Get("candidate_next_words"); n && n->IsArray()) nexts_arr = &std::get<JsonArray>(n->data);
        for (size_t idx = 0; idx < arr.size(); ++idx) {
            const auto& item = arr[idx];
            if (!item.IsObject()) continue;
            std::string txt = item.Get("text") ? item.Get("text")->AsString() : "";
            std::string cmt = item.Get("comment") ? item.Get("comment")->AsString() : "";
            std::string kind = item.Get("kind") ? item.Get("kind")->AsString() : "";
            bool pinned = item.Get("is_pinned") ? item.Get("is_pinned")->AsBool(false) : false;
            int nrank = (ranks_arr && idx < ranks_arr->size()) ? static_cast<int>((*ranks_arr)[idx].AsNumber(0)) : 0;
            std::string prev_w = (prevs_arr && idx < prevs_arr->size()) ? (*prevs_arr)[idx].AsString() : "";
            std::string next_w = (nexts_arr && idx < nexts_arr->size()) ? (*nexts_arr)[idx].AsString() : "";
            xingyu::ui::CandidateView cv{};
            cv.text = Utf8ToWide(txt);
            cv.comment = Utf8ToWide(cmt);
            cv.raw_text_utf8 = txt;
            cv.is_ai = (kind == "ai_mixed");
            cv.is_pinned = pinned;
            cv.is_radical = (kind == "radical");
            cv.is_native = (kind == "native");
            cv.is_ja_convert = (kind == "ja_convert");
            cv.native_rank = nrank;
            cv.prev_word_utf8 = std::move(prev_w);
            cv.next_word_utf8 = std::move(next_w);
            st.candidates.push_back(std::move(cv));
        }
    }
    }
    return st;
}

bool ParseHexColor(const std::string& hex, D2D1_COLOR_F& out) {
    if (hex.empty() || hex[0] != '#' || (hex.size() != 7 && hex.size() != 9)) return false;
    auto hex_byte = [&](size_t pos) -> int {
        auto h = [](char c) -> int {
            if (c >= '0' && c <= '9') return c - '0';
            if (c >= 'a' && c <= 'f') return c - 'a' + 10;
            if (c >= 'A' && c <= 'F') return c - 'A' + 10;
            return -1;
        };
        int hi = h(hex[pos]);
        int lo = h(hex[pos + 1]);
        return (hi < 0 || lo < 0) ? -1 : ((hi << 4) | lo);
    };
    int r = hex_byte(1), g = hex_byte(3), b = hex_byte(5);
    int a = (hex.size() == 9) ? hex_byte(7) : 255;
    if (r < 0 || g < 0 || b < 0 || a < 0) return false;
    out = D2D1::ColorF(r / 255.0f, g / 255.0f, b / 255.0f, a / 255.0f);
    return true;
}

xingyu::ui::RenderSettings ParseResolvedSkin(const std::string& json) {
    xingyu::ui::RenderSettings rs;
    JsonValue root;
    if (!JsonParser(json).Parse(root) || !root.IsObject()) return rs;
    const JsonValue* ap = root.Get("appearance");
    if (!ap || !ap->IsObject()) ap = &root;

    auto read_color = [&](const char* key, D2D1_COLOR_F& dst) {
        if (auto* v = ap->Get(key)) {
            ParseHexColor(v->AsString(), dst);
        }
    };

    if (auto* v = ap->Get("font_family")) {
        auto fam = v->AsString();
        if (fam.empty() || fam == "system" || fam == "System" || fam == "SYSTEM") {
            rs.font_family = L"Microsoft YaHei UI";
        } else {
            rs.font_family = Utf8ToWide(fam);
        }
    }
    if (auto* v = ap->Get("font_size")) rs.font_size = static_cast<float>(v->AsNumber(13.5));
    if (auto* v = ap->Get("font_weight")) {
        int wt = static_cast<int>(v->AsNumber(400));
        rs.font_weight = static_cast<DWRITE_FONT_WEIGHT>(std::clamp(wt, 100, 900));
    }
    if (auto* v = ap->Get("font_contrast")) rs.font_contrast = static_cast<float>(v->AsNumber(1.45));
    if (auto* v = ap->Get("label_same_size")) rs.label_same_size = v->AsBool(true);
    if (auto* v = ap->Get("label_spacing")) rs.label_spacing = static_cast<float>(v->AsNumber(2.0));
    if (auto* v = ap->Get("candidate_spacing")) rs.candidate_spacing = static_cast<float>(v->AsNumber(14.0));
    if (auto* v = ap->Get("corner_radius")) rs.corner_radius = static_cast<float>(v->AsNumber(10.0));
    if (auto* v = ap->Get("highlight_radius")) rs.highlight_radius = static_cast<float>(v->AsNumber(7.0));
    if (auto* v = ap->Get("padding_x")) rs.padding_x = static_cast<float>(v->AsNumber(12.0));
    if (auto* v = ap->Get("padding_y")) rs.padding_y = static_cast<float>(v->AsNumber(9.0));
    if (auto* v = ap->Get("border_width")) rs.border_width = static_cast<float>(v->AsNumber(1.0));
    if (auto* v = ap->Get("panel_opacity")) rs.panel_opacity = static_cast<float>(v->AsNumber(0.98));
    if (auto* v = ap->Get("shadow_strength")) rs.shadow_strength = static_cast<float>(v->AsNumber(0.16));
    if (auto* v = ap->Get("gradient_angle")) rs.gradient_angle = static_cast<float>(v->AsNumber(135.0));
    if (auto* v = ap->Get("divider_visible")) rs.divider_visible = v->AsBool(false);
    if (auto* v = ap->Get("orientation")) rs.orientation_vertical = (v->AsString() == "vertical");
    if (auto* v = ap->Get("hover_toolbar_enabled")) rs.hover_toolbar_enabled = v->AsBool(true);
    if (auto* v = ap->Get("hover_delay_ms")) rs.hover_delay_ms = static_cast<UINT>(v->AsNumber(140));
    if (auto* v = ap->Get("show_comment_badges")) rs.show_comment_badges = v->AsBool(false);
    if (auto* v = ap->Get("fill_style")) {
        auto fs = v->AsString();
        if (!fs.empty()) rs.fill_style = fs;
    }
    if (auto* v = ap->Get("highlight_style")) {
        auto hs = v->AsString();
        if (!hs.empty()) rs.highlight_style = hs;
    }
    if (auto* v = ap->Get("skin_id")) {
        auto th = v->AsString();
        if (!th.empty()) rs.theme_name = th;
    }

    read_color("panel_bg", rs.theme.panel_bg);
    read_color("panel_bg2", rs.theme.panel_bg2);
    read_color("panel_border", rs.theme.panel_border);
    read_color("divider_color", rs.theme.divider_color);
    read_color("preedit_text", rs.theme.preedit_text);
    read_color("text_color", rs.theme.text_color);
    read_color("label_color", rs.theme.label_color);
    read_color("comment_color", rs.theme.comment_color);
    read_color("hilite_bg", rs.theme.hilite_bg);
    read_color("hilite_border", rs.theme.hilite_border);
    read_color("hilite_text", rs.theme.hilite_text);
    read_color("hilite_label", rs.theme.hilite_label);
    read_color("accent_color", rs.theme.accent_color);
    read_color("pill_bg", rs.theme.pill_bg);
    read_color("pill_border", rs.theme.pill_border);
    read_color("pill_hover_bg", rs.theme.pill_hover_bg);
    return rs;
}

// P1-08: Exact depth-1 RFC 8259 field extractor (skips strings, escapes, and nested objects/arrays)
std::string ExtractTopLevelJsonFieldRaw(const std::string& json, const char* target_key) {
    size_t n = json.size();
    size_t i = 0;
    auto skip_ws = [&]() {
        while (i < n && std::isspace(static_cast<unsigned char>(json[i]))) ++i;
    };
    auto skip_string = [&]() -> bool {
        if (i >= n || json[i] != '"') return false;
        ++i;
        while (i < n) {
            char c = json[i++];
            if (c == '\\') {
                if (i >= n) return false;
                ++i;
            } else if (c == '"') {
                return true;
            }
        }
        return false;
    };
    auto skip_value = [&](int depth) -> bool {
        if (depth > 32) return false;
        skip_ws();
        if (i >= n) return false;
        char c = json[i];
        if (c == '"') return skip_string();
        if (c == '{' || c == '[') {
            char open_ch = c;
            char close_ch = (c == '{') ? '}' : ']';
            int d = 0;
            while (i < n) {
                char ch = json[i];
                if (ch == '"') {
                    if (!skip_string()) return false;
                    continue;
                }
                ++i;
                if (ch == open_ch) ++d;
                else if (ch == close_ch) {
                    if (--d == 0) return true;
                }
            }
            return false;
        }
        while (i < n && json[i] != ',' && json[i] != '}' && json[i] != ']' &&
               !std::isspace(static_cast<unsigned char>(json[i]))) {
            ++i;
        }
        return true;
    };

    skip_ws();
    if (i >= n || json[i] != '{') return {};
    ++i;
    const size_t key_len = std::strlen(target_key);
    while (i < n) {
        skip_ws();
        if (i >= n || json[i] == '}') return {};
        if (json[i] != '"') return {};
        size_t kstart = i + 1;
        if (!skip_string()) return {};
        size_t kend = i - 1;
        // WIN20: Support escaped JSON keys (e.g. `snap\u0073hot`) while keeping zero-alloc fast path for normal keys
        bool matched = false;
        const char* kptr = json.data() + kstart;
        const size_t raw_klen = kend - kstart;
        if (std::memchr(kptr, '\\', raw_klen) == nullptr) {
            matched = (raw_klen == key_len) && (json.compare(kstart, key_len, target_key) == 0);
        } else {
            JsonValue parsed_key;
            if (JsonParser(json.substr(kstart - 1, raw_klen + 2)).Parse(parsed_key) && std::holds_alternative<std::string>(parsed_key.data)) {
                matched = (parsed_key.AsString() == target_key);
            }
        }
        skip_ws();
        if (i >= n || json[i] != ':') return {};
        ++i;
        skip_ws();
        size_t vstart = i;
        if (matched) {
            if (i >= n || json[i] != '{') return {};
            if (!skip_value(0)) return {};
            return json.substr(vstart, i - vstart);
        }
        if (!skip_value(0)) return {};
        skip_ws();
        if (i < n && json[i] == ',') { ++i; continue; }
        if (i < n && json[i] == '}') return {};
        return {};
    }
    return {};
}

class SharedStatePublisher {
public:
    ~SharedStatePublisher() { Close(); }

    void Open() {
        std::wstring owner_sid = GetCurrentUserSidString();
        if (owner_sid.empty()) return;

        // B7: Owner full access; AppContainer read-only; Medium-IL No-Write-Up blocks Low-IL sandboxes
        // from FILE_MAP_WRITE while preserving FILE_MAP_READ for Low-IL/AC clients and Medium/High-IL writers.
        std::wstring sddl = L"D:(A;;GA;;;" + owner_sid + L")(A;;GR;;;AC)S:(ML;;NW;;;ME)";
        PSECURITY_DESCRIPTOR sd = nullptr;
        if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.c_str(), SDDL_REVISION_1, &sd, nullptr)) return;
        SECURITY_ATTRIBUTES sa{ sizeof(sa), sd, FALSE };
        std::wstring name = xingyu::ipc::GetSessionStateShmName();
        mapping_ = CreateFileMappingW(INVALID_HANDLE_VALUE, &sa, PAGE_READWRITE, 0, sizeof(xingyu::ipc::SharedImeState), name.c_str());
        std::wstring legacy_name = xingyu::ipc::GetLegacySessionStateShmName();
        legacy_mapping_ = CreateFileMappingW(INVALID_HANDLE_VALUE, &sa, PAGE_READWRITE, 0, sizeof(xingyu::ipc::SharedImeStateV2), legacy_name.c_str());
        std::wstring core_gen_name = xingyu::ipc::GetSessionCoreGenShmName();
        core_gen_mapping_ = CreateFileMappingW(INVALID_HANDLE_VALUE, &sa, PAGE_READWRITE, 0, sizeof(xingyu::ipc::SharedCoreGeneration), core_gen_name.c_str());
        std::wstring hotkeys_name = xingyu::ipc::GetSessionHotkeysShmName();
        hotkeys_mapping_ = CreateFileMappingW(INVALID_HANDLE_VALUE, &sa, PAGE_READWRITE, 0, sizeof(xingyu::ipc::SharedHotkeyTable), hotkeys_name.c_str());
        LocalFree(sd);
        if (mapping_) {
            view_ = static_cast<xingyu::ipc::SharedImeState*>(MapViewOfFile(mapping_, FILE_MAP_WRITE, 0, 0, sizeof(xingyu::ipc::SharedImeState)));
            if (view_) {
                // Monotonically advance seqlock even when reopening an existing mapping across server restart
                if ((ReadAcquire(&view_->seqlock) & 1) == 0) {
                    InterlockedIncrement(&view_->seqlock); // odd = writing
                }
                MemoryBarrier();
                view_->version = xingyu::ipc::kProtocolVersion;
                view_->state_flags = static_cast<LONG>(xingyu::ipc::kRespFlagShiftSwitch);
                view_->is_composing = 0;
                view_->state_revision = 0;
                view_->owner_session_id = 0;
                view_->owner_pid = 0;
                MemoryBarrier();
                InterlockedIncrement(&view_->seqlock); // next even = stable
            }
        }
        if (legacy_mapping_) {
            legacy_view_ = static_cast<xingyu::ipc::SharedImeStateV2*>(MapViewOfFile(legacy_mapping_, FILE_MAP_WRITE, 0, 0, sizeof(xingyu::ipc::SharedImeStateV2)));
            if (legacy_view_) {
                if ((ReadAcquire(&legacy_view_->seqlock) & 1) == 0) {
                    InterlockedIncrement(&legacy_view_->seqlock); // odd = writing
                }
                MemoryBarrier();
                legacy_view_->version = xingyu::ipc::kProtocolVersion;
                legacy_view_->state_flags = static_cast<LONG>(xingyu::ipc::kRespFlagShiftSwitch);
                legacy_view_->is_composing = 0;
                legacy_view_->state_revision = 0;
                legacy_view_->owner_session_id = 0;
                MemoryBarrier();
                InterlockedIncrement(&legacy_view_->seqlock); // next even = stable
            }
        }
        if (core_gen_mapping_) {
            core_gen_view_ = static_cast<xingyu::ipc::SharedCoreGeneration*>(
                MapViewOfFile(core_gen_mapping_, FILE_MAP_WRITE, 0, 0, sizeof(xingyu::ipc::SharedCoreGeneration)));
        }
        if (hotkeys_mapping_) {
            hotkeys_view_ = static_cast<xingyu::ipc::SharedHotkeyTable*>(
                MapViewOfFile(hotkeys_mapping_, FILE_MAP_WRITE, 0, 0, sizeof(xingyu::ipc::SharedHotkeyTable)));
        }
    }

    static bool IsValidCoreDllFilename(const std::wstring& name) {
        constexpr const wchar_t* kPrefix = L"XingYuTSFCore";
        constexpr size_t kPrefixLen = 13;
        constexpr const wchar_t* kSuffix = L".dll";
        constexpr size_t kSuffixLen = 4;
        if (name.size() < kPrefixLen + kSuffixLen || name.size() > 128) return false;
        if (name.compare(0, kPrefixLen, kPrefix) != 0) return false;
        if (name.compare(name.size() - kSuffixLen, kSuffixLen, kSuffix) != 0) return false;
        const size_t mid_len = name.size() - kPrefixLen - kSuffixLen;
        if (mid_len == 0) return true;
        if (mid_len < 2 || name[kPrefixLen] != L'_') return false;
        wchar_t prev = 0;
        for (size_t i = kPrefixLen + 1; i < name.size() - kSuffixLen; ++i) {
            wchar_t ch = name[i];
            bool ok = (ch >= L'A' && ch <= L'Z') ||
                      (ch >= L'a' && ch <= L'z') ||
                      (ch >= L'0' && ch <= L'9') ||
                      ch == L'.' || ch == L'_' || ch == L'-';
            if (!ok) return false;
            if (ch == L'.' && prev == L'.') return false;
            prev = ch;
        }
        return prev != L'.';
    }

    static std::string ReadActiveCoreTag(const std::wstring& dir) {
        std::wstring path = dir + L"\\XingYuTSFCore.active";
        HANDLE hf = CreateFileW(
            path.c_str(), GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
        if (hf == INVALID_HANDLE_VALUE) {
            DWORD err = GetLastError();
            if (err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND) {
                return "XingYuTSFCore.dll";
            }
            return {}; // B8: Fail closed on sharing/access error instead of falling back to unversioned name!
        }
        BY_HANDLE_FILE_INFORMATION fi{};
        bool attr_ok = (GetFileInformationByHandle(hf, &fi) != FALSE) &&
                       ((fi.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) == 0);
        LARGE_INTEGER fsize{};
        bool size_ok = attr_ok && (GetFileSizeEx(hf, &fsize) != FALSE) && fsize.QuadPart > 0 && fsize.QuadPart <= 256;
        char buf[260]{};
        DWORD rd = 0;
        bool ok = size_ok && (ReadFile(hf, buf, static_cast<DWORD>(fsize.QuadPart), &rd, nullptr) != FALSE) &&
                  (rd == static_cast<DWORD>(fsize.QuadPart));
        CloseHandle(hf);
        if (!ok) return {};
        size_t s = 0, e = rd;
        if (e >= 3 && static_cast<unsigned char>(buf[0]) == 0xEF &&
            static_cast<unsigned char>(buf[1]) == 0xBB && static_cast<unsigned char>(buf[2]) == 0xBF) {
            s = 3;
        }
        while (s < e && (buf[s] == ' ' || buf[s] == '\t' || buf[s] == '\r' || buf[s] == '\n')) ++s;
        while (e > s && (buf[e - 1] == ' ' || buf[e - 1] == '\t' || buf[e - 1] == '\r' || buf[e - 1] == '\n')) --e;
        return std::string(buf + s, buf + e);
    }

    void PublishCoreGeneration(const std::wstring& exe_dir) {
        if (!core_gen_view_) return;
        std::string combined = ReadActiveCoreTag(exe_dir) + "|" + ReadActiveCoreTag(exe_dir + L"\\x86");
        uint32_t fnv = 2166136261u;
        for (unsigned char c : combined) {
            fnv ^= static_cast<uint32_t>(c);
            fnv *= 16777619u;
        }
        if ((ReadAcquire(&core_gen_view_->seqlock) & 1) == 0) {
            InterlockedIncrement(&core_gen_view_->seqlock); // odd = writing
        }
        MemoryBarrier();
        core_gen_view_->version = xingyu::ipc::kCoreGenShmVersion;
        LONG next_gen = ReadNoFence(&core_gen_view_->core_gen) + 1;
        if (next_gen == 0) next_gen = 1;
        core_gen_view_->core_gen = next_gen;
        core_gen_view_->active_hash = static_cast<LONG>(fnv);
        MemoryBarrier();
        InterlockedIncrement(&core_gen_view_->seqlock); // even = stable
    }

    void PublishHotkeys(const uint32_t* entries, uint32_t count) {
        std::lock_guard<std::mutex> lk(hotkeys_mu_);
        if (!hotkeys_view_) return;
        uint32_t n = (count > xingyu::ipc::kMaxSharedHotkeys) ? xingyu::ipc::kMaxSharedHotkeys : count;
        if ((ReadAcquire(&hotkeys_view_->seqlock) & 1) == 0) {
            InterlockedIncrement(&hotkeys_view_->seqlock); // odd = writing
        }
        MemoryBarrier();
        hotkeys_view_->version = xingyu::ipc::kHotkeysShmVersion;
        hotkeys_view_->count = static_cast<LONG>(n);
        hotkeys_view_->reserved = 0;
        for (uint32_t i = 0; i < xingyu::ipc::kMaxSharedHotkeys; ++i) {
            hotkeys_view_->entries[i] = (i < n && entries) ? entries[i] : 0u;
        }
        MemoryBarrier();
        InterlockedIncrement(&hotkeys_view_->seqlock); // even = stable
    }

    void BumpUiInteract() {
        if (!view_) return;
        InterlockedIncrement(&view_->ui_interact_seq);
    }

    // Must be called strictly under AppContext::tx_mu (single writer!)
    void Publish(uint32_t state_flags, bool is_composing, uint32_t state_revision, uint32_t owner_session_id, DWORD owner_pid) {
        if (view_) {
            InterlockedIncrement(&view_->seqlock); // odd = writing
            MemoryBarrier();
            view_->state_flags = static_cast<LONG>(state_flags);
            view_->is_composing = is_composing ? 1 : 0;
            view_->state_revision = static_cast<LONG>(state_revision);
            view_->owner_session_id = static_cast<LONG>(owner_session_id);
            view_->owner_pid = static_cast<LONG>(owner_pid);
            MemoryBarrier();
            InterlockedIncrement(&view_->seqlock); // even = stable
        }
        if (legacy_view_) {
            InterlockedIncrement(&legacy_view_->seqlock); // odd = writing
            MemoryBarrier();
            legacy_view_->state_flags = static_cast<LONG>(state_flags);
            legacy_view_->is_composing = is_composing ? 1 : 0;
            legacy_view_->state_revision = static_cast<LONG>(state_revision);
            legacy_view_->owner_session_id = static_cast<LONG>(owner_session_id);
            MemoryBarrier();
            InterlockedIncrement(&legacy_view_->seqlock); // even = stable
        }
    }

    void Close() {
        if (view_) { UnmapViewOfFile(view_); view_ = nullptr; }
        if (mapping_) { CloseHandle(mapping_); mapping_ = nullptr; }
        if (legacy_view_) { UnmapViewOfFile(legacy_view_); legacy_view_ = nullptr; }
        if (legacy_mapping_) { CloseHandle(legacy_mapping_); legacy_mapping_ = nullptr; }
        if (core_gen_view_) { UnmapViewOfFile(core_gen_view_); core_gen_view_ = nullptr; }
        if (core_gen_mapping_) { CloseHandle(core_gen_mapping_); core_gen_mapping_ = nullptr; }
        if (hotkeys_view_) { UnmapViewOfFile(hotkeys_view_); hotkeys_view_ = nullptr; }
        if (hotkeys_mapping_) { CloseHandle(hotkeys_mapping_); hotkeys_mapping_ = nullptr; }
    }

private:
    HANDLE mapping_ = nullptr;
    xingyu::ipc::SharedImeState* view_ = nullptr;
    HANDLE legacy_mapping_ = nullptr;
    xingyu::ipc::SharedImeStateV2* legacy_view_ = nullptr;
    HANDLE core_gen_mapping_ = nullptr;
    xingyu::ipc::SharedCoreGeneration* core_gen_view_ = nullptr;
    HANDLE hotkeys_mapping_ = nullptr;
    xingyu::ipc::SharedHotkeyTable* hotkeys_view_ = nullptr;
    std::mutex hotkeys_mu_;
};

// Best-effort startup cleanup of previously unloaded versioned Core DLLs.
// Strictly skipped while .xingyu_install.lock exists (or unverifiable -> fail closed!) and validates active allowlist.
void CleanupStaleTsfCoreDlls(const std::wstring& exe_dir) {
    if (exe_dir.empty()) return;
    DWORD lock_attrs = GetFileAttributesW((exe_dir + L"\\.xingyu_install.lock").c_str());
    if (lock_attrs != INVALID_FILE_ATTRIBUTES) {
        return;
    }
    DWORD lock_err = GetLastError();
    if (lock_err != ERROR_FILE_NOT_FOUND && lock_err != ERROR_PATH_NOT_FOUND) {
        return; // B8: Fail closed on transient sharing/access error while Setup renews lock!
    }
    auto clean_dir = [](const std::wstring& dir) {
        std::wstring active_path = dir + L"\\XingYuTSFCore.active";
        DWORD act_attrs = GetFileAttributesW(active_path.c_str());
        if (act_attrs == INVALID_FILE_ATTRIBUTES ||
            (act_attrs & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0) {
            return;
        }
        std::string active_utf8 = SharedStatePublisher::ReadActiveCoreTag(dir);
        if (active_utf8.empty()) return;
        std::wstring active_name = Utf8ToWide(active_utf8);
        if (!SharedStatePublisher::IsValidCoreDllFilename(active_name)) {
            return; // B8: Strict allowlist blocks malformed or relative active paths
        }
        DWORD target_attrs = GetFileAttributesW((dir + L"\\" + active_name).c_str());
        if (target_attrs == INVALID_FILE_ATTRIBUTES ||
            (target_attrs & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0) {
            return; // Never delete older cores if active target is missing or reparse point!
        }

        WIN32_FIND_DATAW fd{};
        HANDLE hfind = FindFirstFileW((dir + L"\\XingYuTSFCore*.dll").c_str(), &fd);
        if (hfind == INVALID_HANDLE_VALUE) return;
        do {
            if ((fd.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0) continue;
            if (_wcsicmp(fd.cFileName, active_name.c_str()) == 0) continue;
            DeleteFileW((dir + L"\\" + fd.cFileName).c_str()); // Locked files fail silently until unloaded
        } while (FindNextFileW(hfind, &fd));
        FindClose(hfind);
    };
    clean_dir(exe_dir);
    clean_dir(exe_dir + L"\\x86");
}

struct AppContext {
    FfiApi ffi;
    XingYuHandle* core = nullptr;
    // Lock hierarchy: ALWAYS acquire tx_mu BEFORE state_mu!
    std::mutex tx_mu;    // Serializes ownership checks, FFI mutations, and state publication (IPC01B/IPC07)
    mutable std::mutex state_mu; // Short UI paint snapshot lock
    xingyu::ui::CandidateWindow cand_win;
    xingyu::ui::FloatingBarWindow float_bar;
    bool cand_ready = false;
    bool float_bar_ready = false;
    xingyu::ipc::PipeServer pipe;
    SharedStatePublisher shared_state;
    std::atomic<HWND> host_hwnd{ nullptr };
    std::wstring exe_dir;
    xingyu::ui::RenderState pending_state;
    xingyu::ui::FloatingBarStatus pending_bar_status;
    xingyu::ipc::UiPolicy active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
    uint64_t active_owner_conn_id = 0;
    DWORD active_owner_pid = 0;
    DWORD last_focused_pid = 0;
    uint32_t active_owner_session_id = 0;
    uint32_t active_owner_epoch = 0;
    HWND active_owner_notify_hwnd = nullptr;
    // W06: Per-(owner, epoch) AI permission so unverified/password boxes block BOTH Tab AND floating bar AI!
    bool owner_ai_allowed = true;
    // W02 / W03: Brief reconnect grace window strictly bound to original PID, session, epoch & monotonic conn_id
    uint32_t grace_session_id = 0;
    uint32_t grace_epoch = 0;
    DWORD grace_pid = 0;
    uint64_t grace_min_conn_id = 0;
    uint64_t grace_gen = 0;
    uint64_t armed_grace_gen = 0;
    ULONGLONG grace_deadline_tick = 0;
    // W04 / W04B: Request dedup cursor & cached reply per (pid, session_id, epoch, seq)
    DWORD last_req_pid = 0;
    uint32_t last_req_session_id = 0;
    uint32_t last_req_epoch = 0;
    uint32_t last_req_seq = 0;
    xingyu::ipc::DispatchResult last_req_result;
    // W12: Sequenced mouse-click commit queue cleared ONLY after TSF acknowledges receipt
    struct PendingMouseCommit {
        uint64_t seq = 0;
        uint32_t session_id = 0;
        uint32_t epoch = 0;
        std::string utf8;
    };
    std::deque<PendingMouseCommit> pending_mouse_commits;
    // P0-08: Seed mouse commit seq with boot-tick high bits so server restarts never collide with open TSF ack cursors
    uint64_t next_mouse_commit_seq = ((GetTickCount64() & 0xFFFFFFFFULL) << 32) | 1ULL;
    uint32_t last_policy_rev = 0;
    uint32_t last_published_rev = 0;
    std::atomic<uint32_t> last_published_rev_atomic{ 0 };
    uint32_t pending_state_rev = 0;
    uint32_t last_rendered_rev = 0;
    xingyu::ipc::UiPolicy last_rendered_pol = xingyu::ipc::UiPolicy::Unknown;
    bool last_rendered_visible = false;
    int ui_render_retry_count = 0;
    bool ui_render_retry_armed = false;
    RECT pending_rect{ 360, 360, 362, 386 };
    bool has_pending_rect = false;
    bool demo_mode = false;
    bool ime_active_for_bar = false;
    HWND last_suppress_fg_hwnd = nullptr;
    bool cached_fullscreen_fg = false;
    bool cached_fullscreen_valid = false;
    std::vector<std::string> game_whitelist;
    DWORD cached_non_inline_pid = 0;
    bool cached_non_inline_result = false;
    std::atomic<bool> wake_pending{ false };
    std::atomic<bool> ui_update_pending{ false };
    std::atomic<bool> bar_update_pending{ false };
    std::atomic<bool> open_settings_pending{ false };
    std::atomic<bool> tray_menu_pending{ false };
    bool in_tray_menu = false;
    HWND tray_menu_hwnd = nullptr;
    POINT pending_tray_pt{};
    std::mutex tray_pt_mu;
    std::atomic<bool> shutting_down{ false };
    std::atomic<bool> rime_init_done{ true };
    mutable std::atomic<bool> rime_active{ false };
    std::atomic<bool> smart_punct_after_number{ true };
    std::atomic<bool> page_mouse_wheel{ true };
    // PERF-02: Dynamically manage EVENT_OBJECT_LOCATIONCHANGE strictly on UI thread (disabled when FloatingBar is off,
    // and scoped strictly to current foreground PID when on) so background apps never flood XingYuServer's UI queue!
    HWINEVENTHOOK loc_hook = nullptr;
    DWORD loc_hook_pid = 0;
    bool floating_bar_enabled_cfg = false;
    std::atomic<bool> in_host_draw_atomic{ false };

    void PostUiUpdate() {
        if (!ui_update_pending.exchange(true, std::memory_order_acq_rel)) {
            HWND h = host_hwnd.load(std::memory_order_acquire);
            if (!h || !PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0)) {
                ui_update_pending.store(false, std::memory_order_release);
            }
        }
    }

    void PostBarUpdate() {
        if (!bar_update_pending.exchange(true, std::memory_order_acq_rel)) {
            HWND h = host_hwnd.load(std::memory_order_acquire);
            if (!h || !PostMessageW(h, WM_XINGYU_UPDATE_BAR, 0, 0)) {
                bar_update_pending.store(false, std::memory_order_release);
            }
        }
    }

    void SyncLocationHookOnUiThread(WINEVENTPROC proc) {
        if (!floating_bar_enabled_cfg) {
            if (loc_hook) {
                UnhookWinEvent(loc_hook);
                loc_hook = nullptr;
                loc_hook_pid = 0;
            }
            return;
        }
        HWND fg = GetForegroundWindow();
        DWORD fg_pid = 0;
        if (fg) GetWindowThreadProcessId(fg, &fg_pid);
        if (fg_pid == 0 || fg_pid == GetCurrentProcessId()) {
            if (loc_hook) {
                UnhookWinEvent(loc_hook);
                loc_hook = nullptr;
                loc_hook_pid = 0;
            }
            return;
        }
        if (loc_hook && loc_hook_pid == fg_pid) return;
        if (loc_hook) {
            UnhookWinEvent(loc_hook);
            loc_hook = nullptr;
            loc_hook_pid = 0;
        }
        loc_hook = SetWinEventHook(
            EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, nullptr,
            proc, fg_pid, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        if (loc_hook) {
            loc_hook_pid = fg_pid;
        }
    }
    // Atomically packed configured AI trigger (bit 63 = valid & ai.enabled, bits 32..62 = mod_mask, bits 0..31 = x11 keycode)
    // for zero-tearing W06 unverified-context blocking synchronized under tx_mu on startup and ReloadSettings.
    std::atomic<uint64_t> ai_trigger_packed{ 0 };
    ULONGLONG last_studio_launch_tick = 0;

    // Dual-track Voice-to-Text runtime state (inline inside CandidateWindow — ZERO standalone floating capsule!)
    bool voice_base_enabled = true;
    bool voice_ai_enabled = false;
    bool voice_lan_relay_running = false;
    std::string voice_base_hotkey = "Ctrl+Alt+S";
    std::string voice_ai_hotkey = "Ctrl+Alt+V";
    std::string voice_trigger_mode = "toggle"; // "toggle" | "hold"
    std::string voice_bound_trigger_mode = "toggle"; // R411: session-bound trigger_mode snapshot!
    std::string voice_mandarin_variant = "auto"; // "auto" | "zh_cn" | "zh_tw"
    std::string voice_last_persisted_variant = "auto"; // R205: only reset live override when persisted variant changes!
    bool voice_settings_synced_once = false;
    std::string voice_ai_model_id = "ai_qwen3_1_7b_gguf"; // R211: model-aware listening subtitle
    std::string voice_bound_ai_model_id = "ai_qwen3_1_7b_gguf";
    std::wstring pending_voice_hk_warn; // R207: deferred hotkey registration warning if busy during voice session
    std::string voice_preferred_track = "base"; // "base" | "ai"
    UINT voice_base_vk = 0;
    UINT voice_base_mods = 0;
    UINT voice_ai_vk = 0;
    UINT voice_ai_mods = 0;
    bool voice_esc_hotkey_armed = false;
    UINT voice_started_via_vk = 0;
    ULONGLONG voice_hotkey_down_tick = 0;
    xingyu::ui::RenderSettings last_render_settings{};
    bool has_last_render_settings = false;
    std::atomic<bool> voice_starting{ false };
    std::atomic<bool> voice_listening{ false };
    std::atomic<bool> voice_transcribing{ false };
    std::atomic<bool> voice_inline_visible{ false };
    std::atomic<uint64_t> voice_session_gen{ 0 };
    std::string voice_active_track = "base";
    // A02 + R501: Bind dictation session strictly to foreground window + TSF session + active connection + non-sensitive state!
    HWND voice_bound_hwnd = nullptr;
    uint32_t voice_bound_pid = 0;
    uint32_t voice_bound_session_id = 0;
    uint32_t voice_bound_epoch = 0;
    std::atomic<uint32_t> voice_bound_pid_atomic{ 0 };
    std::atomic<uint32_t> voice_bound_sid_atomic{ 0 };
    std::atomic<uint32_t> voice_bound_epoch_atomic{ 0 };
    // N20 + A04 + A02: Single persistent serial background command worker + separate per-message result queues
    // so Start & Done messages NEVER share mutable result slots or commit stale text to a newer target!
    struct VoiceCmd {
        enum class Kind { Start, StopTranscribe, Cancel } kind;
        uint64_t gen = 0;
        uint64_t capture_id = 0;
        std::string track;
        HWND host = nullptr;
        HWND bound_hwnd = nullptr;
        uint32_t bound_pid = 0;
        uint32_t bound_sid = 0;
        uint32_t bound_epoch = 0;
        UINT trigger_vk = 0;
        bool bound_is_hold = false;
    };
    struct VoiceStartResult {
        uint64_t gen = 0;
        bool ok = false;
        bool cancelled_silently = false;
        uint64_t capture_id = 0;
        bool is_remote = false;
        std::string error;
    };
    struct VoiceTranscribeResultMsg {
        uint64_t gen = 0;
        bool ok = false;
        std::string text;
        std::string error;
        HWND bound_hwnd = nullptr;
        uint32_t bound_pid = 0;
        uint32_t bound_sid = 0;
        uint32_t bound_epoch = 0;
    };
    std::mutex voice_cmd_mu;
    std::condition_variable voice_cmd_cv;
    std::deque<VoiceCmd> voice_cmd_queue;
    bool voice_cmd_stop = false;
    std::thread voice_cmd_thread;
    // A22 + R307: Serialize LAN relay start/stop/reconcile across UI & IPC threads, and guard off-lock FFI calls!
    std::mutex voice_relay_mu;
    std::atomic<uint32_t> active_voice_ffi_calls{ 0 };
    std::mutex voice_done_mu;
    std::deque<VoiceStartResult> voice_start_results;
    std::deque<VoiceTranscribeResultMsg> voice_done_results;
    uint64_t voice_active_capture_id = 0;
    bool voice_bound_is_remote = false;

    // A02: Verify live non-grace TSF connection, exact owner PID/session/epoch, foreground HWND, AND foreground PID ownership!
    bool IsBoundVoiceTargetValidLocked(
        HWND expected_hwnd,
        uint32_t expected_pid,
        uint32_t expected_sid,
        uint32_t expected_epoch) const {
        if (!expected_hwnd || expected_pid == 0 || expected_sid == 0) return false;
        if (active_owner_conn_id == 0 || !owner_ai_allowed) return false;
        if (active_owner_pid != expected_pid
            || active_owner_session_id != expected_sid
            || active_owner_epoch != expected_epoch) {
            return false;
        }
        HWND fg = GetForegroundWindow();
        if (!fg || fg != expected_hwnd) return false;
        DWORD fg_pid = 0;
        GetWindowThreadProcessId(fg, &fg_pid);
        return fg_pid == expected_pid;
    }

    void RunVoiceCmdWorkerLoop() {
        for (;;) {
            VoiceCmd cmd{};
            {
                std::unique_lock<std::mutex> lk(voice_cmd_mu);
                voice_cmd_cv.wait(lk, [this]() { return voice_cmd_stop || !voice_cmd_queue.empty(); });
                if (voice_cmd_stop && voice_cmd_queue.empty()) return;
                cmd = std::move(voice_cmd_queue.front());
                voice_cmd_queue.pop_front();
            }
            XingYuHandle* c = nullptr;
            {
                std::lock_guard<std::mutex> tx(tx_mu);
                if (!shutting_down.load(std::memory_order_acquire)) {
                    c = core;
                    if (c) active_voice_ffi_calls.fetch_add(1, std::memory_order_acq_rel);
                }
            }
            struct ActiveGuard {
                std::atomic<uint32_t>& counter;
                bool armed;
                ~ActiveGuard() {
                    if (armed) counter.fetch_sub(1, std::memory_order_acq_rel);
                }
            } guard{ active_voice_ffi_calls, c != nullptr };

            if (cmd.kind == VoiceCmd::Kind::Cancel) {
                if (c && ffi.voice_cancel_capture_for_handle) {
                    ffi.voice_cancel_capture_for_handle(c, cmd.capture_id);
                }
                continue;
            }

            if (cmd.kind == VoiceCmd::Kind::Start) {
                // N20 + R402: Re-verify shutdown, generation, live bound TSF target & hold-key state BEFORE opening mic!
                bool still_valid_start = false;
                bool gen_matches = false;
                {
                    std::lock_guard<std::mutex> tx(tx_mu);
                    gen_matches = !shutting_down.load(std::memory_order_acquire)
                        && voice_session_gen.load(std::memory_order_acquire) == cmd.gen;
                    if (gen_matches) {
                        bool hold_ok = !cmd.bound_is_hold || cmd.trigger_vk == 0
                            || ((GetAsyncKeyState(static_cast<int>(cmd.trigger_vk)) & 0x8000) != 0);
                        still_valid_start = hold_ok && IsBoundVoiceTargetValidLocked(
                            cmd.bound_hwnd, cmd.bound_pid, cmd.bound_sid, cmd.bound_epoch);
                    }
                }
                if (!still_valid_start) {
                    if (gen_matches && cmd.host) {
                        {
                            std::lock_guard<std::mutex> lk(voice_done_mu);
                            VoiceStartResult sr{};
                            sr.gen = cmd.gen;
                            sr.ok = false;
                            sr.cancelled_silently = true;
                            voice_start_results.push_back(std::move(sr));
                        }
                        if (!PostMessageW(cmd.host, WM_XINGYU_VOICE_STARTED, 0, 0)) {
                            std::lock_guard<std::mutex> lk(voice_done_mu);
                            if (!voice_start_results.empty() && voice_start_results.back().gen == cmd.gen) {
                                voice_start_results.pop_back();
                            }
                            if (voice_session_gen.load(std::memory_order_acquire) == cmd.gen) {
                                voice_starting.store(false, std::memory_order_release);
                            }
                        }
                    }
                    continue;
                }
                bool ok = false;
                uint64_t cid = 0;
                bool is_rem = false;
                std::string err;
                if (c && ffi.voice_start_capture_json) {
                    if (char* js = ffi.voice_start_capture_json(c, cmd.track.c_str(), "", -1)) {
                        JsonValue root;
                        if (JsonParser(js).Parse(root) && root.IsObject()) {
                            if (auto* ov = root.Get("ok")) ok = ov->AsBool(false);
                            if (auto* ev = root.Get("error")) err = ev->AsString("");
                            if (auto* hudv = root.Get("hud")) {
                                if (hudv->IsObject()) {
                                    if (auto* cv = hudv->Get("capture_id")) {
                                        cid = static_cast<uint64_t>(std::max(0.0, cv->AsNumber(0.0)));
                                    }
                                    if (auto* rv = hudv->Get("is_remote")) is_rem = rv->AsBool(false);
                                }
                            }
                        }
                        ffi.free_string(js);
                    }
                } else {
                    err = "语音核心未就绪";
                }
                if (shutting_down.load(std::memory_order_acquire)
                    || voice_session_gen.load(std::memory_order_acquire) != cmd.gen) {
                    if (ok && c && ffi.voice_cancel_capture_for_handle) {
                        ffi.voice_cancel_capture_for_handle(c, cid);
                    }
                    // N20: NEVER clear voice_starting belonging to a newer generation!
                    continue;
                }
                {
                    std::lock_guard<std::mutex> lk(voice_done_mu);
                    VoiceStartResult sr{};
                    sr.gen = cmd.gen;
                    sr.ok = ok;
                    sr.capture_id = cid;
                    sr.is_remote = is_rem;
                    sr.error = std::move(err);
                    voice_start_results.push_back(std::move(sr));
                }
                if (!cmd.host || shutting_down.load(std::memory_order_acquire)
                    || !PostMessageW(cmd.host, WM_XINGYU_VOICE_STARTED, 0, 0)) {
                    {
                        std::lock_guard<std::mutex> lk(voice_done_mu);
                        if (!voice_start_results.empty() && voice_start_results.back().gen == cmd.gen) {
                            voice_start_results.pop_back();
                        }
                    }
                    if (ok && c && ffi.voice_cancel_capture_for_handle) {
                        ffi.voice_cancel_capture_for_handle(c, cid);
                    }
                    if (voice_session_gen.load(std::memory_order_acquire) == cmd.gen) {
                        voice_starting.store(false, std::memory_order_release);
                    }
                }
                continue;
            }

            if (cmd.kind == VoiceCmd::Kind::StopTranscribe) {
                // R301 + R401 + R405: Acquire tx_mu FIRST, then re-check shutdown, gen & live bound TSF target!
                // If target became invalid while queued (without Esc bumping gen), notify UI with same-gen failure
                // so voice_transcribing & global Esc are ALWAYS cleaned up cleanly!
                bool valid_to_transcribe = false;
                bool gen_still_current = false;
                {
                    std::lock_guard<std::mutex> tx(tx_mu);
                    gen_still_current = !shutting_down.load(std::memory_order_acquire)
                        && voice_session_gen.load(std::memory_order_acquire) == cmd.gen;
                    if (gen_still_current) {
                        valid_to_transcribe = IsBoundVoiceTargetValidLocked(
                            cmd.bound_hwnd, cmd.bound_pid, cmd.bound_sid, cmd.bound_epoch);
                    }
                }
                if (!valid_to_transcribe) {
                    if (c && cmd.capture_id != 0 && ffi.voice_cancel_capture_for_handle) {
                        ffi.voice_cancel_capture_for_handle(c, cmd.capture_id);
                    }
                    if (gen_still_current) {
                        {
                            std::lock_guard<std::mutex> lk(voice_done_mu);
                            VoiceTranscribeResultMsg dr{};
                            dr.gen = cmd.gen;
                            dr.ok = false;
                            dr.error = "焦点窗口或输入框已切换，已取消上屏";
                            dr.bound_hwnd = cmd.bound_hwnd;
                            dr.bound_pid = cmd.bound_pid;
                            dr.bound_sid = cmd.bound_sid;
                            dr.bound_epoch = cmd.bound_epoch;
                            voice_done_results.push_back(std::move(dr));
                        }
                        if (!cmd.host || shutting_down.load(std::memory_order_acquire)
                            || !PostMessageW(cmd.host, WM_XINGYU_VOICE_DONE, 0, 0)) {
                            {
                                std::lock_guard<std::mutex> lk(voice_done_mu);
                                if (!voice_done_results.empty() && voice_done_results.back().gen == cmd.gen) {
                                    voice_done_results.pop_back();
                                }
                            }
                            if (voice_session_gen.load(std::memory_order_acquire) == cmd.gen) {
                                voice_transcribing.store(false, std::memory_order_release);
                            }
                        }
                    }
                    continue;
                }
                char* js = nullptr;
                if (c && ffi.voice_stop_and_transcribe_capture_json) {
                    js = ffi.voice_stop_and_transcribe_capture_json(c, cmd.capture_id);
                } else if (c && ffi.voice_stop_and_transcribe_json) {
                    js = ffi.voice_stop_and_transcribe_json(c);
                }
                bool ok = false;
                std::string txt, err;
                if (js) {
                    JsonValue root;
                    if (JsonParser(js).Parse(root) && root.IsObject()) {
                        if (auto* ov = root.Get("ok")) ok = ov->AsBool(false);
                        if (auto* tv = root.Get("text")) txt = tv->AsString("");
                        if (auto* ev = root.Get("error")) err = ev->AsString("");
                    }
                    ffi.free_string(js);
                } else {
                    err = "语音识别核心无响应";
                }
                {
                    std::lock_guard<std::mutex> lk(voice_done_mu);
                    VoiceTranscribeResultMsg dr{};
                    dr.gen = cmd.gen;
                    dr.ok = ok;
                    dr.text = std::move(txt);
                    dr.error = std::move(err);
                    dr.bound_hwnd = cmd.bound_hwnd;
                    dr.bound_pid = cmd.bound_pid;
                    dr.bound_sid = cmd.bound_sid;
                    dr.bound_epoch = cmd.bound_epoch;
                    voice_done_results.push_back(std::move(dr));
                }
                // A02: Keep voice_transcribing=true until WM_XINGYU_VOICE_DONE consumes this result on UI thread
                // (only clear here if PostMessageW itself fails or we are shutting down)!
                if (!cmd.host || shutting_down.load(std::memory_order_acquire)
                    || !PostMessageW(cmd.host, WM_XINGYU_VOICE_DONE, 0, 0)) {
                    {
                        std::lock_guard<std::mutex> lk(voice_done_mu);
                        if (!voice_done_results.empty() && voice_done_results.back().gen == cmd.gen) {
                            voice_done_results.pop_back();
                        }
                    }
                    if (voice_session_gen.load(std::memory_order_acquire) == cmd.gen) {
                        voice_transcribing.store(false, std::memory_order_release);
                    }
                }
            }
        }
    }

    void EnqueueVoiceCmd(VoiceCmd cmd) {
        std::lock_guard<std::mutex> lk(voice_cmd_mu);
        if (voice_cmd_stop) return;
        if (!voice_cmd_thread.joinable()) {
            voice_cmd_thread = std::thread([this]() { RunVoiceCmdWorkerLoop(); });
        }
        voice_cmd_queue.push_back(std::move(cmd));
        voice_cmd_cv.notify_one();
    }

    void StopVoiceCmdWorker() {
        {
            std::lock_guard<std::mutex> lk(voice_cmd_mu);
            voice_cmd_stop = true;
            voice_cmd_queue.clear();
        }
        voice_cmd_cv.notify_all();
        if (voice_cmd_thread.joinable()) {
            voice_cmd_thread.join();
        }
    }

    // N20 + A12: Queue cancel onto serial background worker (zero detached threads, zero UI-thread block!)
    void CancelVoiceCaptureAsync(uint64_t expected_capture_id) {
        VoiceCmd cmd{};
        cmd.kind = VoiceCmd::Kind::Cancel;
        cmd.capture_id = expected_capture_id;
        EnqueueVoiceCmd(std::move(cmd));
    }

    void ArmVoiceEscHotkeyOnUiThread(bool arm) {
        HWND h = host_hwnd.load(std::memory_order_acquire);
        if (!h) {
            voice_esc_hotkey_armed = false;
            return;
        }
        if (arm && !voice_esc_hotkey_armed) {
            voice_esc_hotkey_armed = (RegisterHotKey(h, kVoiceEscHotkeyId, MOD_NOREPEAT, VK_ESCAPE) != 0);
        } else if (!arm && voice_esc_hotkey_armed) {
            UnregisterHotKey(h, kVoiceEscHotkeyId);
            voice_esc_hotkey_armed = false;
        }
    }

    bool PresentVoiceInlineOnUiThread(const xingyu::ui::VoiceInlineState& vw) {
        cand_win.SetVoiceInline(vw);
        bool now_vis = cand_win.IsVoiceInlineVisible();
        voice_inline_visible.store(now_vis, std::memory_order_release);
        ArmVoiceEscHotkeyOnUiThread(now_vis);
        return now_vis;
    }

    void HideVoiceInlineOnUiThread() {
        xingyu::ui::VoiceInlineState empty{};
        empty.visible = false;
        cand_win.SetVoiceInline(empty);
        voice_inline_visible.store(false, std::memory_order_release);
        ArmVoiceEscHotkeyOnUiThread(false);
    }

    void FlushPendingVoiceHotkeyWarnOnUiThread() {
        if (shutting_down.load(std::memory_order_acquire)) return;
        if (pending_voice_hk_warn.empty()) return;
        if (voice_listening.load(std::memory_order_acquire) ||
            voice_starting.load(std::memory_order_acquire) ||
            voice_transcribing.load(std::memory_order_acquire)) {
            return;
        }
        std::wstring msg = std::move(pending_voice_hk_warn);
        pending_voice_hk_warn.clear();
        ShowVoiceInlineErrorOnUiThread(L"快捷键", msg, 3000);
    }

    std::wstring CurrentVoiceListeningSubtitle() const {
        if (voice_bound_is_remote) {
            return L"正在聆听… 完成后将发送至自定义语音 API";
        }
        if (voice_active_track == "ai") {
            if (voice_bound_ai_model_id == "ai_sensevoice") {
                return L"正在聆听… SenseVoice 中英日韩粤混输（本地离线）";
            }
            return L"正在聆听… 中英日混输 + 22 方言自适应";
        }
        return L"正在聆听… 本地单语极速听写";
    }

    std::wstring CurrentVoiceVariantBadge() const {
        if (voice_mandarin_variant == "zh_cn") return L"简";
        if (voice_mandarin_variant == "zh_tw") return L"臺";
        return L"自动";
    }

    std::wstring CurrentVoiceHotkeyHint(const std::string& track) const {
        if (voice_bound_trigger_mode == "hold" && voice_started_via_vk != 0) {
            return L"松开快捷键上屏 · Esc 取消";
        }
        const std::string& hk = (track == "ai") ? voice_ai_hotkey : voice_base_hotkey;
        std::string trimmed = hk;
        trimmed.erase(std::remove_if(trimmed.begin(), trimmed.end(), [](unsigned char c) { return std::isspace(c); }), trimmed.end());
        std::string low = trimmed;
        for (char& c : low) c = static_cast<char>(std::tolower(static_cast<unsigned char>(c)));
        if (low.empty() || low == "none" || low == "off") {
            return L"点 ✓ 上屏 · Esc 取消";
        }
        return L"再按 " + Utf8ToWideLocal(trimmed) + L" 上屏 · Esc 取消";
    }

    void ShowVoiceInlineErrorOnUiThread(const std::wstring& badge, const std::wstring& msg, UINT auto_hide_ms = 2200) {
        xingyu::ui::VoiceInlineState vw{};
        vw.visible = true;
        vw.is_error = true;
        vw.track = voice_active_track;
        vw.track_badge = badge;
        vw.status_text = msg;
        vw.subtitle_text = L"请检查语音设置或重试";
        vw.hotkey_hint = L"Esc 关闭";
        PresentVoiceInlineOnUiThread(vw);
        if (HWND h = host_hwnd.load(std::memory_order_acquire)) {
            SetTimer(h, kVoiceHudAutoHideTimerId, auto_hide_ms, nullptr);
        }
    }

    void CancelActiveVoiceOnUiThread(bool hide_hud = true) {
        voice_session_gen.fetch_add(1, std::memory_order_acq_rel);
        bool was_listening = voice_listening.exchange(false, std::memory_order_acq_rel);
        bool was_starting = voice_starting.exchange(false, std::memory_order_acq_rel);
        voice_transcribing.store(false, std::memory_order_release);
        uint64_t cid = voice_active_capture_id;
        voice_active_capture_id = 0;
        voice_bound_is_remote = false;
        voice_started_via_vk = 0;
        voice_hotkey_down_tick = 0;
        voice_bound_pid_atomic.store(0, std::memory_order_release);
        voice_bound_sid_atomic.store(0, std::memory_order_release);
        voice_bound_epoch_atomic.store(0, std::memory_order_release);
        if (was_listening || (was_starting && cid != 0)) {
            CancelVoiceCaptureAsync(cid);
        }
        HWND h = host_hwnd.load(std::memory_order_acquire);
        if (h) {
            KillTimer(h, kVoiceHudPollTimerId);
            KillTimer(h, kVoiceHudAutoHideTimerId);
        }
        if (hide_hud) {
            HideVoiceInlineOnUiThread();
            FlushPendingVoiceHotkeyWarnOnUiThread();
        }
    }

    static std::wstring Utf8ToWideLocal(const std::string& utf8) {
        if (utf8.empty()) return {};
        int n = MultiByteToWideChar(CP_UTF8, 0, utf8.c_str(), static_cast<int>(utf8.size()), nullptr, 0);
        if (n <= 0) return {};
        std::wstring out(n, L'\0');
        MultiByteToWideChar(CP_UTF8, 0, utf8.c_str(), static_cast<int>(utf8.size()), out.data(), n);
        return out;
    }

    static void SendUnicodeTextToForeground(const std::wstring& wide) {
        if (wide.empty()) return;
        std::vector<INPUT> inputs;
        inputs.reserve(wide.size() * 2);
        for (wchar_t ch : wide) {
            INPUT down{};
            down.type = INPUT_KEYBOARD;
            down.ki.wScan = static_cast<WORD>(ch);
            down.ki.dwFlags = KEYEVENTF_UNICODE;
            INPUT up = down;
            up.ki.dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;
            inputs.push_back(down);
            inputs.push_back(up);
        }
        SendInput(static_cast<UINT>(inputs.size()), inputs.data(), sizeof(INPUT));
    }

    static bool ParseWinGlobalHotkey(const std::string& spec, UINT& out_mods, UINT& out_vk) {
        // R403: Strict ParsedHotkey::parse_scoped parity — handles ⌃/⌥/⇧, trailing `++`, F01-F12, & all punctuation aliases,
        // while rejecting Meta/Cmd/Win/⌘ and unknown/multiple primary tokens!
        out_mods = MOD_NOREPEAT;
        out_vk = 0;
        auto trim_ascii = [](std::string s) {
            size_t b = 0;
            while (b < s.size() && std::isspace(static_cast<unsigned char>(s[b]))) ++b;
            size_t e = s.size();
            while (e > b && std::isspace(static_cast<unsigned char>(s[e - 1]))) --e;
            return s.substr(b, e - b);
        };
        auto ascii_lower = [](std::string s) {
            for (char& c : s) {
                unsigned char uc = static_cast<unsigned char>(c);
                if (uc >= 'A' && uc <= 'Z') c = static_cast<char>(uc + ('a' - 'A'));
            }
            return s;
        };
        std::string trimmed = trim_ascii(spec);
        std::string low_full = ascii_lower(trimmed);
        if (trimmed.empty() || low_full == "none" || low_full == "off" || low_full == "disabled") {
            return false;
        }
        std::string work = trimmed;
        bool trailing_plus = false;
        if (work == "+") {
            trailing_plus = true;
            work.clear();
        } else if (work.size() >= 2 && work[work.size() - 1] == '+' && work[work.size() - 2] == '+') {
            trailing_plus = true;
            work.resize(work.size() - 2);
        }
        std::vector<std::string> tokens;
        if (!work.empty()) {
            size_t pos = 0;
            while (pos <= work.size()) {
                size_t next = work.find('+', pos);
                std::string tok = trim_ascii(next == std::string::npos ? work.substr(pos) : work.substr(pos, next - pos));
                if (tok.empty()) return false;
                tokens.push_back(std::move(tok));
                if (next == std::string::npos) break;
                pos = next + 1;
            }
        }
        if (trailing_plus) tokens.push_back("+");
        if (tokens.empty()) return false;

        std::string key_tok;
        for (const auto& raw_tok : tokens) {
            std::string tok = ascii_lower(raw_tok);
            if (tok == "ctrl" || tok == "control" || raw_tok == "\xE2\x8C\x83") {
                out_mods |= MOD_CONTROL;
            } else if (tok == "alt" || tok == "option" || tok == "opt" || raw_tok == "\xE2\x8C\xA5") {
                out_mods |= MOD_ALT;
            } else if (tok == "shift" || raw_tok == "\xE2\x87\xA7") {
                out_mods |= MOD_SHIFT;
            } else if (tok == "cmd" || tok == "command" || tok == "meta" || tok == "win" || tok == "super" || raw_tok == "\xE2\x8C\x98") {
                return false;
            } else {
                if (!key_tok.empty()) return false;
                key_tok = std::move(tok);
            }
        }
        if (key_tok.empty()) return false;

        const bool has_ctrl = (out_mods & MOD_CONTROL) != 0;
        const bool has_alt = (out_mods & MOD_ALT) != 0;
        const bool has_shift = (out_mods & MOD_SHIFT) != 0;
        const bool has_ctrl_or_alt = has_ctrl || has_alt;

        if (key_tok.size() == 1 && key_tok[0] >= 'a' && key_tok[0] <= 'z') {
            out_vk = static_cast<UINT>('A' + (key_tok[0] - 'a'));
            return has_ctrl_or_alt;
        }
        if (key_tok.size() == 1 && key_tok[0] >= '0' && key_tok[0] <= '9') {
            out_vk = static_cast<UINT>('0' + (key_tok[0] - '0'));
            return has_ctrl_or_alt;
        }
        if (key_tok.size() >= 2 && key_tok.size() <= 3 && key_tok[0] == 'f') {
            bool all_digits = true;
            for (size_t i = 1; i < key_tok.size(); ++i) {
                if (!std::isdigit(static_cast<unsigned char>(key_tok[i]))) { all_digits = false; break; }
            }
            if (all_digits) {
                int fn = std::atoi(key_tok.c_str() + 1);
                if (fn >= 1 && fn <= 12) {
                    if (fn == 4 && has_alt && !has_ctrl && !has_shift) return false; // Block Alt+F4
                    out_vk = static_cast<UINT>(VK_F1 + (fn - 1));
                    return true;
                }
            }
        }
        if (key_tok == "space") { out_vk = VK_SPACE; return has_ctrl_or_alt; }
        if (key_tok == "tab") {
            if (has_alt && !has_ctrl && !has_shift) return false; // Block Alt+Tab
            out_vk = VK_TAB;
            return has_ctrl_or_alt;
        }
        if (key_tok == "'" || key_tok == "\"" || key_tok == "quote" || key_tok == "apostrophe") { out_vk = VK_OEM_7; return has_ctrl_or_alt; }
        if (key_tok == ";" || key_tok == ":" || key_tok == "semicolon") { out_vk = VK_OEM_1; return has_ctrl_or_alt; }
        if (key_tok == "," || key_tok == "<" || key_tok == "comma") { out_vk = VK_OEM_COMMA; return has_ctrl_or_alt; }
        if (key_tok == "." || key_tok == ">" || key_tok == "period") { out_vk = VK_OEM_PERIOD; return has_ctrl_or_alt; }
        if (key_tok == "/" || key_tok == "?" || key_tok == "slash") { out_vk = VK_OEM_2; return has_ctrl_or_alt; }
        if (key_tok == "-" || key_tok == "_" || key_tok == "minus") { out_vk = VK_OEM_MINUS; return has_ctrl_or_alt; }
        if (key_tok == "=" || key_tok == "+" || key_tok == "equal" || key_tok == "plus") { out_vk = VK_OEM_PLUS; return has_ctrl_or_alt; }
        if (key_tok == "[" || key_tok == "{" || key_tok == "bracketleft") { out_vk = VK_OEM_4; return has_ctrl_or_alt; }
        if (key_tok == "]" || key_tok == "}" || key_tok == "bracketright") { out_vk = VK_OEM_6; return has_ctrl_or_alt; }
        if (key_tok == "\\" || key_tok == "|" || key_tok == "backslash") { out_vk = VK_OEM_5; return has_ctrl_or_alt; }
        if (key_tok == "`" || key_tok == "~" || key_tok == "backquote" || key_tok == "grave") { out_vk = VK_OEM_3; return has_ctrl_or_alt; }
        return false;
    }

    void SyncVoiceSettingsOnUiThread(const std::string& settings_str) {
        JsonValue root;
        if (!JsonParser(settings_str).Parse(root) || !root.IsObject()) return;
        const JsonValue* v = root.Get("voice");
        bool next_base = true, next_ai = false, next_relay = false;
        std::string next_bhk = "Ctrl+Alt+S", next_ahk = "Ctrl+Alt+V";
        std::string next_trig = "toggle", next_var = "auto", next_ai_model = "ai_qwen3_1_7b_gguf";
        if (v && v->IsObject()) {
            if (auto* x = v->Get("base_enabled")) next_base = x->AsBool(true);
            if (auto* x = v->Get("ai_mixed_enabled")) next_ai = x->AsBool(false);
            if (auto* x = v->Get("lan_relay_enabled")) next_relay = x->AsBool(false);
            if (auto* x = v->Get("base_hotkey")) next_bhk = x->AsString("Ctrl+Alt+S");
            if (auto* x = v->Get("ai_hotkey")) next_ahk = x->AsString("Ctrl+Alt+V");
            if (auto* x = v->Get("trigger_mode")) next_trig = x->AsString("toggle");
            if (auto* x = v->Get("mandarin_variant")) next_var = x->AsString("auto");
            if (auto* x = v->Get("ai_model_id")) next_ai_model = x->AsString("ai_qwen3_1_7b_gguf");
        }
        // V13: Preserve previous valid hotkey registration if RegisterHotKey fails (occupied by another app)!
        const UINT prev_base_mods = voice_base_mods, prev_base_vk = voice_base_vk;
        const UINT prev_ai_mods = voice_ai_mods, prev_ai_vk = voice_ai_vk;
        const std::string prev_base_spec = voice_base_hotkey;
        const std::string prev_ai_spec = voice_ai_hotkey;

        voice_base_enabled = next_base;
        voice_ai_enabled = next_ai;
        voice_base_hotkey = next_bhk;
        voice_ai_hotkey = next_ahk;
        voice_trigger_mode = (next_trig == "hold") ? "hold" : "toggle";
        voice_ai_model_id = next_ai_model.empty() ? "ai_qwen3_1_7b_gguf" : next_ai_model;
        std::string norm_persisted_var = (next_var == "zh_cn" || next_var == "zh_tw") ? next_var : "auto";
        // R205: Only reset live HUD variant badge when persisted mandarin_variant actually changed (matching Rust R502)!
        if (!voice_settings_synced_once || norm_persisted_var != voice_last_persisted_variant) {
            voice_mandarin_variant = norm_persisted_var;
            voice_last_persisted_variant = norm_persisted_var;
            voice_settings_synced_once = true;
        }
        if (voice_preferred_track == "ai" && !voice_ai_enabled && voice_base_enabled) {
            voice_preferred_track = "base";
        } else if (voice_preferred_track == "base" && !voice_base_enabled && voice_ai_enabled) {
            voice_preferred_track = "ai";
        } else if (!voice_base_enabled && voice_ai_enabled) {
            voice_preferred_track = "ai";
        }

        voice_base_vk = 0;
        voice_base_mods = 0;
        voice_ai_vk = 0;
        voice_ai_mods = 0;
        std::wstring failed_hk_msg;
        HWND h = host_hwnd.load(std::memory_order_acquire);
        if (h) {
            UnregisterHotKey(h, kVoiceBaseHotkeyId);
            UnregisterHotKey(h, kVoiceAiHotkeyId);
            UINT mods = 0, vk = 0;
            if (voice_base_enabled && ParseWinGlobalHotkey(voice_base_hotkey, mods, vk)) {
                if (RegisterHotKey(h, kVoiceBaseHotkeyId, mods, vk)) {
                    voice_base_mods = mods;
                    voice_base_vk = vk;
                } else {
                    if (prev_base_vk != 0 && RegisterHotKey(h, kVoiceBaseHotkeyId, prev_base_mods, prev_base_vk)) {
                        voice_base_mods = prev_base_mods;
                        voice_base_vk = prev_base_vk;
                        voice_base_hotkey = prev_base_spec;
                        failed_hk_msg = L"基础语音快捷键被系统或其他软件占用，已保留原绑定";
                    } else {
                        failed_hk_msg = L"基础语音快捷键被系统或其他软件占用，请在设置中更换";
                    }
                }
            }
            if (voice_ai_enabled && ParseWinGlobalHotkey(voice_ai_hotkey, mods, vk)) {
                if (RegisterHotKey(h, kVoiceAiHotkeyId, mods, vk)) {
                    voice_ai_mods = mods;
                    voice_ai_vk = vk;
                } else {
                    if (prev_ai_vk != 0 && RegisterHotKey(h, kVoiceAiHotkeyId, prev_ai_mods, prev_ai_vk)) {
                        voice_ai_mods = prev_ai_mods;
                        voice_ai_vk = prev_ai_vk;
                        voice_ai_hotkey = prev_ai_spec;
                        failed_hk_msg = L"AI 语音快捷键被系统或其他软件占用，已保留原绑定";
                    } else {
                        failed_hk_msg = L"AI 语音快捷键被系统或其他软件占用，请在设置中更换";
                    }
                }
            }
        }
        if (!failed_hk_msg.empty()) {
            if (!voice_listening.load(std::memory_order_acquire) &&
                !voice_starting.load(std::memory_order_acquire) &&
                !voice_transcribing.load(std::memory_order_acquire)) {
                pending_voice_hk_warn.clear();
                ShowVoiceInlineErrorOnUiThread(L"快捷键", failed_hk_msg, 3000);
            } else {
                // R207: Cache warning while active voice session is busy and display once session finishes!
                pending_voice_hk_warn = failed_hk_msg;
            }
        } else {
            pending_voice_hk_warn.clear();
        }
        // A11: If the currently recording voice track was disabled in settings, cancel recording immediately!
        if (voice_listening.load(std::memory_order_acquire) || voice_starting.load(std::memory_order_acquire)) {
            bool active_disabled = (voice_active_track == "ai" && !voice_ai_enabled)
                || (voice_active_track != "ai" && !voice_base_enabled);
            if (active_disabled) {
                CancelActiveVoiceOnUiThread(true);
            }
        }
        // A22: Serialize LAN relay reconciliation under voice_relay_mu and read authoritative live setting
        // under tx_mu so a stale WM_XINGYU_RELOAD_SETTINGS snapshot can NEVER restart a stopped relay!
        {
            std::lock_guard<std::mutex> rlk(voice_relay_mu);
            bool live_relay = false;
            XingYuHandle* c = nullptr;
            {
                std::lock_guard<std::mutex> tx(tx_mu);
                if (!shutting_down.load(std::memory_order_acquire) && core && ffi.get_settings_json) {
                    c = core;
                    if (char* cur_js = ffi.get_settings_json(core)) {
                        JsonValue cur_root;
                        if (JsonParser(cur_js).Parse(cur_root) && cur_root.IsObject()) {
                            if (const JsonValue* cv = cur_root.Get("voice")) {
                                if (cv->IsObject()) {
                                    if (auto* x = cv->Get("lan_relay_enabled")) live_relay = x->AsBool(false);
                                }
                            }
                        }
                        ffi.free_string(cur_js);
                    }
                }
            }
            if (c) {
                if (live_relay && !voice_lan_relay_running && ffi.voice_start_lan_relay_json) {
                    bool started_ok = false;
                    if (char* js = ffi.voice_start_lan_relay_json(c)) {
                        JsonValue r;
                        if (JsonParser(js).Parse(r) && r.IsObject()) {
                            if (auto* ov = r.Get("ok")) started_ok = ov->AsBool(false);
                        }
                        ffi.free_string(js);
                    }
                    voice_lan_relay_running = started_ok;
                } else if (!live_relay && voice_lan_relay_running && ffi.voice_stop_lan_relay_json) {
                    if (char* js = ffi.voice_stop_lan_relay_json(c)) ffi.free_string(js);
                    voice_lan_relay_running = false;
                }
            }
        }
    }

    void ToggleVoiceCaptureOnUiThread(const std::string& requested_track, UINT trigger_vk = 0) {
        if (!core || !ffi.voice_start_capture_json || !ffi.voice_stop_and_transcribe_json) return;
        if (voice_transcribing.load(std::memory_order_acquire) || voice_starting.load(std::memory_order_acquire)) return;
        HWND h = host_hwnd.load(std::memory_order_acquire);

        if (!voice_listening.load(std::memory_order_acquire)) {
            std::string track = requested_track;
            if (track.empty()) {
                if (voice_preferred_track == "ai" && voice_ai_enabled) track = "ai";
                else if (voice_preferred_track == "base" && voice_base_enabled) track = "base";
                else if (voice_ai_enabled) track = "ai";
                else if (voice_base_enabled) track = "base";
                else {
                    OpenStudioSettings();
                    return;
                }
            }
            if ((track == "ai" && !voice_ai_enabled) || (track != "ai" && !voice_base_enabled)) {
                return;
            }
            // A02: Strictly verify live non-grace TSF connection, foreground PID ownership & non-sensitive state under tx_mu!
            HWND fg = GetForegroundWindow();
            if (!fg) return;
            DWORD fg_pid = 0;
            GetWindowThreadProcessId(fg, &fg_pid);
            DWORD bound_pid = 0;
            uint32_t bound_sid = 0;
            uint32_t bound_epoch = 0;
            uint64_t bound_conn = 0;
            bool ai_allowed_now = false;
            {
                std::lock_guard<std::mutex> tx(tx_mu);
                bound_conn = active_owner_conn_id;
                bound_pid = active_owner_pid;
                bound_sid = active_owner_session_id;
                bound_epoch = active_owner_epoch;
                ai_allowed_now = owner_ai_allowed;
            }
            if (!ai_allowed_now) {
                ShowVoiceInlineErrorOnUiThread(L"安全", L"敏感或密码输入框已禁用语音听写", 2000);
                return;
            }
            if (bound_conn == 0 || bound_pid == 0 || bound_sid == 0 || fg_pid != bound_pid) {
                ShowVoiceInlineErrorOnUiThread(L"语音", L"请先点击任意输入框后再开始语音输入", 2000);
                return;
            }
            uint64_t my_gen = voice_session_gen.fetch_add(1, std::memory_order_acq_rel) + 1;
            voice_active_track = track;
            voice_preferred_track = track;
            // V16: Keep CandidateWindow's embedded mic default_track synced whenever a hotkey starts the other track!
            if (has_last_render_settings && last_render_settings.voice_default_track != track) {
                last_render_settings.voice_default_track = track;
                cand_win.SetSettings(last_render_settings);
            }
            voice_active_capture_id = 0;
            voice_bound_ai_model_id = voice_ai_model_id;
            voice_bound_trigger_mode = voice_trigger_mode;
            voice_bound_hwnd = fg;
            voice_bound_pid = bound_pid;
            voice_bound_session_id = bound_sid;
            voice_bound_epoch = bound_epoch;
            voice_bound_pid_atomic.store(bound_pid, std::memory_order_release);
            voice_bound_sid_atomic.store(bound_sid, std::memory_order_release);
            voice_bound_epoch_atomic.store(bound_epoch, std::memory_order_release);
            voice_started_via_vk = trigger_vk;
            voice_hotkey_down_tick = trigger_vk ? GetTickCount64() : 0;
            voice_starting.store(true, std::memory_order_release);
            if (h) KillTimer(h, kVoiceHudAutoHideTimerId);
            {
                xingyu::ui::VoiceInlineState vw{};
                vw.visible = true;
                vw.processing = true;
                vw.both_tracks_enabled = voice_base_enabled && voice_ai_enabled && !(voice_bound_trigger_mode == "hold" && trigger_vk != 0);
                vw.track = track;
                vw.track_badge = (track == "ai") ? L"AI·三语混输" : L"基础·单语";
                vw.variant_badge = CurrentVoiceVariantBadge();
                vw.status_text = L"正在打开麦克风…";
                vw.subtitle_text = L"正在准备语音引擎…";
                vw.hotkey_hint = L"Esc 取消";
                // R202: Abort cleanly if inline voice card fails to render — NEVER open mic silently without visible UI!
                if (!PresentVoiceInlineOnUiThread(vw)) {
                    CancelActiveVoiceOnUiThread(true);
                    return;
                }
            }
            // N20 + R402: Non-blocking dispatch carrying bound target & hold-key snapshot for pre-mic verification!
            VoiceCmd cmd{};
            cmd.kind = VoiceCmd::Kind::Start;
            cmd.gen = my_gen;
            cmd.track = track;
            cmd.host = h;
            cmd.bound_hwnd = voice_bound_hwnd;
            cmd.bound_pid = voice_bound_pid;
            cmd.bound_sid = voice_bound_session_id;
            cmd.bound_epoch = voice_bound_epoch;
            cmd.trigger_vk = trigger_vk;
            cmd.bound_is_hold = (voice_bound_trigger_mode == "hold");
            EnqueueVoiceCmd(std::move(cmd));
            return;
        }

        // A02: Verify target window, live TSF connection, epoch & non-sensitive state BEFORE transcribing/uploading!
        bool target_still_valid = false;
        {
            std::lock_guard<std::mutex> tx(tx_mu);
            target_still_valid = IsBoundVoiceTargetValidLocked(
                voice_bound_hwnd, voice_bound_pid, voice_bound_session_id, voice_bound_epoch);
        }
        if (!target_still_valid) {
            CancelActiveVoiceOnUiThread(true);
            ShowVoiceInlineErrorOnUiThread(L"安全", L"焦点窗口或输入框已切换，已取消听写", 2000);
            return;
        }

        // Stop capture & transcribe off UI thread on persistent serial background worker (N20 + A04 + A09)
        uint64_t my_gen = voice_session_gen.load(std::memory_order_acquire);
        uint64_t my_cid = voice_active_capture_id;
        voice_active_capture_id = 0;
        voice_started_via_vk = 0;
        voice_hotkey_down_tick = 0;
        voice_listening.store(false, std::memory_order_release);
        voice_transcribing.store(true, std::memory_order_release);
        if (h) KillTimer(h, kVoiceHudPollTimerId);
        {
            xingyu::ui::VoiceInlineState vw{};
            vw.visible = true;
            vw.processing = true;
            vw.both_tracks_enabled = false;
            vw.track = voice_active_track;
            vw.track_badge = (voice_active_track == "ai") ? L"AI·三语混输" : L"基础·单语";
            vw.variant_badge = CurrentVoiceVariantBadge();
            // V05: Truthful local vs remote processing copy!
            vw.status_text = voice_bound_is_remote ? L"正在上传至自定义语音 API 转写…" : L"正在本地离线识别转写…";
            vw.subtitle_text = voice_bound_is_remote ? L"正在请求外部自定义语音 API（非离线）" : L"100% 本地离线推理 · 零音频上传";
            vw.hotkey_hint = L"Esc 中止";
            if (!PresentVoiceInlineOnUiThread(vw)) {
                if (my_cid != 0) CancelVoiceCaptureAsync(my_cid);
                CancelActiveVoiceOnUiThread(true);
                return;
            }
        }
        VoiceCmd cmd{};
        cmd.kind = VoiceCmd::Kind::StopTranscribe;
        cmd.gen = my_gen;
        cmd.capture_id = my_cid;
        cmd.host = h;
        cmd.bound_hwnd = voice_bound_hwnd;
        cmd.bound_pid = voice_bound_pid;
        cmd.bound_sid = voice_bound_session_id;
        cmd.bound_epoch = voice_bound_epoch;
        EnqueueVoiceCmd(std::move(cmd));
    }

    void PollVoiceHudOnUiThread() {
        if (!ffi.voice_poll_hud_json) return;
        // R302: Re-verify bound TSF owner, session/epoch & non-sensitive state on EVERY poll tick!
        {
            std::lock_guard<std::mutex> tx(tx_mu);
            if (!IsBoundVoiceTargetValidLocked(
                    voice_bound_hwnd, voice_bound_pid, voice_bound_session_id, voice_bound_epoch)) {
                CancelActiveVoiceOnUiThread(true);
                return;
            }
        }
        // Cancel immediately on Esc while foreground still belongs to bound window
        if (voice_bound_hwnd && GetForegroundWindow() == voice_bound_hwnd &&
            (GetAsyncKeyState(VK_ESCAPE) & 0x8000) != 0) {
            CancelActiveVoiceOnUiThread(true);
            return;
        }
        // Hold-to-talk release detection when started via global hotkey (R411: uses session-bound trigger_mode!)
        if (voice_bound_trigger_mode == "hold" &&
            voice_started_via_vk != 0 &&
            voice_listening.load(std::memory_order_acquire) &&
            (GetTickCount64() - voice_hotkey_down_tick) >= 180 &&
            (GetAsyncKeyState(static_cast<int>(voice_started_via_vk)) & 0x8000) == 0) {
            ToggleVoiceCaptureOnUiThread(voice_active_track);
            return;
        }
        char* js = ffi.voice_poll_hud_json();
        if (!js) return;
        JsonValue root;
        bool hit_limit = false;
        if (JsonParser(js).Parse(root) && root.IsObject()) {
            xingyu::ui::VoiceInlineState vw{};
            std::string st = root.Get("state") ? root.Get("state")->AsString("idle") : "idle";
            if (st == "limit_reached") {
                hit_limit = true;
            }
            vw.visible = (st == "listening" || st == "processing" || st == "limit_reached");
            vw.listening = (st == "listening");
            vw.processing = (st == "processing" || st == "limit_reached");
            // V06 + R411: Disable in-place track switching while hold-to-talk key is held!
            vw.both_tracks_enabled = voice_base_enabled && voice_ai_enabled && !(voice_bound_trigger_mode == "hold" && voice_started_via_vk != 0);
            vw.track = voice_active_track;
            if (auto* b = root.Get("lang_badge")) vw.track_badge = Utf8ToWideLocal(b->AsString("语音"));
            // V09: Prefer live in-session variant selection!
            vw.variant_badge = CurrentVoiceVariantBadge();
            // V05 + R211: Truthful local/model-aware vs remote copy while listening!
            vw.status_text = CurrentVoiceListeningSubtitle();
            vw.subtitle_text = vw.status_text;
            vw.hotkey_hint = CurrentVoiceHotkeyHint(voice_active_track);
            if (auto* d = root.Get("duration_ms")) vw.duration_ms = static_cast<uint64_t>(std::max(0.0, d->AsNumber(0.0)));
            if (auto* arr = root.Get("bars")) {
                if (auto* vec = std::get_if<JsonArray>(&arr->data)) {
                    for (size_t i = 0; i < 12 && i < vec->size(); ++i) {
                        int v = static_cast<int>((*vec)[i].AsNumber(0.0));
                        vw.bars[i] = static_cast<uint8_t>(std::clamp(v, 0, 100));
                    }
                }
            }
            if (vw.visible) {
                // R202: If inline card fails to render during active recording, cancel recording immediately!
                if (!PresentVoiceInlineOnUiThread(vw)) {
                    ffi.free_string(js);
                    CancelActiveVoiceOnUiThread(true);
                    return;
                }
            }
        }
        ffi.free_string(js);
        // B09: When 60s hard cap stops mic stream, immediately finish & transcribe instead of leaving voice_listening=true!
        if (hit_limit && voice_listening.load(std::memory_order_acquire)) {
            ToggleVoiceCaptureOnUiThread(voice_active_track);
        }
    }

    static uint64_t PackAiTrigger(int32_t kc, int32_t mod_mask) {
        return (1ULL << 63) |
               ((static_cast<uint64_t>(static_cast<uint32_t>(mod_mask)) & 0x7FFFFFFFULL) << 32) |
               static_cast<uint64_t>(static_cast<uint32_t>(kc));
    }

    void SyncHotkeysFromSettingsJson(const std::string& settings_str, bool* out_ai_enabled = nullptr) {
        JsonValue sroot;
        if (!JsonParser(settings_str).Parse(sroot) || !sroot.IsObject()) return;
        bool ai_enabled = false;
        if (const JsonValue* ai = sroot.Get("ai"); ai && ai->IsObject()) {
            if (auto* en = ai->Get("enabled")) ai_enabled = en->AsBool(false);
        }
        if (out_ai_enabled) *out_ai_enabled = ai_enabled;
        if (const JsonValue* inp = sroot.Get("input"); inp && inp->IsObject()) {
            if (auto* sp = inp->Get("smart_punct_after_number")) {
                smart_punct_after_number.store(sp->AsBool(true), std::memory_order_release);
            }
        }
        if (const JsonValue* hk = sroot.Get("hotkeys"); hk && hk->IsObject()) {
            if (auto* mw = hk->Get("page_mouse_wheel")) {
                page_mouse_wheel.store(mw->AsBool(true), std::memory_order_release);
            }
            auto get_hk_str = [&](const char* key, const char* def_val) -> std::string {
                if (auto* v = hk->Get(key)) return v->AsString(def_val);
                return def_val;
            };
            std::vector<uint32_t> packed_hotkeys;
            packed_hotkeys.reserve(xingyu::ipc::kMaxSharedHotkeys);
            auto push_hk = [&](const std::string& s, uint32_t scope, uint32_t extra) {
                uint32_t entry = 0;
                if (ParseHotkeySpec(s, scope, extra, entry) && packed_hotkeys.size() < xingyu::ipc::kMaxSharedHotkeys) {
                    packed_hotkeys.push_back(entry);
                }
            };
            push_hk(get_hk_str("toggle_tw", "Ctrl+Shift+F"), xingyu::ipc::kHkScopeGlobal, 0u);
            push_hk(get_hk_str("toggle_ja", "Ctrl+Shift+J"), xingyu::ipc::kHkScopeGlobal, 0u);
            push_hk(get_hk_str("accent_picker", "Ctrl+Shift+'"), xingyu::ipc::kHkScopeGlobal, 0u);
            push_hk(get_hk_str("toggle_name_mode", "Ctrl+Shift+R"), xingyu::ipc::kHkScopeGlobal, 0u);
            push_hk(get_hk_str("kaomoji", "Ctrl+Shift+E"), xingyu::ipc::kHkScopeGlobal, 0u);
            push_hk(get_hk_str("toggle_radical", "Shift+U"), xingyu::ipc::kHkScopeIdleChinese, 0u);
            push_hk(get_hk_str("toggle_chaifen", "Ctrl+C"), xingyu::ipc::kHkScopeComposingChinese, 0u);
            uint32_t ai_entry = 0;
            int32_t ai_kc = 0, ai_mask = 0;
            if (ai_enabled && ParseHotkeySpec(get_hk_str("ai_trigger", "Tab"), xingyu::ipc::kHkScopeComposing, xingyu::ipc::kHkFlagAiTrigger, ai_entry, &ai_kc, &ai_mask)) {
                if (packed_hotkeys.size() < xingyu::ipc::kMaxSharedHotkeys) packed_hotkeys.push_back(ai_entry);
                ai_trigger_packed.store(PackAiTrigger(ai_kc, ai_mask), std::memory_order_release);
            } else {
                ai_trigger_packed.store(0ULL, std::memory_order_release);
            }
            shared_state.PublishHotkeys(packed_hotkeys.data(), static_cast<uint32_t>(packed_hotkeys.size()));
        }
    }

    // Must be called under tx_mu (or before IPC starts) so W06 & TSF SharedHotkeyTable stay synchronously aligned with core!
    void SyncHotkeysFromCoreLocked() {
        if (!core || !ffi.get_settings_json) return;
        if (char* sjs = ffi.get_settings_json(core)) {
            std::string settings_str(sjs);
            ffi.free_string(sjs);
            SyncHotkeysFromSettingsJson(settings_str, nullptr);
        }
    }

    static int32_t NormalizeHotkeyKeycode(int32_t kc) {
        if (kc >= 'A' && kc <= 'Z') return kc + 32;
        switch (kc) {
        case '"': return '\''; case ':': return ';'; case '<': return ','; case '>': return '.';
        case '?': return '/'; case '_': return '-'; case '+': return '='; case '{': return '[';
        case '}': return ']'; case '|': return '\\'; case '~': return '`';
        case '!': return '1'; case '@': return '2'; case '#': return '3'; case '$': return '4';
        case '%': return '5'; case '^': return '6'; case '&': return '7'; case '*': return '8';
        case '(': return '9'; case ')': return '0';
        default: return kc;
        }
    }

    static bool ParseHotkeySpec(const std::string& raw, uint32_t scope, uint32_t extra_flags,
                                uint32_t& out_packed, int32_t* out_x11 = nullptr, int32_t* out_mask = nullptr) {
        auto trim = [](std::string s) {
            size_t b = 0, e = s.size();
            while (b < e && std::isspace(static_cast<unsigned char>(s[b]))) ++b;
            while (e > b && std::isspace(static_cast<unsigned char>(s[e - 1]))) --e;
            return s.substr(b, e - b);
        };
        std::string spec = trim(raw);
        if (spec.empty()) return false;
        std::string low_all = ToLowerAscii(spec);
        if (low_all == "none" || low_all == "off" || low_all == "disabled") return false;

        std::vector<std::string> tokens;
        bool trailing_plus = false;
        std::string work = spec;
        if (work == "+") {
            trailing_plus = true;
            work.clear();
        } else if (work.size() >= 2 && work.compare(work.size() - 2, 2, "++") == 0) {
            trailing_plus = true;
            work.resize(work.size() - 2);
        }
        if (!work.empty()) {
            size_t start = 0;
            while (start <= work.size()) {
                size_t pos = work.find('+', start);
                std::string tok = trim(pos == std::string::npos ? work.substr(start) : work.substr(start, pos - start));
                if (tok.empty()) return false;
                tokens.push_back(std::move(tok));
                if (pos == std::string::npos) break;
                start = pos + 1;
            }
        }
        if (trailing_plus) tokens.push_back("+");
        if (tokens.empty()) return false;

        bool ctrl = false, shift = false, alt = false;
        std::string key_tok;
        for (const auto& t : tokens) {
            std::string lt = ToLowerAscii(t);
            if (lt == "ctrl" || lt == "control") { ctrl = true; continue; }
            if (lt == "shift") { shift = true; continue; }
            if (lt == "alt" || lt == "option" || lt == "opt") { alt = true; continue; }
            if (lt == "cmd" || lt == "command" || lt == "meta" || lt == "win" || lt == "super") return false;
            if (!key_tok.empty()) return false;
            key_tok = t;
        }
        if (key_tok.empty()) return false;

        std::string lk = ToLowerAscii(key_tok);
        UINT vk = 0;
        int32_t kc = 0;
        if (lk == "tab") { vk = VK_TAB; kc = 0xFF09; }
        else if (lk == "space") { vk = VK_SPACE; kc = 0x20; }
        else if (lk == "'" || lk == "\"" || lk == "quote" || lk == "apostrophe") { vk = VK_OEM_7; kc = '\''; }
        else if (lk == ";" || lk == ":" || lk == "semicolon") { vk = VK_OEM_1; kc = ';'; }
        else if (lk == "," || lk == "<" || lk == "comma") { vk = VK_OEM_COMMA; kc = ','; }
        else if (lk == "." || lk == ">" || lk == "period") { vk = VK_OEM_PERIOD; kc = '.'; }
        else if (lk == "/" || lk == "?" || lk == "slash") { vk = VK_OEM_2; kc = '/'; }
        else if (lk == "-" || lk == "_" || lk == "minus") { vk = VK_OEM_MINUS; kc = '-'; }
        else if (lk == "=" || lk == "+" || lk == "equal" || lk == "plus") { vk = VK_OEM_PLUS; kc = '='; }
        else if (lk == "[" || lk == "{" || lk == "bracketleft") { vk = VK_OEM_4; kc = '['; }
        else if (lk == "]" || lk == "}" || lk == "bracketright") { vk = VK_OEM_6; kc = ']'; }
        else if (lk == "\\" || lk == "|" || lk == "backslash") { vk = VK_OEM_5; kc = '\\'; }
        else if (lk == "`" || lk == "~" || lk == "backquote" || lk == "grave") { vk = VK_OEM_3; kc = '`'; }
        else if (lk.size() >= 2 && lk.size() <= 3 && lk[0] == 'f') {
            int n = 0;
            for (size_t i = 1; i < lk.size(); ++i) {
                if (lk[i] < '0' || lk[i] > '9') { n = -1; break; }
                n = n * 10 + (lk[i] - '0');
            }
            if (n < 1 || n > 12) return false;
            vk = static_cast<UINT>(VK_F1 + (n - 1));
            kc = 0xFFBE + (n - 1);
        } else if (key_tok.size() == 1) {
            unsigned char ch = static_cast<unsigned char>(key_tok[0]);
            if (std::isalpha(ch)) {
                vk = static_cast<UINT>(std::toupper(ch));
                kc = static_cast<int32_t>(std::tolower(ch));
            } else if (std::isdigit(ch)) {
                vk = static_cast<UINT>(ch);
                kc = static_cast<int32_t>(ch);
            } else {
                return false;
            }
        } else {
            return false;
        }

        if (alt && !ctrl && !shift && (vk == VK_TAB || vk == VK_F4)) return false;
        bool is_fn = (vk >= VK_F1 && vk <= VK_F12);
        bool is_alpha = (vk >= 'A' && vk <= 'Z');
        bool has_ca = (ctrl || alt);
        bool allowed = false;
        if (scope == xingyu::ipc::kHkScopeGlobal) allowed = has_ca || is_fn;
        else if (scope == xingyu::ipc::kHkScopeComposing || scope == xingyu::ipc::kHkScopeComposingChinese) allowed = has_ca || is_fn || vk == VK_TAB;
        else if (scope == xingyu::ipc::kHkScopeIdleChinese) allowed = has_ca || is_fn || (shift && !ctrl && !alt && is_alpha);
        if (!allowed) return false;

        out_packed = (vk & xingyu::ipc::kHkVkMask) |
            (ctrl ? xingyu::ipc::kHkModCtrl : 0u) |
            (shift ? xingyu::ipc::kHkModShift : 0u) |
            (alt ? xingyu::ipc::kHkModAlt : 0u) |
            ((scope << xingyu::ipc::kHkScopeShift) & xingyu::ipc::kHkScopeMask) |
            extra_flags;
        if (out_x11) *out_x11 = kc;
        if (out_mask) *out_mask = (shift ? (1 << 0) : 0) | (ctrl ? (1 << 2) : 0) | (alt ? (1 << 3) : 0);
        return true;
    }

    static std::string ToLowerAscii(std::string s) {
        for (char& c : s) {
            if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
        }
        return s;
    }

    static std::vector<std::string> ParseGameWhitelist(const std::string& json) {
        std::vector<std::string> out;
        JsonValue root;
        if (!JsonParser(json).Parse(root) || !root.IsObject()) return out;
        const JsonValue* ac = root.Get("app_compat");
        if (!ac || !ac->IsObject()) return out;
        const JsonValue* arr = ac->Get("non_inline_apps");
        if (!arr) return out;
        if (const auto* items = std::get_if<JsonArray>(&arr->data)) {
            for (const auto& item : *items) {
                std::string name = ToLowerAscii(item.AsString());
                if (!name.empty()) out.push_back(std::move(name));
            }
        }
        return out;
    }

    static std::string GetPidProcessBasenameLower(DWORD pid) {
        if (pid == 0) return {};
        HANDLE proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if (!proc) return {};
        wchar_t path[1024]{};
        DWORD len = static_cast<DWORD>(std::size(path));
        std::string out;
        if (QueryFullProcessImageNameW(proc, 0, path, &len) && len > 0) {
            std::wstring full(path, len);
            auto pos = full.find_last_of(L"\\/");
            std::wstring base = (pos == std::wstring::npos) ? full : full.substr(pos + 1);
            out = ToLowerAscii(WideToUtf8(base));
        }
        CloseHandle(proc);
        return out;
    }

    static std::string GetWindowProcessBasenameLower(HWND hwnd) {
        DWORD pid = 0;
        GetWindowThreadProcessId(hwnd, &pid);
        return GetPidProcessBasenameLower(pid);
    }

    // SEC02: Verify exact canonical Windows system image path, Terminal Services session, AND
    // TokenStatistics AuthenticationId (matching either our token OR its UAC split TokenLinkedToken
    // so elevated XingYuServer accepts same-logon Medium-IL explorer/ctfmon/TextInputHost while
    // rejecting any foreign logon session).
    static bool IsTrustedWindowsShellHost(DWORD pid) {
        if (pid == 0) return false;
        DWORD my_sid = 0, peer_sid = 0;
        if (!ProcessIdToSessionId(GetCurrentProcessId(), &my_sid) ||
            !ProcessIdToSessionId(pid, &peer_sid) || my_sid != peer_sid) {
            return false;
        }
        HANDLE proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if (!proc) return false;
        HANDLE my_tok = nullptr;
        HANDLE peer_tok = nullptr;
        bool auth_match = false;
        if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &my_tok) &&
            OpenProcessToken(proc, TOKEN_QUERY, &peer_tok)) {
            TOKEN_STATISTICS my_stats{};
            TOKEN_STATISTICS peer_stats{};
            DWORD len1 = 0, len2 = 0;
            if (GetTokenInformation(my_tok, TokenStatistics, &my_stats, sizeof(my_stats), &len1) &&
                GetTokenInformation(peer_tok, TokenStatistics, &peer_stats, sizeof(peer_stats), &len2)) {
                auto same_luid = [](const LUID& a, const LUID& b) {
                    return a.LowPart == b.LowPart && a.HighPart == b.HighPart;
                };
                if (same_luid(my_stats.AuthenticationId, peer_stats.AuthenticationId)) {
                    auth_match = true;
                } else {
                    TOKEN_LINKED_TOKEN linked{};
                    DWORD len_l = 0;
                    if (GetTokenInformation(my_tok, TokenLinkedToken, &linked, sizeof(linked), &len_l) && linked.LinkedToken) {
                        TOKEN_STATISTICS linked_stats{};
                        DWORD len_ls = 0;
                        if (GetTokenInformation(linked.LinkedToken, TokenStatistics, &linked_stats, sizeof(linked_stats), &len_ls)) {
                            auth_match = same_luid(linked_stats.AuthenticationId, peer_stats.AuthenticationId);
                        }
                        CloseHandle(linked.LinkedToken);
                    }
                }
            }
        }
        if (peer_tok) CloseHandle(peer_tok);
        if (my_tok) CloseHandle(my_tok);
        if (!auth_match) {
            CloseHandle(proc);
            return false;
        }

        wchar_t path[1024]{};
        DWORD len = static_cast<DWORD>(std::size(path));
        bool ok = (QueryFullProcessImageNameW(proc, 0, path, &len) != FALSE) && len > 0;
        CloseHandle(proc);
        if (!ok) return false;

        wchar_t win_dir[MAX_PATH]{};
        wchar_t sys_dir[MAX_PATH]{};
        UINT wlen = GetSystemWindowsDirectoryW(win_dir, MAX_PATH);
        UINT slen = GetSystemDirectoryW(sys_dir, MAX_PATH);
        if (wlen == 0 || slen == 0) return false;

        std::wstring img(path, len);
        std::wstring win(win_dir, wlen);
        std::wstring sys(sys_dir, slen);
        const std::wstring trusted[] = {
            win + L"\\explorer.exe",
            sys + L"\\ctfmon.exe",
            win + L"\\SystemApps\\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\\TextInputHost.exe",
            win + L"\\SystemApps\\ShellExperienceHost_cw5n1h2txyewy\\ShellExperienceHost.exe",
        };
        for (const auto& t : trusted) {
            if (_wcsicmp(img.c_str(), t.c_str()) == 0) return true;
        }
        return false;
    }

    static bool IsPidInForegroundTree(DWORD client_pid) {
        if (client_pid == 0) return false;
        HWND fg = GetForegroundWindow();
        DWORD fg_pid = 0;
        if (fg) {
            GetWindowThreadProcessId(fg, &fg_pid);
        }
        wchar_t fg_cls[64]{};
        bool is_app_frame = (fg && GetClassNameW(fg, fg_cls, 64) > 0 && wcscmp(fg_cls, L"ApplicationFrameWindow") == 0);
        GUITHREADINFO gti{ sizeof(gti) };
        bool has_gti = (GetGUIThreadInfo(0, &gti) != FALSE);
        DWORD focus_pid = 0;
        if (has_gti && gti.hwndFocus) {
            GetWindowThreadProcessId(gti.hwndFocus, &focus_pid);
            if (focus_pid == client_pid) {
                return true;
            }
            // W01D: When foreground GUI thread holds an explicit hwndFocus PID, strictly require
            // matching that PID! Only allow UWP ApplicationFrameWindow -> CoreWindow fallback when
            // ApplicationFrameWindow itself owns gti.hwndFocus.
            if (focus_pid != 0 && !(is_app_frame && gti.hwndFocus == fg)) {
                return false;
            }
        }
        if (has_gti && gti.hwndActive && !(has_gti && gti.hwndFocus && focus_pid != 0)) {
            DWORD active_pid = 0;
            if (GetWindowThreadProcessId(gti.hwndActive, &active_pid) && active_pid == client_pid) {
                return true;
            }
        }
        if (!fg) return false;
        if (fg_pid != 0 && fg_pid == client_pid && !(has_gti && gti.hwndFocus && focus_pid != 0 && focus_pid != client_pid)) {
            return true;
        }
        // W01 / W01D: Only fall back to child-window check when hwndFocus was unavailable (or UWP ApplicationFrameWindow
        // itself held hwndFocus), and verify cgti.hwndFocus is strictly inside the child window (NOT root owner)!
        struct ChildMatch { DWORD target_pid; bool is_app_frame; bool found; } ctx{ client_pid, is_app_frame, false };
        EnumChildWindows(fg, [](HWND child, LPARAM lp) -> BOOL {
            auto* m = reinterpret_cast<ChildMatch*>(lp);
            if (!IsWindowVisible(child) || !IsWindowEnabled(child)) return TRUE;
            DWORD cpid = 0;
            DWORD ctid = GetWindowThreadProcessId(child, &cpid);
            if (cpid != m->target_pid || ctid == 0) return TRUE;
            if (m->is_app_frame) {
                wchar_t ccls[64]{};
                if (GetClassNameW(child, ccls, 64) == 0 || wcscmp(ccls, L"Windows.UI.Core.CoreWindow") != 0) {
                    return TRUE;
                }
            }
            GUITHREADINFO cgti{ sizeof(cgti) };
            if (GetGUIThreadInfo(ctid, &cgti) && cgti.hwndFocus != nullptr) {
                if (cgti.hwndFocus == child || IsChild(child, cgti.hwndFocus)) {
                    m->found = true;
                    return FALSE;
                }
            }
            return TRUE;
        }, reinterpret_cast<LPARAM>(&ctx));
        return ctx.found;
    }

    // Detects exclusive fullscreen DX/Vulkan games, borderless fullscreen games/videos, and whitelisted games
    // Note: Do NOT check QUNS_BUSY (fires in normal non-game desktop apps and falsely hides floating bar!)
    bool IsFullscreenOrGameForeground() const {
        QUERY_USER_NOTIFICATION_STATE quns = QUNS_ACCEPTS_NOTIFICATIONS;
        if (SUCCEEDED(SHQueryUserNotificationState(&quns))) {
            if (quns == QUNS_RUNNING_D3D_FULL_SCREEN || quns == QUNS_PRESENTATION_MODE) {
                return true;
            }
        }
        HWND fg = GetForegroundWindow();
        HWND h_host = host_hwnd.load(std::memory_order_acquire);
        if (!fg || fg == h_host || fg == cand_win.hwnd() || fg == float_bar.hwnd() || IsIconic(fg)) {
            return false;
        }
        wchar_t cls[64]{};
        if (GetClassNameW(fg, cls, 64) > 0) {
            if (wcscmp(cls, L"Progman") == 0 ||
                wcscmp(cls, L"WorkerW") == 0 ||
                wcscmp(cls, L"Shell_TrayWnd") == 0 ||
                wcscmp(cls, L"Shell_SecondaryTrayWnd") == 0 ||
                wcscmp(cls, L"NotifyIconOverflowWindow") == 0) {
                return false;
            }
        }

        // Check whitelisted game executables (covers windowed, borderless, and exclusive games)
        std::string proc_lower = GetWindowProcessBasenameLower(fg);
        if (!proc_lower.empty()) {
            std::lock_guard<std::mutex> lk(state_mu);
            for (const auto& g : game_whitelist) {
                if (g == proc_lower) return true;
            }
        }

        // Generic borderless fullscreen detection: covers entire monitor (including taskbar area)
        RECT wrc{};
        HMONITOR mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        MONITORINFO mi{ sizeof(mi) };
        if (mon && GetMonitorInfoW(mon, &mi) && GetWindowRect(fg, &wrc)) {
            bool covers_monitor =
                wrc.left <= mi.rcMonitor.left + 2 &&
                wrc.top <= mi.rcMonitor.top + 2 &&
                wrc.right >= mi.rcMonitor.right - 2 &&
                wrc.bottom >= mi.rcMonitor.bottom - 2;
            if (covers_monitor) {
                LONG_PTR style = GetWindowLongPtrW(fg, GWL_STYLE);
                bool has_caption = (style & WS_CAPTION) == WS_CAPTION;
                // Borderless games use WS_POPUP (no caption) or non-zoomed full-monitor rect;
                // normal maximized desktop apps with titlebars stay inside rcWork (or are zoomed with caption).
                if (!has_caption || !IsZoomed(fg)) {
                    return true;
                }
            }
        }
        return false;
    }

    bool ShouldSuppressFloatingBar(xingyu::ipc::UiPolicy pol, bool is_demo, bool ime_active, bool force_recheck = false) {
        if (is_demo) return false;
        if (!ime_active) return true;
        if (pol == xingyu::ipc::UiPolicy::HostDraw) return true;
        HWND fg = GetForegroundWindow();
        if (force_recheck || !cached_fullscreen_valid || fg != last_suppress_fg_hwnd) {
            last_suppress_fg_hwnd = fg;
            cached_fullscreen_fg = IsFullscreenOrGameForeground();
            cached_fullscreen_valid = true;
        }
        return cached_fullscreen_fg;
    }

    void RefreshFloatingBarSuppressionOnUiThread(bool force_recheck) {
        if (!float_bar_ready) return;
        xingyu::ipc::UiPolicy pol = xingyu::ipc::UiPolicy::Unknown;
        bool is_demo = false;
        bool ime_active = false;
        {
            std::lock_guard<std::mutex> lk(state_mu);
            pol = active_ui_policy;
            is_demo = demo_mode;
            ime_active = ime_active_for_bar;
        }
        float_bar.SetSuppressed(ShouldSuppressFloatingBar(pol, is_demo, ime_active, force_recheck));
    }

    // WIN01: Thread-safe non_inline_apps matcher (respects tx_mu -> state_mu lock hierarchy; caches per PID!)
    bool IsPidInNonInlineApps(DWORD pid) {
        if (pid == 0) return false;
        {
            std::lock_guard<std::mutex> lk(state_mu);
            if (game_whitelist.empty()) return false;
            if (cached_non_inline_pid == pid) return cached_non_inline_result;
        }
        std::string proc_lower = GetPidProcessBasenameLower(pid);
        std::lock_guard<std::mutex> lk(state_mu);
        bool matched = false;
        if (!proc_lower.empty()) {
            for (const auto& g : game_whitelist) {
                if (g == proc_lower) {
                    matched = true;
                    break;
                }
            }
        }
        cached_non_inline_pid = pid;
        cached_non_inline_result = matched;
        return matched;
    }

    uint32_t ComputeStateFlags(
        const JsonValue* snap, bool shift_switch, const std::string& cn_en_switch = {}, bool no_inline_preedit = false) const {
        uint32_t flags = xingyu::ipc::kRespFlagCapKeyWithCaret;
        if (no_inline_preedit) {
            flags |= xingyu::ipc::kRespFlagNoInlinePreedit;
        }
        if (smart_punct_after_number.load(std::memory_order_acquire)) {
            flags |= xingyu::ipc::kRespFlagSmartPunctNum;
        }
        // TSF02: Read live `rime_active` atomically from the FFI snapshot (reflecting parked/redeploy/fallback
        // transitions immediately!) and sync `rime_active` cache for any subsequent snap==nullptr responses.
        bool is_rime = rime_active.load(std::memory_order_acquire);
        if (snap && snap->IsObject()) {
            if (auto* ra = snap->Get("rime_active")) {
                is_rime = ra->AsBool(is_rime);
                rime_active.store(is_rime, std::memory_order_release);
            }
        }
        if (!is_rime) {
            flags |= xingyu::ipc::kRespFlagMixedUpperStart;
        }
        if (!cn_en_switch.empty()) {
            if (cn_en_switch == "shift") {
                flags |= xingyu::ipc::kRespFlagShiftSwitch | xingyu::ipc::kRespFlagShiftLeft | xingyu::ipc::kRespFlagShiftRight;
            } else if (cn_en_switch == "lshift") {
                flags |= xingyu::ipc::kRespFlagShiftSwitch | xingyu::ipc::kRespFlagShiftLeft;
            } else if (cn_en_switch == "rshift") {
                flags |= xingyu::ipc::kRespFlagShiftSwitch | xingyu::ipc::kRespFlagShiftRight;
            } else if (cn_en_switch == "ctrl") {
                flags |= xingyu::ipc::kRespFlagCtrlSwitch;
            }
        } else if (shift_switch) {
            flags |= xingyu::ipc::kRespFlagShiftSwitch | xingyu::ipc::kRespFlagShiftLeft | xingyu::ipc::kRespFlagShiftRight;
        }
        if (!snap || !snap->IsObject()) return flags;
        if (auto* v = snap->Get("is_ascii_mode"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagAsciiMode;
        if (auto* v = snap->Get("ai_loading"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagAiLoading;
        if (auto* v = snap->Get("is_traditional"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagModeTw;
        if (auto* v = snap->Get("is_ja_mode"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagModeJa;
        if (auto* v = snap->Get("is_ascii_punct"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagAsciiPunct;
        if (auto* v = snap->Get("is_full_shape"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagFullShape;
        if (auto* v = snap->Get("mode_badge"); v && v->AsString("") == "\xE6\x8B\x86") flags |= xingyu::ipc::kRespFlagRadicalMode;
        return flags;
    }

    static xingyu::ui::FloatingBarStatus ParseBarStatus(const JsonValue* snap) {
        xingyu::ui::FloatingBarStatus st{};
        if (!snap || !snap->IsObject()) return st;
        if (auto* v = snap->Get("is_ascii_mode")) st.is_ascii = v->AsBool(false);
        if (auto* v = snap->Get("is_traditional")) st.is_traditional = v->AsBool(false);
        if (auto* v = snap->Get("is_ja_mode")) st.is_ja = v->AsBool(false);
        if (auto* v = snap->Get("is_ascii_punct")) st.is_ascii_punct = v->AsBool(false);
        if (auto* v = snap->Get("is_full_shape")) st.is_full_shape = v->AsBool(false);
        if (auto* v = snap->Get("ai_loading")) st.ai_loading = v->AsBool(false);
        return st;
    }

    static xingyu::ui::FloatingBarConfig ParseFloatingBarConfig(const std::string& json) {
        xingyu::ui::FloatingBarConfig cfg{};
        JsonValue root;
        if (!JsonParser(json).Parse(root) || !root.IsObject()) return cfg;
        const JsonValue* ap = root.Get("appearance");
        if (!ap || !ap->IsObject()) return cfg;
        const JsonValue* fb = ap->Get("floating_bar");
        if (!fb || !fb->IsObject()) return cfg;
        if (auto* v = fb->Get("show_floating_bar")) cfg.show_floating_bar = v->AsBool(false);
        if (auto* v = fb->Get("auto_hide_edge")) cfg.auto_hide_edge = v->AsBool(false);
        if (auto* v = fb->Get("show_cn_en_btn")) cfg.show_cn_en_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_trad_ja_btn")) cfg.show_trad_ja_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_punct_btn")) cfg.show_punct_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_shape_btn")) cfg.show_shape_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_ai_badge_btn")) cfg.show_ai_badge_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_symbol_btn")) cfg.show_symbol_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_settings_btn")) cfg.show_settings_btn = v->AsBool(true);
        return cfg;
    }

    // Must be called strictly on the UI thread!
    void ApplyRenderSettingsOnUiThread() {
        if (!core || (!ffi.get_resolved_skin_for_mode_json && !ffi.get_resolved_skin_json)) return;
        xingyu::ui::RenderSettings rs;
        bool has_rs = false;
        char* js = ffi.get_resolved_skin_for_mode_json
            ? ffi.get_resolved_skin_for_mode_json(core, IsWindowsAppsDarkTheme() ? 1 : 0)
            : ffi.get_resolved_skin_json(core);
        if (js) {
            rs = ParseResolvedSkin(std::string(js));
            ffi.free_string(js);
            has_rs = true;
        }
        if (ffi.get_settings_json) {
            std::string settings_str;
            {
                // R2-05: Serialize settings read + hotkey/W06 publish under tx_mu with IPC ReloadSettings
                // so a stale UI-thread read can never regress ai_trigger_packed or SharedHotkeyTable.
                std::lock_guard<std::mutex> tx(tx_mu);
                if (char* sjs = ffi.get_settings_json(core)) {
                    settings_str.assign(sjs);
                    ffi.free_string(sjs);
                    SyncHotkeysFromSettingsJson(settings_str, &rs.ai_enabled);
                }
            }
            if (!settings_str.empty()) {
                auto fb_cfg = ParseFloatingBarConfig(settings_str);
                auto next_wl = ParseGameWhitelist(settings_str);
                {
                    std::lock_guard<std::mutex> lk(state_mu);
                    game_whitelist = std::move(next_wl);
                    cached_non_inline_pid = 0;
                    cached_non_inline_result = false;
                }
                cached_fullscreen_valid = false;
                floating_bar_enabled_cfg = fb_cfg.show_floating_bar;
                if (float_bar_ready) {
                    // BAR01: Compute active-IME suppression BEFORE ApplyStyle so enabled floating bar never flashes at startup!
                    RefreshFloatingBarSuppressionOnUiThread(true);
                    float_bar.ApplyStyle(fb_cfg, rs.theme, rs.panel_opacity);
                }
                SyncVoiceSettingsOnUiThread(settings_str);
            }
        }
        if (has_rs) {
            rs.voice_base_enabled = voice_base_enabled;
            rs.voice_ai_enabled = voice_ai_enabled;
            rs.voice_default_track = voice_preferred_track;
            last_render_settings = rs;
            has_last_render_settings = true;
            cand_win.SetSettings(rs);
        }
    }

    void ScheduleUiRenderRetryLockedOnUiThread() {
        last_rendered_rev = 0;
        last_rendered_visible = false;
        HWND h = host_hwnd.load(std::memory_order_acquire);
        if (!h || ui_render_retry_armed || ui_render_retry_count >= 3) return;
        ++ui_render_retry_count;
        ui_render_retry_armed = (SetTimer(h, kUiRetryTimerId, 120, nullptr) != 0);
    }

    void ClearUiRenderRetryOnUiThread() {
        ui_render_retry_count = 0;
        HWND h = host_hwnd.load(std::memory_order_acquire);
        if (ui_render_retry_armed && h) {
            KillTimer(h, kUiRetryTimerId);
        }
        ui_render_retry_armed = false;
    }

    void ShutdownCoreSafely() {
        shutting_down.store(true, std::memory_order_release);
        voice_session_gen.fetch_add(1, std::memory_order_acq_rel);
        // A04 + N20: Drain persistent voice worker and pipe workers BEFORE closing core!
        StopVoiceCmdWorker();
        {
            std::lock_guard<std::mutex> lk(voice_done_mu);
            voice_start_results.clear();
            voice_done_results.clear();
        }
        pipe.Stop();
        while (active_voice_ffi_calls.load(std::memory_order_acquire) > 0) {
            Sleep(10);
        }
        XingYuHandle* to_close = nullptr;
        {
            std::lock_guard<std::mutex> tx(tx_mu);
            to_close = core;
            core = nullptr;
            if (to_close && ffi.set_wake_callback) {
                ffi.set_wake_callback(to_close, nullptr, nullptr);
            }
        }
        if (to_close && ffi.voice_cancel_capture_for_handle) {
            ffi.voice_cancel_capture_for_handle(to_close, 0);
        }
        {
            std::lock_guard<std::mutex> rlk(voice_relay_mu);
            if (to_close && voice_lan_relay_running && ffi.voice_stop_lan_relay_json) {
                if (char* js = ffi.voice_stop_lan_relay_json(to_close)) ffi.free_string(js);
                voice_lan_relay_running = false;
            }
        }
        if (to_close && ffi.close) {
            ffi.close(to_close);
        }
    }

    void RefreshFromCoreOnUiThread() {
        if (!core || !ffi.get_snapshot_json) return;
        xingyu::ui::RenderState snap;
        xingyu::ui::FloatingBarStatus bar;
        xingyu::ipc::UiPolicy pol = xingyu::ipc::UiPolicy::Unknown;
        bool is_demo = false;
        bool ime_active = false;
        bool applied = false;
        {
            std::lock_guard<std::mutex> tx(tx_mu);
            if (char* js = ffi.get_snapshot_json(core)) {
                JsonValue root;
                if (JsonParser(js).Parse(root) && root.IsObject()) {
                    const JsonValue* snap_val = root.Get("snapshot");
                    if (!snap_val || !snap_val->IsObject()) snap_val = &root;
                    uint32_t rev = root.Get("revision") ? static_cast<uint32_t>(root.Get("revision")->AsNumber(0)) : 0;
                    bool shift_sw = root.Get("shift_switch") ? root.Get("shift_switch")->AsBool(true) : true;
                    std::string cn_en = root.Get("cn_en_switch") ? root.Get("cn_en_switch")->AsString() : std::string();
                    snap = ParseSnapshotObj(snap_val);
                    snap.revision = rev;
                    bar = ParseBarStatus(snap_val);
                    uint32_t flags = ComputeStateFlags(snap_val, shift_sw, cn_en, IsPidInNonInlineApps(active_owner_pid));
                    // IPC07: Monotonic revision guard prevents out-of-order overwrites
                    if (rev == 0 || rev >= last_published_rev) {
                        if (rev > 0) {
                            last_published_rev = rev;
                            last_published_rev_atomic.store(rev, std::memory_order_release);
                        }
                        shared_state.Publish(flags, snap.is_composing, rev, active_owner_session_id, active_owner_pid);
                        std::lock_guard<std::mutex> lk(state_mu);
                        is_demo = demo_mode;
                        pending_bar_status = bar;
                        pol = active_ui_policy;
                        ime_active = ime_active_for_bar;
                        // BAR01: While interactive Demo mode is active, keep the demo candidate snapshot
                        // visible (never overwrite with idle core snapshot while leaving demo_mode=true!).
                        if (!is_demo) {
                            pending_state = snap;
                            pending_state_rev = rev;
                        }
                        applied = true;
                    }
                }
                ffi.free_string(js);
            }
        }
        if (!applied) return;
        if (is_demo) {
            if (float_bar_ready) {
                float_bar.SetSuppressed(ShouldSuppressFloatingBar(pol, true, ime_active));
                float_bar.UpdateStatus(bar);
            }
            return;
        }
        // W14: Render candidate window FIRST (lowest latency to screen), then update floating bar
        if (!is_demo && (pol == xingyu::ipc::UiPolicy::HostDraw ||
            (pol == xingyu::ipc::UiPolicy::Unknown && snap.is_composing))) {
            cand_win.Hide();
            last_rendered_visible = false;
            last_rendered_rev = snap.revision;
            last_rendered_pol = pol;
            ClearUiRenderRetryOnUiThread();
        } else {
            bool want_vis = snap.is_composing && (!snap.candidates.empty() || !snap.preedit.empty());
            cand_win.UpdateState(snap);
            bool actual_vis = cand_win.IsVisible();
            if (actual_vis == want_vis) {
                last_rendered_visible = actual_vis;
                last_rendered_rev = snap.revision;
                last_rendered_pol = pol;
                ClearUiRenderRetryOnUiThread();
            } else if (want_vis) {
                ScheduleUiRenderRetryLockedOnUiThread();
            } else {
                last_rendered_rev = 0;
                last_rendered_visible = false;
            }
        }
        if (float_bar_ready) {
            float_bar.SetSuppressed(ShouldSuppressFloatingBar(pol, is_demo, ime_active));
            float_bar.UpdateStatus(bar);
        }
    }

    static void EnableCurrentProcessPrivilege(const wchar_t* priv_name) {
        HANDLE tok = nullptr;
        if (!OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &tok)) return;
        LUID luid{};
        if (LookupPrivilegeValueW(nullptr, priv_name, &luid)) {
            TOKEN_PRIVILEGES tp{};
            tp.PrivilegeCount = 1;
            tp.Privileges[0].Luid = luid;
            tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
            AdjustTokenPrivileges(tok, FALSE, &tp, sizeof(tp), nullptr, nullptr);
        }
        CloseHandle(tok);
    }

    static bool IsProcessTokenUnelevated(DWORD pid) {
        if (pid == 0) return false;
        HANDLE hp = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if (!hp) return false;
        HANDLE ht = nullptr;
        bool unelevated = false;
        if (OpenProcessToken(hp, TOKEN_QUERY, &ht) && ht) {
            TOKEN_ELEVATION te{};
            DWORD len = 0;
            if (GetTokenInformation(ht, TokenElevation, &te, sizeof(te), &len) && te.TokenIsElevated == 0) {
                unelevated = true;
            }
            CloseHandle(ht);
        }
        CloseHandle(hp);
        return unelevated;
    }

    // Launch xingyu-studio.exe strictly at normal Medium-IL even when XingYuServer.exe runs elevated via Task Scheduler.
    // Order: direct ShellExecuteW when confirmed unelevated -> CreateProcessWithTokenW (with SE_IMPERSONATE_NAME +
    // WinSta0\Default + user environment block) -> desktop Explorer COM IShellDispatch2::ShellExecute fallback.
    // R07 fail-closed: never falls through to direct ShellExecuteW unless TokenElevation confirms NOT elevated,
    // and enforces unelevated shell token verification on BOTH Method A and Method B unless TokenElevationTypeDefault is confirmed!
    static bool LaunchExecutableDeElevated(const std::wstring& exe_path, const std::wstring& args = L"") {
        std::wstring work_dir = std::filesystem::path(exe_path).parent_path().wstring();
        const wchar_t* work_dir_ptr = work_dir.empty() ? nullptr : work_dir.c_str();
        const wchar_t* args_ptr = args.empty() ? nullptr : args.c_str();

        HANDLE cur_tok = nullptr;
        bool confirmed_not_elevated = false;
        bool confirmed_non_split_default = false;
        if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &cur_tok)) {
            TOKEN_ELEVATION elev{};
            DWORD elen = 0;
            if (GetTokenInformation(cur_tok, TokenElevation, &elev, sizeof(elev), &elen) &&
                elev.TokenIsElevated == 0) {
                confirmed_not_elevated = true;
            }
            TOKEN_ELEVATION_TYPE etype = TokenElevationTypeFull;
            DWORD tlen = 0;
            if (GetTokenInformation(cur_tok, TokenElevationType, &etype, sizeof(etype), &tlen) &&
                etype == TokenElevationTypeDefault) {
                confirmed_non_split_default = true;
            }
            CloseHandle(cur_tok);
        }
        if (confirmed_not_elevated) {
            AllowSetForegroundWindow(ASFW_ANY);
            HINSTANCE res = ShellExecuteW(nullptr, L"open", exe_path.c_str(), args_ptr, work_dir_ptr, SW_SHOWNORMAL);
            return reinterpret_cast<INT_PTR>(res) > 32;
        }
        const bool require_unelevated_shell = !confirmed_non_split_default;

        // Method A (Primary for elevated server): Duplicate desktop shell's Medium-IL token via CreateProcessWithTokenW
        EnableCurrentProcessPrivilege(SE_IMPERSONATE_NAME);
        if (HWND shell_w = GetShellWindow()) {
            DWORD shell_pid = 0;
            GetWindowThreadProcessId(shell_w, &shell_pid);
            if (shell_pid != 0) {
                if (HANDLE hproc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, shell_pid)) {
                    HANDLE htok = nullptr;
                    bool tok_ok = OpenProcessToken(hproc, TOKEN_DUPLICATE | TOKEN_QUERY, &htok) ||
                                  OpenProcessToken(hproc, TOKEN_DUPLICATE, &htok);
                    if (tok_ok && htok) {
                        HANDLE hprim = nullptr;
                        if (DuplicateTokenEx(
                                htok,
                                TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_DUPLICATE | TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_SESSIONID,
                                nullptr, SecurityImpersonation, TokenPrimary, &hprim)) {
                            // R07 fail-closed: unless confirmed TokenElevationTypeDefault, require shell token TokenIsElevated==0
                            if (require_unelevated_shell) {
                                TOKEN_ELEVATION shell_elev{};
                                DWORD selen = 0;
                                bool shell_unelevated =
                                    GetTokenInformation(hprim, TokenElevation, &shell_elev, sizeof(shell_elev), &selen) &&
                                    shell_elev.TokenIsElevated == 0;
                                if (!shell_unelevated) {
                                    CloseHandle(hprim);
                                    CloseHandle(htok);
                                    CloseHandle(hproc);
                                    return false;
                                }
                            }
                            LPVOID env_block = nullptr;
                            DWORD create_flags = 0;
                            if (CreateEnvironmentBlock(&env_block, hprim, FALSE)) {
                                create_flags |= CREATE_UNICODE_ENVIRONMENT;
                            }
                            wchar_t desktop[] = L"WinSta0\\Default";
                            STARTUPINFOW si{ sizeof(si) };
                            si.lpDesktop = desktop;
                            si.dwFlags = STARTF_USESHOWWINDOW;
                            si.wShowWindow = SW_SHOWNORMAL;
                            PROCESS_INFORMATION pi{};
                            std::wstring cmdline = L"\"" + exe_path + L"\"";
                            if (!args.empty()) {
                                cmdline += L" ";
                                cmdline += args;
                            }
                            BOOL ok = CreateProcessWithTokenW(
                                hprim, 0, exe_path.c_str(), cmdline.data(),
                                create_flags, env_block, work_dir_ptr, &si, &pi);
                            if (env_block) DestroyEnvironmentBlock(env_block);
                            CloseHandle(hprim);
                            CloseHandle(htok);
                            CloseHandle(hproc);
                            if (ok) {
                                AllowSetForegroundWindow(pi.dwProcessId);
                                CloseHandle(pi.hThread);
                                CloseHandle(pi.hProcess);
                                return true;
                            }
                            goto try_shell_com_fallback;
                        }
                        CloseHandle(htok);
                    }
                    CloseHandle(hproc);
                }
            }
        }
    try_shell_com_fallback:
        // Method B (Fallback if seclogon is disabled): Desktop Explorer COM IShellDispatch2::ShellExecute
        {
            IShellWindows* psw = nullptr;
            if (SUCCEEDED(CoCreateInstance(CLSID_ShellWindows, nullptr, CLSCTX_LOCAL_SERVER, IID_PPV_ARGS(&psw))) && psw) {
                VARIANT vEmpty{};
                VariantInit(&vEmpty);
                long lhwnd = 0;
                IDispatch* pdisp = nullptr;
                HRESULT hr = psw->FindWindowSW(&vEmpty, &vEmpty, SWC_DESKTOP, &lhwnd, SWFO_NEEDDISPATCH, &pdisp);
                if (FAILED(hr) || !pdisp) {
                    if (pdisp) {
                        pdisp->Release();
                        pdisp = nullptr;
                    }
                    lhwnd = 0;
                    VARIANT vLoc{};
                    vLoc.vt = VT_I4;
                    vLoc.lVal = CSIDL_DESKTOP;
                    hr = psw->FindWindowSW(&vLoc, &vEmpty, SWC_DESKTOP, &lhwnd, SWFO_NEEDDISPATCH, &pdisp);
                }
                bool com_ok = false;
                bool com_shell_allowed = !require_unelevated_shell;
                if (SUCCEEDED(hr) && pdisp && require_unelevated_shell && lhwnd != 0) {
                    DWORD com_pid = 0;
                    HWND com_hwnd = reinterpret_cast<HWND>(static_cast<LONG_PTR>(lhwnd));
                    if (com_hwnd && GetWindowThreadProcessId(com_hwnd, &com_pid) != 0 && com_pid != 0) {
                        com_shell_allowed = IsProcessTokenUnelevated(com_pid);
                    }
                }
                if (SUCCEEDED(hr) && pdisp && com_shell_allowed) {
                    IServiceProvider* psp = nullptr;
                    if (SUCCEEDED(pdisp->QueryInterface(IID_PPV_ARGS(&psp))) && psp) {
                        IShellBrowser* psb = nullptr;
                        if (SUCCEEDED(psp->QueryService(SID_STopLevelBrowser, IID_PPV_ARGS(&psb))) && psb) {
                            IShellView* psv = nullptr;
                            if (SUCCEEDED(psb->QueryActiveShellView(&psv)) && psv) {
                                IDispatch* pdispBg = nullptr;
                                if (SUCCEEDED(psv->GetItemObject(SVGIO_BACKGROUND, IID_PPV_ARGS(&pdispBg))) && pdispBg) {
                                    IShellFolderViewDual* psfv = nullptr;
                                    if (SUCCEEDED(pdispBg->QueryInterface(IID_PPV_ARGS(&psfv))) && psfv) {
                                        IDispatch* pdispApp = nullptr;
                                        if (SUCCEEDED(psfv->get_Application(&pdispApp)) && pdispApp) {
                                            IShellDispatch2* psd = nullptr;
                                            if (SUCCEEDED(pdispApp->QueryInterface(IID_PPV_ARGS(&psd))) && psd) {
                                                AllowSetForegroundWindow(ASFW_ANY);
                                                BSTR bFile = SysAllocString(exe_path.c_str());
                                                VARIANT vArgs{}, vDir{}, vVerb{}, vShow{};
                                                VariantInit(&vArgs);
                                                if (!args.empty()) {
                                                    vArgs.vt = VT_BSTR;
                                                    vArgs.bstrVal = SysAllocString(args.c_str());
                                                }
                                                VariantInit(&vDir);
                                                if (!work_dir.empty()) {
                                                    vDir.vt = VT_BSTR;
                                                    vDir.bstrVal = SysAllocString(work_dir.c_str());
                                                }
                                                vVerb.vt = VT_BSTR;
                                                vVerb.bstrVal = SysAllocString(L"open");
                                                vShow.vt = VT_I4;
                                                vShow.lVal = SW_SHOWNORMAL;
                                                HRESULT hr_exec = psd->ShellExecute(bFile, vArgs, vDir, vVerb, vShow);
                                                if (bFile) SysFreeString(bFile);
                                                VariantClear(&vArgs);
                                                VariantClear(&vDir);
                                                VariantClear(&vVerb);
                                                psd->Release();
                                                com_ok = SUCCEEDED(hr_exec);
                                            }
                                            pdispApp->Release();
                                        }
                                        psfv->Release();
                                    }
                                    pdispBg->Release();
                                }
                                psv->Release();
                            }
                            psb->Release();
                        }
                        psp->Release();
                    }
                }
                if (pdisp) pdisp->Release();
                psw->Release();
                return com_ok;
            }
        }
        return false;
    }

    void OpenStudioSettings() {
        open_settings_pending.store(false);
        // Bring existing Studio window to front instead of spawning duplicates
        if (HWND existing = FindWindowW(nullptr, L"星语输入法 · XingYu Studio")) {
            if (IsIconic(existing)) ShowWindow(existing, SW_RESTORE);
            else ShowWindow(existing, SW_SHOW);
            AllowSetForegroundWindow(ASFW_ANY);
            SetForegroundWindow(existing);
            BringWindowToTop(existing);
            return;
        }
        // SEC02: Coalesce & rate-limit cold launches so burst clicks/IPC cannot spawn duplicate Studio instances
        ULONGLONG now = GetTickCount64();
        if (last_studio_launch_tick != 0 && (now - last_studio_launch_tick) < 1500) {
            return;
        }
        std::wstring studio = ResolveBundledFile(exe_dir, {
            L"xingyu-studio.exe",
            L"apps\\xingyu-studio\\src-tauri\\target\\release\\xingyu-studio.exe",
            L"apps\\xingyu-studio\\src-tauri\\target\\debug\\xingyu-studio.exe",
        });
        if (!studio.empty()) {
            if (LaunchExecutableDeElevated(studio)) {
                last_studio_launch_tick = now;
            }
        }
    }

    HWND EnsureTrayMenuOwnerHwnd() {
        if (tray_menu_hwnd && IsWindow(tray_menu_hwnd)) return tray_menu_hwnd;
        // F08: Dedicated non-WS_EX_NOACTIVATE hidden tool window so SetForegroundWindow succeeds
        // and TrackPopupMenuEx always dismisses reliably on outside clicks!
        tray_menu_hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW, L"STATIC", L"", WS_POPUP,
            -32000, -32000, 1, 1, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
        return tray_menu_hwnd;
    }

    void ShowTrayContextMenuOnUiThread(POINT pt) {
        tray_menu_pending.store(false);
        if (in_tray_menu) {
            EndMenu();
            return;
        }
        HWND h = EnsureTrayMenuOwnerHwnd();
        if (!h) h = host_hwnd.load(std::memory_order_acquire);
        if (!h) return;
        if (pt.x == 0 && pt.y == 0) {
            GetCursorPos(&pt);
        }
        xingyu::ui::FloatingBarStatus bar{};
        std::wstring mode_badge;
        {
            std::lock_guard<std::mutex> lk(state_mu);
            bar = pending_bar_status;
            mode_badge = pending_state.mode_badge;
        }
        HMENU menu = CreatePopupMenu();
        if (!menu) return;
        AppendMenuW(menu, MF_STRING | (!bar.is_ascii ? MF_CHECKED : 0), 101,
            bar.is_ascii ? L"切换为中文输入 (Shift)" : L"中文输入 (Shift 切英文)");
        AppendMenuW(menu, MF_STRING | (!bar.is_ascii_punct ? MF_CHECKED : 0), 102, L"中文标点");
        AppendMenuW(menu, MF_STRING | (bar.is_full_shape ? MF_CHECKED : 0), 103, L"全角字符");
        AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
        AppendMenuW(menu, MF_STRING | (bar.is_traditional ? MF_CHECKED : 0), 104, L"台湾繁体 (Ctrl+Shift+F)");
        AppendMenuW(menu, MF_STRING | (bar.is_ja ? MF_CHECKED : 0), 105, L"完整日语 (Ctrl+Shift+J)");
        AppendMenuW(menu, MF_STRING | (mode_badge == L"名" ? MF_CHECKED : 0), 106, L"人名模式 (Ctrl+Shift+R)");
        AppendMenuW(menu, MF_STRING | (mode_badge == L"拆" ? MF_CHECKED : 0), 107, L"拆字与五笔画反查 (Shift+U)");
        AppendMenuW(menu, MF_STRING, 108, L"变音欧洲字母 (Ctrl+Shift+')");
        AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
        AppendMenuW(menu, MF_STRING, 100, L"打开星语设置…");

        HWND prev_fg = GetForegroundWindow();
        in_tray_menu = true;
        AllowSetForegroundWindow(ASFW_ANY);
        SetForegroundWindow(h);
        UINT cmd = TrackPopupMenuEx(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x, pt.y, h, nullptr);
        PostMessageW(h, WM_NULL, 0, 0);
        DestroyMenu(menu);
        in_tray_menu = false;

        // X06: Check cancellation BEFORE restoring foreground so clicking another window isn't overridden!
        if (cmd == 0) return;
        if (cmd != 100 && prev_fg && IsWindow(prev_fg) && prev_fg != h && prev_fg != host_hwnd.load(std::memory_order_acquire)) {
            AllowSetForegroundWindow(ASFW_ANY);
            SetForegroundWindow(prev_fg);
        }
        shared_state.BumpUiInteract();
        if (cmd == 100) {
            OpenStudioSettings();
            return;
        }
        unsigned int mode_cmd = 0;
        switch (cmd) {
        case 101: mode_cmd = 0; break;
        case 102: mode_cmd = 3; break;
        case 103: mode_cmd = 5; break;
        case 104: mode_cmd = 1; break;
        case 105: mode_cmd = 2; break;
        case 106: mode_cmd = 6; break;
        case 107: mode_cmd = 7; break;
        case 108: mode_cmd = 4; break;
        default: return;
        }
        if (core && ffi.toggle_mode) {
            {
                std::lock_guard<std::mutex> tx(tx_mu);
                if (shutting_down.load(std::memory_order_acquire)) return;
                if (mode_cmd == 4 || mode_cmd == 6 || mode_cmd == 7) {
                    std::lock_guard<std::mutex> lk(state_mu);
                    if (active_ui_policy == xingyu::ipc::UiPolicy::Unknown) {
                        active_ui_policy = xingyu::ipc::UiPolicy::ServerDraw;
                    }
                }
                if (char* js = ffi.toggle_mode(core, mode_cmd)) {
                    ffi.free_string(js);
                }
            }
            RefreshFromCoreOnUiThread();
        }
    }

    void ShowInteractiveDemo() {
        xingyu::ui::RenderState st;
        st.schema_id = "wanxiang_pro";
        st.raw_input = "woshi";
        st.preedit = L"wo'shi";
        st.mode_badge = L"中";
        st.is_composing = true;
        st.highlighted_index = 0;
        st.candidates = {
            { L"我是", L"", "我是", false, false },
            { L"卧室", L"", "卧室", false, false },
            { L"我市", L"", "我市", false, false },
            { L"卧式", L"", "卧式", false, false },
            { L"我事", L"", "我事", false, false },
            { L"星语✨", L"", "星语✨", false, false },
        };
        xingyu::ipc::UiPolicy pol = xingyu::ipc::UiPolicy::Unknown;
        bool ime_active = false;
        xingyu::ui::FloatingBarStatus bar;
        {
            std::lock_guard<std::mutex> lk(state_mu);
            demo_mode = true;
            pending_state = st;
            pol = active_ui_policy;
            ime_active = ime_active_for_bar;
            bar = pending_bar_status;
        }
        cand_win.MoveNearCaret({ 360, 320, 362, 344 });
        cand_win.UpdateState(st);
        // BAR01-A: Immediately recompute floating bar suppression when entering Demo mode!
        if (float_bar_ready) {
            float_bar.SetSuppressed(ShouldSuppressFloatingBar(pol, true, ime_active));
            float_bar.UpdateStatus(bar);
        }
    }
};

VOID CALLBACK OnForegroundOrMoveWinEvent(
    HWINEVENTHOOK, DWORD event, HWND hwnd, LONG idObject, LONG idChild, DWORD, DWORD);

LRESULT CALLBACK HostWndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* app = reinterpret_cast<AppContext*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(cs->lpCreateParams));
        return TRUE;
    }
    if (!app) return DefWindowProcW(hwnd, msg, wp, lp);

    switch (msg) {
    case WM_XINGYU_UPDATE_UI: {
        // PERF-02: Clear coalescing flag BEFORE reading pending_state so concurrent writers never lose a repaint!
        app->ui_update_pending.store(false, std::memory_order_release);
        xingyu::ui::RenderState st;
        xingyu::ui::FloatingBarStatus bar;
        xingyu::ipc::UiPolicy pol = xingyu::ipc::UiPolicy::Unknown;
        RECT rc{};
        bool move = false;
        bool is_demo = false;
        bool ime_active = false;
        {
            std::lock_guard<std::mutex> lk(app->state_mu);
            st = app->pending_state;
            bar = app->pending_bar_status;
            pol = app->active_ui_policy;
            rc = app->pending_rect;
            move = app->has_pending_rect;
            is_demo = app->demo_mode;
            ime_active = app->ime_active_for_bar;
            // W14: Only consume has_pending_rect when we are actually going to show/position the candidate window!
            bool will_hide = !is_demo && (pol == xingyu::ipc::UiPolicy::HostDraw ||
                (pol == xingyu::ipc::UiPolicy::Unknown && st.is_composing));
            if (!will_hide && move) {
                app->has_pending_rect = false;
            }
        }
        if (ime_active) {
            KillTimer(hwnd, kBarInactiveTimerId);
        }
        // P0-02 / W14: Render candidate window FIRST (lowest latency to pixels), then diff-update floating bar!
        if (!is_demo && (pol == xingyu::ipc::UiPolicy::HostDraw ||
            (pol == xingyu::ipc::UiPolicy::Unknown && st.is_composing))) {
            app->cand_win.Hide();
            app->last_rendered_visible = false;
            app->last_rendered_rev = st.revision;
            app->last_rendered_pol = pol;
            app->ClearUiRenderRetryOnUiThread();
        } else {
            bool want_vis = st.is_composing && (!st.candidates.empty() || !st.preedit.empty());
            // UI02: Verify actual live window visibility matches cached visibility before coalescing!
            bool coalesced = !is_demo && !move && st.revision > 0 &&
                st.revision == app->last_rendered_rev &&
                pol == app->last_rendered_pol &&
                want_vis == app->last_rendered_visible &&
                app->cand_win.IsVisible() == app->last_rendered_visible;
            if (!coalesced) {
                if (move) app->cand_win.MoveNearCaret(rc);
                app->cand_win.UpdateState(st);
                bool actual_vis = app->cand_win.IsVisible();
                if (actual_vis == want_vis) {
                    app->last_rendered_rev = st.revision;
                    app->last_rendered_pol = pol;
                    app->last_rendered_visible = actual_vis;
                    app->ClearUiRenderRetryOnUiThread();
                } else if (want_vis) {
                    // UI02: Render/swapchain failure hid window — invalidate cache and schedule bounded recovery retry!
                    app->ScheduleUiRenderRetryLockedOnUiThread();
                } else {
                    app->last_rendered_rev = 0;
                    app->last_rendered_visible = false;
                }
            }
        }
        if (app->float_bar_ready) {
            app->float_bar.SetSuppressed(app->ShouldSuppressFloatingBar(pol, is_demo, ime_active));
            app->float_bar.UpdateStatus(bar);
        }
        return 0;
    }
    case WM_XINGYU_AI_WAKE:
        app->wake_pending.store(false);
        app->RefreshFromCoreOnUiThread();
        return 0;
    case WM_XINGYU_UPDATE_BAR: {
        app->bar_update_pending.store(false, std::memory_order_release);
        xingyu::ui::FloatingBarStatus bar;
        xingyu::ipc::UiPolicy pol = xingyu::ipc::UiPolicy::Unknown;
        bool is_demo = false;
        bool ime_active = false;
        {
            std::lock_guard<std::mutex> lk(app->state_mu);
            bar = app->pending_bar_status;
            pol = app->active_ui_policy;
            is_demo = app->demo_mode;
            ime_active = app->ime_active_for_bar;
        }
        if (ime_active) {
            KillTimer(hwnd, kBarInactiveTimerId);
        }
        if (app->float_bar_ready) {
            app->float_bar.SetSuppressed(app->ShouldSuppressFloatingBar(pol, is_demo, ime_active));
            app->float_bar.UpdateStatus(bar);
        }
        return 0;
    }
    case WM_XINGYU_BAR_MAYBE_HIDE:
        SetTimer(hwnd, kBarInactiveTimerId, kBarInactiveHideDelayMs, nullptr);
        return 0;
    case WM_XINGYU_ARM_GRACE: {
        // W02: Only UI thread manages Win32 timers, bound strictly to monotonic disconnect generation!
        uint64_t req_gen = static_cast<uint64_t>(wp);
        bool should_arm = false;
        UINT delay_ms = static_cast<UINT>(kReconnectGraceMs);
        {
            std::lock_guard<std::mutex> tx(app->tx_mu);
            if (app->shutting_down.load(std::memory_order_acquire)) return 0;
            if (app->active_owner_conn_id == 0 && app->grace_session_id != 0 && app->grace_gen == req_gen) {
                ULONGLONG now = GetTickCount64();
                delay_ms = (now >= app->grace_deadline_tick)
                    ? 1u
                    : static_cast<UINT>(std::min<ULONGLONG>(kReconnectGraceMs, app->grace_deadline_tick - now));
                app->armed_grace_gen = req_gen;
                should_arm = true;
            }
        }
        if (should_arm) {
            if (SetTimer(hwnd, kDisconnectGraceTimerId, delay_ms, nullptr) == 0) {
                // If SetTimer fails, trigger immediate check via WM_TIMER fallback
                PostMessageW(hwnd, WM_TIMER, kDisconnectGraceTimerId, 0);
            }
        }
        return 0;
    }
    case WM_XINGYU_DISARM_GRACE:
        KillTimer(hwnd, kDisconnectGraceTimerId);
        return 0;
    case WM_TIMER:
        if (wp == kBarInactiveTimerId) {
            KillTimer(hwnd, kBarInactiveTimerId);
            bool still_inactive = false;
            {
                std::lock_guard<std::mutex> tx(app->tx_mu);
                if (app->shutting_down.load(std::memory_order_acquire)) return 0;
                still_inactive = (app->active_owner_conn_id == 0 && app->grace_session_id == 0);
                if (still_inactive) {
                    std::lock_guard<std::mutex> lk(app->state_mu);
                    app->ime_active_for_bar = false;
                }
            }
            if (still_inactive) {
                app->RefreshFloatingBarSuppressionOnUiThread(true);
            }
            return 0;
        }
        if (wp == kUiRetryTimerId) {
            KillTimer(hwnd, kUiRetryTimerId);
            app->ui_render_retry_armed = false;
            app->PostUiUpdate();
            return 0;
        }
        if (wp == kVoiceHudPollTimerId) {
            if (app->voice_listening.load(std::memory_order_acquire)) {
                app->PollVoiceHudOnUiThread();
            } else {
                KillTimer(hwnd, kVoiceHudPollTimerId);
            }
            return 0;
        }
        if (wp == kVoiceHudAutoHideTimerId) {
            KillTimer(hwnd, kVoiceHudAutoHideTimerId);
            if (!app->voice_listening.load(std::memory_order_acquire) &&
                !app->voice_starting.load(std::memory_order_acquire) &&
                !app->voice_transcribing.load(std::memory_order_acquire)) {
                app->HideVoiceInlineOnUiThread();
                app->FlushPendingVoiceHotkeyWarnOnUiThread();
            }
            return 0;
        }
        if (wp == kDisconnectGraceTimerId) {
            KillTimer(hwnd, kDisconnectGraceTimerId);
            bool need_refresh = false;
            {
                std::lock_guard<std::mutex> tx(app->tx_mu);
                if (app->shutting_down.load(std::memory_order_acquire)) return 0;
                // W02 / W03: Verify exact disconnect generation & deadline before expiring; clear ALL owner identity!
                if (app->active_owner_conn_id == 0 &&
                    app->grace_session_id != 0 &&
                    app->grace_gen == app->armed_grace_gen) {
                    ULONGLONG now = GetTickCount64();
                    if (now < app->grace_deadline_tick) {
                        UINT rem = static_cast<UINT>(app->grace_deadline_tick - now);
                        SetTimer(hwnd, kDisconnectGraceTimerId, std::max<UINT>(1u, rem), nullptr);
                        return 0;
                    }
                    app->grace_session_id = 0;
                    app->grace_epoch = 0;
                    app->grace_pid = 0;
                    app->grace_min_conn_id = 0;
                    app->grace_deadline_tick = 0;
                    app->active_owner_pid = 0;
                    app->active_owner_session_id = 0;
                    app->active_owner_epoch = 0;
                    app->active_owner_notify_hwnd = nullptr;
                    app->owner_ai_allowed = true;
                    app->pending_mouse_commits.clear();
                    app->last_req_pid = 0;
                    app->last_req_session_id = 0;
                    app->last_req_epoch = 0;
                    app->last_req_seq = 0;
                    app->last_req_result = {};
                    if (app->core && app->ffi.set_host_draw_mode) {
                        if (char* hjs = app->ffi.set_host_draw_mode(app->core, 0)) {
                            app->ffi.free_string(hjs);
                        }
                    }
                    if (app->core && app->ffi.clear_composition) {
                        app->ffi.clear_composition(app->core);
                    }
                    {
                        std::lock_guard<std::mutex> lk(app->state_mu);
                        app->active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
                        app->last_policy_rev = 0;
                        app->ime_active_for_bar = false;
                    }
                    need_refresh = true;
                }
            }
            if (need_refresh) {
                app->RefreshFromCoreOnUiThread();
            }
            return 0;
        }
        break;
    case WM_XINGYU_RELOAD_SETTINGS:
        app->last_rendered_rev = 0;
        app->ApplyRenderSettingsOnUiThread();
        app->SyncLocationHookOnUiThread(OnForegroundOrMoveWinEvent);
        app->RefreshFromCoreOnUiThread();
        return 0;
    case WM_XINGYU_SHOW_DEMO:
        app->last_rendered_rev = 0;
        app->ShowInteractiveDemo();
        return 0;
    case WM_XINGYU_OPEN_SETTINGS:
        // SEC03: Execute IPC-triggered OpenSettings ONLY when an authorized pending flag is armed!
        if (app->open_settings_pending.exchange(false)) {
            app->OpenStudioSettings();
        }
        return 0;
    case WM_HOTKEY:
        if (wp == kVoiceBaseHotkeyId) {
            app->ToggleVoiceCaptureOnUiThread("base", app->voice_base_vk);
            return 0;
        }
        if (wp == kVoiceAiHotkeyId) {
            app->ToggleVoiceCaptureOnUiThread("ai", app->voice_ai_vk);
            return 0;
        }
        if (wp == kVoiceEscHotkeyId) {
            app->CancelActiveVoiceOnUiThread(true);
            return 0;
        }
        break;
    case WM_XINGYU_VOICE_CANCEL:
        app->CancelActiveVoiceOnUiThread(true);
        return 0;
    case WM_XINGYU_VOICE_STARTED: {
        AppContext::VoiceStartResult sr{};
        bool has_res = false;
        {
            std::lock_guard<std::mutex> lk(app->voice_done_mu);
            if (!app->voice_start_results.empty()) {
                sr = std::move(app->voice_start_results.front());
                app->voice_start_results.pop_front();
                has_res = true;
            }
        }
        if (!has_res) return 0;
        const bool ok = sr.ok;
        const uint64_t rgen = sr.gen;
        const uint64_t cid = sr.capture_id;
        const bool is_rem = sr.is_remote;
        const std::string& err = sr.error;
        // N01 + N20: NEVER clear voice_starting belonging to a newer generation; unconditionally cancel stale cid!
        if (rgen != app->voice_session_gen.load(std::memory_order_acquire)) {
            if (ok && cid != 0) app->CancelVoiceCaptureAsync(cid);
            return 0;
        }
        if (ok) {
            // A02 + A11 + N01: Re-check track enable, live TSF connection, foreground PID/HWND, epoch & non-sensitive!
            bool track_ok = (app->voice_active_track == "ai") ? app->voice_ai_enabled : app->voice_base_enabled;
            bool target_ok = false;
            {
                std::lock_guard<std::mutex> tx(app->tx_mu);
                target_ok = app->IsBoundVoiceTargetValidLocked(
                    app->voice_bound_hwnd,
                    app->voice_bound_pid,
                    app->voice_bound_session_id,
                    app->voice_bound_epoch);
            }
            // V07 + R411: If hold-to-talk key was already released while mic was initializing, abort cleanly!
            bool hold_released_early = (app->voice_bound_trigger_mode == "hold" &&
                app->voice_started_via_vk != 0 &&
                (GetAsyncKeyState(static_cast<int>(app->voice_started_via_vk)) & 0x8000) == 0);
            if (!track_ok || !target_ok || hold_released_early) {
                // N01: Explicitly stop the just-opened capture_id BEFORE clearing voice_starting!
                if (cid != 0) app->CancelVoiceCaptureAsync(cid);
                app->voice_starting.store(false, std::memory_order_release);
                app->CancelActiveVoiceOnUiThread(true);
                return 0;
            }
            app->voice_active_capture_id = cid;
            app->voice_bound_is_remote = is_rem;
            app->voice_listening.store(true, std::memory_order_release);
            app->voice_starting.store(false, std::memory_order_release);
            KillTimer(hwnd, kVoiceHudAutoHideTimerId);
            // R406: If poll timer cannot be created, cancel recording immediately (never lose target/release/cap checks)!
            if (SetTimer(hwnd, kVoiceHudPollTimerId, 60, nullptr) == 0) {
                app->CancelActiveVoiceOnUiThread(true);
                return 0;
            }
            app->PollVoiceHudOnUiThread();
        } else {
            app->voice_starting.store(false, std::memory_order_release);
            if (sr.cancelled_silently) {
                app->CancelActiveVoiceOnUiThread(true);
            } else {
                app->ShowVoiceInlineErrorOnUiThread(
                    L"语音",
                    AppContext::Utf8ToWideLocal(err.empty() ? "启动麦克风失败" : err),
                    2400);
            }
        }
        return 0;
    }
    case WM_XINGYU_VOICE_DONE: {
        AppContext::VoiceTranscribeResultMsg dr{};
        bool has_res = false;
        {
            std::lock_guard<std::mutex> lk(app->voice_done_mu);
            if (!app->voice_done_results.empty()) {
                dr = std::move(app->voice_done_results.front());
                app->voice_done_results.pop_front();
                has_res = true;
            }
        }
        if (!has_res) return 0;
        if (dr.gen != app->voice_session_gen.load(std::memory_order_acquire)) {
            return 0;
        }
        // A02: Release voice_transcribing ONLY on UI thread after verifying generation & consuming this message!
        app->voice_transcribing.store(false, std::memory_order_release);
        app->voice_bound_pid_atomic.store(0, std::memory_order_release);
        app->voice_bound_sid_atomic.store(0, std::memory_order_release);
        app->voice_bound_epoch_atomic.store(0, std::memory_order_release);
        if (dr.ok && !dr.text.empty()) {
            app->HideVoiceInlineOnUiThread();
            // A02 + V01: Strictly verify live TSF connection, foreground HWND/PID, exact message-bound session/epoch & non-sensitive!
            // NEVER fall back to unbound SendInput when notify_hwnd is invalid or queue is full!
            bool still_same_target = false;
            HWND notify_hwnd = nullptr;
            bool queued_tsf_commit = false;
            bool queue_full = false;
            {
                std::lock_guard<std::mutex> tx(app->tx_mu);
                still_same_target = app->IsBoundVoiceTargetValidLocked(
                    dr.bound_hwnd,
                    dr.bound_pid,
                    dr.bound_sid,
                    dr.bound_epoch);
                if (still_same_target &&
                    app->active_owner_notify_hwnd &&
                    IsWindow(app->active_owner_notify_hwnd)) {
                    notify_hwnd = app->active_owner_notify_hwnd;
                    // R201 + R304 + R305: Preserve & commit any active non-virtual preedit BEFORE voice text in exact order!
                    // Require non-empty raw_input so empty special modes (Name/Radical prompts) NEVER commit instructional text;
                    // prioritize ja_clauses -> ja_convert candidate text (F6-F10) -> raw_input (1:1 parity with macOS!).
                    std::string preedit_commit;
                    if (app->core && app->ffi.get_snapshot_json) {
                        if (char* sjs = app->ffi.get_snapshot_json(app->core)) {
                            JsonValue sroot;
                            if (JsonParser(sjs).Parse(sroot) && sroot.IsObject()) {
                                const JsonValue* sn = sroot.Get("snapshot");
                                if (sn && sn->IsObject() &&
                                    sn->Get("is_composing") &&
                                    sn->Get("is_composing")->AsBool(false)) {
                                    std::string raw_in = sn->Get("raw_input") ? sn->Get("raw_input")->AsString("") : "";
                                    std::string badge = sn->Get("mode_badge") ? sn->Get("mode_badge")->AsString("") : "";
                                    bool is_virtual = (raw_in.empty() || raw_in == "/ac" || raw_in.rfind("/ywz", 0) == 0 || badge == "\xE9\xA2\x9C");
                                    if (!is_virtual) {
                                        if (const JsonValue* jc = sn->Get("ja_clauses")) {
                                            if (auto* arr = std::get_if<JsonArray>(&jc->data)) {
                                                for (const auto& item : *arr) {
                                                    preedit_commit += item.AsString("");
                                                }
                                            }
                                        }
                                        if (preedit_commit.empty()) {
                                            if (const JsonValue* cands = sn->Get("candidates")) {
                                                if (auto* carr = std::get_if<JsonArray>(&cands->data)) {
                                                    if (!carr->empty() && (*carr)[0].IsObject()) {
                                                        const JsonValue& first = (*carr)[0];
                                                        std::string ckind = first.Get("kind") ? first.Get("kind")->AsString("") : "";
                                                        std::string ctext = first.Get("text") ? first.Get("text")->AsString("") : "";
                                                        if (ckind == "ja_convert" && !ctext.empty()) {
                                                            preedit_commit = ctext;
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        if (preedit_commit.empty()) {
                                            std::string sel_pfx = sn->Get("selected_prefix") ? sn->Get("selected_prefix")->AsString("") : "";
                                            preedit_commit = sel_pfx + raw_in;
                                        }
                                    }
                                }
                            }
                            app->ffi.free_string(sjs);
                        }
                    }
                    const size_t needed_slots = preedit_commit.empty() ? 1u : 2u;
                    if (app->pending_mouse_commits.size() + needed_slots <= 16) {
                        if (app->core && app->ffi.clear_composition) {
                            app->ffi.clear_composition(app->core);
                        }
                        if (!preedit_commit.empty()) {
                            app->pending_mouse_commits.push_back({
                                app->next_mouse_commit_seq++,
                                dr.bound_sid,
                                dr.bound_epoch,
                                std::move(preedit_commit)
                            });
                        }
                        app->pending_mouse_commits.push_back({
                            app->next_mouse_commit_seq++,
                            dr.bound_sid,
                            dr.bound_epoch,
                            dr.text
                        });
                        queued_tsf_commit = true;
                    } else {
                        queue_full = true;
                    }
                }
            }
            if (queued_tsf_commit && notify_hwnd) {
                PostMessageW(notify_hwnd, g_wm_drain_commit, dr.bound_sid, dr.bound_epoch);
                app->RefreshFromCoreOnUiThread();
                app->FlushPendingVoiceHotkeyWarnOnUiThread();
            } else if (queue_full && notify_hwnd) {
                PostMessageW(notify_hwnd, g_wm_drain_commit, dr.bound_sid, dr.bound_epoch);
                app->ShowVoiceInlineErrorOnUiThread(L"语音", L"目标输入框待提交队列繁忙，已取消本次上屏，请重试", 2400);
            } else {
                app->ShowVoiceInlineErrorOnUiThread(L"安全", L"焦点窗口或输入框已切换，已取消上屏", 2200);
            }
        } else {
            app->ShowVoiceInlineErrorOnUiThread(
                L"语音",
                AppContext::Utf8ToWideLocal(dr.error.empty() ? "未识别到语音内容" : dr.error),
                2400);
        }
        return 0;
    }
    case WM_XINGYU_SHOW_TRAY_MENU:
        if (app->tray_menu_pending.exchange(false)) {
            POINT pt{};
            {
                std::lock_guard<std::mutex> lk(app->tray_pt_mu);
                pt = app->pending_tray_pt;
            }
            app->ShowTrayContextMenuOnUiThread(pt);
        }
        return 0;
    case WM_DISPLAYCHANGE:
        app->RefreshFloatingBarSuppressionOnUiThread(true);
        return 0;
    case WM_SETTINGCHANGE:
        if (lp != 0 && _wcsicmp(reinterpret_cast<const wchar_t*>(lp), L"ImmersiveColorSet") == 0) {
            app->last_rendered_rev = 0;
            app->ApplyRenderSettingsOnUiThread();
        }
        return 0;
    case WM_QUERYENDSESSION:
        return TRUE;
    case WM_ENDSESSION:
        if (wp != 0) {
            app->shutting_down.store(true, std::memory_order_release);
            app->ShutdownCoreSafely();
            PostQuitMessage(0);
        }
        return 0;
    case WM_DESTROY:
        KillTimer(hwnd, kDisconnectGraceTimerId);
        KillTimer(hwnd, kUiRetryTimerId);
        KillTimer(hwnd, kBarInactiveTimerId);
        KillTimer(hwnd, kVoiceHudPollTimerId);
        KillTimer(hwnd, kVoiceHudAutoHideTimerId);
        UnregisterHotKey(hwnd, kVoiceBaseHotkeyId);
        UnregisterHotKey(hwnd, kVoiceAiHotkeyId);
        app->ArmVoiceEscHotkeyOnUiThread(false);
        if (app->ffi.voice_cancel_capture) app->ffi.voice_cancel_capture();
        if (app->core && app->ffi.voice_stop_lan_relay_json) {
            if (char* js = app->ffi.voice_stop_lan_relay_json(app->core)) app->ffi.free_string(js);
        }
        app->cand_win.HideAll();
        if (app->tray_menu_hwnd) {
            DestroyWindow(app->tray_menu_hwnd);
            app->tray_menu_hwnd = nullptr;
        }
        app->host_hwnd.store(nullptr, std::memory_order_release);
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

AppContext* g_win_event_app = nullptr;

VOID CALLBACK OnForegroundOrMoveWinEvent(
    HWINEVENTHOOK, DWORD event, HWND hwnd, LONG idObject, LONG idChild, DWORD, DWORD) {
    if (!g_win_event_app) return;
    // WIN16: For EVENT_OBJECT_LOCATIONCHANGE, filter strictly to the current foreground top-level window
    // so programmatic fullscreen toggles (F11 / games / video players) update FloatingBar with zero churn!
    if (event == EVENT_OBJECT_LOCATIONCHANGE) {
        if (idObject != OBJID_WINDOW || idChild != CHILDID_SELF || !hwnd) return;
        if (hwnd != GetForegroundWindow()) return;
    }
    if (event == EVENT_SYSTEM_FOREGROUND && hwnd) {
        if ((g_win_event_app->voice_listening.load(std::memory_order_acquire)
            || g_win_event_app->voice_starting.load(std::memory_order_acquire))
            && hwnd != g_win_event_app->voice_bound_hwnd) {
            g_win_event_app->CancelActiveVoiceOnUiThread(true);
        }
        g_win_event_app->SyncLocationHookOnUiThread(OnForegroundOrMoveWinEvent);
    }
    g_win_event_app->RefreshFloatingBarSuppressionOnUiThread(true);
}

void OnCoreWake(void* userdata, uint64_t) {
    auto* app = static_cast<AppContext*>(userdata);
    if (!app) return;
    HWND h = app->host_hwnd.load(std::memory_order_acquire);
    if (!h) return;
    if (!app->wake_pending.exchange(true)) {
        if (!PostMessageW(h, WM_XINGYU_AI_WAKE, 0, 0)) {
            app->wake_pending.store(false);
        }
    }
}

} // namespace

int WINAPI wWinMain(HINSTANCE hinst, HINSTANCE, PWSTR cmdline, int) {
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

    // High-responsiveness scheduling: keep IME engine & UI thread responsive under heavy PC load,
    // opt out of Windows 11 EcoQoS background throttling, and protect hot working set from OS page-out!
    if (!SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS)) {
        SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
    }
    SetProcessPriorityBoost(GetCurrentProcess(), FALSE);
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    {
        PROCESS_POWER_THROTTLING_STATE pts{};
        pts.Version = PROCESS_POWER_THROTTLING_CURRENT_VERSION;
        pts.ControlMask = PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;
        pts.StateMask = 0;
        SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, &pts, sizeof(pts));
    }
    {
        MEMORY_PRIORITY_INFORMATION mpi{};
        mpi.MemoryPriority = MEMORY_PRIORITY_NORMAL;
        SetProcessInformation(GetCurrentProcess(), ProcessMemoryPriority, &mpi, sizeof(mpi));
    }

    // WIN04: Yield immediately (<1ms) if Setup holds .xingyu_install.lock and has not authorized elevated launch,
    // blocking premature respawns from older in-memory TSF DLLs before touching mutex, FFI, Rime, or pipe.
    if (ShouldYieldToInstallLock(GetExeDir())) {
        return 0;
    }

    // P0-03: Enforce single instance across Medium-IL and elevated instances using owner-SID + Low-IL DACL
    // AND fail closed when ERROR_ACCESS_DENIED indicates an elevated instance already holds the mutex!
    HANDLE single_mutex = nullptr;
    {
        std::wstring owner_sid = GetCurrentUserSidString();
        PSECURITY_DESCRIPTOR sd = nullptr;
        SECURITY_ATTRIBUTES sa{};
        SECURITY_ATTRIBUTES* psa = nullptr;
        if (!owner_sid.empty()) {
            std::wstring sddl = L"D:(A;;GA;;;" + owner_sid + L")S:(ML;;NW;;;LW)";
            if (ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.c_str(), SDDL_REVISION_1, &sd, nullptr)) {
                sa = { sizeof(sa), sd, FALSE };
                psa = &sa;
            }
        }
        single_mutex = CreateMutexW(psa, FALSE, L"Local\\XingYuIME_Server_v1");
        DWORD err = GetLastError();
        if (sd) LocalFree(sd);
        if ((single_mutex && err == ERROR_ALREADY_EXISTS) ||
            (!single_mutex && err == ERROR_ACCESS_DENIED)) {
            if (cmdline && wcsstr(cmdline, L"--demo") != nullptr) {
                SendPipeSignalToExistingInstance(xingyu::ipc::MsgType::ShowDemo);
            }
            if (single_mutex) CloseHandle(single_mutex);
            return 0;
        }
    }

    CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    int exit_code = 0;
    {
    AppContext app;
    app.exe_dir = GetExeDir();
    std::wstring ffi_path = ResolveBundledFile(app.exe_dir, {
        L"xingyu_ffi.dll",
        L"target\\release\\xingyu_ffi.dll",
    });
    bool ffi_ok = !ffi_path.empty() && app.ffi.Load(ffi_path);
    std::wstring local_data = GetLocalDataDirW();
    if (ffi_ok && app.ffi.open) {
        std::string data_dir = WideToUtf8(local_data);
        app.core = app.ffi.open(data_dir.c_str());
    }
    // Fail-closed: NEVER stay alive holding the single-instance mutex or named pipe without a live Rust core!
    // Prevents an upgrade-race spawn (while xingyu_ffi.dll is temporarily moved aside) from wedging the IME.
    if (!ffi_ok || !app.core) {
        if (app.ffi.mod) {
            FreeLibrary(app.ffi.mod);
            app.ffi.mod = nullptr;
        }
        exit_code = 2;
    } else {
    // Pure-Rust default: NEVER silently hijack users into legacy `%LOCALAPPDATA%\XingYuIME\runtime\rime.dll`
    // left over from early dev builds (which adds 10-56ms Lua/LevelDB/384MB-gram latency spikes during games).
    // Legacy librime attach remains strictly opt-in via `XINGYU_ENABLE_LEGACY_RIME=1` for explicit compatibility testing.
    std::string rime_dll_utf8;
    std::string rime_shared_utf8;
    std::string rime_user_utf8;
    wchar_t legacy_rime_env[16]{};
    bool allow_legacy_rime =
        GetEnvironmentVariableW(L"XINGYU_ENABLE_LEGACY_RIME", legacy_rime_env, static_cast<DWORD>(std::size(legacy_rime_env))) > 0 &&
        wcscmp(legacy_rime_env, L"1") == 0;
    if (allow_legacy_rime && app.core && app.ffi.attach_rime) {
        std::wstring rime_dll = ResolveBundledFile(app.exe_dir, {
            L"runtime\\rime.dll",
            L"rime.dll",
        });
        if (rime_dll.empty()) {
            std::wstring local_rime = local_data + L"\\runtime\\rime.dll";
            if (std::filesystem::is_regular_file(local_rime)) {
                rime_dll = local_rime;
            }
        }
        if (!rime_dll.empty()) {
            std::filesystem::path rime_dir = std::filesystem::path(rime_dll).parent_path();
            std::wstring shared_dir = (rime_dir / L"data").wstring();
            std::wstring user_dir = local_data + L"\\rime_user";
            rime_dll_utf8 = WideToUtf8(rime_dll);
            rime_shared_utf8 = WideToUtf8(shared_dir);
            rime_user_utf8 = WideToUtf8(user_dir);
        }
    }

    // Hidden top-level host window (receives WM_DISPLAYCHANGE / WM_SETTINGCHANGE / WM_ENDSESSION cleanly, zero tray/taskbar UI)
    WNDCLASSEXW hwc{ sizeof(hwc) };
    hwc.lpfnWndProc = HostWndProc;
    hwc.hInstance = hinst;
    hwc.lpszClassName = L"XingYuServerHostV1";
    RegisterClassExW(&hwc);
    HWND host_w = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        L"XingYuServerHostV1", L"XingYuServer",
        WS_POPUP,
        0, 0, 0, 0,
        nullptr, nullptr, hinst, &app);
    app.host_hwnd.store(host_w, std::memory_order_release);

    app.shared_state.Open();
    app.shared_state.PublishCoreGeneration(app.exe_dir);
    CleanupStaleTsfCoreDlls(app.exe_dir);
    // W09 + R2-13: Distinguish HWND creation from transient D3D/DComp device readiness so recovery timer stays active!
    app.cand_ready = app.cand_win.Create(hinst);
    if (!app.cand_ready) {
        app.cand_win.Hide();
    }
    app.float_bar.Create(hinst);
    app.float_bar_ready = (app.float_bar.hwnd() != nullptr);
    app.ApplyRenderSettingsOnUiThread();
    app.RefreshFromCoreOnUiThread();

    // P1-06 + WIN16 + PERF-02: Event-driven foreground & move/size-end hooks; EVENT_OBJECT_LOCATIONCHANGE
    // is bound dynamically ONLY when FloatingBar is enabled and scoped strictly to current foreground PID!
    g_win_event_app = &app;
    HWINEVENTHOOK fg_hook = SetWinEventHook(
        EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, nullptr,
        OnForegroundOrMoveWinEvent, 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
    HWINEVENTHOOK move_hook = SetWinEventHook(
        EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND, nullptr,
        OnForegroundOrMoveWinEvent, 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
    app.SyncLocationHookOnUiThread(OnForegroundOrMoveWinEvent);

    if (app.core && app.ffi.set_wake_callback) {
        app.ffi.set_wake_callback(app.core, &OnCoreWake, &app);
    }

    // Wire Floating Status Bar interactive actions directly into xingyu-core (serialized under tx_mu)
    app.float_bar.on_action = [&](const std::string& action) {
        app.shared_state.BumpUiInteract();
        if (action == "settings") {
            app.OpenStudioSettings();
            return;
        }
        if (action == "hide_bar") {
            // BAR02: Use serialized cross-process read-modify-write via Rust core ("set_floating_bar")
            // so right-click Hide NEVER overwrites concurrent Studio edits or custom phrases!
            bool saved = false;
            if (app.core && app.ffi.candidate_action) {
                std::lock_guard<std::mutex> tx(app.tx_mu);
                if (app.shutting_down.load(std::memory_order_acquire)) return;
                if (char* js = app.ffi.candidate_action(app.core, "set_floating_bar", "", "false", "", 0, "")) {
                    JsonValue root;
                    if (JsonParser(js).Parse(root) && root.IsObject()) {
                        if (auto* okv = root.Get("ok")) saved = okv->AsBool(false);
                    }
                    app.ffi.free_string(js);
                }
            }
            if (saved) {
                app.RefreshFromCoreOnUiThread();
            }
            app.ApplyRenderSettingsOnUiThread();
            return;
        }
        if (!app.core) return;
        if (action == "ai") {
            bool triggered = false;
            {
                std::lock_guard<std::mutex> tx(app.tx_mu);
                if (app.shutting_down.load(std::memory_order_acquire)) return;
                // W06: Enforce the EXACT same per-(owner, epoch) AI permission as Tab so unverified/password boxes cannot leak via FloatingBar!
                if (app.active_owner_conn_id != 0 && app.owner_ai_allowed && app.ffi.trigger_ai) {
                    if (char* js = app.ffi.trigger_ai(app.core, "")) {
                        app.ffi.free_string(js);
                        triggered = true;
                    }
                    // UI01: Ensure ServerDraw when floating bar initiates composition while idle
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    if (app.active_ui_policy == xingyu::ipc::UiPolicy::Unknown) {
                        app.active_ui_policy = xingyu::ipc::UiPolicy::ServerDraw;
                    }
                }
            }
            if (triggered) {
                app.RefreshFromCoreOnUiThread();
            }
            return;
        }
        if (!app.ffi.toggle_mode) return;
        {
            std::lock_guard<std::mutex> tx(app.tx_mu);
            if (app.shutting_down.load(std::memory_order_acquire)) return;
            unsigned int cmd = 0;
            if (action == "toggle_cn_en") cmd = 0;
            else if (action == "cycle_lang") {
                bool is_trad = false, is_ja = false;
                {
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    is_trad = app.pending_bar_status.is_traditional;
                    is_ja = app.pending_bar_status.is_ja;
                }
                if (!is_trad && !is_ja) cmd = 1;
                else if (is_trad && !is_ja) cmd = 2;
                else {
                    if (char* js = app.ffi.toggle_mode(app.core, 2)) app.ffi.free_string(js);
                    if (app.ffi.get_snapshot_json) {
                        if (char* sjs = app.ffi.get_snapshot_json(app.core)) {
                            JsonValue root;
                            if (JsonParser(sjs).Parse(root) && root.IsObject()) {
                                auto bar = AppContext::ParseBarStatus(root.Get("snapshot"));
                                if (bar.is_traditional) {
                                    if (char* js2 = app.ffi.toggle_mode(app.core, 1)) app.ffi.free_string(js2);
                                }
                            }
                            app.ffi.free_string(sjs);
                        }
                    }
                    goto done_float_action;
                }
            } else if (action == "toggle_punct") cmd = 3;
            else if (action == "toggle_shape") cmd = 5;
            else if (action == "accent") {
                cmd = 4;
                // UI01: Promote Unknown -> ServerDraw so idle floating-bar accent picker renders immediately!
                std::lock_guard<std::mutex> lk(app.state_mu);
                if (app.active_ui_policy == xingyu::ipc::UiPolicy::Unknown) {
                    app.active_ui_policy = xingyu::ipc::UiPolicy::ServerDraw;
                }
            } else {
                return;
            }
            if (char* js = app.ffi.toggle_mode(app.core, cmd)) {
                app.ffi.free_string(js);
            }
        }
    done_float_action:
        app.RefreshFromCoreOnUiThread();
    };

    app.cand_win.on_open_settings = [&]() {
        app.shared_state.BumpUiInteract();
        app.OpenStudioSettings();
    };

    app.cand_win.on_voice_start = [&](const std::string& track) {
        app.shared_state.BumpUiInteract();
        app.ToggleVoiceCaptureOnUiThread(track, 0);
    };

    app.cand_win.on_voice_cycle_track = [&]() {
        app.shared_state.BumpUiInteract();
        if (!app.voice_base_enabled || !app.voice_ai_enabled) return;
        // V06 + R411: Do not discard/restart hold-to-talk audio without its key binding while holding the hotkey!
        if (app.voice_bound_trigger_mode == "hold" && app.voice_started_via_vk != 0 &&
            (app.voice_listening.load(std::memory_order_acquire) || app.voice_starting.load(std::memory_order_acquire))) {
            return;
        }
        std::string next_track = (app.voice_preferred_track == "ai") ? "base" : "ai";
        app.voice_preferred_track = next_track;
        if (app.has_last_render_settings) {
            app.last_render_settings.voice_default_track = next_track;
            app.cand_win.SetSettings(app.last_render_settings);
        }
        if (app.voice_listening.load(std::memory_order_acquire) &&
            !app.voice_transcribing.load(std::memory_order_acquire) &&
            !app.voice_starting.load(std::memory_order_acquire)) {
            app.CancelActiveVoiceOnUiThread(false);
            app.ToggleVoiceCaptureOnUiThread(next_track, 0);
        }
    };

    app.cand_win.on_voice_cycle_variant = [&]() {
        app.shared_state.BumpUiInteract();
        // R209: Disallow variant switching while transcription is already in-flight!
        if (app.voice_transcribing.load(std::memory_order_acquire)) return;
        std::string next_var = (app.voice_mandarin_variant == "auto")
            ? "zh_cn"
            : (app.voice_mandarin_variant == "zh_cn" ? "zh_tw" : "auto");
        app.voice_mandarin_variant = next_var;
        if (app.ffi.voice_set_variant_override_json) {
            if (char* js = app.ffi.voice_set_variant_override_json(next_var.c_str())) {
                app.ffi.free_string(js);
            }
        }
        if (app.voice_listening.load(std::memory_order_acquire)) {
            app.PollVoiceHudOnUiThread();
        }
    };

    app.cand_win.on_voice_render_failed = [&]() {
        app.CancelActiveVoiceOnUiThread(true);
    };

    app.cand_win.on_voice_commit = [&]() {
        app.shared_state.BumpUiInteract();
        if (app.voice_listening.load(std::memory_order_acquire)) {
            app.ToggleVoiceCaptureOnUiThread(app.voice_active_track, 0);
        }
    };

    app.cand_win.on_voice_cancel = [&]() {
        app.shared_state.BumpUiInteract();
        app.CancelActiveVoiceOnUiThread(true);
    };

    app.cand_win.on_scroll_page = [&](int dir) {
        if (!app.page_mouse_wheel.load(std::memory_order_acquire)) return;
        app.shared_state.BumpUiInteract();
        {
            std::lock_guard<std::mutex> lk(app.state_mu);
            if (app.demo_mode) return;
        }
        if (!app.core || !app.ffi.process_key) return;
        {
            std::lock_guard<std::mutex> tx(app.tx_mu);
            if (app.shutting_down.load(std::memory_order_acquire)) return;
            if (app.active_owner_conn_id == 0 || app.active_owner_session_id == 0) return;
            int kc = (dir > 0) ? 0xFF56 : 0xFF55; // X11 Page_Down / Page_Up
            if (char* js = app.ffi.process_key(app.core, kc, 0)) {
                JsonValue root;
                if (JsonParser(js).Parse(root) && root.IsObject()) {
                    const JsonValue* snap_val = root.Get("snapshot");
                    uint32_t rev = root.Get("revision") ? static_cast<uint32_t>(root.Get("revision")->AsNumber(0)) : 0;
                    bool sw = root.Get("shift_switch") ? root.Get("shift_switch")->AsBool(true) : true;
                    std::string cn_en = root.Get("cn_en_switch") ? root.Get("cn_en_switch")->AsString() : std::string();
                    auto snap = ParseSnapshotObj(snap_val);
                    snap.revision = rev;
                    auto bar = AppContext::ParseBarStatus(snap_val);
                    uint32_t flags = app.ComputeStateFlags(snap_val, sw, cn_en, app.IsPidInNonInlineApps(app.active_owner_pid));
                    if (rev >= app.last_published_rev) {
                        if (rev > 0) app.last_published_rev = rev;
                        app.shared_state.Publish(flags, snap.is_composing, rev, app.active_owner_session_id, app.active_owner_pid);
                        std::lock_guard<std::mutex> lk(app.state_mu);
                        app.pending_state = std::move(snap);
                        app.pending_state_rev = rev;
                        app.pending_bar_status = bar;
                    }
                }
                app.ffi.free_string(js);
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
                }
            }
        }
    };

    app.cand_win.on_render_failed = [&]() {
        // UI02: Invalidate coalescing cache and trigger bounded deduplicated recovery retry
        app.ScheduleUiRenderRetryLockedOnUiThread();
    };

    // Wire hover micro-toolbar clicks straight into xingyu-core CRDT store!
    app.cand_win.on_hover_action = [&](const xingyu::ui::HoverActionEvent& ev) {
        app.shared_state.BumpUiInteract();
        bool is_demo = false;
        {
            std::lock_guard<std::mutex> lk(app.state_mu);
            is_demo = app.demo_mode;
        }
        if (is_demo) {
            if (ev.action == "reset") {
                app.ShowInteractiveDemo();
                return;
            }
            xingyu::ui::RenderState updated;
            {
                std::lock_guard<std::mutex> lk(app.state_mu);
                auto& cands = app.pending_state.candidates;
                if (ev.candidate_index < 0 || ev.candidate_index >= static_cast<int>(cands.size())) return;
                if (ev.action == "pin") {
                    auto item = cands[ev.candidate_index];
                    item.is_pinned = true;
                    cands.erase(cands.begin() + ev.candidate_index);
                    cands.insert(cands.begin(), std::move(item));
                } else if (ev.action == "delete") {
                    cands.erase(cands.begin() + ev.candidate_index);
                } else if (ev.action == "up" && ev.candidate_index > 0) {
                    std::swap(cands[ev.candidate_index], cands[ev.candidate_index - 1]);
                } else if (ev.action == "down" && ev.candidate_index + 1 < static_cast<int>(cands.size())) {
                    std::swap(cands[ev.candidate_index], cands[ev.candidate_index + 1]);
                }
                updated = app.pending_state;
            }
            app.cand_win.UpdateState(updated);
            return;
        }
        if (!app.core || !app.ffi.candidate_action) return;
        if (ev.word_utf8.empty()) return;
        {
            std::lock_guard<std::mutex> tx(app.tx_mu);
            if (app.shutting_down.load(std::memory_order_acquire)) return;
            // W12: Block hover-toolbar preference mutation during disconnect grace period (no active owner connection)
            if (app.active_owner_conn_id == 0 || app.active_owner_session_id == 0) return;
            // RUST01 + A08: Use exact global native rank and cross-page neighbor captured from CandidateWindow frame
            int eff_pos = (ev.native_rank > 0) ? ev.native_rank : (ev.candidate_index + 1);
            if (char* js = app.ffi.candidate_action(
                    app.core, ev.action.c_str(), ev.schema_id.c_str(), ev.raw_input.c_str(),
                    ev.word_utf8.c_str(), eff_pos, ev.neighbor_utf8.c_str())) {
                JsonValue root;
                if (JsonParser(js).Parse(root) && root.IsObject()) {
                    const JsonValue* snap_val = root.Get("snapshot");
                    uint32_t rev = root.Get("revision") ? static_cast<uint32_t>(root.Get("revision")->AsNumber(0)) : 0;
                    bool sw = root.Get("shift_switch") ? root.Get("shift_switch")->AsBool(true) : true;
                    std::string cn_en = root.Get("cn_en_switch") ? root.Get("cn_en_switch")->AsString() : std::string();
                    auto snap = ParseSnapshotObj(snap_val);
                    snap.revision = rev;
                    auto bar = AppContext::ParseBarStatus(snap_val);
                    uint32_t flags = app.ComputeStateFlags(snap_val, sw, cn_en, app.IsPidInNonInlineApps(app.active_owner_pid));
                    if (rev >= app.last_published_rev) {
                        if (rev > 0) app.last_published_rev = rev;
                        app.shared_state.Publish(flags, snap.is_composing, rev, app.active_owner_session_id, app.active_owner_pid);
                        std::lock_guard<std::mutex> lk(app.state_mu);
                        app.pending_state = std::move(snap);
                        app.pending_state_rev = rev;
                        app.pending_bar_status = bar;
                    }
                }
                app.ffi.free_string(js);
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
                }
            }
        }
    };

    app.cand_win.on_select_candidate = [&](int idx, uint32_t rendered_rev) {
        app.shared_state.BumpUiInteract();
        bool is_demo = false;
        {
            std::lock_guard<std::mutex> lk(app.state_mu);
            is_demo = app.demo_mode;
        }
        if (is_demo) {
            // BAR01: Clear demo_mode on exit and immediately recompute floating bar visibility!
            {
                std::lock_guard<std::mutex> lk(app.state_mu);
                app.demo_mode = false;
            }
            app.cand_win.Hide();
            app.last_rendered_rev = 0;
            app.last_rendered_visible = false;
            app.RefreshFloatingBarSuppressionOnUiThread(true);
            return;
        }
        if (!app.core || (!app.ffi.select_candidate_rev && !app.ffi.select_candidate)) return;
        std::string commit;
        HWND notify_hwnd = nullptr;
        uint32_t owner_sid = 0;
        uint32_t owner_epoch = 0;
        bool should_notify_tsf = false;
        {
            std::lock_guard<std::mutex> tx(app.tx_mu);
            if (app.shutting_down.load(std::memory_order_acquire)) return;
            // W12: Disable mouse clicks when disconnected or missing verified owner TSF notify window (zero unsafe SendInput fallback!)
            if (app.active_owner_conn_id == 0 || app.active_owner_session_id == 0 ||
                app.active_owner_pid == 0 || !app.active_owner_notify_hwnd || !IsWindow(app.active_owner_notify_hwnd)) {
                app.cand_win.Hide();
                app.last_rendered_rev = 0;
                app.last_rendered_visible = false;
                return;
            }
            if (!AppContext::IsPidInForegroundTree(app.active_owner_pid)) {
                app.cand_win.Hide();
                app.last_rendered_rev = 0;
                app.last_rendered_visible = false;
                return;
            }
            owner_sid = app.active_owner_session_id;
            owner_epoch = app.active_owner_epoch;
            notify_hwnd = app.active_owner_notify_hwnd;
            // R2-12: Backpressure before calling FFI select_candidate so unacknowledged mouse commits are NEVER evicted!
            if (app.pending_mouse_commits.size() >= 16) {
                PostMessageW(notify_hwnd, g_wm_drain_commit, owner_sid, owner_epoch);
                return;
            }
            char* js = app.ffi.select_candidate_rev
                ? app.ffi.select_candidate_rev(app.core, idx, rendered_rev)
                : app.ffi.select_candidate(app.core, idx);
            if (js) {
                JsonValue root;
                if (JsonParser(js).Parse(root) && root.IsObject()) {
                    bool handled = root.Get("handled") ? root.Get("handled")->AsBool(false) : false;
                    if (auto* cv = root.Get("commit"); cv && !cv->IsNull()) {
                        commit = cv->AsString();
                    }
                    const JsonValue* snap_val = root.Get("snapshot");
                    uint32_t rev = root.Get("revision") ? static_cast<uint32_t>(root.Get("revision")->AsNumber(0)) : 0;
                    bool sw = root.Get("shift_switch") ? root.Get("shift_switch")->AsBool(true) : true;
                    std::string cn_en = root.Get("cn_en_switch") ? root.Get("cn_en_switch")->AsString() : std::string();
                    auto snap = ParseSnapshotObj(snap_val);
                    snap.revision = rev;
                    auto bar = AppContext::ParseBarStatus(snap_val);
                    uint32_t flags = app.ComputeStateFlags(snap_val, sw, cn_en, app.IsPidInNonInlineApps(app.active_owner_pid));
                    // D04: Enqueue both normal commits AND mouse partial-selection preedit updates (commit=="" && is_composing && rev advanced)
                    // so host TSF inline preedit refreshes immediately on mouse partial candidate clicks!
                    bool partial_preedit_sync = commit.empty() && handled && snap.is_composing && rev > app.last_published_rev;
                    if (!commit.empty() || partial_preedit_sync) {
                        app.pending_mouse_commits.push_back({
                            app.next_mouse_commit_seq++,
                            owner_sid,
                            owner_epoch,
                            commit
                        });
                        flags |= xingyu::ipc::kRespFlagPendingCommit;
                        should_notify_tsf = true;
                    }
                    if (rev >= app.last_published_rev) {
                        if (rev > 0) app.last_published_rev = rev;
                        app.shared_state.Publish(flags, snap.is_composing, rev, app.active_owner_session_id, app.active_owner_pid);
                        std::lock_guard<std::mutex> lk(app.state_mu);
                        app.pending_state = std::move(snap);
                        app.pending_state_rev = rev;
                        app.pending_bar_status = bar;
                        if (!app.pending_state.is_composing && app.active_ui_policy == xingyu::ipc::UiPolicy::HostDraw) {
                            app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
                        }
                    }
                }
                app.ffi.free_string(js);
            }
        }
        if (should_notify_tsf && notify_hwnd && IsWindow(notify_hwnd)) {
            PostMessageW(notify_hwnd, g_wm_drain_commit, owner_sid, owner_epoch);
        }
        app.PostUiUpdate();
    };

    // ALL helpers below MUST be called while holding app.tx_mu (IPC01/IPC01B/IPC05/IPC06/IPC07)!
    auto is_valid_grace_reconnect_locked = [&](uint64_t conn_id, DWORD client_pid, const xingyu::ipc::RequestHeader& hdr, bool allow_higher_epoch = false) -> bool {
        bool epoch_ok = allow_higher_epoch
            ? (hdr.context_epoch >= app.grace_epoch)
            : (hdr.context_epoch == app.grace_epoch);
        return app.active_owner_conn_id == 0 &&
            app.grace_session_id != 0 &&
            app.grace_session_id == hdr.session_id &&
            epoch_ok &&
            app.grace_pid != 0 &&
            app.grace_pid == client_pid &&
            conn_id > app.grace_min_conn_id &&
            GetTickCount64() <= app.grace_deadline_tick;
    };

    auto clear_grace_locked = [&]() {
        app.grace_session_id = 0;
        app.grace_epoch = 0;
        app.grace_pid = 0;
        app.grace_min_conn_id = 0;
        app.grace_deadline_tick = 0;
        ++app.grace_gen;
        if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
            PostMessageW(h, WM_XINGYU_DISARM_GRACE, 0, 0);
        }
    };

    auto clear_last_req_locked = [&]() {
        app.last_req_pid = 0;
        app.last_req_session_id = 0;
        app.last_req_epoch = 0;
        app.last_req_seq = 0;
        app.last_req_result = {};
    };

    auto is_verified_foreground_locked = [&](DWORD client_pid, const xingyu::ipc::RequestHeader& hdr) -> bool {
        if (client_pid == 0) return false;
        // W01 / Upgrade compat: Always require kernel-verified foreground PID/tree!
        // Enforce client-side foreground-thread bit strictly when client advertises kReqFlagFgAware;
        // legacy in-memory pre-upgrade XingYuTSF.dlls omit kReqFlagFgAware and rely on kernel PID verification.
        if ((hdr.flags & xingyu::ipc::kReqFlagFgAware) != 0 &&
            (hdr.flags & xingyu::ipc::kReqFlagForegroundThread) == 0) {
            return false;
        }
        return AppContext::IsPidInForegroundTree(client_pid);
    };

    // IPC05 / W03 / W04C: Bind ownership strictly to (pid, session_id, exact context_epoch) and conn_id >= active_owner_conn_id
    // (atomically migrating active_owner_conn_id when a fresh retry pipe arrives before old disconnect callback fires!);
    // only FocusOut/CancelComposition allow higher epoch (including across grace reconnect)!
    auto is_owner_locked = [&](uint64_t conn_id, DWORD client_pid, const xingyu::ipc::RequestHeader& hdr, bool allow_higher_epoch = false) -> bool {
        if (conn_id == 0 || hdr.session_id == 0) return false;
        bool epoch_ok = allow_higher_epoch
            ? (hdr.context_epoch >= app.active_owner_epoch)
            : (hdr.context_epoch == app.active_owner_epoch);
        if (app.active_owner_conn_id != 0 &&
            conn_id >= app.active_owner_conn_id &&
            app.active_owner_pid == client_pid &&
            app.active_owner_session_id == hdr.session_id &&
            epoch_ok) {
            app.active_owner_conn_id = conn_id;
            return true;
        }
        if (is_valid_grace_reconnect_locked(conn_id, client_pid, hdr, allow_higher_epoch)) {
            app.active_owner_conn_id = conn_id;
            app.active_owner_pid = client_pid;
            app.active_owner_session_id = hdr.session_id;
            app.active_owner_epoch = hdr.context_epoch;
            // R501: Cancel any active voice/transcribing session immediately if focus moved to a different box or sensitive field!
            if (app.voice_listening.load(std::memory_order_acquire) ||
                app.voice_starting.load(std::memory_order_acquire) ||
                app.voice_transcribing.load(std::memory_order_acquire)) {
                bool still_same_voice = app.owner_ai_allowed &&
                    client_pid == app.voice_bound_pid_atomic.load(std::memory_order_acquire) &&
                    hdr.session_id == app.voice_bound_sid_atomic.load(std::memory_order_acquire) &&
                    hdr.context_epoch == app.voice_bound_epoch_atomic.load(std::memory_order_acquire);
                if (!still_same_voice) {
                    if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                        PostMessageW(h, WM_XINGYU_VOICE_CANCEL, 0, 0);
                    }
                }
            }
            clear_grace_locked();
            {
                std::lock_guard<std::mutex> lk(app.state_mu);
                app.ime_active_for_bar = true;
            }
            return true;
        }
        return false;
    };

    auto can_mutate_locked = [&](uint64_t conn_id, DWORD client_pid, const xingyu::ipc::RequestHeader& hdr) -> bool {
        if (conn_id == 0 || hdr.session_id == 0) return false;
        // W03 / W04D: Reject stale replaced conn_id or older epoch ONLY for the SAME (pid, session_id)!
        bool same_active_identity = (app.active_owner_pid == client_pid && app.active_owner_session_id == hdr.session_id);
        bool same_grace_identity = (app.grace_pid == client_pid && app.grace_session_id == hdr.session_id);
        if ((same_active_identity &&
             (hdr.context_epoch < app.active_owner_epoch ||
              (app.active_owner_conn_id != 0 && conn_id < app.active_owner_conn_id))) ||
            (app.active_owner_conn_id == 0 && same_grace_identity &&
             (hdr.context_epoch < app.grace_epoch || conn_id <= app.grace_min_conn_id))) {
            return false;
        }
        if (app.active_owner_conn_id == 0) {
            if (is_valid_grace_reconnect_locked(conn_id, client_pid, hdr)) {
                app.active_owner_conn_id = conn_id;
                app.active_owner_pid = client_pid;
                app.active_owner_session_id = hdr.session_id;
                app.active_owner_epoch = hdr.context_epoch;
                clear_grace_locked();
                {
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    app.ime_active_for_bar = true;
                }
                return true;
            }
            // W01: Require verified foreground for any non-grace ownership claim (blocks background process hijack!)
            if (!is_verified_foreground_locked(client_pid, hdr)) {
                return false;
            }
            if (app.grace_session_id != 0 && app.core && app.ffi.clear_composition) {
                app.ffi.clear_composition(app.core);
            }
            clear_grace_locked();
            clear_last_req_locked();
            app.pending_mouse_commits.clear();
            app.active_owner_notify_hwnd = nullptr;
            app.owner_ai_allowed = (hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) == 0;
            app.active_owner_conn_id = conn_id;
            app.active_owner_pid = client_pid;
            app.active_owner_session_id = hdr.session_id;
            app.active_owner_epoch = hdr.context_epoch;
            // R501: Cancel any active voice/transcribing session immediately if focus moved to a different box or sensitive field!
            if (app.voice_listening.load(std::memory_order_acquire) ||
                app.voice_starting.load(std::memory_order_acquire) ||
                app.voice_transcribing.load(std::memory_order_acquire)) {
                bool still_same_voice = app.owner_ai_allowed &&
                    client_pid == app.voice_bound_pid_atomic.load(std::memory_order_acquire) &&
                    hdr.session_id == app.voice_bound_sid_atomic.load(std::memory_order_acquire) &&
                    hdr.context_epoch == app.voice_bound_epoch_atomic.load(std::memory_order_acquire);
                if (!still_same_voice) {
                    if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                        PostMessageW(h, WM_XINGYU_VOICE_CANCEL, 0, 0);
                    }
                }
            }
            {
                std::lock_guard<std::mutex> lk(app.state_mu);
                app.ime_active_for_bar = true;
                app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
                app.last_policy_rev = 0;
            }
            if (app.core && app.ffi.set_host_draw_mode) {
                if (char* hjs = app.ffi.set_host_draw_mode(app.core, 0)) {
                    app.ffi.free_string(hjs);
                }
            }
            if (client_pid != app.last_focused_pid) {
                std::string proc_name = AppContext::GetPidProcessBasenameLower(client_pid);
                if (app.core && app.ffi.focus_app && !proc_name.empty()) {
                    if (char* fjs = app.ffi.focus_app(app.core, proc_name.c_str())) {
                        app.ffi.free_string(fjs);
                    }
                }
                app.last_focused_pid = client_pid;
            }
            return true;
        }
        if (app.active_owner_session_id == hdr.session_id &&
            app.active_owner_pid == client_pid &&
            hdr.context_epoch >= app.active_owner_epoch &&
            conn_id >= app.active_owner_conn_id) {
            bool epoch_advanced = (hdr.context_epoch > app.active_owner_epoch);
            if (epoch_advanced) {
                if (app.core && app.ffi.clear_composition) {
                    app.ffi.clear_composition(app.core);
                }
                {
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
                    app.last_policy_rev = 0;
                }
                if (app.core && app.ffi.set_host_draw_mode) {
                    if (char* hjs = app.ffi.set_host_draw_mode(app.core, 0)) {
                        app.ffi.free_string(hjs);
                    }
                }
                clear_last_req_locked();
                app.pending_mouse_commits.clear();
                app.owner_ai_allowed = (hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) == 0;
            }
            app.active_owner_conn_id = conn_id;
            app.active_owner_pid = client_pid;
            app.active_owner_epoch = hdr.context_epoch;
            return true;
        }
        // W01: Kernel-verified foreground PID + foreground thread auto-takeover!
        if (is_verified_foreground_locked(client_pid, hdr)) {
            bool switching_session = (app.active_owner_pid != client_pid || app.active_owner_session_id != hdr.session_id);
            bool switching_app = (app.active_owner_pid != 0 && app.active_owner_pid != client_pid);
            if (switching_session && app.core && app.ffi.clear_composition) {
                app.ffi.clear_composition(app.core);
            }
            clear_last_req_locked();
            app.pending_mouse_commits.clear();
            app.active_owner_notify_hwnd = nullptr;
            app.owner_ai_allowed = (hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) == 0;
            app.active_owner_conn_id = conn_id;
            app.active_owner_pid = client_pid;
            app.active_owner_session_id = hdr.session_id;
            app.active_owner_epoch = hdr.context_epoch;
            // R501: Cancel any active voice/transcribing session immediately if focus moved to a different box or sensitive field!
            if (app.voice_listening.load(std::memory_order_acquire) ||
                app.voice_starting.load(std::memory_order_acquire) ||
                app.voice_transcribing.load(std::memory_order_acquire)) {
                bool still_same_voice = app.owner_ai_allowed &&
                    client_pid == app.voice_bound_pid_atomic.load(std::memory_order_acquire) &&
                    hdr.session_id == app.voice_bound_sid_atomic.load(std::memory_order_acquire) &&
                    hdr.context_epoch == app.voice_bound_epoch_atomic.load(std::memory_order_acquire);
                if (!still_same_voice) {
                    if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                        PostMessageW(h, WM_XINGYU_VOICE_CANCEL, 0, 0);
                    }
                }
            }
            {
                std::lock_guard<std::mutex> lk(app.state_mu);
                app.ime_active_for_bar = true;
                if (switching_session) {
                    app.last_policy_rev = 0;
                    app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
                }
            }
            if (switching_session && app.core && app.ffi.set_host_draw_mode) {
                if (char* hjs = app.ffi.set_host_draw_mode(app.core, 0)) {
                    app.ffi.free_string(hjs);
                }
            }
            if (switching_app || client_pid != app.last_focused_pid) {
                std::string proc_name = AppContext::GetPidProcessBasenameLower(client_pid);
                if (app.core && app.ffi.focus_app && !proc_name.empty()) {
                    if (char* fjs = app.ffi.focus_app(app.core, proc_name.c_str())) {
                        app.ffi.free_string(fjs);
                    }
                }
                app.last_focused_pid = client_pid;
            }
            return true;
        }
        return false;
    };

    auto fill_authentic_flags_locked = [&](xingyu::ipc::DispatchResult& out) {
        if (!app.core || !app.ffi.get_snapshot_json) return;
        if (char* js = app.ffi.get_snapshot_json(app.core)) {
            JsonValue root;
            if (JsonParser(js).Parse(root) && root.IsObject()) {
                bool sw = root.Get("shift_switch") ? root.Get("shift_switch")->AsBool(true) : true;
                std::string cn_en = root.Get("cn_en_switch") ? root.Get("cn_en_switch")->AsString() : std::string();
                out.state_flags = app.ComputeStateFlags(root.Get("snapshot"), sw, cn_en, app.IsPidInNonInlineApps(app.active_owner_pid));
                if (auto* rv = root.Get("revision")) out.state_revision = static_cast<uint32_t>(rv->AsNumber(0));
            }
            app.ffi.free_string(js);
        }
    };

    auto publish_from_ffi_locked = [&](const xingyu::ipc::RequestHeader& hdr, const char* js, xingyu::ipc::DispatchResult& out, bool force_snapshot, bool update_policy, bool force_publish) {
        if (!js) return;
        std::string raw(js);
        JsonValue root;
        if (!JsonParser(raw).Parse(root) || !root.IsObject()) return;
        if (auto* hv = root.Get("handled")) out.handled = hv->AsBool(false);
        if (auto* cv = root.Get("commit"); cv && !cv->IsNull()) out.commit_utf8 = cv->AsString();
        if (auto* rv = root.Get("revision")) out.state_revision = static_cast<uint32_t>(rv->AsNumber(0));
        bool shift_sw = root.Get("shift_switch") ? root.Get("shift_switch")->AsBool(true) : true;
        std::string cn_en = root.Get("cn_en_switch") ? root.Get("cn_en_switch")->AsString() : std::string();
        const JsonValue* snap_val = root.Get("snapshot");
        auto pol = static_cast<xingyu::ipc::UiPolicy>(hdr.ui_policy);
        bool parse_cands = (pol != xingyu::ipc::UiPolicy::HostDraw);
        auto snap = ParseSnapshotObj(snap_val, parse_cands);
        snap.revision = out.state_revision;
        auto bar = AppContext::ParseBarStatus(snap_val);
        out.is_composing = snap.is_composing;
        out.state_flags = app.ComputeStateFlags(snap_val, shift_sw, cn_en, app.IsPidInNonInlineApps(app.active_owner_pid));
        if (out.is_composing && snap_val && snap_val->IsObject()) {
            if (auto* pv = snap_val->Get("preedit")) out.preedit_utf8 = pv->AsString();
        }
        bool want_snap = force_snapshot ||
            (hdr.flags & xingyu::ipc::kReqFlagWantSnapshot) != 0 ||
            (out.is_composing && (pol == xingyu::ipc::UiPolicy::Unknown || pol == xingyu::ipc::UiPolicy::HostDraw));
        if (want_snap) {
            out.snapshot_json = ExtractTopLevelJsonFieldRaw(raw, "snapshot");
        }
        // IPC07: Monotonic publication under tx_mu guarantees zero out-of-order overwrites!
        if (force_publish || out.state_revision == 0 || out.state_revision >= app.last_published_rev) {
            if (out.state_revision > 0) {
                app.last_published_rev = out.state_revision;
                app.last_published_rev_atomic.store(out.state_revision, std::memory_order_release);
            }
            app.shared_state.Publish(out.state_flags, out.is_composing, out.state_revision, app.active_owner_session_id, app.active_owner_pid);
            std::lock_guard<std::mutex> lk(app.state_mu);
            app.demo_mode = false;
            if (!out.is_composing) {
                // P0-05: Reset HostDraw -> Unknown so idle floating bar restores, but keep ServerDraw sticky across words!
                if (app.active_ui_policy == xingyu::ipc::UiPolicy::HostDraw) {
                    app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
                    app.in_host_draw_atomic.store(false, std::memory_order_release);
                }
            } else if (update_policy) {
                app.active_ui_policy = pol;
                app.in_host_draw_atomic.store(pol == xingyu::ipc::UiPolicy::HostDraw, std::memory_order_release);
            }
            app.pending_state = std::move(snap);
            app.pending_state_rev = out.state_revision;
            app.pending_bar_status = bar;
        }
    };

    // P0-03: Start Named Pipe IPC v2 server and fail closed if another instance already owns the pipe!
    bool pipe_ok = app.pipe.Start([&](uint64_t conn_id, DWORD client_pid, const xingyu::ipc::RequestHeader& hdr, const std::vector<uint8_t>& payload) -> xingyu::ipc::DispatchResult {
        xingyu::ipc::DispatchResult out{};
        auto type = static_cast<xingyu::ipc::MsgType>(hdr.type);
        // Admin/Studio control messages permitted with session_id == 0
        if (type == xingyu::ipc::MsgType::Ping) {
            // WIN04: Completely lock-free Ping guarantees <1ms installer/health responsiveness even during Rime warmup!
            out.handled = true;
            out.state_flags |= xingyu::ipc::kRespFlagCapGracefulFlush | xingyu::ipc::kRespFlagCapKeyWithCaret;
            out.state_revision = app.last_published_rev_atomic.load(std::memory_order_acquire);
            return out;
        }
        if (type == xingyu::ipc::MsgType::ShowDemo) {
            if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                PostMessageW(h, WM_XINGYU_SHOW_DEMO, 0, 0);
            }
            out.handled = true;
            return out;
        }
        if (type == xingyu::ipc::MsgType::FlushUserFreq || type == xingyu::ipc::MsgType::GracefulShutdown) {
            // APP01-B / WIN02-E: Hold tx_mu across shutdown freeze, synchronous flush, and WM_CLOSE delivery!
            // Once GracefulShutdown succeeds, shutting_down stays permanently true (idempotent on duplicate calls,
            // never re-running flush or clearing shutting_down so NO new writes can sneak in before process exit!).
            bool ok = false;
            {
                std::lock_guard<std::mutex> tx(app.tx_mu);
                if (app.shutting_down.load(std::memory_order_acquire)) {
                    out.handled = (type == xingyu::ipc::MsgType::GracefulShutdown);
                    return out;
                }
                if (type == xingyu::ipc::MsgType::GracefulShutdown) {
                    app.shutting_down.store(true, std::memory_order_release);
                }
                if (app.core && app.ffi.flush_user_freq) {
                    ok = (app.ffi.flush_user_freq(app.core) != 0);
                }
                if (type == xingyu::ipc::MsgType::GracefulShutdown) {
                    if (ok) {
                        HWND h = app.host_hwnd.load(std::memory_order_acquire);
                        if (!h || PostMessageW(h, WM_CLOSE, 0, 0) == FALSE) {
                            ok = false;
                            app.shutting_down.store(false, std::memory_order_release);
                        }
                    } else {
                        app.shutting_down.store(false, std::memory_order_release);
                    }
                }
            }
            out.handled = ok;
            return out;
        }

        if (type == xingyu::ipc::MsgType::ReplaceUserFreq) {
            bool ok = false;
            {
                std::lock_guard<std::mutex> tx(app.tx_mu);
                if (app.shutting_down.load(std::memory_order_acquire)) {
                    out.handled = false;
                    return out;
                }
                if (app.core && app.ffi.candidate_action) {
                    if (char* js = app.ffi.candidate_action(app.core, "replace_user_freq_from_disk", "", "", "", 1, "")) {
                        JsonValue root;
                        ok = JsonParser(js).Parse(root) && root.IsObject() && root.Get("ok") && root.Get("ok")->AsBool(false);
                        app.ffi.free_string(js);
                    }
                }
            }
            out.handled = ok;
            return out;
        }

        if (type == xingyu::ipc::MsgType::MergeE2eeUserdb) {
            // SYNC06 + R5-08 + R7-12: Atomically merge Studio's staged E2EE userdb with live in-memory typing
            // under tx_mu, forwarding IPC-bound `tx_id` so stale/cancelled stages can NEVER commit!
            bool committed = false;
            bool reload_failed = false;
            std::string tx_id(reinterpret_cast<const char*>(payload.data()), payload.size());
            // R8-11: Reject empty/whitespace IPC 23 payload immediately before touching stage or FFI!
            auto has_non_ws = [](const std::string& s) {
                for (unsigned char c : s) {
                    if (c > ' ') return true;
                }
                return false;
            };
            if (!has_non_ws(tx_id)) {
                out.handled = false;
                return out;
            }
            {
                std::lock_guard<std::mutex> tx(app.tx_mu);
                if (app.shutting_down.load(std::memory_order_acquire)) {
                    out.handled = false;
                    return out;
                }
                if (app.core && app.ffi.candidate_action) {
                    if (char* js = app.ffi.candidate_action(app.core, "merge_e2ee_userdb_stage", "", "", tx_id.c_str(), 1, "")) {
                        JsonValue root;
                        if (JsonParser(js).Parse(root) && root.IsObject()) {
                            bool ok = root.Get("ok") && root.Get("ok")->AsBool(false);
                            committed = root.Get("committed") ? root.Get("committed")->AsBool(ok) : ok;
                            reload_failed = root.Get("extra_dict_reload_failed") && root.Get("extra_dict_reload_failed")->AsBool(false);
                        }
                        app.ffi.free_string(js);
                    }
                }
            }
            out.handled = committed;
            if (reload_failed) {
                out.state_flags |= xingyu::ipc::kRespFlagExtraDictReloadFailed;
            }
            return out;
        }

        if (type == xingyu::ipc::MsgType::ForgetOrClearLearned) {
            // R5-07: Execute forget (non-empty UTF-8 payload) or clear-all (empty payload) atomically
            // inside `app.tx_mu` so zero concurrent typing is lost between flush and reload!
            bool ok = false;
            std::string word(reinterpret_cast<const char*>(payload.data()), payload.size());
            {
                std::lock_guard<std::mutex> tx(app.tx_mu);
                if (app.shutting_down.load(std::memory_order_acquire)) {
                    out.handled = false;
                    return out;
                }
                if (app.core && app.ffi.candidate_action) {
                    const char* act = word.empty() ? "clear_learned_data" : "forget_learned_word";
                    if (char* js = app.ffi.candidate_action(app.core, act, "", "", word.c_str(), 1, "")) {
                        JsonValue root;
                        ok = JsonParser(js).Parse(root) && root.IsObject() && root.Get("ok") && root.Get("ok")->AsBool(false);
                        app.ffi.free_string(js);
                    }
                }
            }
            out.handled = ok;
            return out;
        }

        if (type == xingyu::ipc::MsgType::VoiceControl) {
            // A22 + N14 + R307: Authoritative voice runtime & LAN relay control inside XingYuServer!
            // Run blocking Sherpa/llama unload OUTSIDE tx_mu so TSF keystroke IPC is NEVER stalled!
            std::string cmd(reinterpret_cast<const char*>(payload.data()), payload.size());
            XingYuHandle* c = nullptr;
            {
                std::lock_guard<std::mutex> tx(app.tx_mu);
                if (!app.shutting_down.load(std::memory_order_acquire) && app.core) {
                    c = app.core;
                    app.active_voice_ffi_calls.fetch_add(1, std::memory_order_acq_rel);
                }
            }
            if (!c) {
                out.handled = false;
                return out;
            }
            struct ActiveGuard {
                std::atomic<uint32_t>& counter;
                ~ActiveGuard() { counter.fetch_sub(1, std::memory_order_acq_rel); }
            } guard{ app.active_voice_ffi_calls };

            bool ok = false;
            if (cmd == "unload_caches") {
                if (app.ffi.voice_stop_server_json) {
                    if (char* js = app.ffi.voice_stop_server_json(c)) {
                        JsonValue r;
                        if (JsonParser(js).Parse(r) && r.IsObject()) {
                            if (auto* ov = r.Get("ok")) ok = ov->AsBool(false);
                        }
                        app.ffi.free_string(js);
                    }
                }
            } else if (cmd == "lan_relay_start") {
                std::lock_guard<std::mutex> rlk(app.voice_relay_mu);
                // R307 + A22: Confirm reload succeeded AND persisted `lan_relay_enabled` is STILL true before binding!
                bool reloaded = false;
                bool live_enabled = false;
                {
                    std::lock_guard<std::mutex> tx(app.tx_mu);
                    if (app.core && app.ffi.reload_settings) {
                        reloaded = (app.ffi.reload_settings(app.core) != 0);
                    }
                    if (reloaded && app.core && app.ffi.get_settings_json) {
                        if (char* sjs = app.ffi.get_settings_json(app.core)) {
                            JsonValue sroot;
                            if (JsonParser(sjs).Parse(sroot) && sroot.IsObject()) {
                                if (const JsonValue* v = sroot.Get("voice")) {
                                    if (v->IsObject()) {
                                        if (auto* ev = v->Get("lan_relay_enabled")) {
                                            live_enabled = ev->AsBool(false);
                                        }
                                    }
                                }
                            }
                            app.ffi.free_string(sjs);
                        }
                    }
                }
                if (reloaded && live_enabled && app.ffi.voice_start_lan_relay_json) {
                    if (char* js = app.ffi.voice_start_lan_relay_json(c)) {
                        JsonValue r;
                        if (JsonParser(js).Parse(r) && r.IsObject()) {
                            if (auto* ov = r.Get("ok")) ok = ov->AsBool(false);
                        }
                        app.ffi.free_string(js);
                    }
                    app.voice_lan_relay_running = ok;
                } else {
                    ok = false;
                }
            } else if (cmd == "lan_relay_stop") {
                std::lock_guard<std::mutex> rlk(app.voice_relay_mu);
                {
                    std::lock_guard<std::mutex> tx(app.tx_mu);
                    if (app.core && app.ffi.reload_settings) app.ffi.reload_settings(app.core);
                }
                // N21: Parse actual stop JSON result & verify relay is confirmed stopped; return error on failure!
                bool stopped_ok = false;
                if (app.ffi.voice_stop_lan_relay_json) {
                    if (char* js = app.ffi.voice_stop_lan_relay_json(c)) {
                        JsonValue r;
                        if (JsonParser(js).Parse(r) && r.IsObject()) {
                            bool json_ok = r.Get("ok") && r.Get("ok")->AsBool(false);
                            bool still_running = false;
                            if (const JsonValue* st = r.Get("status")) {
                                if (st->IsObject()) {
                                    if (const JsonValue* rr = st->Get("lan_relay_running")) {
                                        still_running = rr->AsBool(false);
                                    }
                                }
                            }
                            stopped_ok = json_ok && !still_running;
                        }
                        app.ffi.free_string(js);
                    }
                }
                if (stopped_ok) {
                    app.voice_lan_relay_running = false;
                }
                ok = stopped_ok;
            }
            out.handled = ok;
            return out;
        }

        if (type == xingyu::ipc::MsgType::ReloadSettings) {
            // PERF-02 + UP04: Run potentially slow settings/extra-dict reload OUTSIDE app.tx_mu so keystrokes
            // are NEVER stalled, then synchronously refresh hotkeys/W06 under tx_mu before replying!
            XingYuHandle* c = nullptr;
            {
                std::lock_guard<std::mutex> tx(app.tx_mu);
                if (!app.shutting_down.load(std::memory_order_acquire) && app.core && app.ffi.reload_settings) {
                    c = app.core;
                    app.active_voice_ffi_calls.fetch_add(1, std::memory_order_acq_rel);
                }
            }
            if (!c) {
                out.handled = false;
                return out;
            }
            struct ActiveReloadGuard {
                std::atomic<uint32_t>& counter;
                ~ActiveReloadGuard() { counter.fetch_sub(1, std::memory_order_acq_rel); }
            } guard{ app.active_voice_ffi_calls };
            bool ok = (app.ffi.reload_settings(c) != 0);
            if (ok) {
                std::lock_guard<std::mutex> tx(app.tx_mu);
                if (!app.shutting_down.load(std::memory_order_acquire) && app.core) {
                    // D2: Synchronously update W06 ai_trigger_packed and SharedHotkeyTable under tx_mu
                    app.SyncHotkeysFromCoreLocked();
                }
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_RELOAD_SETTINGS, 0, 0);
                    PostMessageW(h, WM_XINGYU_AI_WAKE, 0, 0);
                }
            }
            out.handled = ok;
            return out;
        }

        std::lock_guard<std::mutex> tx(app.tx_mu);
        if (app.shutting_down.load(std::memory_order_acquire)) {
            out.handled = false;
            return out;
        }

        if (type == xingyu::ipc::MsgType::ShowTrayMenu) {
            bool authorized = is_owner_locked(conn_id, client_pid, hdr) ||
                (client_pid != 0 && app.active_owner_pid != 0 && client_pid == app.active_owner_pid) ||
                is_verified_foreground_locked(client_pid, hdr) ||
                AppContext::IsTrustedWindowsShellHost(client_pid);
            if (!authorized) {
                out.handled = false;
                return out;
            }
            POINT pt{ 0, 0 };
            if (payload.size() == sizeof(xingyu::ipc::PointPayload)) {
                xingyu::ipc::PointPayload pp{};
                std::memcpy(&pp, payload.data(), sizeof(pp));
                pt.x = pp.x;
                pt.y = pp.y;
            }
            {
                std::lock_guard<std::mutex> lk(app.tray_pt_mu);
                app.pending_tray_pt = pt;
            }
            if (!app.tray_menu_pending.exchange(true)) {
                HWND h = app.host_hwnd.load(std::memory_order_acquire);
                if (!h || !PostMessageW(h, WM_XINGYU_SHOW_TRAY_MENU, 0, 0)) {
                    app.tray_menu_pending.store(false);
                    out.handled = false;
                    return out;
                }
            }
            out.handled = true;
            return out;
        }

        if (type == xingyu::ipc::MsgType::OpenSettings) {
            // SEC02: Require active IME owner, verified foreground PID, or canonical Windows system LangBar host
            // and coalesce burst requests to prevent unauthorized background launches or process DoS.
            bool authorized = is_owner_locked(conn_id, client_pid, hdr) ||
                (client_pid != 0 && app.active_owner_pid != 0 && client_pid == app.active_owner_pid) ||
                is_verified_foreground_locked(client_pid, hdr) ||
                AppContext::IsTrustedWindowsShellHost(client_pid);
            if (!authorized) {
                out.handled = false;
                return out;
            }
            if (!app.open_settings_pending.exchange(true)) {
                // IPC01: Roll back pending flag & return handled=false if PostMessageW fails!
                HWND h = app.host_hwnd.load(std::memory_order_acquire);
                if (!h || !PostMessageW(h, WM_XINGYU_OPEN_SETTINGS, 0, 0)) {
                    app.open_settings_pending.store(false);
                    out.handled = false;
                    return out;
                }
            }
            out.handled = true;
            return out;
        }

        if (type == xingyu::ipc::MsgType::UpdateCaretRect && payload.size() == sizeof(xingyu::ipc::RectPayload)) {
            if (!is_owner_locked(conn_id, client_pid, hdr)) { out.handled = false; return out; }
            xingyu::ipc::RectPayload rp{};
            std::memcpy(&rp, payload.data(), sizeof(rp));
            if (rp.left != 0 || rp.top != 0 || rp.right != 0 || rp.bottom != 0) {
                bool should_redraw = false;
                {
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    bool changed = (std::abs(app.pending_rect.left - rp.left) >= 2 ||
                        std::abs(app.pending_rect.top - rp.top) >= 2 ||
                        std::abs(app.pending_rect.bottom - rp.bottom) >= 2);
                    app.pending_rect = { rp.left, rp.top, rp.right, rp.bottom };
                    app.has_pending_rect = true;
                    // Never trigger a pre-KeyDown empty repaint; only move live composing window when caret actually moved!
                    should_redraw = app.pending_state.is_composing && changed;
                }
                if (should_redraw) {
                    app.PostUiUpdate();
                }
            }
            out.handled = true;
            return out;
        }
        if (type == xingyu::ipc::MsgType::RegisterNotifyHwnd && payload.size() == sizeof(uint64_t)) {
            if (!is_owner_locked(conn_id, client_pid, hdr)) { out.handled = false; return out; }
            uint64_t raw_h = 0;
            std::memcpy(&raw_h, payload.data(), sizeof(raw_h));
            HWND nh = reinterpret_cast<HWND>(static_cast<uintptr_t>(raw_h));
            DWORD hpid = 0;
            if (nh && IsWindow(nh) && GetWindowThreadProcessId(nh, &hpid) && (client_pid == 0 || hpid == client_pid)) {
                app.active_owner_notify_hwnd = nh;
                out.handled = true;
            } else {
                out.handled = false;
            }
            return out;
        }
        if (type == xingyu::ipc::MsgType::DrainPendingCommit) {
            if (!is_owner_locked(conn_id, client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            // W12: Pop only entries explicitly acknowledged by client; return next unacked commit without dropping!
            uint64_t ack_seq = 0;
            if (payload.size() == sizeof(xingyu::ipc::DrainCommitPayload)) {
                xingyu::ipc::DrainCommitPayload dp{};
                std::memcpy(&dp, payload.data(), sizeof(dp));
                ack_seq = dp.ack_commit_seq;
            }
            while (!app.pending_mouse_commits.empty()) {
                const auto& f = app.pending_mouse_commits.front();
                if (f.session_id != hdr.session_id || f.epoch != hdr.context_epoch || f.seq <= ack_seq) {
                    app.pending_mouse_commits.pop_front();
                } else {
                    break;
                }
            }
            if (!app.pending_mouse_commits.empty()) {
                const auto& next = app.pending_mouse_commits.front();
                uint64_t next_seq = next.seq;
                std::string next_text = next.utf8;
                if (app.core && app.ffi.get_snapshot_json) {
                    if (char* js = app.ffi.get_snapshot_json(app.core)) {
                        publish_from_ffi_locked(hdr, js, out, false, false, true);
                        app.ffi.free_string(js);
                    }
                }
                out.commit_utf8 = std::move(next_text);
                out.snapshot_json = "{\"commit_seq\":" + std::to_string(next_seq) + "}";
                out.handled = true;
            } else {
                fill_authentic_flags_locked(out);
                out.handled = false;
            }
            return out;
        }
        if (type == xingyu::ipc::MsgType::FocusIn) {
            if (hdr.session_id == 0) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            // W03 / W04D: Reject stale FocusIn ONLY for the SAME (pid, session_id) with older epoch or older replaced conn_id
            bool same_active_identity = (app.active_owner_pid == client_pid && app.active_owner_session_id == hdr.session_id);
            bool same_grace_identity = (app.grace_pid == client_pid && app.grace_session_id == hdr.session_id);
            if ((same_active_identity &&
                 (hdr.context_epoch < app.active_owner_epoch ||
                  (app.active_owner_conn_id != 0 && conn_id < app.active_owner_conn_id))) ||
                (app.active_owner_conn_id == 0 && same_grace_identity &&
                 (hdr.context_epoch < app.grace_epoch || conn_id <= app.grace_min_conn_id))) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            bool active_same_refresh = (app.active_owner_conn_id != 0 &&
                app.active_owner_pid == client_pid &&
                app.active_owner_session_id == hdr.session_id &&
                hdr.context_epoch == app.active_owner_epoch);
            bool grace_reconnect = is_valid_grace_reconnect_locked(conn_id, client_pid, hdr);
            bool is_reconnect = active_same_refresh || grace_reconnect;

            // W01: Block ANY non-foreground background window from stealing ownership or clobbering
            // global ascii_mode via FocusIn (both while composing AND when idle!).
            if (!is_reconnect && !is_verified_foreground_locked(client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            // FG01: While an active composition or unacked mouse commit exists in the SAME PID,
            // reject legacy FocusIn (lacking kReqFlagForegroundThread proof) from a different session
            // so a background STA thread cannot wipe the focused thread's composition; real KeyDown still takes over!
            if (!is_reconnect && (hdr.flags & xingyu::ipc::kReqFlagForegroundThread) == 0) {
                bool owner_busy = !app.pending_mouse_commits.empty();
                if (!owner_busy) {
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    owner_busy = app.pending_state.is_composing;
                }
                bool same_pid_other_active = (app.active_owner_conn_id != 0 &&
                    app.active_owner_pid == client_pid &&
                    app.active_owner_session_id != hdr.session_id);
                bool same_pid_other_grace = (app.active_owner_conn_id == 0 &&
                    app.grace_session_id != 0 &&
                    GetTickCount64() <= app.grace_deadline_tick &&
                    app.grace_pid == client_pid &&
                    app.grace_session_id != hdr.session_id);
                if (owner_busy && (same_pid_other_active || same_pid_other_grace)) {
                    fill_authentic_flags_locked(out);
                    out.handled = false;
                    return out;
                }
            }
            clear_grace_locked();
            if (!is_reconnect) {
                if (app.core && app.ffi.clear_composition) {
                    app.ffi.clear_composition(app.core);
                }
                clear_last_req_locked();
                app.pending_mouse_commits.clear();
                app.active_owner_notify_hwnd = nullptr;
                app.owner_ai_allowed = (hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) == 0;
                std::lock_guard<std::mutex> lk(app.state_mu);
                app.last_policy_rev = 0;
                app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
            } else if ((hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) != 0) {
                app.owner_ai_allowed = false;
            }
            if (!is_reconnect && app.core && app.ffi.set_host_draw_mode) {
                if (char* hjs = app.ffi.set_host_draw_mode(app.core, 0)) {
                    app.ffi.free_string(hjs);
                }
            }
            app.active_owner_conn_id = conn_id;
            app.active_owner_pid = client_pid;
            app.active_owner_session_id = hdr.session_id;
            app.active_owner_epoch = hdr.context_epoch;
            // R501: Cancel any active voice/transcribing session immediately if focus moved to a different box or sensitive field!
            if (app.voice_listening.load(std::memory_order_acquire) ||
                app.voice_starting.load(std::memory_order_acquire) ||
                app.voice_transcribing.load(std::memory_order_acquire)) {
                bool still_same_voice = app.owner_ai_allowed &&
                    client_pid == app.voice_bound_pid_atomic.load(std::memory_order_acquire) &&
                    hdr.session_id == app.voice_bound_sid_atomic.load(std::memory_order_acquire) &&
                    hdr.context_epoch == app.voice_bound_epoch_atomic.load(std::memory_order_acquire);
                if (!still_same_voice) {
                    if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                        PostMessageW(h, WM_XINGYU_VOICE_CANCEL, 0, 0);
                    }
                }
            }
            {
                std::lock_guard<std::mutex> lk(app.state_mu);
                app.ime_active_for_bar = true;
            }
            if (!is_reconnect) {
                app.last_focused_pid = client_pid;
                std::string proc_name(reinterpret_cast<const char*>(payload.data()), payload.size());
                if (app.core && app.ffi.focus_app) {
                    if (char* js = app.ffi.focus_app(app.core, proc_name.c_str())) {
                        publish_from_ffi_locked(hdr, js, out, false, false, true);
                        app.ffi.free_string(js);
                    }
                }
            } else if (app.core && app.ffi.get_snapshot_json) {
                if (char* js = app.ffi.get_snapshot_json(app.core)) {
                    publish_from_ffi_locked(hdr, js, out, false, false, false);
                    app.ffi.free_string(js);
                }
            }
            out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
            out.handled = true;
            app.PostUiUpdate();
            return out;
        }
        if (type == xingyu::ipc::MsgType::FocusOut || type == xingyu::ipc::MsgType::CancelComposition) {
            // IPC01B / W03 / FG02 / FG07: Capture pre-reconnect epoch BEFORE is_owner_locked so grace-period
            // higher-epoch CancelComposition ALWAYS detects epoch advance and resets owner_ai_allowed cleanly!
            uint32_t prev_epoch = (app.active_owner_conn_id != 0) ? app.active_owner_epoch : app.grace_epoch;
            if (is_owner_locked(conn_id, client_pid, hdr, true)) {
                if (app.core && app.ffi.clear_composition) {
                    app.ffi.clear_composition(app.core);
                }
                {
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
                    app.last_policy_rev = 0;
                }
                clear_last_req_locked();
                // R3-14: Only discard pending mouse commits on FocusOut or real epoch advance (not same-epoch CancelComposition!)
                if (type == xingyu::ipc::MsgType::FocusOut || hdr.context_epoch > prev_epoch) {
                    app.pending_mouse_commits.clear();
                }
                if (type == xingyu::ipc::MsgType::FocusOut) {
                    // FG02 + R501: Clear owner identity BEFORE publish_from_ffi_locked & cancel any active voice session!
                    if (app.voice_listening.load(std::memory_order_acquire) ||
                        app.voice_starting.load(std::memory_order_acquire) ||
                        app.voice_transcribing.load(std::memory_order_acquire)) {
                        if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                            PostMessageW(h, WM_XINGYU_VOICE_CANCEL, 0, 0);
                        }
                    }
                    clear_grace_locked();
                    app.active_owner_conn_id = 0;
                    app.active_owner_pid = 0;
                    app.active_owner_session_id = 0;
                    app.active_owner_epoch = 0;
                    app.active_owner_notify_hwnd = nullptr;
                    app.owner_ai_allowed = true;
                    if (app.core && app.ffi.set_host_draw_mode) {
                        if (char* hjs = app.ffi.set_host_draw_mode(app.core, 0)) {
                            app.ffi.free_string(hjs);
                        }
                    }
                } else {
                    // W03 / FG07 / R601: Atomically advance active_owner_epoch, update AI policy, and cancel any bound voice/transcribing session!
                    bool blocked = (hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) != 0;
                    if (hdr.context_epoch > prev_epoch) {
                        app.active_owner_epoch = hdr.context_epoch;
                        app.owner_ai_allowed = !blocked;
                        if (app.core && app.ffi.set_host_draw_mode) {
                            if (char* hjs = app.ffi.set_host_draw_mode(app.core, 0)) {
                                app.ffi.free_string(hjs);
                            }
                        }
                    } else if (blocked) {
                        app.owner_ai_allowed = false;
                    }
                    if ((hdr.context_epoch > prev_epoch || blocked) &&
                        (app.voice_listening.load(std::memory_order_acquire) ||
                         app.voice_starting.load(std::memory_order_acquire) ||
                         app.voice_transcribing.load(std::memory_order_acquire))) {
                        if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                            PostMessageW(h, WM_XINGYU_VOICE_CANCEL, 0, 0);
                        }
                    }
                }
                if (app.core && app.ffi.get_snapshot_json) {
                    if (char* js = app.ffi.get_snapshot_json(app.core)) {
                        publish_from_ffi_locked(hdr, js, out, false, false, true);
                        app.ffi.free_string(js);
                    }
                }
                if (type == xingyu::ipc::MsgType::CancelComposition) {
                    out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
                }
                app.PostUiUpdate();
                if (type == xingyu::ipc::MsgType::FocusOut) {
                    if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                        PostMessageW(h, WM_XINGYU_BAR_MAYBE_HIDE, 0, 0);
                    }
                }
                out.handled = true;
            } else {
                fill_authentic_flags_locked(out);
                out.handled = false;
            }
            return out;
        }
        if (type == xingyu::ipc::MsgType::SetUiPolicy) {
            if (!is_owner_locked(conn_id, client_pid, hdr)) { out.handled = false; return out; }
            uint32_t target_rev = 0;
            if (payload.size() == sizeof(uint32_t)) {
                std::memcpy(&target_rev, payload.data(), sizeof(target_rev));
            }
            auto pol = static_cast<xingyu::ipc::UiPolicy>(hdr.ui_policy);
            bool accepted = false;
            bool need_redraw = false;
            {
                std::lock_guard<std::mutex> lk(app.state_mu);
                if (target_rev == 0 || target_rev >= app.last_policy_rev) {
                    auto prev = app.active_ui_policy;
                    app.last_policy_rev = target_rev;
                    app.active_ui_policy = pol;
                    app.in_host_draw_atomic.store(pol == xingyu::ipc::UiPolicy::HostDraw, std::memory_order_release);
                    accepted = true;
                    // W14: Redraw on ANY policy transition (including Unknown -> ServerDraw!)
                    need_redraw = (prev != pol);
                }
            }
            if (accepted && app.core && app.ffi.set_host_draw_mode) {
                if (char* hjs = app.ffi.set_host_draw_mode(app.core, pol == xingyu::ipc::UiPolicy::HostDraw ? 1 : 0)) {
                    // R2-04 + R3-04: Always pass force_snapshot=true (param #4) so HostDraw->ServerDraw fallback refreshes candidates/revision!
                    publish_from_ffi_locked(hdr, hjs, out, true, false, true);
                    app.ffi.free_string(hjs);
                    need_redraw = true;
                }
            }
            if (accepted && need_redraw) {
                app.PostUiUpdate();
            }
            out.handled = accepted;
            return out;
        }
        if (type == xingyu::ipc::MsgType::GetSnapshot && app.core && app.ffi.get_snapshot_json) {
            // IPC05: Reject cross-context snapshot snooping from non-owner connections/sessions/epochs
            if (!is_owner_locked(conn_id, client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.is_composing = false;
                out.handled = false;
                return out;
            }
            if (char* js = app.ffi.get_snapshot_json(app.core)) {
                publish_from_ffi_locked(hdr, js, out, true, false, false);
                app.ffi.free_string(js);
                out.handled = true;
            }
            return out;
        }
        if (type == xingyu::ipc::MsgType::SelectCandidate &&
            (payload.size() == sizeof(xingyu::ipc::SelectCandidatePayload) || payload.size() == sizeof(int32_t)) &&
            app.core && (app.ffi.select_candidate_rev || app.ffi.select_candidate)) {
            // W01F: SelectCandidate is ONLY valid for the exact current owner (or valid grace reconnect);
            // never allow a stale host Finalize callback from another thread to hijack ownership and wipe composition!
            if (!is_owner_locked(conn_id, client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            int32_t idx = 0;
            uint32_t exp_rev = 0;
            if (payload.size() == sizeof(xingyu::ipc::SelectCandidatePayload)) {
                xingyu::ipc::SelectCandidatePayload sp{};
                std::memcpy(&sp, payload.data(), sizeof(sp));
                idx = sp.index;
                exp_rev = sp.expected_revision;
            } else {
                std::memcpy(&idx, payload.data(), sizeof(idx));
            }
            char* js = app.ffi.select_candidate_rev
                ? app.ffi.select_candidate_rev(app.core, idx, exp_rev)
                : app.ffi.select_candidate(app.core, idx);
            if (js) {
                publish_from_ffi_locked(hdr, js, out, false, true, false);
                app.ffi.free_string(js);
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
                }
            }
            if (!app.pending_mouse_commits.empty()) {
                out.state_flags |= xingyu::ipc::kRespFlagPendingCommit;
            }
            out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
            return out;
        }
        if (type == xingyu::ipc::MsgType::ShiftTap && app.core && app.ffi.shift_tap) {
            if (!can_mutate_locked(conn_id, client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            if (char* js = app.ffi.shift_tap(app.core)) {
                publish_from_ffi_locked(hdr, js, out, false, true, false);
                app.ffi.free_string(js);
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
                }
            }
            if (!app.pending_mouse_commits.empty()) {
                out.state_flags |= xingyu::ipc::kRespFlagPendingCommit;
            }
            out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
            return out;
        }
        if (type == xingyu::ipc::MsgType::CtrlTap && app.core && (app.ffi.ctrl_tap || app.ffi.toggle_mode)) {
            if (!can_mutate_locked(conn_id, client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            char* js = app.ffi.ctrl_tap ? app.ffi.ctrl_tap(app.core) : app.ffi.toggle_mode(app.core, 0);
            if (js) {
                publish_from_ffi_locked(hdr, js, out, false, true, false);
                app.ffi.free_string(js);
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
                }
            }
            if (!app.pending_mouse_commits.empty()) {
                out.state_flags |= xingyu::ipc::kRespFlagPendingCommit;
            }
            out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
            return out;
        }
        if (type == xingyu::ipc::MsgType::ToggleMode && payload.size() == sizeof(uint32_t) &&
            app.core && app.ffi.toggle_mode) {
            if (!can_mutate_locked(conn_id, client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            uint32_t cmd = 0;
            std::memcpy(&cmd, payload.data(), sizeof(cmd));
            if (char* js = app.ffi.toggle_mode(app.core, cmd)) {
                publish_from_ffi_locked(hdr, js, out, false, true, false);
                app.ffi.free_string(js);
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
                }
            }
            if (!app.pending_mouse_commits.empty()) {
                out.state_flags |= xingyu::ipc::kRespFlagPendingCommit;
            }
            out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
            return out;
        }
        if ((type == xingyu::ipc::MsgType::KeyDown || type == xingyu::ipc::MsgType::KeyUp) &&
            (payload.size() == sizeof(xingyu::ipc::KeyPayload) || payload.size() == sizeof(xingyu::ipc::KeyWithCaretPayload)) &&
            app.core) {
            // W04B / W04C: Replay cached DispatchResult ONLY for the exact active owner (same pid/session/epoch
            // with conn_id >= active_owner_conn_id) or a valid grace reconnect, atomically migrating
            // active_owner_conn_id to the new pipe before returning so old disconnect callbacks cannot arm grace!
            bool eligible_for_replay =
                (app.active_owner_conn_id != 0 &&
                 app.active_owner_pid == client_pid &&
                 app.active_owner_session_id == hdr.session_id &&
                 app.active_owner_epoch == hdr.context_epoch &&
                 conn_id >= app.active_owner_conn_id) ||
                is_valid_grace_reconnect_locked(conn_id, client_pid, hdr);
            if (eligible_for_replay &&
                hdr.seq != 0 &&
                app.last_req_pid == client_pid &&
                app.last_req_session_id == hdr.session_id &&
                app.last_req_epoch == hdr.context_epoch) {
                if (hdr.seq < app.last_req_seq) {
                    fill_authentic_flags_locked(out);
                    out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
                    out.handled = false;
                    return out;
                }
                if (hdr.seq == app.last_req_seq) {
                    app.active_owner_conn_id = conn_id;
                    app.active_owner_pid = client_pid;
                    app.active_owner_session_id = hdr.session_id;
                    app.active_owner_epoch = hdr.context_epoch;
                    clear_grace_locked();
                    return app.last_req_result;
                }
            }
            if (!can_mutate_locked(conn_id, client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            app.last_req_pid = client_pid;
            app.last_req_session_id = hdr.session_id;
            app.last_req_epoch = hdr.context_epoch;
            app.last_req_seq = hdr.seq;

            xingyu::ipc::KeyPayload kp{};
            if (payload.size() == sizeof(xingyu::ipc::KeyWithCaretPayload)) {
                xingyu::ipc::KeyWithCaretPayload kcp{};
                std::memcpy(&kcp, payload.data(), sizeof(kcp));
                kp.keycode = kcp.keycode;
                kp.mask = kcp.mask;
                if ((hdr.flags & xingyu::ipc::kReqFlagHasCaretRect) != 0 &&
                    (kcp.left != 0 || kcp.top != 0 || kcp.right != 0 || kcp.bottom != 0)) {
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    app.pending_rect = { kcp.left, kcp.top, kcp.right, kcp.bottom };
                    app.has_pending_rect = true;
                }
            } else {
                std::memcpy(&kp, payload.data(), sizeof(kp));
            }
            int sensitive = (hdr.flags & xingyu::ipc::kReqFlagSensitive) ? 1 : 0;
            if (sensitive || (hdr.flags & xingyu::ipc::kReqFlagUnverifiedAiBlocked) != 0) {
                app.owner_ai_allowed = false;
            }
            // W06: Block configured AI trigger (KeyDown press only) if context sensitivity was unverified/sensitive
            // at any point during this epoch, returning authentic is_composing/preedit/snapshot while handled=false!
            uint64_t packed_ai = app.ai_trigger_packed.load(std::memory_order_acquire);
            bool is_press = (kp.mask & (1 << 30)) == 0;
            bool is_configured_ai_key = is_press && ((packed_ai & (1ULL << 63)) != 0) &&
                AppContext::NormalizeHotkeyKeycode(kp.keycode) == static_cast<int32_t>(static_cast<uint32_t>(packed_ai & 0xFFFFFFFFULL)) &&
                (kp.mask & ((1 << 0) | (1 << 2) | (1 << 3))) == static_cast<int32_t>((packed_ai >> 32) & 0x7FFFFFFFULL);
            // V02 + V03 + V18 + R413 + R501 + R506:
            // - Restrict active voice key absorption strictly to the bound (pid, session_id, epoch) owner;
            //   if a DIFFERENT TSF owner starts typing while an old voice/transcribing session is active, cancel the stale
            //   voice session immediately without swallowing the new owner's keystrokes!
            // - When ONLY a transient error card is visible over an active composition, dismiss it and ONLY absorb
            //   candidate-selection/paging keys so normal typing letters/Backspace/Enter NEVER lose keystrokes!
            const bool voice_busy = app.voice_listening.load(std::memory_order_acquire)
                || app.voice_starting.load(std::memory_order_acquire)
                || app.voice_transcribing.load(std::memory_order_acquire);
            const bool voice_vis = app.voice_inline_visible.load(std::memory_order_acquire);
            const bool same_voice_owner = (client_pid != 0 &&
                client_pid == app.voice_bound_pid_atomic.load(std::memory_order_acquire) &&
                hdr.session_id == app.voice_bound_sid_atomic.load(std::memory_order_acquire) &&
                hdr.context_epoch == app.voice_bound_epoch_atomic.load(std::memory_order_acquire));
            if (voice_busy && !same_voice_owner) {
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_VOICE_CANCEL, 0, 0);
                }
            } else if (is_press && kp.keycode == 0xFF1B && (voice_busy || voice_vis)) {
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_VOICE_CANCEL, 0, 0);
                }
                if (app.ffi.get_snapshot_json) {
                    if (char* js = app.ffi.get_snapshot_json(app.core)) {
                        publish_from_ffi_locked(hdr, js, out, false, false, false);
                        app.ffi.free_string(js);
                    }
                } else {
                    fill_authentic_flags_locked(out);
                }
                out.handled = true;
                out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
                app.last_req_result = out;
                return out;
            } else if (is_press && voice_busy && same_voice_owner) {
                if (app.ffi.get_snapshot_json) {
                    if (char* js = app.ffi.get_snapshot_json(app.core)) {
                        publish_from_ffi_locked(hdr, js, out, false, false, false);
                        app.ffi.free_string(js);
                    }
                } else {
                    fill_authentic_flags_locked(out);
                }
                out.handled = true;
                out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
                app.last_req_result = out;
                return out;
            } else if (is_press && voice_vis && !voice_busy) {
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_VOICE_CANCEL, 0, 0);
                }
                const bool no_ctrl_alt = (kp.mask & ((1 << 2) | (1 << 3))) == 0;
                const int32_t k = kp.keycode;
                // R506 + R603: Only absorb candidate selection/paging keys (NOT numpad 0xFFB0-0xFFB9 which are composition input!)
                const bool is_cand_selection_key = no_ctrl_alt && (
                    k == 0x20 ||
                    (k >= '0' && k <= '9') ||
                    k == '[' || k == ']' || k == ';' || k == '\'' ||
                    k == ',' || k == '.' || k == '-' || k == '=' ||
                    k == 0xFF55 || k == 0xFF56 || k == 0xFF52 || k == 0xFF54);
                if (is_cand_selection_key && app.ffi.get_snapshot_json) {
                    if (char* js = app.ffi.get_snapshot_json(app.core)) {
                        publish_from_ffi_locked(hdr, js, out, false, false, false);
                        app.ffi.free_string(js);
                        if (out.is_composing) {
                            out.handled = true;
                            out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
                            app.last_req_result = out;
                            return out;
                        }
                    }
                }
            }
            if (is_configured_ai_key && !app.owner_ai_allowed) {
                if (app.ffi.get_snapshot_json) {
                    if (char* js = app.ffi.get_snapshot_json(app.core)) {
                        publish_from_ffi_locked(hdr, js, out, false, false, false);
                        app.ffi.free_string(js);
                    }
                } else {
                    fill_authentic_flags_locked(out);
                }
                out.handled = false;
                out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
                app.last_req_result = out;
                return out;
            }
            char* js = app.ffi.process_key_ex
                ? app.ffi.process_key_ex(app.core, kp.keycode, kp.mask, sensitive)
                : (app.ffi.process_key ? app.ffi.process_key(app.core, kp.keycode, kp.mask) : nullptr);
            if (js) {
                publish_from_ffi_locked(hdr, js, out, false, true, false);
                app.ffi.free_string(js);
                auto pol = static_cast<xingyu::ipc::UiPolicy>(hdr.ui_policy);
                if (pol != xingyu::ipc::UiPolicy::HostDraw || !out.is_composing) {
                    app.PostUiUpdate();
                } else {
                    app.PostBarUpdate();
                }
            }
            if (!app.pending_mouse_commits.empty()) {
                out.state_flags |= xingyu::ipc::kRespFlagPendingCommit;
            }
            out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
            app.last_req_result = out;
            return out;
        }
        return out;
    }, [&](uint64_t disconnected_conn_id, uint32_t) {
        // W02 / W03: Never call SetTimer from pipe worker thread! Record grace metadata + monotonic gen,
        // then post WM_XINGYU_ARM_GRACE so the UI thread arms the timer cleanly.
        uint64_t armed_gen = 0;
        {
            std::lock_guard<std::mutex> tx(app.tx_mu);
            if (disconnected_conn_id != 0 && app.active_owner_conn_id == disconnected_conn_id) {
                app.grace_session_id = app.active_owner_session_id;
                app.grace_epoch = app.active_owner_epoch;
                app.grace_pid = app.active_owner_pid;
                app.grace_min_conn_id = disconnected_conn_id;
                app.grace_deadline_tick = GetTickCount64() + kReconnectGraceMs;
                armed_gen = ++app.grace_gen;
                app.active_owner_conn_id = 0;
            }
        }
        if (armed_gen != 0) {
            if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                PostMessageW(h, WM_XINGYU_ARM_GRACE, static_cast<WPARAM>(armed_gen), 0);
            }
        }
    });

    struct AutoUpdateShared {
        HANDLE stop_event = nullptr;
        std::atomic<bool> stop_flag{ false };
        std::atomic<bool> done{ true };
        std::atomic<HWND> host_hwnd{ nullptr };
        std::atomic<bool>* in_host_draw_ptr = nullptr;
        XingYuHandle* core = nullptr;
        FfiApi ffi{};
        bool is_elevated = false;

        ~AutoUpdateShared() {
            if (stop_event) {
                CloseHandle(stop_event);
                stop_event = nullptr;
            }
        }
    };
    auto auto_upd = std::make_shared<AutoUpdateShared>();
    auto_upd->stop_event = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    auto_upd->host_hwnd.store(app.host_hwnd.load(std::memory_order_acquire), std::memory_order_release);
    auto_upd->core = app.core;
    auto_upd->ffi = app.ffi;
    auto_upd->is_elevated = IsCurrentProcessElevated();

    std::thread rime_init_thread;
    std::thread warmup_thread;
    std::atomic<bool> warmup_done{ true };
    std::thread auto_update_thread;
    if (!pipe_ok) {
        exit_code = 1;
    } else {
        // PERF: Pre-warm static Rust lexicon, LmStore, and NeuralReranker tables off the keystroke path
        // right after Named Pipe startup so the very first keystroke never hits a ~28ms cold lazy-init stall!
        if (app.ffi.warmup_static_models && !app.shutting_down.load(std::memory_order_acquire)) {
            warmup_done.store(false, std::memory_order_release);
            auto warmup_fn = app.ffi.warmup_static_models;
            warmup_thread = std::thread([warmup_fn, &warmup_done]() {
                SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                warmup_fn();
                warmup_done.store(true, std::memory_order_release);
            });
        }
        // WIN04: Mount librime asynchronously off-lock now that the Named Pipe & builtin Rust IME are already live!
        if (!rime_dll_utf8.empty() && app.core && app.ffi.attach_rime && !app.shutting_down.load(std::memory_order_acquire)) {
            app.rime_init_done.store(false, std::memory_order_release);
            XingYuHandle* core_for_rime = app.core;
            auto attach_fn = app.ffi.attach_rime;
            rime_init_thread = std::thread([&app, core_for_rime, attach_fn,
                dll = std::move(rime_dll_utf8),
                shared = std::move(rime_shared_utf8),
                user = std::move(rime_user_utf8)]() {
                SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                if (!app.shutting_down.load(std::memory_order_acquire)) {
                    int ok = attach_fn(core_for_rime, dll.c_str(), shared.c_str(), user.c_str());
                    app.rime_active.store(ok != 0, std::memory_order_release);
                }
                app.rime_init_done.store(true, std::memory_order_release);
                if (!app.shutting_down.load(std::memory_order_acquire)) {
                    if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                        PostMessageW(h, WM_XINGYU_RELOAD_SETTINGS, 0, 0);
                    }
                }
            });
        }

        if (cmdline && wcsstr(cmdline, L"--demo") != nullptr) {
            app.ShowInteractiveDemo();
        }

        // B01/WIN01/WIN02/WIN03/WIN04/PERF-02: Refcounted background updater (zero stack `&app` capture!)
        // running at background CPU/I/O priority, using compiled FFI version (`""`), checking launch return,
        // and skipping direct model downloads when elevated!
        auto in_host_draw_shared = std::make_shared<std::atomic<bool>>(false);
        auto_upd->in_host_draw_ptr = nullptr;
        auto_upd->done.store(false, std::memory_order_release);
        auto* host_draw_mirror = &app.in_host_draw_atomic;
        // Mirror pointer safely ONLY while !stop_flag; we snapshot via a small atomic owned by AutoUpdateShared!
        (void)host_draw_mirror;
        (void)in_host_draw_shared;
        auto_update_thread = std::thread([au = auto_upd]() {
            struct DoneGuard {
                std::shared_ptr<AutoUpdateShared> s;
                ~DoneGuard() { s->done.store(true, std::memory_order_release); }
            } done_guard{ au };
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
            SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);

            std::string last_prompted_ver;
            ULONGLONG last_delegated_models_tick = 0;
            auto wait_interruptible = [&](DWORD ms) -> bool {
                if (au->stop_flag.load(std::memory_order_acquire)) return false;
                if (au->stop_event) {
                    DWORD w = WaitForSingleObject(au->stop_event, ms);
                    if (w == WAIT_OBJECT_0) return false;
                } else {
                    Sleep(ms);
                }
                return !au->stop_flag.load(std::memory_order_acquire);
            };
            if (!wait_interruptible(45000)) return;
            while (!au->stop_flag.load(std::memory_order_acquire)) {
                XingYuHandle* hc = au->core;
                if (!hc) return;
                bool app_due = false, dicts_due = false, models_due = false;
                if (au->ffi.auto_update_status_json && au->ffi.free_string) {
                    std::string st_json;
                    if (char* js = au->ffi.auto_update_status_json(hc)) {
                        st_json.assign(js);
                        au->ffi.free_string(js);
                    }
                    JsonValue root;
                    if (!st_json.empty() && JsonParser(st_json).Parse(root) && root.IsObject()) {
                        if (auto* x = root.Get("app_due")) app_due = x->AsBool(false);
                        if (auto* x = root.Get("dicts_due")) dicts_due = x->AsBool(false);
                        if (auto* x = root.Get("models_due")) models_due = x->AsBool(false);
                    }
                }
                if (app_due && au->ffi.check_windows_update_if_due_json && au->ffi.free_string &&
                    !au->stop_flag.load(std::memory_order_acquire)) {
                    // Never interrupt an active exclusive fullscreen/D3D game!
                    QUERY_USER_NOTIFICATION_STATE quns = QUNS_ACCEPTS_NOTIFICATIONS;
                    bool in_fullscreen_game = SUCCEEDED(SHQueryUserNotificationState(&quns)) &&
                        (quns == QUNS_RUNNING_D3D_FULL_SCREEN || quns == QUNS_PRESENTATION_MODE);
                    if (!in_fullscreen_game) {
                        std::string chk_json;
                        // WIN01 / B04: Pass empty string so xingyu_ffi.dll's CI-verified CARGO_PKG_VERSION is authoritative!
                        if (char* js = au->ffi.check_windows_update_if_due_json(hc, "")) {
                            chk_json.assign(js);
                            au->ffi.free_string(js);
                        }
                        JsonValue cr;
                        if (!chk_json.empty() && JsonParser(chk_json).Parse(cr) && cr.IsObject()) {
                            bool has_upd = cr.Get("has_update") && cr.Get("has_update")->AsBool(false);
                            std::string latest = cr.Get("latest_version") ? cr.Get("latest_version")->AsString("") : "";
                            if (has_upd && !latest.empty() && latest != last_prompted_ver &&
                                !au->stop_flag.load(std::memory_order_acquire)) {
                                wchar_t self_path[MAX_PATH] = {};
                                if (GetModuleFileNameW(nullptr, self_path, MAX_PATH) > 0) {
                                    std::wstring dir(self_path);
                                    size_t sl = dir.find_last_of(L"\\/");
                                    if (sl != std::wstring::npos) {
                                        std::wstring studio = dir.substr(0, sl + 1) + L"xingyu-studio.exe";
                                        if (GetFileAttributesW(studio.c_str()) != INVALID_FILE_ATTRIBUTES) {
                                            CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
                                            bool launched = AppContext::LaunchExecutableDeElevated(studio, L"--auto-update");
                                            CoUninitialize();
                                            // WIN04: Record last_prompted_ver ONLY when Studio actually launched!
                                            if (launched) {
                                                last_prompted_ver = latest;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if (dicts_due && au->ffi.update_installed_extra_dicts_json && au->ffi.free_string &&
                    !au->stop_flag.load(std::memory_order_acquire)) {
                    std::string rep_json;
                    if (char* js = au->ffi.update_installed_extra_dicts_json(hc, "")) {
                        rep_json.assign(js);
                        au->ffi.free_string(js);
                    }
                    JsonValue rr;
                    if (!rep_json.empty() && JsonParser(rep_json).Parse(rr) && rr.IsObject()) {
                        const JsonValue* rep = rr.Get("report");
                        if (rep && rep->IsObject() && rep->Get("updated") && rep->Get("updated")->AsNumber(0.0) > 0.5) {
                            if (!au->stop_flag.load(std::memory_order_acquire)) {
                                if (HWND h = au->host_hwnd.load(std::memory_order_acquire)) {
                                    PostMessageW(h, WM_XINGYU_RELOAD_SETTINGS, 0, 0);
                                }
                            }
                        }
                    }
                }
                // UP06: Re-query live `models_due` AFTER dict updates finish so toggling auto_update_models
                // off during the dictionary sweep immediately prevents model verification/downloads!
                models_due = false;
                if (au->ffi.auto_update_status_json && au->ffi.free_string &&
                    !au->stop_flag.load(std::memory_order_acquire)) {
                    std::string st_json2;
                    if (char* js = au->ffi.auto_update_status_json(hc)) {
                        st_json2.assign(js);
                        au->ffi.free_string(js);
                    }
                    JsonValue root2;
                    if (!st_json2.empty() && JsonParser(st_json2).Parse(root2) && root2.IsObject()) {
                        if (auto* x = root2.Get("models_due")) models_due = x->AsBool(false);
                    }
                }
                // UP05 + WIN03: Run local model file checks directly from non-elevated Server; elevated
                // instances delegate daily model verification to de-elevated Studio (`--auto-update-models`)
                // so child tools never inherit elevated tokens while daily auto-update still runs reliably!
                if (models_due && !au->stop_flag.load(std::memory_order_acquire)) {
                    if (!au->is_elevated) {
                        if (au->ffi.update_installed_models_json && au->ffi.free_string) {
                            if (char* js = au->ffi.update_installed_models_json(hc)) {
                                au->ffi.free_string(js);
                            }
                        }
                    } else {
                        QUERY_USER_NOTIFICATION_STATE quns = QUNS_ACCEPTS_NOTIFICATIONS;
                        bool in_fullscreen_game = SUCCEEDED(SHQueryUserNotificationState(&quns)) &&
                            (quns == QUNS_RUNNING_D3D_FULL_SCREEN || quns == QUNS_PRESENTATION_MODE);
                        ULONGLONG now_ms = GetTickCount64();
                        if (!in_fullscreen_game &&
                            (last_delegated_models_tick == 0 || (now_ms - last_delegated_models_tick) >= 21600000ULL)) {
                            wchar_t self_path[MAX_PATH] = {};
                            if (GetModuleFileNameW(nullptr, self_path, MAX_PATH) > 0) {
                                std::wstring dir(self_path);
                                size_t sl = dir.find_last_of(L"\\/");
                                if (sl != std::wstring::npos) {
                                    std::wstring studio = dir.substr(0, sl + 1) + L"xingyu-studio.exe";
                                    if (GetFileAttributesW(studio.c_str()) != INVALID_FILE_ATTRIBUTES) {
                                        CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
                                        bool launched = AppContext::LaunchExecutableDeElevated(studio, L"--auto-update-models");
                                        CoUninitialize();
                                        if (launched) {
                                            last_delegated_models_tick = now_ms;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if (!wait_interruptible(1800000)) return;
            }
        });

        MSG msg{};
        while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
            // SHIFT05: Immediately record ANY mouse press/drag-start/wheel on FloatingBar or CandidateWindow
            // so cross-process server UI clicks/drags never falsely trigger Shift/Ctrl tap switching!
            switch (msg.message) {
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
                app.shared_state.BumpUiInteract();
                break;
            default:
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // WIN17 + WIN04 + B01/WIN02: Unified cleanup — wake background auto-updater immediately, unhook dynamic
    // location hook, flush & close core safely, join finished threads, and TerminateProcess if a background
    // thread is still blocked in OS/network I/O so destructors/DllMain never UAF or deadlock!
    if (fg_hook) UnhookWinEvent(fg_hook);
    if (move_hook) UnhookWinEvent(move_hook);
    if (app.loc_hook) {
        UnhookWinEvent(app.loc_hook);
        app.loc_hook = nullptr;
        app.loc_hook_pid = 0;
    }
    g_win_event_app = nullptr;
    app.shutting_down.store(true, std::memory_order_release);
    auto_upd->stop_flag.store(true, std::memory_order_release);
    auto_upd->host_hwnd.store(nullptr, std::memory_order_release);
    if (auto_upd->stop_event) {
        SetEvent(auto_upd->stop_event);
    }
    app.ShutdownCoreSafely();
    if (HWND h = app.host_hwnd.exchange(nullptr, std::memory_order_acq_rel)) {
        DestroyWindow(h);
    }
    bool bg_still_blocked = false;
    if (auto_update_thread.joinable()) {
        for (int i = 0; i < 40 && !auto_upd->done.load(std::memory_order_acquire); ++i) {
            Sleep(10);
        }
        if (auto_upd->done.load(std::memory_order_acquire)) {
            auto_update_thread.join();
        } else {
            auto_update_thread.detach();
            bg_still_blocked = true;
        }
    }
    if (warmup_thread.joinable()) {
        for (int i = 0; i < 40 && !warmup_done.load(std::memory_order_acquire); ++i) {
            Sleep(10);
        }
        if (warmup_done.load(std::memory_order_acquire)) {
            warmup_thread.join();
        } else {
            warmup_thread.detach();
            bg_still_blocked = true;
        }
    }
    if (rime_init_thread.joinable()) {
        for (int i = 0; i < 40 && !app.rime_init_done.load(std::memory_order_acquire); ++i) {
            Sleep(10);
        }
        if (app.rime_init_done.load(std::memory_order_acquire)) {
            rime_init_thread.join();
        } else {
            rime_init_thread.detach();
            bg_still_blocked = true;
        }
    }
    if (bg_still_blocked) {
        // A4 + B01: Core has already flushed user_freq & closed cleanly; use TerminateProcess (NOT ExitProcess!)
        // so DllMain(DLL_PROCESS_DETACH)/C++ static destructors never deadlock or UAF on blocked worker threads!
        if (single_mutex) CloseHandle(single_mutex);
        TerminateProcess(GetCurrentProcess(), static_cast<UINT>(exit_code));
    }
    } // end else (ffi_ok && app.core)
    } // AppContext & all COM D2D/D3D/DComp resources destroyed BEFORE CoUninitialize!
    CoUninitialize();
    if (single_mutex) CloseHandle(single_mutex);
    return exit_code;
}
