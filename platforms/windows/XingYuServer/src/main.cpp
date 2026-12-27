#include "candidate_window.h"
#include "floating_bar.h"
#include "pipe_server.h"
#include "xingyu_core.h"
#include <windows.h>
#include <sddl.h>
#include <shellapi.h>
#include <shlobj.h>
#include <algorithm>
#include <atomic>
#include <cctype>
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
constexpr UINT_PTR kGameWatchTimerId = 501;
constexpr UINT_PTR kDisconnectGraceTimerId = 502;
constexpr ULONGLONG kReconnectGraceMs = 1500;
const UINT g_wm_drain_commit = RegisterWindowMessageW(L"XingYuIME_DrainPendingCommit_v1");

// Dynamic FFI loader so XingYuServer works cleanly when xingyu_ffi.dll sits beside the exe
struct FfiApi {
    HMODULE mod = nullptr;
    decltype(&xingyu_free_string) free_string = nullptr;
    decltype(&xingyu_open) open = nullptr;
    decltype(&xingyu_close) close = nullptr;
    decltype(&xingyu_attach_rime) attach_rime = nullptr;
    decltype(&xingyu_reload_settings) reload_settings = nullptr;
    decltype(&xingyu_clear_composition) clear_composition = nullptr;
    decltype(&xingyu_set_wake_callback) set_wake_callback = nullptr;
    decltype(&xingyu_get_state_revision) get_state_revision = nullptr;
    decltype(&xingyu_focus_app) focus_app = nullptr;
    decltype(&xingyu_shift_tap) shift_tap = nullptr;
    decltype(&xingyu_toggle_mode) toggle_mode = nullptr;
    decltype(&xingyu_process_key) process_key = nullptr;
    decltype(&xingyu_process_key_ex) process_key_ex = nullptr;
    decltype(&xingyu_select_candidate) select_candidate = nullptr;
    decltype(&xingyu_select_candidate_rev) select_candidate_rev = nullptr;
    decltype(&xingyu_get_snapshot_json) get_snapshot_json = nullptr;
    decltype(&xingyu_trigger_ai) trigger_ai = nullptr;
    decltype(&xingyu_candidate_action) candidate_action = nullptr;
    decltype(&xingyu_get_settings_json) get_settings_json = nullptr;
    decltype(&xingyu_get_resolved_skin_json) get_resolved_skin_json = nullptr;
    decltype(&xingyu_sync_now) sync_now = nullptr;

    bool Load(const std::wstring& dll_path) {
        mod = LoadLibraryW(dll_path.c_str());
        if (!mod) return false;
        free_string = reinterpret_cast<decltype(free_string)>(GetProcAddress(mod, "xingyu_free_string"));
        open = reinterpret_cast<decltype(open)>(GetProcAddress(mod, "xingyu_open"));
        close = reinterpret_cast<decltype(close)>(GetProcAddress(mod, "xingyu_close"));
        attach_rime = reinterpret_cast<decltype(attach_rime)>(GetProcAddress(mod, "xingyu_attach_rime"));
        reload_settings = reinterpret_cast<decltype(reload_settings)>(GetProcAddress(mod, "xingyu_reload_settings"));
        clear_composition = reinterpret_cast<decltype(clear_composition)>(GetProcAddress(mod, "xingyu_clear_composition"));
        set_wake_callback = reinterpret_cast<decltype(set_wake_callback)>(GetProcAddress(mod, "xingyu_set_wake_callback"));
        get_state_revision = reinterpret_cast<decltype(get_state_revision)>(GetProcAddress(mod, "xingyu_get_state_revision"));
        focus_app = reinterpret_cast<decltype(focus_app)>(GetProcAddress(mod, "xingyu_focus_app"));
        shift_tap = reinterpret_cast<decltype(shift_tap)>(GetProcAddress(mod, "xingyu_shift_tap"));
        toggle_mode = reinterpret_cast<decltype(toggle_mode)>(GetProcAddress(mod, "xingyu_toggle_mode"));
        process_key = reinterpret_cast<decltype(process_key)>(GetProcAddress(mod, "xingyu_process_key"));
        process_key_ex = reinterpret_cast<decltype(process_key_ex)>(GetProcAddress(mod, "xingyu_process_key_ex"));
        select_candidate = reinterpret_cast<decltype(select_candidate)>(GetProcAddress(mod, "xingyu_select_candidate"));
        select_candidate_rev = reinterpret_cast<decltype(select_candidate_rev)>(GetProcAddress(mod, "xingyu_select_candidate_rev"));
        get_snapshot_json = reinterpret_cast<decltype(get_snapshot_json)>(GetProcAddress(mod, "xingyu_get_snapshot_json"));
        trigger_ai = reinterpret_cast<decltype(trigger_ai)>(GetProcAddress(mod, "xingyu_trigger_ai"));
        candidate_action = reinterpret_cast<decltype(candidate_action)>(GetProcAddress(mod, "xingyu_candidate_action"));
        get_settings_json = reinterpret_cast<decltype(get_settings_json)>(GetProcAddress(mod, "xingyu_get_settings_json"));
        get_resolved_skin_json = reinterpret_cast<decltype(get_resolved_skin_json)>(GetProcAddress(mod, "xingyu_get_resolved_skin_json"));
        sync_now = reinterpret_cast<decltype(sync_now)>(GetProcAddress(mod, "xingyu_sync_now"));
        return free_string && open && close && process_key && candidate_action;
    }
};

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

