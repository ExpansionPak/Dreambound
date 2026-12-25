#pragma once

#include <ostream>
#include <streambuf>
#include <string>
#include <string_view>
#include <vector>

// people post their logs, the home folder and the username stay out of them
namespace LogScrub {

struct Rule {
    std::string find;
    std::string put;
};

std::vector<Rule> RulesFor(const std::string& home, const std::string& shortHome, bool windows);

class Scrubber {
public:
    Scrubber();
    Scrubber(std::vector<Rule> rules, bool anyCase);

    // holds back an ending that could still turn into a match
    std::string Feed(std::string_view text);
    std::string Finish();

private:
    size_t MatchAt(size_t at, const Rule& rule) const;

    std::vector<Rule> rules_;
    bool anyCase_ = false;
    std::string pending_;
};

std::string Clean(std::string_view text);

// in front of another stream, cleaned on the way through
class Buffer : public std::streambuf {
public:
    explicit Buffer(std::ostream& out) : out_(out) {}
    ~Buffer() override;

protected:
    int_type overflow(int_type c) override;
    std::streamsize xsputn(const char* data, std::streamsize size) override;
    int sync() override;

private:
    std::ostream& out_;
    Scrubber scrubber_;
};

} // namespace LogScrub
