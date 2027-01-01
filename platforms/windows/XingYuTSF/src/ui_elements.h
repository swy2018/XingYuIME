#pragma once
#include <windows.h>
#include <msctf.h>
#include <ctffunc.h>
#include <atomic>
#include <functional>
#include <string>
#include <vector>

namespace xingyu::tsf {

// {8B4C2A1E-7F93-4D6B-9E12-5A8C3F1D6B10}
inline constexpr GUID GUID_XingYuCandidateUIElement = {
    0x8b4c2a1e, 0x7f93, 0x4d6b, { 0x9e, 0x12, 0x5a, 0x8c, 0x3f, 0x1d, 0x6b, 0x10 }
};
// {8B4C2A1E-7F93-4D6B-9E12-5A8C3F1D6B11}
inline constexpr GUID GUID_XingYuReadingUIElement = {
    0x8b4c2a1e, 0x7f93, 0x4d6b, { 0x9e, 0x12, 0x5a, 0x8c, 0x3f, 0x1d, 0x6b, 0x11 }
};

struct UiLessSnapshot {
    std::wstring preedit;
    int page_size = 9;
    int current_page = 0;
    int highlighted_index = 0;
    std::vector<std::wstring> candidates;
};

// Parses compact CompositionSnapshot JSON into UiLessSnapshot (zero external deps, safe on malformed input)
bool ParseUiLessSnapshotJson(const std::string& json, UiLessSnapshot& out);

// Implements ITfUIElement + ITfCandidateListUIElement + ITfCandidateListUIElementBehavior
// All getters read strictly from local DLL memory (zero IPC inside getters!).
class XingYuCandidateUIElement final : public ITfCandidateListUIElementBehavior {
public:
    XingYuCandidateUIElement();
    ~XingYuCandidateUIElement();

    void SetDocumentMgr(ITfDocumentMgr* pdim);
    void UpdateSnapshot(const UiLessSnapshot& snap, uint32_t revision);
    void ClearSnapshot() {
        snap_ = {};
        snapshot_revision_ = 0;
        has_host_selection_ = false;
        host_selection_invalidated_ = false;
        host_selected_text_.clear();
        ResetHostReadStats();
    }
    void ResetHostReadStats() {
        qi_mask_ = 0;
        get_count_calls_ = 0;
        get_sel_calls_ = 0;
        get_string_calls_ = 0;
        get_page_index_calls_ = 0;
        get_doc_mgr_calls_ = 0;
        get_flags_calls_ = 0;
        has_unknown_qi_ = false;
        last_unknown_qi_ = {};
    }
    bool HasCandidates() const { return !snap_.candidates.empty(); }
    uint32_t CandidateCount() const { return static_cast<uint32_t>(snap_.candidates.size()); }
    uint32_t QiMask() const { return qi_mask_; }
    uint32_t GetCountCalls() const { return get_count_calls_; }
    uint32_t GetSelectionCalls() const { return get_sel_calls_; }
    uint32_t GetStringCalls() const { return get_string_calls_; }
    uint32_t GetPageIndexCalls() const { return get_page_index_calls_; }
    uint32_t GetDocMgrCalls() const { return get_doc_mgr_calls_; }
    uint32_t GetFlagsCalls() const { return get_flags_calls_; }
    bool HasUnknownQi() const { return has_unknown_qi_; }
    const GUID& LastUnknownQi() const { return last_unknown_qi_; }
    void SetShown(BOOL shown) { shown_ = shown; }
    void ClearCallbacks() {
        on_finalize = nullptr;
        on_abort = nullptr;
        on_host_show = nullptr;
        on_host_read_candidates = nullptr;
    }

    std::function<void(UINT, uint32_t)> on_finalize;
    std::function<void()> on_abort;
    std::function<void(BOOL)> on_host_show;
    std::function<void()> on_host_read_candidates;

    // IUnknown
    STDMETHODIMP QueryInterface(REFIID riid, void** ppvObj) override;
    STDMETHODIMP_(ULONG) AddRef() override;
    STDMETHODIMP_(ULONG) Release() override;

    // ITfUIElement
    STDMETHODIMP GetDescription(BSTR* pbstrDescription) override;
    STDMETHODIMP GetGUID(GUID* pguid) override;
    STDMETHODIMP Show(BOOL bShow) override;
    STDMETHODIMP IsShown(BOOL* pbShow) override;

    // ITfCandidateListUIElement
    STDMETHODIMP GetUpdatedFlags(DWORD* pdwFlags) override;
    STDMETHODIMP GetDocumentMgr(ITfDocumentMgr** ppdim) override;
    STDMETHODIMP GetCount(UINT* puCount) override;
    STDMETHODIMP GetSelection(UINT* puIndex) override;
    STDMETHODIMP GetString(UINT uIndex, BSTR* pstr) override;
    STDMETHODIMP GetPageIndex(UINT* pIndex, UINT uSize, UINT* puPageCnt) override;
    STDMETHODIMP SetPageIndex(UINT* pIndex, UINT uPageCnt) override;
    STDMETHODIMP GetCurrentPage(UINT* puPage) override;