xingyu::ui::RenderState ParseSnapshotObj(const JsonValue* snap) {
    xingyu::ui::RenderState st;
    if (!snap || !snap->IsObject()) return st;

    if (auto* v = snap->Get("schema_id")) st.schema_id = v->AsString();
    if (auto* v = snap->Get("raw_input")) st.raw_input = v->AsString();
    if (auto* v = snap->Get("preedit")) st.preedit = Utf8ToWide(v->AsString());
    if (auto* v = snap->Get("mode_badge")) {
        auto b = v->AsString();
        if (!b.empty()) st.mode_badge = Utf8ToWide(b);
    }
    if (auto* v = snap->Get("is_composing")) st.is_composing = v->AsBool(false);
    if (auto* v = snap->Get("highlighted_index")) st.highlighted_index = static_cast<int>(v->AsNumber(0));
    if (auto* v = snap->Get("ai_loading")) st.ai_loading = v->AsBool(false);
    if (auto* v = snap->Get("ai_status")) st.ai_status = Utf8ToWide(v->AsString());

    if (auto* arr_val = snap->Get("candidates"); arr_val && arr_val->IsArray()) {
        const auto& arr = std::get<JsonArray>(arr_val->data);
        for (const auto& item : arr) {
            if (!item.IsObject()) continue;
            std::string txt = item.Get("text") ? item.Get("text")->AsString() : "";
            std::string cmt = item.Get("comment") ? item.Get("comment")->AsString() : "";
            std::string kind = item.Get("kind") ? item.Get("kind")->AsString() : "";
            bool pinned = item.Get("is_pinned") ? item.Get("is_pinned")->AsBool(false) : false;
            st.candidates.push_back({ Utf8ToWide(txt), Utf8ToWide(cmt), txt, kind == "ai_mixed", pinned });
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

void InjectUnicodeCommitToForeground(const std::string& utf8) {
    std::wstring wide = Utf8ToWide(utf8);
    if (wide.empty()) return;
    std::vector<INPUT> inputs;
    inputs.reserve(wide.size() * 2);
    for (wchar_t ch : wide) {
        INPUT down{};
        down.type = INPUT_KEYBOARD;
        down.ki.wScan = ch;
        down.ki.dwFlags = KEYEVENTF_UNICODE;
        inputs.push_back(down);

        INPUT up = down;
        up.ki.dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;
        inputs.push_back(up);
    }
    SendInput(static_cast<UINT>(inputs.size()), inputs.data(), sizeof(INPUT));
}

// Extract raw JSON value substring for top-level `"snapshot"` directly from a single atomic FFI response (zero second FFI lock)
std::string ExtractTopLevelJsonFieldRaw(const std::string& json, const char* key) {
    std::string needle = std::string("\"") + key + "\"";
    size_t pos = json.find(needle);
    if (pos == std::string::npos) return {};
    pos = json.find(':', pos + needle.size());
    if (pos == std::string::npos) return {};
    ++pos;
    while (pos < json.size() && std::isspace(static_cast<unsigned char>(json[pos]))) ++pos;
    if (pos >= json.size() || json[pos] != '{') return {};
    size_t start = pos;
    int depth = 0;
    bool in_str = false;
    bool esc = false;
    for (size_t i = start; i < json.size(); ++i) {
        char c = json[i];
        if (in_str) {
            if (esc) esc = false;
            else if (c == '\\') esc = true;
            else if (c == '"') in_str = false;
            continue;
        }
        if (c == '"') in_str = true;
        else if (c == '{') ++depth;
        else if (c == '}') {
            --depth;
            if (depth == 0) return json.substr(start, i - start + 1);
        }
    }
    return {};
}

class SharedStatePublisher {
public:
    ~SharedStatePublisher() { Close(); }

    void Open() {
        HANDLE tok = nullptr;
        if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &tok)) return;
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
        if (owner_sid.empty()) return;

        // Owner full access; AppContainer & Low-IL read-only (zero tamper risk from sandboxed apps)
        std::wstring sddl = L"D:(A;;GA;;;" + owner_sid + L")(A;;GR;;;AC)S:(ML;;NW;;;LW)";
        PSECURITY_DESCRIPTOR sd = nullptr;
        if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.c_str(), SDDL_REVISION_1, &sd, nullptr)) return;
        SECURITY_ATTRIBUTES sa{ sizeof(sa), sd, FALSE };
        std::wstring name = xingyu::ipc::GetSessionStateShmName();
        mapping_ = CreateFileMappingW(INVALID_HANDLE_VALUE, &sa, PAGE_READWRITE, 0, sizeof(xingyu::ipc::SharedImeState), name.c_str());
        LocalFree(sd);
        if (!mapping_) return;
        view_ = static_cast<xingyu::ipc::SharedImeState*>(MapViewOfFile(mapping_, FILE_MAP_WRITE, 0, 0, sizeof(xingyu::ipc::SharedImeState)));
        if (view_) {
            view_->version = xingyu::ipc::kProtocolVersion;
            view_->state_flags = static_cast<LONG>(xingyu::ipc::kRespFlagShiftSwitch);
            view_->is_composing = 0;
            view_->state_revision = 0;
            view_->owner_session_id = 0;
            MemoryBarrier();
            // Even sequence marks stable initial snapshot (IPC02 seqlock)
            InterlockedExchange(&view_->seqlock, 2);
        }
    }

    // Must be called strictly under AppContext::tx_mu (single writer!)
    void Publish(uint32_t state_flags, bool is_composing, uint32_t state_revision, uint32_t owner_session_id) {
        if (!view_) return;
        InterlockedIncrement(&view_->seqlock); // odd = writing
        MemoryBarrier();
        view_->state_flags = static_cast<LONG>(state_flags);
        view_->is_composing = is_composing ? 1 : 0;
        view_->state_revision = static_cast<LONG>(state_revision);
        view_->owner_session_id = static_cast<LONG>(owner_session_id);
        MemoryBarrier();
        InterlockedIncrement(&view_->seqlock); // even = stable
    }

    void Close() {
        if (view_) { UnmapViewOfFile(view_); view_ = nullptr; }
        if (mapping_) { CloseHandle(mapping_); mapping_ = nullptr; }
    }

private:
    HANDLE mapping_ = nullptr;
    xingyu::ipc::SharedImeState* view_ = nullptr;
};

