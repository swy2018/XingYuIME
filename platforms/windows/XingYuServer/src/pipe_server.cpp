#include "pipe_server.h"
#include <sddl.h>
#include <cstring>
#include <memory>

#pragma comment(lib, "advapi32.lib")

namespace xingyu::ipc {

namespace {

constexpr uint32_t kMaxPayloadBytes = kMaxIpcPayloadBytes;
constexpr size_t kMaxConcurrentClients = 256;
constexpr DWORD kMidFrameReadTimeoutMs = 5000;

void TruncateUtf8Safe(std::string& s, size_t max_bytes) {
    if (s.size() <= max_bytes) return;
    size_t len = max_bytes;
    while (len > 0 && (static_cast<unsigned char>(s[len]) & 0xC0) == 0x80) {
        --len;
    }
    s.resize(len);
}

bool ReadExact(
    HANDLE pipe, HANDLE stop_event, HANDLE ev, void* dst, size_t len,
    DWORD first_wait_ms, DWORD cont_wait_ms, ULONGLONG& frame_deadline) {
    auto* p = static_cast<uint8_t*>(dst);
    size_t done = 0;
    if (frame_deadline == 0 && first_wait_ms != INFINITE) {
        frame_deadline = GetTickCount64() + first_wait_ms;
    }

    while (done < len) {
        // R3-18: Enforce whole-frame deadline BEFORE and AFTER synchronous buffered reads too!
        if (frame_deadline != 0 && GetTickCount64() >= frame_deadline) {
            return false;
        }
        OVERLAPPED ov{};
        ov.hEvent = ev;
        ResetEvent(ev);
        DWORD chunk = 0;
        BOOL ok = ReadFile(pipe, p + done, static_cast<DWORD>(len - done), &chunk, &ov);
        if (!ok) {
            if (GetLastError() != ERROR_IO_PENDING) {
                return false;
            }
            // WIN19 + R2-18: Enforce ONE absolute whole-frame deadline across both header and payload!
            DWORD wait_ms = INFINITE;
            if (done == 0 && frame_deadline == 0 && first_wait_ms == INFINITE) {
                wait_ms = INFINITE;
            } else {
                ULONGLONG now = GetTickCount64();
                if (frame_deadline == 0) {
                    frame_deadline = now + cont_wait_ms;
                }
                if (now >= frame_deadline) {
                    CancelIoEx(pipe, &ov);
                    DWORD dummy = 0;
                    GetOverlappedResult(pipe, &ov, &dummy, TRUE);
                    return false;
                }
                wait_ms = static_cast<DWORD>(frame_deadline - now);
            }
            HANDLE waits[2] = { ev, stop_event };
            DWORD w = WaitForMultipleObjects(2, waits, FALSE, wait_ms);
            if (w != WAIT_OBJECT_0) {
                CancelIoEx(pipe, &ov);
                DWORD dummy = 0;
                GetOverlappedResult(pipe, &ov, &dummy, TRUE);
                return false;
            }
            if (!GetOverlappedResult(pipe, &ov, &chunk, FALSE) || chunk == 0) {
                return false;
            }
        } else if (chunk == 0) {
            return false;
        }
        if (frame_deadline == 0) {
            frame_deadline = GetTickCount64() + cont_wait_ms;
        } else if (GetTickCount64() > frame_deadline) {
            return false;
        }
        done += chunk;
    }
    return true;
}

bool WriteExact(HANDLE pipe, HANDLE stop_event, HANDLE ev, const void* src, size_t len) {
    const auto* p = static_cast<const uint8_t*>(src);
    size_t done = 0;

    while (done < len) {
        OVERLAPPED ov{};
        ov.hEvent = ev;
        ResetEvent(ev);
        DWORD chunk = 0;
        BOOL ok = WriteFile(pipe, p + done, static_cast<DWORD>(len - done), &chunk, &ov);
        if (!ok) {
            if (GetLastError() != ERROR_IO_PENDING) {
                return false;
            }
            HANDLE waits[2] = { ev, stop_event };
            DWORD w = WaitForMultipleObjects(2, waits, FALSE, 2000);
            if (w != WAIT_OBJECT_0) {
                CancelIoEx(pipe, &ov);
                DWORD dummy = 0;
                GetOverlappedResult(pipe, &ov, &dummy, TRUE);
                return false;
            }
            if (!GetOverlappedResult(pipe, &ov, &chunk, FALSE) || chunk == 0) {
                return false;
            }
        } else if (chunk == 0) {
            return false;
        }
        done += chunk;
    }
    return true;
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
    start_ok_.store(false);
    stop_event_ = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    start_event_ = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!stop_event_ || !start_event_) {
        if (stop_event_) { CloseHandle(stop_event_); stop_event_ = nullptr; }
        if (start_event_) { CloseHandle(start_event_); start_event_ = nullptr; }
        running_.store(false);
        return false;
    }
    cb_ = std::move(cb);
    on_disconnect_ = std::move(on_disconnect);
    // R2-16 + R3-17: Catch std::exception (system_error AND bad_alloc) on accept-thread creation!
    try {
        accept_thread_ = std::thread([this]() { RunLoop(); });
    } catch (const std::exception&) {
        CloseHandle(stop_event_);
        CloseHandle(start_event_);
        stop_event_ = nullptr;
        start_event_ = nullptr;
        running_.store(false);
        return false;
    }
    DWORD w = WaitForSingleObject(start_event_, 3000);
    if (w != WAIT_OBJECT_0 || !start_ok_.load()) {
        Stop();
        return false;
    }
    return true;
}

void PipeServer::DetachFinishedClientsLocked(std::vector<std::unique_ptr<ClientEntry>>& out_done) {
    auto it = clients_.begin();
    while (it != clients_.end()) {
        if ((*it)->done.load()) {
            out_done.push_back(std::move(*it));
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
    if (start_event_) {
        CloseHandle(start_event_);
        start_event_ = nullptr;
    }
    if (stop_event_) {
        CloseHandle(stop_event_);
        stop_event_ = nullptr;
    }
}

void PipeServer::RunLoop() {
    // PERF-02: Keep pipe listener at THREAD_PRIORITY_HIGHEST so focus-switch reconnects never stall under 100% CPU!
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    auto signal_start = [&](bool ok) {
        start_ok_.store(ok);
        if (start_event_) SetEvent(start_event_);
    };

    ScopedSecurityDescriptor sec;
    if (!sec.Init()) {
        // Fail closed: never expose a null-DACL named pipe
        running_.store(false);
        signal_start(false);
        return;
    }

    const std::wstring pipe_name = GetSessionPipeName();
    HANDLE connect_ev = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!connect_ev) {
        running_.store(false);
        signal_start(false);
        return;
    }

    auto create_pipe = [&](bool first) -> HANDLE {
        DWORD open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED |
                          (first ? FILE_FLAG_FIRST_PIPE_INSTANCE : 0);
        return CreateNamedPipeW(
            pipe_name.c_str(),
            open_mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            65536,
            65536,
            0,
            &sec.sa);
    };

    HANDLE pipe = create_pipe(true);
    if (pipe == INVALID_HANDLE_VALUE) {
        running_.store(false);
        signal_start(false);
        CloseHandle(connect_ev);
        return;
    }
    signal_start(true);

    while (running_) {
        if (pipe == INVALID_HANDLE_VALUE) {
            pipe = create_pipe(false);
            if (pipe == INVALID_HANDLE_VALUE) {
                WaitForSingleObject(stop_event_, 50);
                continue;
            }
        }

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
                    pipe = INVALID_HANDLE_VALUE;
                    break;
                }
            }
        }

