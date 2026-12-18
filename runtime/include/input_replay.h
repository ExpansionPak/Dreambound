#pragma once

#include <filesystem>
#include <string>

// boot to crash input log, det mode, replays frame for frame
namespace InputReplay {

// before mods load, picks record or replay
void Start(const std::filesystem::path& logDir, const std::string& replayPath, double speed);

// mod list for the header, after mods load
void SetMods(const std::string& mods);

// frame boundary, after latch, before mod hooks
void BeforeHooks();

// frame boundary, after mod hooks
void AfterHooks();

// crash paths and exit
void Flush();

bool Replaying();
std::filesystem::path RecordingPath();

} // namespace InputReplay
