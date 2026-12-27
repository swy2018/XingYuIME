#include "pipe_server.h"
#include <sddl.h>
#include <cstring>
#include <memory>

#pragma comment(lib, "advapi32.lib")

namespace xingyu::ipc {

namespace {

constexpr uint32_t kMaxPayloadBytes = kMaxIpcPayloadBytes;
constexpr size_t kMaxConcurrentClients = 64;

void TruncateUtf8Safe(std::string& s, size_t max_bytes) {
    if (s.size() <= max_bytes) return;
    size_t len = max_bytes;
    while (len > 0 && (static_cast<unsigned char>(s[len]) & 0xC0) == 0x80) {
        --len;
    }
    s.resize(len);
}

bool ReadExact(HANDLE pipe, HANDLE stop_event, void* dst, size_t len) {
    auto* p = static_cast<uint8_t*>(dst);
    size_t done = 0;
    HANDLE ev = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!ev) return false;

    bool ok_all = true;
    while (done < len) {
        OVERLAPPED ov{};
        ov.hEvent = ev;
        ResetEvent(ev);
        DWORD chunk = 0;
        BOOL ok = ReadFile(pipe, p + done, static_cast<DWORD>(len - done), &chunk, &ov);
        if (!ok) {
            if (GetLastError() != ERROR_IO_PENDING) {
                ok_all = false;
                break;
            }
            HANDLE waits[2] = { ev, stop_event };
            DWORD w = WaitForMultipleObjects(2, waits, FALSE, INFINITE);
            if (w != WAIT_OBJECT_0) {
                CancelIoEx(pipe, &ov);
                DWORD dummy = 0;
                GetOverlappedResult(pipe, &ov, &dummy, TRUE);
                ok_all = false;
                break;
            }
            if (!GetOverlappedResult(pipe, &ov, &chunk, FALSE) || chunk == 0) {
                ok_all = false;
                break;
            }
        } else if (chunk == 0) {
            ok_all = false;
            break;
        }
        done += chunk;
    }
    CloseHandle(ev);
    return ok_all;
}

bool WriteExact(HANDLE pipe, HANDLE stop_event, const void* src, size_t len) {
    const auto* p = static_cast<const uint8_t*>(src);
    size_t done = 0;
    HANDLE ev = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!ev) return false;

    bool ok_all = true;
    while (done < len) {
        OVERLAPPED ov{};
        ov.hEvent = ev;
        ResetEvent(ev);
        DWORD chunk = 0;
        BOOL ok = WriteFile(pipe, p + done, static_cast<DWORD>(len - done), &chunk, &ov);
        if (!ok) {
            if (GetLastError() != ERROR_IO_PENDING) {
                ok_all = false;
                break;
            }
            HANDLE waits[2] = { ev, stop_event };
            DWORD w = WaitForMultipleObjects(2, waits, FALSE, 2000);
            if (w != WAIT_OBJECT_0) {
                CancelIoEx(pipe, &ov);
                DWORD dummy = 0;
                GetOverlappedResult(pipe, &ov, &dummy, TRUE);
                ok_all = false;
                break;
            }
            if (!GetOverlappedResult(pipe, &ov, &chunk, FALSE) || chunk == 0) {
                ok_all = false;
                break;
            }
        } else if (chunk == 0) {
            ok_all = false;
            break;
        }
        done += chunk;
    }
    CloseHandle(ev);
    return ok_all;
}

std::wstring GetCurrentUserSidString() {
    HANDLE tok = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &tok)) return {};
    DWORD needed = 0;
    GetTokenInformation(tok, TokenUser, nullptr, 0, &needed);
    std::vector<uint8_t> buf(needed);
    std::wstring sid_str;
    if (needed > 0 && GetTokenInformation(tok, TokenUser, buf.data(), needed, &needed)) {
        auto* tu = reinterpret_cast<TOKEN_USER*>(buf.data());
        LPWSTR raw = nullptr;
        if (ConvertSidToStringSidW(tu->User.Sid, &raw) && raw) {
            sid_str.assign(raw);
            LocalFree(raw);
        }
    }
    CloseHandle(tok);
    return sid_str;
}

struct ScopedSecurityDescriptor {
    PSECURITY_DESCRIPTOR sd = nullptr;
    SECURITY_ATTRIBUTES sa{};