        if (!running_ || !connected) {
            CloseHandle(pipe);
            pipe = INVALID_HANDLE_VALUE;
            if (!running_) break;
            continue;
        }

        // Pre-create next listening pipe instance BEFORE dispatching accepted client to eliminate ERROR_PIPE_BUSY window
        HANDLE next_pipe = running_ ? create_pipe(false) : INVALID_HANDLE_VALUE;

        std::vector<std::unique_ptr<ClientEntry>> finished;
        {
            std::lock_guard<std::mutex> lk(mu_);
            DetachFinishedClientsLocked(finished);
            if (clients_.size() >= kMaxConcurrentClients) {
                DisconnectNamedPipe(pipe);
                CloseHandle(pipe);
            } else {
                // WIN18 + R2-17: Insert container slot BEFORE starting std::thread so bad_alloc never destroys a joinable thread!
                try {
                    auto entry = std::make_unique<ClientEntry>();
                    entry->conn_id = next_conn_id_.fetch_add(1);
                    DWORD cpid = 0;
                    if (GetNamedPipeClientProcessId(pipe, &cpid)) {
                        entry->client_pid = cpid;
                    }
                    entry->pipe = pipe;
                    clients_.push_back(std::move(entry));
                    ClientEntry* raw = clients_.back().get();
                    try {
                        raw->thread = std::thread([this, raw]() { HandleClient(raw); });
                    } catch (const std::exception&) {
                        // R3-16: Pop pushed ClientEntry on BOTH std::system_error AND std::bad_alloc before closing pipe!
                        clients_.pop_back();
                        DisconnectNamedPipe(pipe);
                        CloseHandle(pipe);
                    }
                } catch (const std::bad_alloc&) {
                    DisconnectNamedPipe(pipe);
                    CloseHandle(pipe);
                }
            }
        }
        // Join finished client threads outside mu_ so listener never blocks active dispatches
        for (auto& c : finished) {
            if (c->thread.joinable()) {
                c->thread.join();
            }
        }
        pipe = next_pipe;
    }

    if (pipe != INVALID_HANDLE_VALUE) {
        CloseHandle(pipe);
    }
    CloseHandle(connect_ev);
}

void PipeServer::HandleClient(ClientEntry* entry) {
    // Keep keystroke IPC worker responsive even when games/browsers saturate CPU
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    HANDLE pipe = entry->pipe;
    HANDLE io_ev = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    std::vector<uint8_t> payload;
    std::vector<uint8_t> out;
    if (io_ev) {
        out.reserve(4096);
        while (running_) {
            RequestHeader hdr{};
            ULONGLONG frame_deadline = 0;
            if (!ReadExact(pipe, stop_event_, io_ev, &hdr, sizeof(hdr), INFINITE, kMidFrameReadTimeoutMs, frame_deadline)) {
                break;
            }
            if (hdr.version != kProtocolVersion || hdr.payload_bytes > kMaxPayloadBytes) {
                break;
            }
            payload.resize(hdr.payload_bytes);
            if (hdr.payload_bytes > 0 &&
                !ReadExact(pipe, stop_event_, io_ev, payload.data(), hdr.payload_bytes, kMidFrameReadTimeoutMs, kMidFrameReadTimeoutMs, frame_deadline)) {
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
            out.resize(total_len);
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
            if (!WriteExact(pipe, stop_event_, io_ev, out.data(), out.size())) {
                break;
            }
        }
        CloseHandle(io_ev);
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
