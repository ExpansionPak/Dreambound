#include "log_scrub.h"

#include <algorithm>
#include <cstdlib>

#if defined(_WIN32)
#include "runtime_config.h"
#include <filesystem>
#include <windows.h>
#endif

namespace LogScrub {
namespace {

char Lower(char c) {
    return c >= 'A' && c <= 'Z' ? static_cast<char>(c - 'A' + 'a') : c;
}

std::string Swap(std::string s, const std::string& from, const std::string& to) {
    for (size_t at = 0; (at = s.find(from, at)) != std::string::npos; at += to.size()) {
        s.replace(at, from.size(), to);
    }
    return s;
}

#if defined(_WIN32)
constexpr bool kWindows = true;

std::string Utf8(const std::wstring& s) {
    return RuntimeConfigFile::PathToUtf8(std::filesystem::path(s));
}

std::wstring Home() {
    const wchar_t* home = _wgetenv(L"USERPROFILE");
    return home ? home : L"";
}

std::string HomeUtf8() {
    return Utf8(Home());
}

// JOHNSM~1, temp paths use it
std::string ShortHomeUtf8() {
    const std::wstring home = Home();
    std::wstring s(32768, L'\0');
    const DWORD n = GetShortPathNameW(home.c_str(), s.data(), static_cast<DWORD>(s.size()));
    if (n == 0 || n >= s.size()) {
        return {};
    }
    s.resize(n);
    return Utf8(s);
}
#else
constexpr bool kWindows = false;

std::string HomeUtf8() {
    const char* home = std::getenv("HOME");
    return home ? home : "";
}

std::string ShortHomeUtf8() {
    return {};
}
#endif

const std::vector<Rule>& HostRules() {
    static const std::vector<Rule> rules = RulesFor(HomeUtf8(), ShortHomeUtf8(), kWindows);
    return rules;
}

} // namespace

std::vector<Rule> RulesFor(const std::string& home, const std::string& shortHome, bool windows) {
    std::vector<Rule> rules;
    auto add = [&](const std::string& find, const std::string& put) {
        const bool have = std::any_of(rules.begin(), rules.end(), [&](const Rule& r) { return r.find == find; });
        if (!have) {
            rules.push_back({find, put});
        }
    };
    for (std::string path : {home, shortHome}) {
        while (!path.empty() && (path.back() == '/' || path.back() == '\\')) {
            path.pop_back();
        }
        const size_t cut = path.find_last_of(windows ? "/\\" : "/");
        if (cut == std::string::npos || cut + 1 >= path.size()) {
            continue;
        }
        const std::string name = path.substr(cut + 1);
        if (!windows) {
            add(path, "~");
            add("/" + name + "/", "/<user>/");
            continue;
        }
        const std::string back = Swap(path, "/", "\\");
        for (const std::string& sep : {std::string("\\"), std::string("/"), std::string("\\\\")}) {
            add(Swap(back, "\\", sep), "%USERPROFILE%");
            add(sep + name + sep, sep + "<user>" + sep);
        }
    }
    // longest first, a path wins over the name in it
    std::stable_sort(rules.begin(), rules.end(), [](const Rule& a, const Rule& b) { return a.find.size() > b.find.size(); });
    return rules;
}

Scrubber::Scrubber() : Scrubber(HostRules(), kWindows) {}

Scrubber::Scrubber(std::vector<Rule> rules, bool anyCase) : rules_(std::move(rules)), anyCase_(anyCase) {}

// how much of the rule matches from here, up to the end of what's there
size_t Scrubber::MatchAt(size_t at, const Rule& rule) const {
    size_t n = 0;
    while (n < rule.find.size() && at + n < pending_.size()) {
        const char a = pending_[at + n];
        const char b = rule.find[n];
        if (a != b && !(anyCase_ && Lower(a) == Lower(b))) {
            return 0;
        }
        ++n;
    }
    return n;
}

std::string Scrubber::Feed(std::string_view text) {
    pending_.append(text);
    std::string out;
    out.reserve(pending_.size());
    size_t at = 0;
    while (at < pending_.size()) {
        const Rule* hit = nullptr;
        bool wait = false;
        for (const Rule& rule : rules_) {
            const size_t n = MatchAt(at, rule);
            if (n == rule.find.size()) {
                hit = &rule;
                break;
            }
            if (n != 0) {
                wait = true;
                break;
            }
        }
        if (wait) {
            break;
        }
        if (hit) {
            out += hit->put;
            at += hit->find.size();
        } else {
            out += pending_[at++];
        }
    }
    pending_.erase(0, at);
    return out;
}

std::string Scrubber::Finish() {
    std::string out;
    while (!pending_.empty()) {
        // the start of a match that never came
        out += pending_.front();
        pending_.erase(0, 1);
        out += Feed({});
    }
    return out;
}

std::string Clean(std::string_view text) {
    Scrubber s;
    std::string out = s.Feed(text);
    return out + s.Finish();
}

Buffer::~Buffer() {
    const std::string rest = scrubber_.Finish();
    out_.write(rest.data(), static_cast<std::streamsize>(rest.size()));
    out_.flush();
}

Buffer::int_type Buffer::overflow(int_type c) {
    if (traits_type::eq_int_type(c, traits_type::eof())) {
        return traits_type::not_eof(c);
    }
    const char one = traits_type::to_char_type(c);
    return xsputn(&one, 1) == 1 ? c : traits_type::eof();
}

std::streamsize Buffer::xsputn(const char* data, std::streamsize size) {
    const std::string text = scrubber_.Feed({data, static_cast<size_t>(size)});
    out_.write(text.data(), static_cast<std::streamsize>(text.size()));
    return out_ ? size : 0;
}

int Buffer::sync() {
    out_.flush();
    return out_ ? 0 : -1;
}

} // namespace LogScrub