    bool Init() {
        std::wstring owner_sid = GetCurrentUserSidString();
        if (owner_sid.empty()) return false;
        // Grant full control ONLY to current user SID; grant AppContainer (AC) 0x0012019B
        // (read/write data & attributes, explicitly EXCLUDING FILE_CREATE_PIPE_INSTANCE 0x4!)
        // plus Low integrity label so UWP/sandboxed apps connect safely without pipe hijacking.
        std::wstring sddl = L"D:(A;;GA;;;" + owner_sid + L")(A;;0x0012019B;;;AC)S:(ML;;NW;;;LW)";
        if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.c_str(), SDDL_REVISION_1, &sd, nullptr)) {
            return false;
        }
        sa.nLength = sizeof(sa);
        sa.lpSecurityDescriptor = sd;
        sa.bInheritHandle = FALSE;
        return true;
    }

    ~ScopedSecurityDescriptor() {
        if (sd) LocalFree(sd);
    }
};

} // namespace

PipeServer::~PipeServer() {
    Stop();
}

bool PipeServer::Start(RequestCallback cb, DisconnectCallback on_disconnect) {
    if (running_.exchange(true)) return false;
    stop_event_ = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!stop_event_) {
        running_.store(false);
        return false;
    }
    cb_ = std::move(cb);
    on_disconnect_ = std::move(on_disconnect);
    accept_thread_ = std::thread([this]() { RunLoop(); });
    return true;
}

void PipeServer::ReapFinishedClientsLocked() {
    auto it = clients_.begin();
    while (it != clients_.end()) {
        if ((*it)->done.load()) {
            if ((*it)->thread.joinable()) {
                (*it)->thread.join();
            }
            it = clients_.erase(it);
        } else {
            ++it;
        }
    }
}

void PipeServer::Stop() {
    // IPC09: Always signal stop_event_, join accept_thread_, and release handles even if RunLoop exited early!
    running_.store(false);
    if (stop_event_) {
        SetEvent(stop_event_);
    }

    if (accept_thread_.joinable()) {
        accept_thread_.join();
    }

    std::vector<std::unique_ptr<ClientEntry>> to_join;
    {
        std::lock_guard<std::mutex> lk(mu_);
        for (auto& c : clients_) {
            if (c->pipe != INVALID_HANDLE_VALUE) {
                CancelIoEx(c->pipe, nullptr);
            }
        }
        to_join.swap(clients_);
    }
    for (auto& c : to_join) {
        if (c->thread.joinable()) {
            c->thread.join();
        }
    }
    if (stop_event_) {
        CloseHandle(stop_event_);
        stop_event_ = nullptr;
    }
}

void PipeServer::RunLoop() {
    ScopedSecurityDescriptor sec;
    if (!sec.Init()) {
        // Fail closed: never expose a null-DACL named pipe
        running_.store(false);
        return;
    }

    const std::wstring pipe_name = GetSessionPipeName();
    HANDLE connect_ev = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!connect_ev) {
        running_.store(false);
        return;
    }

    bool first_instance = true;
    while (running_) {
        DWORD open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED |
                          (first_instance ? FILE_FLAG_FIRST_PIPE_INSTANCE : 0);
        HANDLE pipe = CreateNamedPipeW(
            pipe_name.c_str(),
            open_mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            static_cast<DWORD>(kMaxConcurrentClients),
            65536,
            65536,
            0,
            &sec.sa);
        if (pipe == INVALID_HANDLE_VALUE) {
            DWORD err = GetLastError();
            if (first_instance && (err == ERROR_ACCESS_DENIED || err == ERROR_PIPE_BUSY)) {
                running_.store(false);
                break;
            }
            WaitForSingleObject(stop_event_, 100);
            continue;
        }
        first_instance = false;

        OVERLAPPED ov{};
        ov.hEvent = connect_ev;
        ResetEvent(connect_ev);
        BOOL connected = ConnectNamedPipe(pipe, &ov);
        if (!connected) {
            DWORD err = GetLastError();
            if (err == ERROR_PIPE_CONNECTED) {
                connected = TRUE;
            } else if (err == ERROR_IO_PENDING) {
                HANDLE waits[2] = { connect_ev, stop_event_ };
                DWORD w = WaitForMultipleObjects(2, waits, FALSE, INFINITE);
                if (w == WAIT_OBJECT_0) {
                    DWORD dummy = 0;
                    connected = GetOverlappedResult(pipe, &ov, &dummy, FALSE);
                } else {
                    CancelIoEx(pipe, &ov);
                    DWORD dummy = 0;
                    GetOverlappedResult(pipe, &ov, &dummy, TRUE);
                    CloseHandle(pipe);
                    break;
                }
            }
        }

        if (!running_ || !connected) {
            CloseHandle(pipe);
            if (!running_) break;
            continue;
        }

        std::lock_guard<std::mutex> lk(mu_);
        ReapFinishedClientsLocked();
        if (clients_.size() >= kMaxConcurrentClients) {
            DisconnectNamedPipe(pipe);
            CloseHandle(pipe);
            continue;
        }
        auto entry = std::make_unique<ClientEntry>();
        entry->conn_id = next_conn_id_.fetch_add(1);
        DWORD cpid = 0;
        if (GetNamedPipeClientProcessId(pipe, &cpid)) {
            entry->client_pid = cpid;
        }
        entry->pipe = pipe;
        ClientEntry* raw = entry.get();
        entry->thread = std::thread([this, raw]() { HandleClient(raw); });
        clients_.push_back(std::move(entry));
    }

    CloseHandle(connect_ev);
}

