#include "input_replay.h"

#include "frame_input.h"
#include "guest_clock.h"
#include "guest_abi/guest_region.h"
#include "nand_path.h"
#include "runtime_config.h"
#include "runtime_log.h"

#include <algorithm>
#include <array>
#include <chrono>
#include <cstdint>
#include <cstdlib>
#include <fstream>
#include <mutex>
#include <sstream>
#include <string_view>
#include <vector>

extern const char* const kMkwSetupVersion;

namespace InputReplay {
namespace {

namespace fs = std::filesystem;

constexpr uint32_t kFlushEvery = 60;
constexpr uint32_t kRealTimeTail = 300;
constexpr std::string_view kMagic = "dreambound-replay 1";

struct Event {
    uint32_t frame;
    uint32_t slot;
    FrameInput::Input input;
};

enum class Mode { Off, Record, Replay };

std::mutex g_mutex;
Mode g_mode = Mode::Off;
std::ofstream g_out;
fs::path g_path;
uint32_t g_frame = 0;
std::array<FrameInput::Input, FrameInput::kSlots> g_last{};
bool g_haveLast = false;
std::vector<Event> g_events;
size_t g_next = 0;
uint32_t g_lastFrame = 0;
std::array<FrameInput::Input, FrameInput::kSlots> g_cur{};
bool g_handedBack = false;
std::string g_wantBuild;
std::string g_wantMods;
double g_speed = 1.0;
std::chrono::steady_clock::time_point g_progressAt{};
uint32_t g_progressFrame = 0;
bool g_slowed = false;

constexpr char kB64[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

std::string Encode(const std::vector<uint8_t>& in) {
    std::string out;
    out.reserve((in.size() + 2) / 3 * 4);
    for (size_t i = 0; i < in.size(); i += 3) {
        const uint32_t n = (uint32_t(in[i]) << 16) | (i + 1 < in.size() ? uint32_t(in[i + 1]) << 8 : 0) |
                           (i + 2 < in.size() ? uint32_t(in[i + 2]) : 0);
        out += kB64[(n >> 18) & 63];
        out += kB64[(n >> 12) & 63];
        out += i + 1 < in.size() ? kB64[(n >> 6) & 63] : '=';
        out += i + 2 < in.size() ? kB64[n & 63] : '=';
    }
    return out;
}

std::vector<uint8_t> Decode(std::string_view in) {
    std::array<int, 256> map{};
    map.fill(-1);
    for (int i = 0; i < 64; ++i) {
        map[static_cast<uint8_t>(kB64[i])] = i;
    }
    std::vector<uint8_t> out;
    uint32_t acc = 0;
    int bits = 0;
    for (const char c : in) {
        const int v = map[static_cast<uint8_t>(c)];
        if (v < 0) {
            continue;
        }
        acc = (acc << 6) | static_cast<uint32_t>(v);
        bits += 6;
        if (bits >= 8) {
            bits -= 8;
            out.push_back(static_cast<uint8_t>(acc >> bits));
        }
    }
    return out;
}

std::string Build() {
    return kMkwSetupVersion && *kMkwSetupVersion ? kMkwSetupVersion : "unknown";
}

void SetEnv(const char* name, const std::string& value) {
#if defined(_WIN32)
    _putenv_s(name, value.c_str());
#else
    setenv(name, value.c_str(), 1);
#endif
}

void WriteInput(uint32_t frame, size_t slot, const FrameInput::Input& in) {
    g_out << "i " << frame << ' ' << slot << ' ' << std::hex << in.buttons << std::dec << ' '
          << int(in.present) << ' ' << int(in.shake) << ' ' << int(in.pointer) << ' ' << in.pointerX << ' '
          << in.pointerY << '\n';
}

bool Same(const FrameInput::Input& a, const FrameInput::Input& b) {
    return a.buttons == b.buttons && a.present == b.present && a.shake == b.shake && a.pointer == b.pointer &&
           a.pointerX == b.pointerX && a.pointerY == b.pointerY;
}

// windows recordings end lines with \r\n
bool ReadLine(std::istream& in, std::string& line) {
    if (!std::getline(in, line)) {
        return false;
    }
    if (!line.empty() && line.back() == '\r') {
        line.pop_back();
    }
    return true;
}

// replays come from strangers, nothing goes outside the replay nand
bool StaysInside(const fs::path& rel) {
    if (rel.empty() || rel.has_root_path()) {
        return false;
    }
    return std::none_of(rel.begin(), rel.end(), [](const fs::path& part) { return part == ".."; });
}

void StartRecording(const fs::path& logDir) {
    g_path = logDir / "inputs.dbreplay";
    g_out.open(g_path, std::ios::out | std::ios::trunc | std::ios::binary);
    if (!g_out) {
        RT_LOG(RT_TAG_RUNTIME) << "[replay] can't write " << RuntimeConfigFile::PathToUtf8(g_path) << std::endl;
        return;
    }
    GuestClock::EnableDeterministic();
    g_mode = Mode::Record;
    g_out << kMagic << '\n';
    g_out << "build " << Build() << '\n';
    g_out << "game " << ::GuestRegion::CurrentFacts().gameId << '\n';
    const fs::path root = RuntimeNandPath::DiscoverNandRootPath();
    std::error_code ec;
    size_t files = 0;
    for (auto it = fs::recursive_directory_iterator(root, ec); !ec && it != fs::recursive_directory_iterator();
         it.increment(ec)) {
        if (!it->is_regular_file(ec)) {
            continue;
        }
        std::string rel = RuntimeConfigFile::PathToUtf8(fs::relative(it->path(), root, ec));
        std::replace(rel.begin(), rel.end(), '\\', '/');
        if (ec || rel.empty() || rel.find(' ') != std::string::npos) {
            continue;
        }
        std::ifstream in(it->path(), std::ios::binary);
        std::vector<uint8_t> bytes((std::istreambuf_iterator<char>(in)), std::istreambuf_iterator<char>());
        g_out << "nand " << rel << ' ' << Encode(bytes) << '\n';
        ++files;
    }
    g_out.flush();
    RT_LOG(RT_TAG_RUNTIME) << "[replay] recording inputs to " << RuntimeConfigFile::PathToUtf8(g_path) << " ("
                           << files << " nand files)" << std::endl;
}

void StartReplay(const fs::path& logDir, const std::string& replayPath, double speed) {
    std::ifstream in(fs::u8path(replayPath), std::ios::binary);
    std::string line;
    if (!in || !ReadLine(in, line) || line != kMagic) {
        RT_LOG(RT_TAG_RUNTIME) << "[replay] not a replay file: " << replayPath << std::endl;
        return;
    }
    const fs::path nand = logDir.parent_path().parent_path() / "ReplayNAND";
    std::error_code ec;
    fs::remove_all(nand, ec);
    fs::create_directories(nand, ec);
    size_t files = 0;
    while (ReadLine(in, line)) {
        std::istringstream s(line);
        std::string tag;
        s >> tag;
        if (tag == "i") {
            Event e{};
            unsigned buttons = 0, present = 0, shake = 0, pointer = 0;
            int x = 0, y = 0;
            s >> e.frame >> e.slot >> std::hex >> buttons >> std::dec >> present >> shake >> pointer >> x >> y;
            if (!s || e.slot >= FrameInput::kSlots) {
                continue;
            }
            e.input.buttons = static_cast<uint16_t>(buttons);
            e.input.present = static_cast<uint8_t>(present);
            e.input.shake = static_cast<uint8_t>(shake);
            e.input.pointer = static_cast<uint8_t>(pointer);
            e.input.pointerX = static_cast<int16_t>(x);
            e.input.pointerY = static_cast<int16_t>(y);
            g_events.push_back(e);
            g_lastFrame = std::max(g_lastFrame, e.frame);
        } else if (tag == "f") {
            uint32_t frame = 0;
            if (s >> frame) {
                g_lastFrame = std::max(g_lastFrame, frame);
            }
        } else if (tag == "nand") {
            std::string rel, data;
            s >> rel >> data;
            if (!StaysInside(fs::u8path(rel))) {
                RT_LOG(RT_TAG_RUNTIME) << "[replay] skipped a file outside the nand: " << rel << std::endl;
                continue;
            }
            const fs::path out = nand / fs::u8path(rel);
            fs::create_directories(out.parent_path(), ec);
            const std::vector<uint8_t> bytes = Decode(data);
            std::ofstream f(out, std::ios::binary | std::ios::trunc);
            f.write(reinterpret_cast<const char*>(bytes.data()), static_cast<std::streamsize>(bytes.size()));
            ++files;
        } else if (tag == "build") {
            s >> g_wantBuild;
        } else if (tag == "mods") {
            std::getline(s >> std::ws, g_wantMods);
        }
    }
    SetEnv("DREAMBOUND_NAND_ROOT", RuntimeConfigFile::PathToUtf8(nand));
    GuestClock::EnableDeterministic();
    g_mode = Mode::Replay;
    g_speed = speed;
    if (speed != 1.0) {
        GuestClock::SetSpeed(speed);
        RuntimeConfigFile::Mutable().vsync = false;
        RT_LOG(RT_TAG_RUNTIME) << "[replay] speed " << (speed <= 0.0 ? std::string("unlimited") : std::to_string(speed) + "x")
                               << ", real time for the last " << kRealTimeTail << " frames" << std::endl;
    }
    RT_LOG(RT_TAG_RUNTIME) << "[replay] replaying " << replayPath << ": " << g_events.size() << " input changes over "
                           << g_lastFrame << " frames, " << files << " nand files" << std::endl;
    if (!g_wantBuild.empty() && g_wantBuild != Build()) {
        RT_LOG(RT_TAG_RUNTIME) << "[replay] WARNING recorded on build " << g_wantBuild << ", this is " << Build()
                               << ", it may desync" << std::endl;
    }
}

} // namespace

void Start(const fs::path& logDir, const std::string& replayPath, double speed) {
    std::lock_guard<std::mutex> lock(g_mutex);
    if (!replayPath.empty()) {
        StartReplay(logDir, replayPath, speed);
        return;
    }
    if (RuntimeConfigFile::RecordInputs(true)) {
        StartRecording(logDir);
    }
}

void SetMods(const std::string& mods) {
    std::lock_guard<std::mutex> lock(g_mutex);
    if (g_mode == Mode::Record) {
        g_out << "mods " << mods << '\n';
    } else if (g_mode == Mode::Replay && g_wantMods != mods) {
        RT_LOG(RT_TAG_RUNTIME) << "[replay] WARNING recorded with mods [" << g_wantMods << "], loaded [" << mods
                               << "], it may desync" << std::endl;
    }
}

void BeforeHooks() {
    std::lock_guard<std::mutex> lock(g_mutex);
    if (g_mode == Mode::Off) {
        return;
    }
    ++g_frame;
    if (g_mode != Mode::Replay || g_handedBack) {
        return;
    }
    if (!g_slowed && g_speed != 1.0 && g_frame + kRealTimeTail >= g_lastFrame) {
        g_slowed = true;
        GuestClock::SetSpeed(1.0);
        RT_LOG(RT_TAG_RUNTIME) << "[replay] real time from frame " << g_frame << std::endl;
    }
    if (g_frame > g_lastFrame) {
        g_handedBack = true;
        RT_LOG(RT_TAG_RUNTIME) << "[replay] finished at frame " << g_lastFrame << ", input is live" << std::endl;
        return;
    }
    if (g_frame % 600 == 0) {
        const auto now = std::chrono::steady_clock::now();
        if (g_progressFrame != 0) {
            const double secs = std::chrono::duration<double>(now - g_progressAt).count();
            RT_LOG(RT_TAG_RUNTIME) << "[replay] frame " << g_frame << "/" << g_lastFrame << ", "
                                   << static_cast<int>((g_frame - g_progressFrame) / secs) << " fps" << std::endl;
        }
        g_progressAt = now;
        g_progressFrame = g_frame;
    }
    while (g_next < g_events.size() && g_events[g_next].frame <= g_frame) {
        g_cur[g_events[g_next].slot] = g_events[g_next].input;
        ++g_next;
    }
    for (size_t slot = 0; slot < FrameInput::kSlots; ++slot) {
        FrameInput::Set(slot, g_cur[slot]);
    }
}

void AfterHooks() {
    std::lock_guard<std::mutex> lock(g_mutex);
    if (g_mode != Mode::Record || !g_out) {
        return;
    }
    for (size_t slot = 0; slot < FrameInput::kSlots; ++slot) {
        const FrameInput::Input in = FrameInput::Get(slot);
        if (!g_haveLast || !Same(in, g_last[slot])) {
            WriteInput(g_frame, slot, in);
            g_last[slot] = in;
        }
    }
    g_haveLast = true;
    if (g_frame % kFlushEvery == 0) {
        g_out << "f " << g_frame << '\n';
        g_out.flush();
    }
}

void Flush() {
    std::unique_lock<std::mutex> lock(g_mutex, std::try_to_lock);
    if (g_mode == Mode::Record && g_out && !lock.owns_lock()) {
        g_out.flush();
        return;
    }
    if (g_mode == Mode::Record && g_out) {
        g_out << "f " << g_frame << '\n';
        g_out.flush();
    }
}

bool Replaying() {
    return g_mode == Mode::Replay;
}

fs::path RecordingPath() {
    return g_mode == Mode::Record ? g_path : fs::path{};
}

} // namespace InputReplay