struct AppContext {
    FfiApi ffi;
    XingYuHandle* core = nullptr;
    // Lock hierarchy: ALWAYS acquire tx_mu BEFORE state_mu!
    std::mutex tx_mu;    // Serializes ownership checks, FFI mutations, and state publication (IPC01B/IPC07)
    std::mutex state_mu; // Short UI paint snapshot lock
    xingyu::ui::CandidateWindow cand_win;
    xingyu::ui::FloatingBarWindow float_bar;
    bool cand_ready = false;
    bool float_bar_ready = false;
    xingyu::ipc::PipeServer pipe;
    SharedStatePublisher shared_state;
    HWND host_hwnd = nullptr;
    std::wstring exe_dir;
    xingyu::ui::RenderState pending_state;
    xingyu::ui::FloatingBarStatus pending_bar_status;
    xingyu::ipc::UiPolicy active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
    uint64_t active_owner_conn_id = 0;
    DWORD active_owner_pid = 0;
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
    // W04: Request dedup cursor per (session_id, epoch)
    uint32_t last_req_session_id = 0;
    uint32_t last_req_epoch = 0;
    uint32_t last_req_seq = 0;
    // W12: Sequenced mouse-click commit queue cleared ONLY after TSF acknowledges receipt
    struct PendingMouseCommit {
        uint64_t seq = 0;
        uint32_t session_id = 0;
        uint32_t epoch = 0;
        std::string utf8;
    };
    std::deque<PendingMouseCommit> pending_mouse_commits;
    uint64_t next_mouse_commit_seq = 1;
    uint32_t last_policy_rev = 0;
    uint32_t last_published_rev = 0;
    uint32_t pending_state_rev = 0;
    RECT pending_rect{ 360, 360, 362, 386 };
    bool has_pending_rect = false;
    bool demo_mode = false;
    std::vector<std::string> game_whitelist;
    std::atomic<bool> sync_in_flight{ false };
    std::atomic<bool> wake_pending{ false };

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