void PipeServer::HandleClient(ClientEntry* entry) {
    HANDLE pipe = entry->pipe;
    while (running_) {
        RequestHeader hdr{};
        if (!ReadExact(pipe, stop_event_, &hdr, sizeof(hdr))) {
            break;
        }
        if (hdr.version != kProtocolVersion || hdr.payload_bytes > kMaxPayloadBytes) {
            break;
        }
        std::vector<uint8_t> payload(hdr.payload_bytes);
        if (hdr.payload_bytes > 0 && !ReadExact(pipe, stop_event_, payload.data(), hdr.payload_bytes)) {
            break;
        }

        auto mtype = static_cast<MsgType>(hdr.type);
        if (hdr.session_id != 0) {
            entry->last_session_id = hdr.session_id;
        }
        if (mtype == MsgType::KeyDown || mtype == MsgType::KeyUp ||
            mtype == MsgType::FocusIn || mtype == MsgType::ShiftTap) {
            entry->sent_key_event = true;
        }

        DispatchResult res{};
        if (cb_) {
            res = cb_(entry->conn_id, entry->client_pid, hdr, payload);
        }

        // IPC08: Never silently truncate committed text; reject absurdly oversized (>1MB) commits cleanly
        if (res.commit_utf8.size() > kMaxPayloadBytes) {
            res.commit_utf8.clear();
            res.handled = false;
        }
        TruncateUtf8Safe(res.preedit_utf8, kMaxPayloadBytes);
        if (res.snapshot_json.size() > kMaxPayloadBytes) {
            res.snapshot_json = "{\"candidates\":[]}";
        }

        ResponseHeader rhdr{};
        rhdr.version = kProtocolVersion;
        rhdr.handled = res.handled ? 1u : 0u;
        rhdr.is_composing = res.is_composing ? 1u : 0u;
        rhdr.state_flags = res.state_flags;
        rhdr.state_revision = res.state_revision;
        rhdr.commit_bytes = static_cast<uint32_t>(res.commit_utf8.size());
        rhdr.preedit_bytes = static_cast<uint32_t>(res.preedit_utf8.size());
        rhdr.snapshot_bytes = static_cast<uint32_t>(res.snapshot_json.size());

        size_t total_len = sizeof(rhdr) + res.commit_utf8.size() + res.preedit_utf8.size() + res.snapshot_json.size();
        std::vector<uint8_t> out(total_len);
        size_t off = 0;
        std::memcpy(out.data() + off, &rhdr, sizeof(rhdr));
        off += sizeof(rhdr);
        if (!res.commit_utf8.empty()) {
            std::memcpy(out.data() + off, res.commit_utf8.data(), res.commit_utf8.size());
            off += res.commit_utf8.size();
        }
        if (!res.preedit_utf8.empty()) {
            std::memcpy(out.data() + off, res.preedit_utf8.data(), res.preedit_utf8.size());
            off += res.preedit_utf8.size();
        }
        if (!res.snapshot_json.empty()) {
            std::memcpy(out.data() + off, res.snapshot_json.data(), res.snapshot_json.size());
        }
        if (!WriteExact(pipe, stop_event_, out.data(), out.size())) {
            break;
        }
    }

    // Clear handle under lock BEFORE CloseHandle to prevent Stop() cancelling a recycled handle
    HANDLE to_close = INVALID_HANDLE_VALUE;
    {
        std::lock_guard<std::mutex> lk(mu_);
        to_close = entry->pipe;
        entry->pipe = INVALID_HANDLE_VALUE;
    }
    if (to_close != INVALID_HANDLE_VALUE) {
        DisconnectNamedPipe(to_close);
        CloseHandle(to_close);
    }
    // W23: Notify server unconditionally on every disconnect; server matches active_owner_conn_id
    if (running_ && on_disconnect_) {
        on_disconnect_(entry->conn_id, entry->last_session_id);
    }
    entry->done.store(true);
}

} // namespace xingyu::ipc