    // ITfCandidateListUIElementBehavior
    STDMETHODIMP SetSelection(UINT nIndex) override;
    STDMETHODIMP Finalize() override;
    STDMETHODIMP Abort() override;

private:
    std::atomic<ULONG> ref_count_{ 1 };
    ITfDocumentMgr* doc_mgr_ = nullptr;
    BOOL shown_ = FALSE;
    UiLessSnapshot snap_;
    uint32_t snapshot_revision_ = 0;
    bool has_host_selection_ = false;
    bool host_selection_invalidated_ = false;
    std::wstring host_selected_text_;
    uint32_t qi_mask_ = 0;
    uint32_t get_count_calls_ = 0;
    uint32_t get_sel_calls_ = 0;
    uint32_t get_string_calls_ = 0;
    uint32_t get_page_index_calls_ = 0;
    uint32_t get_doc_mgr_calls_ = 0;
    uint32_t get_flags_calls_ = 0;
    bool has_unknown_qi_ = false;
    GUID last_unknown_qi_{};
};

// Implements ITfUIElement + ITfReadingInformationUIElement for games displaying reading/preedit HUD
class XingYuReadingUIElement final : public ITfReadingInformationUIElement {
public:
    XingYuReadingUIElement();
    ~XingYuReadingUIElement();

    void SetContext(ITfContext* pic);
    void UpdatePreedit(const std::wstring& preedit);
    void SetShown(BOOL shown) { shown_ = shown; }

    // IUnknown
    STDMETHODIMP QueryInterface(REFIID riid, void** ppvObj) override;
    STDMETHODIMP_(ULONG) AddRef() override;
    STDMETHODIMP_(ULONG) Release() override;

    // ITfUIElement
    STDMETHODIMP GetDescription(BSTR* pbstrDescription) override;
    STDMETHODIMP GetGUID(GUID* pguid) override;
    STDMETHODIMP Show(BOOL bShow) override;
    STDMETHODIMP IsShown(BOOL* pbShow) override;

    // ITfReadingInformationUIElement
    STDMETHODIMP GetUpdatedFlags(DWORD* pdwFlags) override;
    STDMETHODIMP GetContext(ITfContext** ppic) override;
    STDMETHODIMP GetString(BSTR* pstr) override;
    STDMETHODIMP GetMaxReadingStringLength(UINT* pcchMax) override;
    STDMETHODIMP GetErrorIndex(UINT* pErrorIndex) override;
    STDMETHODIMP IsVerticalOrderPreferred(BOOL* pfVertical) override;

private:
    std::atomic<ULONG> ref_count_{ 1 };
    ITfContext* ctx_ = nullptr;
    BOOL shown_ = FALSE;
    std::wstring preedit_;
};

// Minimalist Windows 11 Taskbar Input Mode Badge (中 / 英 / 繁 / あ) via GUID_LBI_INPUTMODE
class XingYuLangBarButton final
    : public ITfLangBarItemButton
    , public ITfSource {
public:
    explicit XingYuLangBarButton(const GUID& service_clsid);
    ~XingYuLangBarButton();

    void SetModeBadge(wchar_t badge_char, const wchar_t* tooltip);
    void SetStateFlags(uint32_t flags) { state_flags_ = flags; }
    void ClearCallbacks() {
        on_click = nullptr;
        on_right_click = nullptr;
        on_toggle_mode = nullptr;
        on_open_settings = nullptr;
    }
    std::function<void()> on_click;
    std::function<void(POINT)> on_right_click;
    std::function<void(uint32_t)> on_toggle_mode;
    std::function<void()> on_open_settings;

    // IUnknown
    STDMETHODIMP QueryInterface(REFIID riid, void** ppvObj) override;
    STDMETHODIMP_(ULONG) AddRef() override;
    STDMETHODIMP_(ULONG) Release() override;

    // ITfLangBarItem
    STDMETHODIMP GetInfo(TF_LANGBARITEMINFO* pInfo) override;
    STDMETHODIMP GetStatus(DWORD* pdwStatus) override;
    STDMETHODIMP Show(BOOL fShow) override;
    STDMETHODIMP GetTooltipString(BSTR* pbstrToolTip) override;

    // ITfLangBarItemButton
    STDMETHODIMP OnClick(TfLBIClick click, POINT pt, const RECT* prcArea) override;
    STDMETHODIMP InitMenu(ITfMenu* pMenu) override;
    STDMETHODIMP OnMenuSelect(UINT wID) override;
    STDMETHODIMP GetIcon(HICON* phIcon) override;
    STDMETHODIMP GetText(BSTR* pbstrText) override;

    // ITfSource
    STDMETHODIMP AdviseSink(REFIID riid, IUnknown* punk, DWORD* pdwCookie) override;
    STDMETHODIMP UnadviseSink(DWORD dwCookie) override;

private:
    HICON RenderGlyphIcon(wchar_t ch) const;

    std::atomic<ULONG> ref_count_{ 1 };
    GUID clsid_{};
    wchar_t badge_ = L'中';
    uint32_t state_flags_ = 0;
    std::wstring tooltip_ = L"星语输入法（中文）";
    ITfLangBarItemSink* sink_ = nullptr;
    DWORD sink_cookie_ = 0;
};

} // namespace xingyu::tsf
