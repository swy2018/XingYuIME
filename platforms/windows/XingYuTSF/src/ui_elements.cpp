#include "ui_elements.h"
#include "tsf_service.h"
#include <olectl.h>
#include <algorithm>
#include <cctype>
#include <cstring>

namespace xingyu::tsf {

namespace {

std::wstring Utf8ToWideLocal(const std::string& s) {
    if (s.empty()) return {};
    int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
    if (n <= 0) return {};
    std::wstring w(n, L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), w.data(), n);
    return w;
}

bool IsSystemTaskbarLightTheme() {
    DWORD val = 0;
    DWORD sz = sizeof(val);
    if (RegGetValueW(
            HKEY_CURRENT_USER,
            L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
            L"SystemUsesLightTheme",
            RRF_RT_REG_DWORD,
            nullptr,
            &val,
            &sz) == ERROR_SUCCESS) {
        return val != 0;
    }
    return false;
}

// Minimal safe JSON extractor specifically for CompositionSnapshot inside TSF DLL
class MiniJson {
public:
    explicit MiniJson(const std::string& s) : s_(s) {}

    void SkipWs() {
        while (i_ < s_.size() && std::isspace(static_cast<unsigned char>(s_[i_]))) ++i_;
    }

    static void AppendUtf8(std::string& out, uint32_t cp) {
        if (cp <= 0x7F) out.push_back(static_cast<char>(cp));
        else if (cp <= 0x7FF) {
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

    bool Hex4(uint32_t& out) {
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

    bool ReadString(std::string& out) {
        SkipWs();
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
                    if (!Hex4(u1)) return false;
                    if (u1 >= 0xD800 && u1 <= 0xDBFF && i_ + 2 <= s_.size() && s_[i_] == '\\' && s_[i_ + 1] == 'u') {
                        i_ += 2;
                        uint32_t u2 = 0;
                        if (!Hex4(u2)) return false;
                        if (u2 >= 0xDC00 && u2 <= 0xDFFF) {
                            AppendUtf8(out, 0x10000 + (((u1 - 0xD800) << 10) | (u2 - 0xDC00)));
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

    bool ReadInt(int& out) {
        SkipWs();
        size_t start = i_;
        if (i_ < s_.size() && s_[i_] == '-') ++i_;
        while (i_ < s_.size() && std::isdigit(static_cast<unsigned char>(s_[i_]))) ++i_;
        if (i_ == start) return false;
        try {
            out = std::stoi(s_.substr(start, i_ - start));
            return true;
        } catch (...) {
            return false;
        }
    }

    bool SkipValue(int depth = 0) {
        if (depth > 24) return false;
        SkipWs();
        if (i_ >= s_.size()) return false;
        char c = s_[i_];
        if (c == '"') {
            std::string dummy;
            return ReadString(dummy);
        }
        if (c == '{') {
            ++i_;
            SkipWs();
            if (i_ < s_.size() && s_[i_] == '}') { ++i_; return true; }
            while (i_ < s_.size()) {
                std::string k;
                if (!ReadString(k)) return false;
                SkipWs();
                if (i_ >= s_.size() || s_[i_] != ':') return false;
                ++i_;
                if (!SkipValue(depth + 1)) return false;
                SkipWs();
                if (i_ < s_.size() && s_[i_] == ',') { ++i_; continue; }
                if (i_ < s_.size() && s_[i_] == '}') { ++i_; return true; }
                return false;
            }
            return false;
        }
        if (c == '[') {
            ++i_;
            SkipWs();
            if (i_ < s_.size() && s_[i_] == ']') { ++i_; return true; }
            while (i_ < s_.size()) {
                if (!SkipValue(depth + 1)) return false;
                SkipWs();
                if (i_ < s_.size() && s_[i_] == ',') { ++i_; continue; }
                if (i_ < s_.size() && s_[i_] == ']') { ++i_; return true; }
                return false;
            }
            return false;
        }
        while (i_ < s_.size() && s_[i_] != ',' && s_[i_] != '}' && s_[i_] != ']' && !std::isspace(static_cast<unsigned char>(s_[i_]))) {
            ++i_;
        }
        return true;
    }

    bool ParseSnapshot(UiLessSnapshot& out) {
        out = {};
        bool saw_snapshot_field = false;
        SkipWs();
        if (i_ >= s_.size() || s_[i_] != '{') return false;
        ++i_;
        SkipWs();
        if (i_ < s_.size() && s_[i_] == '}') { ++i_; return false; }
        while (i_ < s_.size()) {
            std::string key;
            if (!ReadString(key)) return false;
            SkipWs();
            if (i_ >= s_.size() || s_[i_] != ':') return false;
            ++i_;
            SkipWs();
            if (key == "preedit") {
                std::string v;
                if (!ReadString(v)) return false;
                out.preedit = Utf8ToWideLocal(v);
                saw_snapshot_field = true;
            } else if (key == "page_size") {
                int v = 9;
                if (!ReadInt(v)) return false;
                out.page_size = std::clamp(v, 1, 16);
                saw_snapshot_field = true;
            } else if (key == "page_no") {
                int v = 0;
                if (!ReadInt(v)) return false;
                out.current_page = std::max(0, v);
                saw_snapshot_field = true;
            } else if (key == "highlighted_index") {
                int v = 0;
                if (!ReadInt(v)) return false;
                out.highlighted_index = std::max(0, v);
                saw_snapshot_field = true;
            } else if (key == "candidates" && i_ < s_.size() && s_[i_] == '[') {
                saw_snapshot_field = true;
                ++i_;
                SkipWs();
                if (i_ < s_.size() && s_[i_] == ']') {
                    ++i_;
                } else {
                    while (i_ < s_.size()) {
                        SkipWs();
                        if (i_ >= s_.size() || s_[i_] != '{') return false;
                        ++i_;
                        std::string text;
                        SkipWs();
                        if (i_ < s_.size() && s_[i_] == '}') {
                            ++i_;
                        } else {
                            while (i_ < s_.size()) {
                                std::string ck;
                                if (!ReadString(ck)) return false;
                                SkipWs();
                                if (i_ >= s_.size() || s_[i_] != ':') return false;
                                ++i_;
                                if (ck == "text") {
                                    if (!ReadString(text)) return false;
                                } else {
                                    if (!SkipValue(1)) return false;
                                }
                                SkipWs();
                                if (i_ < s_.size() && s_[i_] == ',') { ++i_; continue; }
                                if (i_ < s_.size() && s_[i_] == '}') { ++i_; break; }
                                return false;
                            }
                        }
                        if (!text.empty()) {
                            out.candidates.push_back(Utf8ToWideLocal(text));
                        }
                        SkipWs();
                        if (i_ < s_.size() && s_[i_] == ',') { ++i_; continue; }
                        if (i_ < s_.size() && s_[i_] == ']') { ++i_; break; }
                        return false;
                    }
                }
            } else {
                if (!SkipValue(0)) return false;
            }
            SkipWs();
            if (i_ < s_.size() && s_[i_] == ',') { ++i_; continue; }
            if (i_ < s_.size() && s_[i_] == '}') { ++i_; return saw_snapshot_field; }
            return false;
        }
        return false;
    }

private:
    const std::string& s_;
    size_t i_ = 0;
};

} // namespace

bool ParseUiLessSnapshotJson(const std::string& json, UiLessSnapshot& out) {
    if (json.empty()) return false;
    return MiniJson(json).ParseSnapshot(out);
}

// ---------- XingYuCandidateUIElement ----------

XingYuCandidateUIElement::XingYuCandidateUIElement() {
    ++g_dll_ref_count;
}

XingYuCandidateUIElement::~XingYuCandidateUIElement() {
    if (doc_mgr_) {
        doc_mgr_->Release();
        doc_mgr_ = nullptr;
    }
}

void XingYuCandidateUIElement::SetDocumentMgr(ITfDocumentMgr* pdim) {
    if (doc_mgr_ == pdim) return;
    if (doc_mgr_) doc_mgr_->Release();
    doc_mgr_ = pdim;
    if (doc_mgr_) doc_mgr_->AddRef();
}

void XingYuCandidateUIElement::UpdateSnapshot(const UiLessSnapshot& snap, uint32_t revision) {
    bool same_preedit = (!snap.preedit.empty() && snap.preedit == snap_.preedit);
    snap_ = snap;
    snapshot_revision_ = revision;
    if (!same_preedit) {
        has_host_selection_ = false;
        host_selection_invalidated_ = false;
        host_selected_text_.clear();
    } else if (has_host_selection_ && !host_selected_text_.empty()) {
        // TSF02: Preserve host SetSelection highlight by candidate identity across async AI updates;
        // if displaced out of the list, mark invalidated and refuse Finalize until host re-selects!
        bool found = false;
        for (size_t i = 0; i < snap_.candidates.size(); ++i) {
            if (snap_.candidates[i] == host_selected_text_) {
                snap_.highlighted_index = static_cast<int>(i);
                found = true;
                break;
            }
        }
        host_selection_invalidated_ = !found;
    }
}

STDMETHODIMP XingYuCandidateUIElement::QueryInterface(REFIID riid, void** ppvObj) {
    if (!ppvObj) return E_INVALIDARG;
    *ppvObj = nullptr;
    if (IsEqualIID(riid, IID_IUnknown)) {
        qi_mask_ |= 0x01u;
        *ppvObj = static_cast<ITfCandidateListUIElementBehavior*>(this);
        AddRef();
        return S_OK;
    }
    if (IsEqualIID(riid, IID_ITfUIElement)) {
        qi_mask_ |= 0x02u;
        *ppvObj = static_cast<ITfCandidateListUIElementBehavior*>(this);
        AddRef();
        return S_OK;
    }
    if (IsEqualIID(riid, IID_ITfCandidateListUIElement)) {
        qi_mask_ |= 0x04u;
        *ppvObj = static_cast<ITfCandidateListUIElementBehavior*>(this);
        AddRef();
        return S_OK;
    }
    if (IsEqualIID(riid, IID_ITfCandidateListUIElementBehavior)) {
        qi_mask_ |= 0x08u;
        *ppvObj = static_cast<ITfCandidateListUIElementBehavior*>(this);
        AddRef();
        return S_OK;
    }
    qi_mask_ |= 0x10u;
    has_unknown_qi_ = true;
    last_unknown_qi_ = riid;
    return E_NOINTERFACE;
}

STDMETHODIMP_(ULONG) XingYuCandidateUIElement::AddRef() { return ++ref_count_; }

STDMETHODIMP_(ULONG) XingYuCandidateUIElement::Release() {
    ULONG r = --ref_count_;
    if (r == 0) {
        delete this;
        --g_dll_ref_count;
    }
    return r;
}

STDMETHODIMP XingYuCandidateUIElement::GetDescription(BSTR* pbstrDescription) {
    if (!pbstrDescription) return E_INVALIDARG;
    *pbstrDescription = SysAllocString(L"星语候选列表");
    return *pbstrDescription ? S_OK : E_OUTOFMEMORY;
}

STDMETHODIMP XingYuCandidateUIElement::GetGUID(GUID* pguid) {
    if (!pguid) return E_INVALIDARG;
    *pguid = GUID_XingYuCandidateUIElement;
    return S_OK;
}

STDMETHODIMP XingYuCandidateUIElement::Show(BOOL bShow) {
    shown_ = bShow;
    AddRef();
    auto cb = on_host_show;
    if (cb) cb(bShow);
    Release();
    return S_OK;
}

STDMETHODIMP XingYuCandidateUIElement::IsShown(BOOL* pbShow) {
    if (!pbShow) return E_INVALIDARG;
    *pbShow = shown_;
    return S_OK;
}

STDMETHODIMP XingYuCandidateUIElement::GetUpdatedFlags(DWORD* pdwFlags) {
    if (!pdwFlags) return E_INVALIDARG;
    ++get_flags_calls_;
    *pdwFlags = TF_CLUIE_DOCUMENTMGR | TF_CLUIE_COUNT | TF_CLUIE_SELECTION |
                TF_CLUIE_STRING | TF_CLUIE_PAGEINDEX | TF_CLUIE_CURRENTPAGE;
    return S_OK;
}

STDMETHODIMP XingYuCandidateUIElement::GetDocumentMgr(ITfDocumentMgr** ppdim) {
    if (!ppdim) return E_INVALIDARG;
    ++get_doc_mgr_calls_;
    *ppdim = doc_mgr_;
    if (doc_mgr_) doc_mgr_->AddRef();
    return doc_mgr_ ? S_OK : E_FAIL;
}

STDMETHODIMP XingYuCandidateUIElement::GetCount(UINT* puCount) {
    if (!puCount) return E_INVALIDARG;
    ++get_count_calls_;
    *puCount = static_cast<UINT>(snap_.candidates.size());
    return S_OK;
}

STDMETHODIMP XingYuCandidateUIElement::GetSelection(UINT* puIndex) {
    if (!puIndex) return E_INVALIDARG;
    ++get_sel_calls_;
    if (snap_.candidates.empty()) {
        *puIndex = 0;
        return S_OK;
    }
    int idx = std::clamp(snap_.highlighted_index, 0, static_cast<int>(snap_.candidates.size()) - 1);
    *puIndex = static_cast<UINT>(idx);
    return S_OK;
}

STDMETHODIMP XingYuCandidateUIElement::GetString(UINT uIndex, BSTR* pstr) {
    if (!pstr) return E_INVALIDARG;
    *pstr = nullptr;
    if (uIndex >= snap_.candidates.size()) return E_INVALIDARG;
    *pstr = SysAllocString(snap_.candidates[uIndex].c_str());
    if (!*pstr) return E_OUTOFMEMORY;
    uint32_t calls = ++get_string_calls_;
    if (calls == 1) {
        auto cb = on_host_read_candidates;
        if (cb) {
            AddRef();
            cb();
            Release();
        }
    }
    return S_OK;
}

STDMETHODIMP XingYuCandidateUIElement::GetPageIndex(UINT* pIndex, UINT uSize, UINT* puPageCnt) {
    if (!puPageCnt) return E_INVALIDARG;
    ++get_page_index_calls_;
    const UINT page_cnt = snap_.candidates.empty() ? 0u : 1u;
    *puPageCnt = page_cnt;
    if (!pIndex || page_cnt == 0 || uSize == 0) return S_OK;
    pIndex[0] = 0;
    return S_OK;
}

STDMETHODIMP XingYuCandidateUIElement::SetPageIndex(UINT*, UINT) {
    return S_OK;
}

STDMETHODIMP XingYuCandidateUIElement::GetCurrentPage(UINT* puPage) {
    if (!puPage) return E_INVALIDARG;
    *puPage = 0;
    return S_OK;
}

STDMETHODIMP XingYuCandidateUIElement::SetSelection(UINT nIndex) {
    // TSF02: SetSelection moves highlight and records candidate identity for AI refresh survival
    if (nIndex < snap_.candidates.size()) {
        snap_.highlighted_index = static_cast<int>(nIndex);
        host_selected_text_ = snap_.candidates[nIndex];
        has_host_selection_ = true;
        host_selection_invalidated_ = false;
    }
    return S_OK;
}

STDMETHODIMP XingYuCandidateUIElement::Finalize() {
    if (host_selection_invalidated_) {
        // TSF02: Refuse committing default item after host-selected candidate disappeared
        return S_OK;
    }
    auto cb = on_finalize;
    if (cb && !snap_.candidates.empty()) {
        UINT sel = static_cast<UINT>(std::clamp(snap_.highlighted_index, 0, static_cast<int>(snap_.candidates.size()) - 1));
        uint32_t rev = snapshot_revision_;
        has_host_selection_ = false;
        host_selection_invalidated_ = false;
        host_selected_text_.clear();
        AddRef();
        cb(sel, rev);
        Release();
    }
    return S_OK;
}

STDMETHODIMP XingYuCandidateUIElement::Abort() {
    auto cb = on_abort;
    if (cb) {
        AddRef();
        cb();
        Release();
    }
    return S_OK;
}

// ---------- XingYuReadingUIElement ----------

XingYuReadingUIElement::XingYuReadingUIElement() {
    ++g_dll_ref_count;
}

XingYuReadingUIElement::~XingYuReadingUIElement() {
    if (ctx_) {
        ctx_->Release();
        ctx_ = nullptr;
    }
}

void XingYuReadingUIElement::SetContext(ITfContext* pic) {
    if (ctx_ == pic) return;
    if (ctx_) ctx_->Release();
    ctx_ = pic;
    if (ctx_) ctx_->AddRef();
}

void XingYuReadingUIElement::UpdatePreedit(const std::wstring& preedit) {
    preedit_ = preedit;
}

STDMETHODIMP XingYuReadingUIElement::QueryInterface(REFIID riid, void** ppvObj) {
    if (!ppvObj) return E_INVALIDARG;
    *ppvObj = nullptr;
    if (IsEqualIID(riid, IID_IUnknown) ||
        IsEqualIID(riid, IID_ITfUIElement) ||
        IsEqualIID(riid, IID_ITfReadingInformationUIElement)) {
        *ppvObj = static_cast<ITfReadingInformationUIElement*>(this);
        AddRef();
        return S_OK;
    }
    return E_NOINTERFACE;
}

STDMETHODIMP_(ULONG) XingYuReadingUIElement::AddRef() { return ++ref_count_; }

STDMETHODIMP_(ULONG) XingYuReadingUIElement::Release() {
    ULONG r = --ref_count_;
    if (r == 0) {
        delete this;
        --g_dll_ref_count;
    }
    return r;
}

STDMETHODIMP XingYuReadingUIElement::GetDescription(BSTR* pbstrDescription) {
    if (!pbstrDescription) return E_INVALIDARG;
    *pbstrDescription = SysAllocString(L"星语预输入拼音");
    return *pbstrDescription ? S_OK : E_OUTOFMEMORY;
}

STDMETHODIMP XingYuReadingUIElement::GetGUID(GUID* pguid) {
    if (!pguid) return E_INVALIDARG;
    *pguid = GUID_XingYuReadingUIElement;
    return S_OK;
}

STDMETHODIMP XingYuReadingUIElement::Show(BOOL bShow) {
    shown_ = bShow;
    return S_OK;
}

STDMETHODIMP XingYuReadingUIElement::IsShown(BOOL* pbShow) {
    if (!pbShow) return E_INVALIDARG;
    *pbShow = shown_;
    return S_OK;
}

STDMETHODIMP XingYuReadingUIElement::GetUpdatedFlags(DWORD* pdwFlags) {
    if (!pdwFlags) return E_INVALIDARG;
    *pdwFlags = TF_RIUIE_CONTEXT | TF_RIUIE_STRING | TF_RIUIE_MAXREADINGSTRINGLENGTH |
                TF_RIUIE_ERRORINDEX | TF_RIUIE_VERTICALORDER;
    return S_OK;
}

STDMETHODIMP XingYuReadingUIElement::GetContext(ITfContext** ppic) {
    if (!ppic) return E_INVALIDARG;
    *ppic = ctx_;
    if (ctx_) ctx_->AddRef();
    return ctx_ ? S_OK : E_FAIL;
}

STDMETHODIMP XingYuReadingUIElement::GetString(BSTR* pstr) {
    if (!pstr) return E_INVALIDARG;
    *pstr = SysAllocString(preedit_.c_str());
    return *pstr ? S_OK : E_OUTOFMEMORY;
}

STDMETHODIMP XingYuReadingUIElement::GetMaxReadingStringLength(UINT* pcchMax) {
    if (!pcchMax) return E_INVALIDARG;
    *pcchMax = static_cast<UINT>(std::max<size_t>(32, preedit_.size()));
    return S_OK;
}

STDMETHODIMP XingYuReadingUIElement::GetErrorIndex(UINT* pErrorIndex) {
    if (!pErrorIndex) return E_INVALIDARG;
    *pErrorIndex = 0;
    return S_OK;
}

STDMETHODIMP XingYuReadingUIElement::IsVerticalOrderPreferred(BOOL* pfVertical) {
    if (!pfVertical) return E_INVALIDARG;
    *pfVertical = FALSE;
    return S_OK;
}

// ---------- XingYuLangBarButton (Minimalist 中 / 英 / 繁 / あ) ----------

XingYuLangBarButton::XingYuLangBarButton(const GUID& service_clsid)
    : clsid_(service_clsid) {
    ++g_dll_ref_count;
}

XingYuLangBarButton::~XingYuLangBarButton() {
    if (sink_) {
        sink_->Release();
        sink_ = nullptr;
    }
}

void XingYuLangBarButton::SetModeBadge(wchar_t badge_char, const wchar_t* tooltip) {
    bool changed = (badge_ != badge_char) || (tooltip && tooltip_ != tooltip);
    badge_ = badge_char;
    if (tooltip) tooltip_ = tooltip;
    if (changed && sink_) {
        // R4: Pin sink_ across re-entrant host OnUpdate callbacks
        ITfLangBarItemSink* s = sink_;
        s->AddRef();
        s->OnUpdate(TF_LBI_ICON | TF_LBI_TEXT | TF_LBI_TOOLTIP);
        s->Release();
    }
}

STDMETHODIMP XingYuLangBarButton::QueryInterface(REFIID riid, void** ppvObj) {
    if (!ppvObj) return E_INVALIDARG;
    *ppvObj = nullptr;
    if (IsEqualIID(riid, IID_IUnknown) ||
        IsEqualIID(riid, IID_ITfLangBarItem) ||
        IsEqualIID(riid, IID_ITfLangBarItemButton)) {
        *ppvObj = static_cast<ITfLangBarItemButton*>(this);
    } else if (IsEqualIID(riid, IID_ITfSource)) {
        *ppvObj = static_cast<ITfSource*>(this);
    } else {
        return E_NOINTERFACE;
    }
    AddRef();
    return S_OK;
}

STDMETHODIMP_(ULONG) XingYuLangBarButton::AddRef() { return ++ref_count_; }

STDMETHODIMP_(ULONG) XingYuLangBarButton::Release() {
    ULONG r = --ref_count_;
    if (r == 0) {
        delete this;
        --g_dll_ref_count;
    }
    return r;
}

STDMETHODIMP XingYuLangBarButton::GetInfo(TF_LANGBARITEMINFO* pInfo) {
    if (!pInfo) return E_INVALIDARG;
    std::memset(pInfo, 0, sizeof(*pInfo));
    pInfo->clsidService = clsid_;
    pInfo->guidItem = GUID_LBI_INPUTMODE;
    pInfo->dwStyle = TF_LBI_STYLE_BTN_BUTTON | TF_LBI_STYLE_SHOWNINTRAY;
    pInfo->ulSort = 0;
    wcsncpy_s(pInfo->szDescription, L"星语输入模式", _TRUNCATE);
    return S_OK;
}

STDMETHODIMP XingYuLangBarButton::GetStatus(DWORD* pdwStatus) {
    if (!pdwStatus) return E_INVALIDARG;
    *pdwStatus = 0;
    return S_OK;
}

STDMETHODIMP XingYuLangBarButton::Show(BOOL) {
    return S_OK;
}

STDMETHODIMP XingYuLangBarButton::GetTooltipString(BSTR* pbstrToolTip) {
    if (!pbstrToolTip) return E_INVALIDARG;
    *pbstrToolTip = SysAllocString(tooltip_.c_str());
    return *pbstrToolTip ? S_OK : E_OUTOFMEMORY;
}

STDMETHODIMP XingYuLangBarButton::OnClick(TfLBIClick click, POINT pt, const RECT* prcArea) {
    if (click == TF_LBI_CLK_LEFT) {
        auto cb = on_click;
        if (cb) { AddRef(); cb(); Release(); }
    } else if (click == TF_LBI_CLK_RIGHT) {
        POINT anchor = pt;
        if (anchor.x == 0 && anchor.y == 0) {
            if (prcArea && (prcArea->left != 0 || prcArea->top != 0)) {
                anchor.x = prcArea->left;
                anchor.y = prcArea->top;
            } else {
                GetCursorPos(&anchor);
            }
        }
        auto cb = on_right_click;
        if (cb) { AddRef(); cb(anchor); Release(); }
    }
    return S_OK;
}

STDMETHODIMP XingYuLangBarButton::InitMenu(ITfMenu* pMenu) {
    if (!pMenu) return E_INVALIDARG;
    auto add = [&](UINT id, DWORD flags, const wchar_t* text) {
        pMenu->AddMenuItem(id, flags, nullptr, nullptr, text, text ? static_cast<ULONG>(wcslen(text)) : 0, nullptr);
    };
    bool is_ascii = (state_flags_ & xingyu::ipc::kRespFlagAsciiMode) != 0;
    bool is_ascii_punct = (state_flags_ & xingyu::ipc::kRespFlagAsciiPunct) != 0;
    bool is_full_shape = (state_flags_ & xingyu::ipc::kRespFlagFullShape) != 0;
    bool is_tw = (state_flags_ & xingyu::ipc::kRespFlagModeTw) != 0;
    bool is_ja = (state_flags_ & xingyu::ipc::kRespFlagModeJa) != 0;

    add(101, !is_ascii ? TF_LBMENUF_CHECKED : 0, is_ascii ? L"切换为中文输入 (Shift)" : L"中文输入 (Shift 切英文)");
    add(102, !is_ascii_punct ? TF_LBMENUF_CHECKED : 0, L"中文标点");
    add(103, is_full_shape ? TF_LBMENUF_CHECKED : 0, L"全角字符");
    add(0, TF_LBMENUF_SEPARATOR, nullptr);
    add(104, is_tw ? TF_LBMENUF_CHECKED : 0, L"台湾繁体 (Ctrl+Shift+F)");
    add(105, is_ja ? TF_LBMENUF_CHECKED : 0, L"完整日语 (Ctrl+Shift+J)");
    add(106, 0, L"人名模式 (Ctrl+Shift+R)");
    add(107, 0, L"拆字与五笔画反查 (Shift+U)");
    add(108, 0, L"变音欧洲字母 (Ctrl+Shift+')");
    add(0, TF_LBMENUF_SEPARATOR, nullptr);
    add(100, 0, L"打开星语设置中心 (XingYu Studio)…");
    return S_OK;
}

STDMETHODIMP XingYuLangBarButton::OnMenuSelect(UINT wID) {
    if (wID == 100) {
        auto cb = on_open_settings;
        if (cb) { AddRef(); cb(); Release(); }
        return S_OK;
    }
    uint32_t mode_cmd = 0;
    switch (wID) {
    case 101: mode_cmd = 0; break;
    case 102: mode_cmd = 3; break;
    case 103: mode_cmd = 5; break;
    case 104: mode_cmd = 1; break;
    case 105: mode_cmd = 2; break;
    case 106: mode_cmd = 6; break;
    case 107: mode_cmd = 7; break;
    case 108: mode_cmd = 4; break;
    default: return S_OK;
    }
    auto cb = on_toggle_mode;
    if (cb) { AddRef(); cb(mode_cmd); Release(); }
    return S_OK;
}

HICON XingYuLangBarButton::RenderGlyphIcon(wchar_t ch) const {
    const int sz = 32;
    BITMAPINFO bi{};
    bi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bi.bmiHeader.biWidth = sz;
    bi.bmiHeader.biHeight = -sz; // top-down
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;

    void* bits = nullptr;
    HDC screen_dc = GetDC(nullptr);
    if (!screen_dc) return nullptr;
    HDC mem_dc = CreateCompatibleDC(screen_dc);
    if (!mem_dc) {
        ReleaseDC(nullptr, screen_dc);
        return nullptr;
    }
    HBITMAP color_bmp = CreateDIBSection(mem_dc, &bi, DIB_RGB_COLORS, &bits, nullptr, 0);
    HICON icon = nullptr;

    if (color_bmp && bits) {
        std::memset(bits, 0, sz * sz * 4);
        HGDIOBJ old_bmp = SelectObject(mem_dc, color_bmp);
        // Draw crisp white glyph on black background into alpha channel via luminance
        HFONT font = CreateFontW(
            -27, 0, 0, 0, FW_SEMIBOLD, FALSE, FALSE, FALSE,
            DEFAULT_CHARSET, OUT_TT_PRECIS, CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY, DEFAULT_PITCH | FF_SWISS, L"Microsoft YaHei UI");
        if (font) {
            HGDIOBJ old_font = SelectObject(mem_dc, font);
            SetBkMode(mem_dc, TRANSPARENT);
            SetTextColor(mem_dc, RGB(255, 255, 255));
            RECT rc{ 0, 0, sz, sz };
            wchar_t str[2] = { ch, 0 };
            DrawTextW(mem_dc, str, 1, &rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            SelectObject(mem_dc, old_font);
            DeleteObject(font);
        }
        SelectObject(mem_dc, old_bmp);

        // Convert rendered luminance to clean premultiplied alpha matching taskbar light/dark theme
        bool light_tb = IsSystemTaskbarLightTheme();
        uint8_t cr = light_tb ? 24 : 255;
        uint8_t cg = light_tb ? 28 : 255;
        uint8_t cb = light_tb ? 36 : 255;
        auto* px = static_cast<uint8_t*>(bits);
        for (int i = 0; i < sz * sz; ++i) {
            uint8_t a = px[i * 4 + 1]; // green channel luminance
            px[i * 4 + 0] = static_cast<uint8_t>((cb * a) / 255);
            px[i * 4 + 1] = static_cast<uint8_t>((cg * a) / 255);
            px[i * 4 + 2] = static_cast<uint8_t>((cr * a) / 255);
            px[i * 4 + 3] = a;
        }

        uint8_t mask_bits[sz * (sz / 8)]{};
        HBITMAP mask_bmp = CreateBitmap(sz, sz, 1, 1, mask_bits);
        if (mask_bmp) {
            ICONINFO ii{};
            ii.fIcon = TRUE;
            ii.hbmColor = color_bmp;
            ii.hbmMask = mask_bmp;
            icon = CreateIconIndirect(&ii);
            DeleteObject(mask_bmp);
        }
    }

    if (color_bmp) DeleteObject(color_bmp);
    DeleteDC(mem_dc);
    ReleaseDC(nullptr, screen_dc);
    return icon;
}

STDMETHODIMP XingYuLangBarButton::GetIcon(HICON* phIcon) {
    if (!phIcon) return E_INVALIDARG;
    *phIcon = RenderGlyphIcon(badge_);
    return *phIcon ? S_OK : E_FAIL;
}

STDMETHODIMP XingYuLangBarButton::GetText(BSTR* pbstrText) {
    if (!pbstrText) return E_INVALIDARG;
    wchar_t buf[2] = { badge_, 0 };
    *pbstrText = SysAllocString(buf);
    return *pbstrText ? S_OK : E_OUTOFMEMORY;
}

STDMETHODIMP XingYuLangBarButton::AdviseSink(REFIID riid, IUnknown* punk, DWORD* pdwCookie) {
    if (!punk || !pdwCookie) return E_INVALIDARG;
    if (!IsEqualIID(riid, IID_ITfLangBarItemSink)) return CONNECT_E_CANNOTCONNECT;
    if (sink_) return CONNECT_E_ADVISELIMIT;
    HRESULT hr = punk->QueryInterface(IID_ITfLangBarItemSink, reinterpret_cast<void**>(&sink_));
    if (FAILED(hr)) return hr;
    sink_cookie_ = 1;
    *pdwCookie = sink_cookie_;
    return S_OK;
}

STDMETHODIMP XingYuLangBarButton::UnadviseSink(DWORD dwCookie) {
    if (dwCookie != sink_cookie_ || !sink_) return CONNECT_E_NOCONNECTION;
    sink_->Release();
    sink_ = nullptr;
    sink_cookie_ = 0;
    return S_OK;
}

} // namespace xingyu::tsf