    static std::string GetWindowProcessBasenameLower(HWND hwnd) {
        DWORD pid = 0;
        GetWindowThreadProcessId(hwnd, &pid);
        if (pid == 0) return {};
        HANDLE proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if (!proc) return {};
        wchar_t path[MAX_PATH]{};
        DWORD len = MAX_PATH;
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
        if (!fg || fg == host_hwnd || fg == cand_win.hwnd() || fg == float_bar.hwnd() || IsIconic(fg)) {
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

    bool ShouldSuppressFloatingBar(xingyu::ipc::UiPolicy pol, bool is_demo) const {
        if (is_demo) return false;
        if (pol == xingyu::ipc::UiPolicy::HostDraw) return true;
        return IsFullscreenOrGameForeground();
    }

    static uint32_t ComputeStateFlags(const JsonValue* snap, bool shift_switch) {
        uint32_t flags = shift_switch ? xingyu::ipc::kRespFlagShiftSwitch : 0u;
        if (!snap || !snap->IsObject()) return flags;
        if (auto* v = snap->Get("is_ascii_mode"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagAsciiMode;
        if (auto* v = snap->Get("ai_loading"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagAiLoading;
        if (auto* v = snap->Get("is_traditional"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagModeTw;
        if (auto* v = snap->Get("is_ja_mode"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagModeJa;
        if (auto* v = snap->Get("is_ascii_punct"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagAsciiPunct;
        return flags;
    }

    static xingyu::ui::FloatingBarStatus ParseBarStatus(const JsonValue* snap) {
        xingyu::ui::FloatingBarStatus st{};
        if (!snap || !snap->IsObject()) return st;
        if (auto* v = snap->Get("is_ascii_mode")) st.is_ascii = v->AsBool(false);
        if (auto* v = snap->Get("is_traditional")) st.is_traditional = v->AsBool(false);
        if (auto* v = snap->Get("is_ja_mode")) st.is_ja = v->AsBool(false);
        if (auto* v = snap->Get("is_ascii_punct")) st.is_ascii_punct = v->AsBool(false);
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
        if (auto* v = fb->Get("show_floating_bar")) cfg.show_floating_bar = v->AsBool(true);
        if (auto* v = fb->Get("auto_hide_edge")) cfg.auto_hide_edge = v->AsBool(false);
        if (auto* v = fb->Get("show_cn_en_btn")) cfg.show_cn_en_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_trad_ja_btn")) cfg.show_trad_ja_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_punct_btn")) cfg.show_punct_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_ai_badge_btn")) cfg.show_ai_badge_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_symbol_btn")) cfg.show_symbol_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_settings_btn")) cfg.show_settings_btn = v->AsBool(true);
        return cfg;
    }

    // Must be called strictly on the UI thread!
    void ApplyRenderSettingsOnUiThread() {
        if (!core || !ffi.get_resolved_skin_json) return;
        xingyu::ui::RenderSettings rs;
        bool has_rs = false;
        if (char* js = ffi.get_resolved_skin_json(core)) {
            rs = ParseResolvedSkin(std::string(js));
            ffi.free_string(js);
            has_rs = true;
        }
        if (ffi.get_settings_json) {
            if (char* sjs = ffi.get_settings_json(core)) {
                std::string settings_str(sjs);
                ffi.free_string(sjs);
                // W25: Pass real ai.enabled state to candidate window so zero-candidate hint matches actual Tab capability
                JsonValue sroot;
                if (JsonParser(settings_str).Parse(sroot) && sroot.IsObject()) {
                    if (const JsonValue* ai = sroot.Get("ai"); ai && ai->IsObject()) {
                        if (auto* en = ai->Get("enabled")) rs.ai_enabled = en->AsBool(false);
                    }
                }
                auto fb_cfg = ParseFloatingBarConfig(settings_str);
                game_whitelist = ParseGameWhitelist(settings_str);
                if (float_bar_ready) {
                    float_bar.ApplyStyle(fb_cfg, rs.theme, rs.panel_opacity);
                    // W22: Read active_ui_policy and demo_mode under state_mu before invoking suppression check
                    xingyu::ipc::UiPolicy pol = xingyu::ipc::UiPolicy::Unknown;
                    bool is_demo = false;
                    {
                        std::lock_guard<std::mutex> lk(state_mu);
                        pol = active_ui_policy;
                        is_demo = demo_mode;
                    }
                    float_bar.SetSuppressed(ShouldSuppressFloatingBar(pol, is_demo));
                }
            }
        }
        if (has_rs) {
            cand_win.SetSettings(rs);
        }
    }

    void RefreshFromCoreOnUiThread() {
        if (!core || !ffi.get_snapshot_json) return;
        xingyu::ui::RenderState snap;
        xingyu::ui::FloatingBarStatus bar;
        xingyu::ipc::UiPolicy pol = xingyu::ipc::UiPolicy::Unknown;
        bool is_demo = false;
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
                    snap = ParseSnapshotObj(snap_val);
                    snap.revision = rev;
                    bar = ParseBarStatus(snap_val);
                    uint32_t flags = ComputeStateFlags(snap_val, shift_sw);
                    // IPC07: Monotonic revision guard prevents out-of-order overwrites
                    if (rev == 0 || rev >= last_published_rev) {
                        if (rev > 0) last_published_rev = rev;
                        shared_state.Publish(flags, snap.is_composing, rev, active_owner_session_id);
                        std::lock_guard<std::mutex> lk(state_mu);
                        pending_state = snap;
                        pending_state_rev = rev;
                        pending_bar_status = bar;
                        pol = active_ui_policy;
                        is_demo = demo_mode;
                        applied = true;
                    }
                }
                ffi.free_string(js);
            }
        }
        if (!applied) return;
        if (float_bar_ready) {
            float_bar.UpdateStatus(bar);
            float_bar.SetSuppressed(ShouldSuppressFloatingBar(pol, is_demo));
        }
        // W14: Wait for UiPolicy resolution (Unknown -> ServerDraw) so HostDraw games never get a 1-frame flash
        if (!is_demo && (pol == xingyu::ipc::UiPolicy::HostDraw ||
            (pol == xingyu::ipc::UiPolicy::Unknown && snap.is_composing))) {
            cand_win.Hide();
        } else {
            cand_win.UpdateState(snap);
        }
    }

    void OpenStudioSettings() {
        // Bring existing Studio window to front instead of spawning duplicates
        if (HWND existing = FindWindowW(nullptr, L"星语输入法 · XingYu Studio")) {
            ShowWindow(existing, SW_RESTORE);
            SetForegroundWindow(existing);
            return;
        }
        std::wstring studio = ResolveBundledFile(exe_dir, {
            L"xingyu-studio.exe",
            L"apps\\xingyu-studio\\src-tauri\\target\\release\\xingyu-studio.exe",
            L"apps\\xingyu-studio\\src-tauri\\target\\debug\\xingyu-studio.exe",
        });
        if (!studio.empty()) {
            // Launch via desktop explorer.exe so Studio ALWAYS runs at normal Medium-IL (de-elevated)
            // even when XingYuServer.exe runs elevated via Task Scheduler!
            std::wstring quoted = L"\"" + studio + L"\"";
            ShellExecuteW(nullptr, L"open", L"explorer.exe", quoted.c_str(), nullptr, SW_SHOWNORMAL);
        }
    }

    void TriggerBackgroundSync() {
        if (!core || !ffi.sync_now || sync_in_flight.exchange(true)) return;
        std::thread([this]() {
            if (char* r = ffi.sync_now(core)) {
                ffi.free_string(r);
            }
            bool ok = true;
            {
                std::lock_guard<std::mutex> tx(tx_mu);
                if (ffi.reload_settings) ok = (ffi.reload_settings(core) != 0);
            }
            if (ok) {
                PostMessageW(host_hwnd, WM_XINGYU_RELOAD_SETTINGS, 0, 0);
                PostMessageW(host_hwnd, WM_XINGYU_AI_WAKE, 0, 0);
            }
            sync_in_flight.store(false);
        }).detach();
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
        {
            std::lock_guard<std::mutex> lk(state_mu);
            demo_mode = true;
            pending_state = st;
        }
        cand_win.MoveNearCaret({ 360, 320, 362, 344 });
        cand_win.UpdateState(st);
    }
};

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
        xingyu::ui::RenderState st;
        xingyu::ui::FloatingBarStatus bar;
        xingyu::ipc::UiPolicy pol = xingyu::ipc::UiPolicy::Unknown;
        RECT rc{};
        bool move = false;
        bool is_demo = false;
        {
            std::lock_guard<std::mutex> lk(app->state_mu);
            st = app->pending_state;
            bar = app->pending_bar_status;
            pol = app->active_ui_policy;
            rc = app->pending_rect;
            move = app->has_pending_rect;
            is_demo = app->demo_mode;
            // W14: Only consume has_pending_rect when we are actually going to show/position the candidate window!
            bool will_hide = !is_demo && (pol == xingyu::ipc::UiPolicy::HostDraw ||
                (pol == xingyu::ipc::UiPolicy::Unknown && st.is_composing));
            if (!will_hide && move) {
                app->has_pending_rect = false;
            }
        }
        if (app->float_bar_ready) {
            app->float_bar.UpdateStatus(bar);
            app->float_bar.SetSuppressed(app->ShouldSuppressFloatingBar(pol, is_demo));
        }
        // W14: Wait for UiPolicy negotiation before showing server candidate window
        if (!is_demo && (pol == xingyu::ipc::UiPolicy::HostDraw ||
            (pol == xingyu::ipc::UiPolicy::Unknown && st.is_composing))) {
            app->cand_win.Hide();
        } else {
            if (move) app->cand_win.MoveNearCaret(rc);
            app->cand_win.UpdateState(st);
        }
        return 0;
    }
    case WM_XINGYU_AI_WAKE:
        app->wake_pending.store(false);
        app->RefreshFromCoreOnUiThread();
        return 0;
    case WM_XINGYU_UPDATE_BAR: {
        xingyu::ui::FloatingBarStatus bar;
        xingyu::ipc::UiPolicy pol = xingyu::ipc::UiPolicy::Unknown;
        bool is_demo = false;
        {
            std::lock_guard<std::mutex> lk(app->state_mu);
            bar = app->pending_bar_status;
            pol = app->active_ui_policy;
            is_demo = app->demo_mode;
        }
        if (app->float_bar_ready) {
            app->float_bar.SetSuppressed(app->ShouldSuppressFloatingBar(pol, is_demo));
            app->float_bar.UpdateStatus(bar);
        }
        return 0;
    }
    case WM_XINGYU_ARM_GRACE: {
        // W02: Only UI thread manages Win32 timers, bound strictly to monotonic disconnect generation!
        uint64_t req_gen = static_cast<uint64_t>(wp);
        bool should_arm = false;
        UINT delay_ms = static_cast<UINT>(kReconnectGraceMs);
        {
            std::lock_guard<std::mutex> tx(app->tx_mu);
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
        if (wp == kGameWatchTimerId) {
            if (app->float_bar_ready) {
                xingyu::ipc::UiPolicy pol = xingyu::ipc::UiPolicy::Unknown;
                bool is_demo = false;
                {
                    std::lock_guard<std::mutex> lk(app->state_mu);
                    pol = app->active_ui_policy;
                    is_demo = app->demo_mode;
                }
                app->float_bar.SetSuppressed(app->ShouldSuppressFloatingBar(pol, is_demo));
            }
            return 0;
        }
        if (wp == kDisconnectGraceTimerId) {
            KillTimer(hwnd, kDisconnectGraceTimerId);
            bool need_refresh = false;
            {
                std::lock_guard<std::mutex> tx(app->tx_mu);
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
                    if (app->core && app->ffi.clear_composition) {
                        app->ffi.clear_composition(app->core);
                    }
                    {
                        std::lock_guard<std::mutex> lk(app->state_mu);
                        app->active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
                        app->last_policy_rev = 0;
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
        app->ApplyRenderSettingsOnUiThread();
        return 0;
    case WM_XINGYU_SHOW_DEMO:
        app->ShowInteractiveDemo();
        return 0;
    case WM_DESTROY:
        KillTimer(hwnd, kGameWatchTimerId);
        KillTimer(hwnd, kDisconnectGraceTimerId);
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

void OnCoreWake(void* userdata, uint64_t) {
    auto* app = static_cast<AppContext*>(userdata);
    if (!app || !app->host_hwnd) return;
    if (!app->wake_pending.exchange(true)) {
        PostMessageW(app->host_hwnd, WM_XINGYU_AI_WAKE, 0, 0);
    }
}

} // namespace

int WINAPI wWinMain(HINSTANCE hinst, HINSTANCE, PWSTR cmdline, int) {
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

    // Enforce single instance per user session; forward --demo to existing server cleanly
    HANDLE single_mutex = CreateMutexW(nullptr, FALSE, L"Local\\XingYuIME_Server_v1");
    if (single_mutex && GetLastError() == ERROR_ALREADY_EXISTS) {
        if (cmdline && wcsstr(cmdline, L"--demo") != nullptr) {
            SendPipeSignalToExistingInstance(xingyu::ipc::MsgType::ShowDemo);
        }
        CloseHandle(single_mutex);
        return 0;
    }

    CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    {
    AppContext app;
    app.exe_dir = GetExeDir();
    std::wstring ffi_path = ResolveBundledFile(app.exe_dir, {
        L"xingyu_ffi.dll",
        L"target\\release\\xingyu_ffi.dll",
    });
    if (!ffi_path.empty()) {
        app.ffi.Load(ffi_path);
    }

    std::wstring local_data = GetLocalDataDirW();
    if (app.ffi.open) {
        std::string data_dir = WideToUtf8(local_data);
        app.core = app.ffi.open(data_dir.c_str());
        // Attach bundled BSD-3-Clause librime.dll from XingYu runtime dir if present (zero coupling to GPL Weasel)
        if (app.core && app.ffi.attach_rime) {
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
                app.ffi.attach_rime(
                    app.core,
                    WideToUtf8(rime_dll).c_str(),
                    WideToUtf8(shared_dir).c_str(),
                    WideToUtf8(user_dir).c_str());
            }
        }
    }

    // Create hidden message host window (no extra notification tray icon — user accesses Settings via FloatingBar / LangBar / Start Menu)
    WNDCLASSEXW hwc{ sizeof(hwc) };
    hwc.lpfnWndProc = HostWndProc;
    hwc.hInstance = hinst;
    hwc.lpszClassName = L"XingYuServerHostV1";
    RegisterClassExW(&hwc);
    app.host_hwnd = CreateWindowExW(0, L"XingYuServerHostV1", L"XingYuServer", 0, 0, 0, 0, 0, HWND_MESSAGE, nullptr, hinst, &app);

    app.shared_state.Open();
    // W09: Track candidate & floating bar initialization state cleanly; never dereference partially initialized DComp resources
    app.cand_ready = app.cand_win.Create(hinst);
    if (!app.cand_ready) {
        app.cand_win.Hide();
    }
    app.float_bar_ready = app.float_bar.Create(hinst);
    app.ApplyRenderSettingsOnUiThread();
    app.RefreshFromCoreOnUiThread();
    SetTimer(app.host_hwnd, kGameWatchTimerId, 250, nullptr);

    if (app.core && app.ffi.set_wake_callback) {
        app.ffi.set_wake_callback(app.core, &OnCoreWake, &app);
    }

    // Wire Floating Status Bar interactive actions directly into xingyu-core (serialized under tx_mu)
    app.float_bar.on_action = [&](const std::string& action) {
        if (action == "settings") {
            app.OpenStudioSettings();
            return;
        }
        if (!app.core) return;
        if (action == "ai") {
            bool triggered = false;
            {
                std::lock_guard<std::mutex> tx(app.tx_mu);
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

    // Wire Sogou-style hover micro-toolbar clicks straight into xingyu-core CRDT store!
    app.cand_win.on_hover_action = [&](const xingyu::ui::HoverActionEvent& ev) {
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
            // W12: Block hover-toolbar preference mutation during disconnect grace period (no active owner connection)
            if (app.active_owner_conn_id == 0 || app.active_owner_session_id == 0) return;
            // RUST01: Use exact rendered candidate identity captured from CandidateWindow frame
            if (char* js = app.ffi.candidate_action(
                    app.core, ev.action.c_str(), ev.schema_id.c_str(), ev.raw_input.c_str(),
                    ev.word_utf8.c_str(), ev.candidate_index + 1, ev.neighbor_utf8.c_str())) {
                JsonValue root;
                if (JsonParser(js).Parse(root) && root.IsObject()) {
                    const JsonValue* snap_val = root.Get("snapshot");
                    uint32_t rev = root.Get("revision") ? static_cast<uint32_t>(root.Get("revision")->AsNumber(0)) : 0;
                    bool sw = root.Get("shift_switch") ? root.Get("shift_switch")->AsBool(true) : true;
                    auto snap = ParseSnapshotObj(snap_val);
                    snap.revision = rev;
                    auto bar = AppContext::ParseBarStatus(snap_val);
                    uint32_t flags = AppContext::ComputeStateFlags(snap_val, sw);
                    if (rev >= app.last_published_rev) {
                        if (rev > 0) app.last_published_rev = rev;
                        app.shared_state.Publish(flags, snap.is_composing, rev, app.active_owner_session_id);
                        std::lock_guard<std::mutex> lk(app.state_mu);
                        app.pending_state = std::move(snap);
                        app.pending_state_rev = rev;
                        app.pending_bar_status = bar;
                    }
                }
                app.ffi.free_string(js);
                PostMessageW(app.host_hwnd, WM_XINGYU_UPDATE_UI, 0, 0);
            }
        }
    };

    app.cand_win.on_select_candidate = [&](int idx, uint32_t rendered_rev) {
        bool is_demo = false;
        {
            std::lock_guard<std::mutex> lk(app.state_mu);
            is_demo = app.demo_mode;
        }
        if (is_demo) {
            app.cand_win.Hide();
            return;
        }
        if (!app.core || (!app.ffi.select_candidate_rev && !app.ffi.select_candidate)) return;
        std::string commit;
        HWND notify_hwnd = nullptr;
        uint32_t owner_sid = 0;
        uint32_t owner_epoch = 0;
        {
            std::lock_guard<std::mutex> tx(app.tx_mu);
            // W12: Disable mouse clicks when disconnected or missing verified owner TSF notify window (zero unsafe SendInput fallback!)
            if (app.active_owner_conn_id == 0 || app.active_owner_session_id == 0 ||
                app.active_owner_pid == 0 || !app.active_owner_notify_hwnd || !IsWindow(app.active_owner_notify_hwnd)) {
                app.cand_win.Hide();
                return;
            }
            HWND fg = GetForegroundWindow();
            DWORD fg_pid = 0;
            if (!fg || !GetWindowThreadProcessId(fg, &fg_pid) || fg_pid != app.active_owner_pid) {
                app.cand_win.Hide();
                return;
            }
            owner_sid = app.active_owner_session_id;
            owner_epoch = app.active_owner_epoch;
            notify_hwnd = app.active_owner_notify_hwnd;
            char* js = app.ffi.select_candidate_rev
                ? app.ffi.select_candidate_rev(app.core, idx, rendered_rev)
                : app.ffi.select_candidate(app.core, idx);
            if (js) {
                JsonValue root;
                if (JsonParser(js).Parse(root) && root.IsObject()) {
                    if (auto* cv = root.Get("commit"); cv && !cv->IsNull()) {
                        commit = cv->AsString();
                    }
                    const JsonValue* snap_val = root.Get("snapshot");
                    uint32_t rev = root.Get("revision") ? static_cast<uint32_t>(root.Get("revision")->AsNumber(0)) : 0;
                    bool sw = root.Get("shift_switch") ? root.Get("shift_switch")->AsBool(true) : true;
                    auto snap = ParseSnapshotObj(snap_val);
                    snap.revision = rev;
                    auto bar = AppContext::ParseBarStatus(snap_val);
                    uint32_t flags = AppContext::ComputeStateFlags(snap_val, sw);
                    if (!commit.empty()) {
                        if (app.pending_mouse_commits.size() >= 16) {
                            app.pending_mouse_commits.pop_front();
                        }
                        app.pending_mouse_commits.push_back({
                            app.next_mouse_commit_seq++,
                            owner_sid,
                            owner_epoch,
                            commit
                        });
                        flags |= xingyu::ipc::kRespFlagPendingCommit;
                    }
                    if (rev >= app.last_published_rev) {
                        if (rev > 0) app.last_published_rev = rev;
                        app.shared_state.Publish(flags, snap.is_composing, rev, app.active_owner_session_id);
                        std::lock_guard<std::mutex> lk(app.state_mu);
                        app.pending_state = std::move(snap);
                        app.pending_state_rev = rev;
                        app.pending_bar_status = bar;
                        if (!app.pending_state.is_composing) {
                            app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
                        }
                    }
                }
                app.ffi.free_string(js);
            }
        }
        if (!commit.empty() && notify_hwnd && IsWindow(notify_hwnd)) {
            PostMessageW(notify_hwnd, g_wm_drain_commit, owner_sid, owner_epoch);
        }
        PostMessageW(app.host_hwnd, WM_XINGYU_UPDATE_UI, 0, 0);
    };

    // ALL helpers below MUST be called while holding app.tx_mu (IPC01/IPC01B/IPC05/IPC06/IPC07)!
    auto is_valid_grace_reconnect_locked = [&](uint64_t conn_id, DWORD client_pid, const xingyu::ipc::RequestHeader& hdr) -> bool {
        return app.active_owner_conn_id == 0 &&
            app.grace_session_id != 0 &&
            app.grace_session_id == hdr.session_id &&
            app.grace_epoch == hdr.context_epoch &&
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
        if (app.host_hwnd) {
            PostMessageW(app.host_hwnd, WM_XINGYU_DISARM_GRACE, 0, 0);
        }
    };

    auto is_verified_foreground_locked = [&](DWORD client_pid, const xingyu::ipc::RequestHeader& hdr) -> bool {
        if (client_pid == 0) return false;
        if ((hdr.flags & xingyu::ipc::kReqFlagForegroundThread) == 0) return false;
        HWND fg = GetForegroundWindow();
        DWORD fg_pid = 0;
        return fg && GetWindowThreadProcessId(fg, &fg_pid) && fg_pid == client_pid;
    };

    // IPC05 / W03: Bind ownership strictly to (conn_id, pid, session_id, context_epoch); verify grace reconnect identity & deadline!
    auto is_owner_locked = [&](uint64_t conn_id, DWORD client_pid, const xingyu::ipc::RequestHeader& hdr) -> bool {
        if (conn_id == 0 || hdr.session_id == 0) return false;
        if (app.active_owner_conn_id == conn_id &&
            app.active_owner_pid == client_pid &&
            app.active_owner_session_id == hdr.session_id &&
            hdr.context_epoch >= app.active_owner_epoch) {
            return true;
        }
        if (is_valid_grace_reconnect_locked(conn_id, client_pid, hdr)) {
            app.active_owner_conn_id = conn_id;
            app.active_owner_pid = client_pid;
            app.active_owner_session_id = hdr.session_id;
            app.active_owner_epoch = hdr.context_epoch;
            clear_grace_locked();
            return true;
        }
        return false;
    };

    auto can_mutate_locked = [&](uint64_t conn_id, DWORD client_pid, const xingyu::ipc::RequestHeader& hdr) -> bool {
        if (conn_id == 0 || hdr.session_id == 0) return false;
        // W03: Reject stale replaced conn_id or older epoch for the active/grace session BEFORE any foreground check!
        if (app.active_owner_session_id == hdr.session_id &&
            (hdr.context_epoch < app.active_owner_epoch ||
             (app.active_owner_conn_id != 0 && conn_id < app.active_owner_conn_id) ||
             (app.active_owner_conn_id == 0 && conn_id <= app.grace_min_conn_id))) {
            return false;
        }
        if (app.active_owner_conn_id == 0) {
            if (is_valid_grace_reconnect_locked(conn_id, client_pid, hdr)) {
                app.active_owner_conn_id = conn_id;
                app.active_owner_pid = client_pid;
                app.active_owner_session_id = hdr.session_id;
                app.active_owner_epoch = hdr.context_epoch;
                clear_grace_locked();
                return true;
            }
            // W01: If an unexpired grace composition exists, non-grace takeover MUST pass foreground PID + thread check!
            bool grace_alive = (app.grace_session_id != 0 && GetTickCount64() <= app.grace_deadline_tick);
            if (grace_alive && !is_verified_foreground_locked(client_pid, hdr)) {
                return false;
            }
            if (app.grace_session_id != 0 && app.core && app.ffi.clear_composition) {
                app.ffi.clear_composition(app.core);
            }
            clear_grace_locked();
            app.pending_mouse_commits.clear();
            app.active_owner_notify_hwnd = nullptr;
            app.owner_ai_allowed = (hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) == 0;
            app.active_owner_conn_id = conn_id;
            app.active_owner_pid = client_pid;
            app.active_owner_session_id = hdr.session_id;
            app.active_owner_epoch = hdr.context_epoch;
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
            bool switching_session = (app.active_owner_session_id != hdr.session_id);
            bool switching_app = (app.active_owner_pid != 0 && app.active_owner_pid != client_pid);
            if (switching_session && app.core && app.ffi.clear_composition) {
                app.ffi.clear_composition(app.core);
            }
            app.pending_mouse_commits.clear();
            app.active_owner_notify_hwnd = nullptr;
            app.owner_ai_allowed = (hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) == 0;
            app.active_owner_conn_id = conn_id;
            app.active_owner_pid = client_pid;
            app.active_owner_session_id = hdr.session_id;
            app.active_owner_epoch = hdr.context_epoch;
            if (switching_session) {
                std::lock_guard<std::mutex> lk(app.state_mu);
                app.last_policy_rev = 0;
                app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
            }
            if (switching_app) {
                HWND fg = GetForegroundWindow();
                std::string proc_name = fg ? AppContext::GetWindowProcessBasenameLower(fg) : std::string();
                if (app.core && app.ffi.focus_app && !proc_name.empty()) {
                    if (char* fjs = app.ffi.focus_app(app.core, proc_name.c_str())) {
                        app.ffi.free_string(fjs);
                    }
                }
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
                out.state_flags = AppContext::ComputeStateFlags(root.Get("snapshot"), sw);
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
        const JsonValue* snap_val = root.Get("snapshot");
        auto snap = ParseSnapshotObj(snap_val);
        snap.revision = out.state_revision;
        auto bar = AppContext::ParseBarStatus(snap_val);
        out.is_composing = snap.is_composing;
        out.state_flags = AppContext::ComputeStateFlags(snap_val, shift_sw);
        if (snap_val && snap_val->IsObject()) {
            if (auto* pv = snap_val->Get("preedit")) out.preedit_utf8 = pv->AsString();
        }
        auto pol = static_cast<xingyu::ipc::UiPolicy>(hdr.ui_policy);
        bool want_snap = force_snapshot ||
            (hdr.flags & xingyu::ipc::kReqFlagWantSnapshot) != 0 ||
            (out.is_composing && (pol == xingyu::ipc::UiPolicy::Unknown || pol == xingyu::ipc::UiPolicy::HostDraw));
        if (want_snap) {
            out.snapshot_json = ExtractTopLevelJsonFieldRaw(raw, "snapshot");
        }
        // IPC07: Monotonic publication under tx_mu guarantees zero out-of-order overwrites!
        if (force_publish || out.state_revision == 0 || out.state_revision >= app.last_published_rev) {
            if (out.state_revision > 0) app.last_published_rev = out.state_revision;
            app.shared_state.Publish(out.state_flags, out.is_composing, out.state_revision, app.active_owner_session_id);
            std::lock_guard<std::mutex> lk(app.state_mu);
            app.demo_mode = false;
            if (!out.is_composing) {
                // UI01: Reset HostDraw policy when composition ends so idle floating bar restores & next composition renegotiates
                app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
            } else if (update_policy) {
                app.active_ui_policy = pol;
            }
            app.pending_state = std::move(snap);
            app.pending_state_rev = out.state_revision;
            app.pending_bar_status = bar;
        }
    };

    // Start Named Pipe IPC v2 server for XingYuTSF.dll & XingYu Studio
    app.pipe.Start([&](uint64_t conn_id, DWORD client_pid, const xingyu::ipc::RequestHeader& hdr, const std::vector<uint8_t>& payload) -> xingyu::ipc::DispatchResult {
        xingyu::ipc::DispatchResult out{};
        auto type = static_cast<xingyu::ipc::MsgType>(hdr.type);
        // Admin/Studio control messages permitted with session_id == 0
        if (type == xingyu::ipc::MsgType::Ping) {
            std::lock_guard<std::mutex> tx(app.tx_mu);
            out.handled = true;
            if (app.core && app.ffi.get_state_revision) {
                out.state_revision = static_cast<uint32_t>(app.ffi.get_state_revision(app.core));
            }
            return out;
        }
        if (type == xingyu::ipc::MsgType::ShowDemo) {
            PostMessageW(app.host_hwnd, WM_XINGYU_SHOW_DEMO, 0, 0);
            out.handled = true;
            return out;
        }
        if (type == xingyu::ipc::MsgType::ReloadSettings) {
            bool ok = true;
            {
                std::lock_guard<std::mutex> tx(app.tx_mu);
                if (app.core && app.ffi.reload_settings) {
                    ok = (app.ffi.reload_settings(app.core) != 0);
                }
            }
            if (ok) {
                PostMessageW(app.host_hwnd, WM_XINGYU_RELOAD_SETTINGS, 0, 0);
                PostMessageW(app.host_hwnd, WM_XINGYU_AI_WAKE, 0, 0);
            }
            out.handled = ok;
            return out;
        }

        std::lock_guard<std::mutex> tx(app.tx_mu);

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
                    PostMessageW(app.host_hwnd, WM_XINGYU_UPDATE_UI, 0, 0);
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
            // W03: Reject stale FocusIn from same session with older epoch or older replaced conn_id
            if (app.active_owner_session_id == hdr.session_id &&
                (hdr.context_epoch < app.active_owner_epoch ||
                 (app.active_owner_conn_id != 0 && conn_id < app.active_owner_conn_id) ||
                 (app.active_owner_conn_id == 0 && conn_id <= app.grace_min_conn_id))) {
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

            // W01: Enforce foreground PID + foreground thread BOTH when an active owner is composing
            // AND during an unexpired disconnect grace window!
            bool owner_composing = false;
            {
                std::lock_guard<std::mutex> lk(app.state_mu);
                owner_composing = app.pending_state.is_composing;
            }
            bool has_live_owner = (app.active_owner_conn_id != 0) ||
                (app.grace_session_id != 0 && GetTickCount64() <= app.grace_deadline_tick);
            if (!is_reconnect && owner_composing && has_live_owner) {
                if (!is_verified_foreground_locked(client_pid, hdr)) {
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
                app.pending_mouse_commits.clear();
                app.active_owner_notify_hwnd = nullptr;
                app.owner_ai_allowed = (hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) == 0;
                std::lock_guard<std::mutex> lk(app.state_mu);
                app.last_policy_rev = 0;
                app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
            } else if ((hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) != 0) {
                app.owner_ai_allowed = false;
            }
            app.active_owner_conn_id = conn_id;
            app.active_owner_pid = client_pid;
            app.active_owner_session_id = hdr.session_id;
            app.active_owner_epoch = hdr.context_epoch;
            if (!is_reconnect) {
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
            out.handled = true;
            PostMessageW(app.host_hwnd, WM_XINGYU_UPDATE_UI, 0, 0);
            return out;
        }
        if (type == xingyu::ipc::MsgType::FocusOut || type == xingyu::ipc::MsgType::CancelComposition) {
            // IPC01B: Ownership verification, clear, and shared-state publish execute in ONE atomic tx_mu transaction
            if (is_owner_locked(conn_id, client_pid, hdr)) {
                if (app.core && app.ffi.clear_composition) {
                    app.ffi.clear_composition(app.core);
                }
                {
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
                    app.last_policy_rev = 0;
                }
                if (app.core && app.ffi.get_snapshot_json) {
                    if (char* js = app.ffi.get_snapshot_json(app.core)) {
                        publish_from_ffi_locked(hdr, js, out, false, false, true);
                        app.ffi.free_string(js);
                    }
                }
                if (type == xingyu::ipc::MsgType::FocusOut) {
                    clear_grace_locked();
                    app.active_owner_conn_id = 0;
                    app.active_owner_pid = 0;
                    app.active_owner_session_id = 0;
                    app.active_owner_epoch = 0;
                    app.active_owner_notify_hwnd = nullptr;
                    app.owner_ai_allowed = true;
                    app.pending_mouse_commits.clear();
                }
                PostMessageW(app.host_hwnd, WM_XINGYU_UPDATE_UI, 0, 0);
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
                    accepted = true;
                    // W14: Redraw on ANY policy transition (including Unknown -> ServerDraw!)
                    need_redraw = (prev != pol);
                }
            }
            if (accepted && need_redraw) {
                PostMessageW(app.host_hwnd, WM_XINGYU_UPDATE_UI, 0, 0);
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
            if (!can_mutate_locked(conn_id, client_pid, hdr)) {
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
                PostMessageW(app.host_hwnd, WM_XINGYU_UPDATE_UI, 0, 0);
            }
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
                PostMessageW(app.host_hwnd, WM_XINGYU_UPDATE_UI, 0, 0);
            }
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
                PostMessageW(app.host_hwnd, WM_XINGYU_UPDATE_UI, 0, 0);
            }
            return out;
        }
        if ((type == xingyu::ipc::MsgType::KeyDown || type == xingyu::ipc::MsgType::KeyUp) &&
            payload.size() == sizeof(xingyu::ipc::KeyPayload) && app.core) {
            if (!can_mutate_locked(conn_id, client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            // W04: Deduplicate already-processed seq for same (session_id, epoch)
            if (hdr.seq != 0 &&
                app.last_req_session_id == hdr.session_id &&
                app.last_req_epoch == hdr.context_epoch &&
                hdr.seq <= app.last_req_seq) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            app.last_req_session_id = hdr.session_id;
            app.last_req_epoch = hdr.context_epoch;
            app.last_req_seq = hdr.seq;

            xingyu::ipc::KeyPayload kp{};
            std::memcpy(&kp, payload.data(), sizeof(kp));
            int sensitive = (hdr.flags & xingyu::ipc::kReqFlagSensitive) ? 1 : 0;
            if (sensitive || (hdr.flags & xingyu::ipc::kReqFlagUnverifiedAiBlocked) != 0) {
                app.owner_ai_allowed = false;
            }
            // W06: Block Tab AI if context sensitivity was unverified/sensitive at any point during this epoch!
            if (kp.keycode == 0xFF09 && !app.owner_ai_allowed) {
                fill_authentic_flags_locked(out);
                out.handled = false;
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
                    PostMessageW(app.host_hwnd, WM_XINGYU_UPDATE_UI, 0, 0);
                } else {
                    PostMessageW(app.host_hwnd, WM_XINGYU_UPDATE_BAR, 0, 0);
                }
            }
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
        if (armed_gen != 0 && app.host_hwnd) {
            PostMessageW(app.host_hwnd, WM_XINGYU_ARM_GRACE, static_cast<WPARAM>(armed_gen), 0);
        }
    });

    if (cmdline && wcsstr(cmdline, L"--demo") != nullptr) {
        app.ShowInteractiveDemo();
    }

    MSG msg{};
    while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    if (app.core && app.ffi.set_wake_callback) {
        app.ffi.set_wake_callback(app.core, nullptr, nullptr);
    }
    app.pipe.Stop();
    while (app.sync_in_flight.load()) {
        Sleep(20);
    }
    if (app.core && app.ffi.close) {
        app.ffi.close(app.core);
    }
    } // AppContext & all COM D2D/D3D/DComp resources destroyed BEFORE CoUninitialize!
    CoUninitialize();
    if (single_mutex) CloseHandle(single_mutex);
    return 0;
}
