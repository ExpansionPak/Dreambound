#include <atomic>
#include <chrono>
#include <cstdlib>
#include <cstring>
#include <cstdint>
#include <fstream>
#include <mutex>
#include <optional>
#include <string>
#include <filesystem>
#include <thread>
#include <vector>


#include "../internal.hpp"
#include "../io.hpp"
#include "../sqlite_utils.hpp"
#include "../gfx/clear.hpp"
#include "../gx/pipeline.hpp"
#include "gpu.hpp"

#include <sqlite3.h>
#include <fmt/format.h>
#include <magic_enum.hpp>
#if defined(AURORA_CACHE_USE_ZSTD)
#include <zstd.h>
#endif
#define XXH_STATIC_LINKING_ONLY
#include <xxhash.h>
#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#endif

namespace aurora::webgpu {
static Module Log("aurora::gpu::cache");

static sqlite3* db;
static sqlite3_stmt* load_stmt;
static sqlite3_stmt* store_stmt;
static std::atomic<bool> cache_broken;
static bool cache_damaged;
static std::mutex cache_mutex;
static std::vector<XXH128_hash_t> cache_keys_used;
#if defined(AURORA_CACHE_USE_ZSTD)
static std::vector<uint8_t> compress_buffer;
#endif

constexpr int CACHE_SCHEMA = 2;
// empty share of the file that gets it compacted
constexpr uint64_t CompactFreePercent = 25;
constexpr uint64_t CompactMinFreeBytes = 64ull * 1024 * 1024;
static std::atomic<bool> compacting;
static std::atomic<bool> compact_stop;
static struct CompactThread {
  std::thread thread;

  void stop() {
    if (thread.joinable()) {
      compact_stop = true;
      thread.join();
    }
  }
  // exits that skip cache_shutdown
  ~CompactThread() { stop(); }
} compactor;

static std::filesystem::path cache_path() { return io::fs_path_from_string(g_config.cachePath) / "dawn_cache.db"; }
// there while the cache is open, holds the boot it was opened in
static std::filesystem::path marker_path() { return io::fs_path_from_string(g_config.cachePath) / "dawn_cache.open"; }

static std::filesystem::path known_path() { return io::fs_path_from_string(g_config.cachePath) / "boot_shaders.txt"; }

static std::string boot_id() {
  std::string id;
#if defined(_WIN32)
  const auto now = std::chrono::system_clock::now().time_since_epoch();
  const auto up = std::chrono::milliseconds(GetTickCount64());
  id = std::to_string(std::chrono::duration_cast<std::chrono::seconds>(now - up).count());
#else
  std::ifstream("/proc/sys/kernel/random/boot_id") >> id;
#endif
  return id;
}

static bool same_boot(const std::string& a, const std::string& b) {
#if defined(_WIN32)
  // start time in seconds, moves a little with clock syncs
  const auto diff = std::strtoll(a.c_str(), nullptr, 10) - std::strtoll(b.c_str(), nullptr, 10);
  return diff > -120 && diff < 120;
#else
  return !a.empty() && a == b;
#endif
}

// a killed game leaves sqlite intact, a pc that went down might not
static bool needs_full_check() {
  std::ifstream file(marker_path());
  if (!file) {
    return false;
  }
  std::string opened;
  file >> opened;
  return !same_boot(opened, boot_id());
}

static void write_marker(const std::string& text) { std::ofstream(marker_path(), std::ios::trunc) << text << '\n'; }

static void init_abort() {
  cache_broken = true;
  sqlite3_close(db);
  db = nullptr;
}

static int check(int ret) {
  if (ret != SQLITE_OK) {
    Log.error("SQLite operation failed: {}", sqlite3_errmsg(db));
  }

  return ret;
}

static bool ensure_schema_up_to_date() {
  sqlite::Transaction tx(db, Log, true);

  if (!tx) {
    Log.error("Failed to open schema check transaction", sqlite3_errmsg(db));
    return false;
  }

  auto ret = sqlite::exec(db, "CREATE TABLE IF NOT EXISTS aurora_schema(value INTEGER);");

  if (ret != SQLITE_OK) {
    Log.error("Failed to create schema table: {}", sqlite3_errmsg(db));
    return false;
  }

  bool match = false;
  auto cmd = fmt::format("SELECT * FROM aurora_schema WHERE value = {}", CACHE_SCHEMA);
  ret = sqlite::exec(db, cmd.c_str(), [&match](int, char**, char**) { match = true; }, nullptr);

  if (ret != SQLITE_OK) {
    Log.error("Failed to check schema table: {}", sqlite3_errmsg(db));
    return false;
  }

  if (match) {
    return true;
  }

  cmd = fmt::format(
      R"(DROP TABLE IF EXISTS cache;
CREATE TABLE cache (
  key BLOB PRIMARY KEY NOT NULL,
  value BLOB NOT NULL,
  size INTEGER NOT NULL,
  compressed INTEGER NOT NULL
);
DELETE FROM aurora_schema;
INSERT INTO aurora_schema VALUES ({});)",
      CACHE_SCHEMA);
  ret = sqlite::exec(db, cmd.c_str());

  if (ret != SQLITE_OK) {
    Log.error("Failed to update schema: {}", sqlite3_errmsg(db));
    return false;
  }

  tx.commit();
  return true;
}

static bool cache_init_core() {
  Log.debug("SQLite version {}", sqlite3_libversion());

  std::string file = io::fs_path_to_string(cache_path());
  Log.debug("Using dawn cache at {}", file);
  auto ret = sqlite3_open(file.c_str(), &db);

  if (ret != SQLITE_OK) {
    Log.error("Failed to open database: {}", sqlite3_errmsg(db));
    return false;
  }

  // Do not pass sizes or shader blobs from a damaged database to Dawn.
  // reads the whole file, gigabytes on some drivers
  if (needs_full_check()) {
    Log.info("Shader cache was open when the system went down, checking it");
    sqlite3_stmt* integrity = nullptr;
    bool healthy = sqlite3_prepare_v2(db, "PRAGMA quick_check", -1, &integrity, nullptr) == SQLITE_OK;

    if (healthy) {
      healthy = sqlite3_step(integrity) == SQLITE_ROW;
      const auto* message = healthy ? sqlite3_column_text(integrity, 0) : nullptr;
      healthy = message && std::strcmp(reinterpret_cast<const char*>(message), "ok") == 0;
    }

    sqlite3_finalize(integrity);

    if (!healthy) {
      cache_damaged = true;
      Log.warn("Shader cache is damaged, starting a new one next time");
      return false;
    }
  }
  write_marker(boot_id());

  // WAL mode + NORMAL = no need for disk syncs, consistent but not durable is fine.
  ret = sqlite::exec(db, "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;");

  if (ret != SQLITE_OK) {
    Log.error("Failed to set pragmas: {}", sqlite3_errmsg(db));
    return false;
  }

  if (!ensure_schema_up_to_date()) {
    Log.error("Failed to validate schema");
    return false;
  }

  ret = sqlite3_prepare_v3(db, "SELECT value, size, compressed FROM cache WHERE key = ?", -1, SQLITE_PREPARE_PERSISTENT,
                           &load_stmt, nullptr);

  if (ret != SQLITE_OK) {
    Log.error("Failed to prepare statement: {}", sqlite3_errmsg(db));
    return false;
  }

  ret = sqlite3_prepare_v3(db, "REPLACE INTO cache (key, value, size, compressed) VALUES (?, ?, ?, ?)", -1,
                           SQLITE_PREPARE_PERSISTENT, &store_stmt, nullptr);

  if (ret != SQLITE_OK) {
    Log.error("Failed to prepare statement: {}", sqlite3_errmsg(db));
    return false;
  }

  return true;
}

static std::optional<uint64_t> select_uint64(const char* sql) {
  sqlite3_stmt* stmt = nullptr;
  auto ret = sqlite3_prepare_v3(db, sql, -1, 0, &stmt, nullptr);

  if (ret != SQLITE_OK) {
    Log.error("Failed to prepare statement '{}': {}", sql, sqlite3_errmsg(db));
    return std::nullopt;
  }

  std::optional<uint64_t> result;
  ret = sqlite3_step(stmt);

  if (ret == SQLITE_ROW) {
    result = static_cast<uint64_t>(sqlite3_column_int64(stmt, 0));
  } else if (ret != SQLITE_DONE) {
    Log.error("Failed to execute statement '{}': {}", sql, sqlite3_errmsg(db));
  }

  sqlite3_finalize(stmt);
  return result;
}

static bool fill_used_key_table(const std::vector<XXH128_hash_t>& usedKeys) {
  auto ret = sqlite::exec(db,
                          "CREATE TEMP TABLE IF NOT EXISTS cache_keys_used ("
                          "key BLOB PRIMARY KEY NOT NULL"
                          ");"
                          "DELETE FROM cache_keys_used;");

  if (ret != SQLITE_OK) {
    Log.error("Failed to prepare dawn cache prune key table: {}", sqlite3_errmsg(db));
    return false;
  }

  sqlite3_stmt* stmt = nullptr;
  ret = sqlite3_prepare_v3(db, "INSERT OR IGNORE INTO cache_keys_used (key) VALUES (?)", -1, 0, &stmt, nullptr);

  if (ret != SQLITE_OK) {
    Log.error("Failed to prepare dawn cache prune key insert: {}", sqlite3_errmsg(db));
    return false;
  }

  for (const auto& keyHash : usedKeys) {
    ret = sqlite3_bind_blob(stmt, 1, &keyHash, sizeof(keyHash), SQLITE_TRANSIENT);

    if (ret != SQLITE_OK) {
      Log.error("Failed to bind dawn cache prune key: {}", sqlite3_errmsg(db));
      sqlite3_finalize(stmt);
      return false;
    }

    ret = sqlite3_step(stmt);

    if (ret != SQLITE_DONE) {
      Log.error("Failed to insert dawn cache prune key: {}", sqlite3_errmsg(db));
      sqlite3_finalize(stmt);
      return false;
    }

    sqlite3_reset(stmt);
    sqlite3_clear_bindings(stmt);
  }

  sqlite3_finalize(stmt);
  return true;
}

static bool cache_init() {
  if (cache_broken) {
    return false;
  }

  if (db) {
    return true;
  }

  if (!cache_init_core()) {
    Log.error("SQLite DB init failed");
    init_abort();
    if (cache_damaged) {
      std::error_code ec;
      for (const char* end : {"", "-wal", "-shm"}) {
        auto path = cache_path();
        path += end;
        std::filesystem::remove(path, ec);
      }
      std::filesystem::remove(known_path(), ec);
      std::filesystem::remove(marker_path(), ec);
    }
    return false;
  }

  Log.debug("SQLite cache init succeeded");

  return true;
}

size_t load_from_cache(void const* key, size_t keySize, void* value, size_t valueSize, void*) {
  std::lock_guard lock(cache_mutex);

  if (!cache_init()) {
    return 0;
  }

  sqlite::Transaction tx(db, Log);

  if (!tx) {
    Log.error("Failed to open load transaction");
    return 0;
  }

  const auto keyHash = XXH128(key, keySize, 0);
  check(sqlite3_bind_blob(load_stmt, 1, &keyHash, sizeof(keyHash), SQLITE_TRANSIENT));

  const auto ret = sqlite3_step(load_stmt);
  size_t foundSize;
  bool loadSucceeded = false;

  if (ret == SQLITE_ROW) {
    // Hit
    const auto foundPtr = sqlite3_column_blob(load_stmt, 0);
    foundSize = sqlite3_column_int64(load_stmt, 1);
    const bool compressed = sqlite3_column_int(load_stmt, 2) != 0;
    const auto blobSize = sqlite3_column_bytes(load_stmt, 0);
    bool validEntry = foundPtr && foundSize > 0 && foundSize <= 256u * 1024u * 1024u;

    if (!compressed) {
      validEntry = validEntry && foundSize == static_cast<size_t>(blobSize);
    }
#if defined(AURORA_CACHE_USE_ZSTD)
    else {
      const auto decodedSize = ZSTD_getFrameContentSize(foundPtr, blobSize);
      validEntry = validEntry && decodedSize == foundSize;
    }
#else
    else {
      validEntry = false;
    }
#endif
    if (!validEntry) {
      Log.warn("Ignoring invalid shader cache entry");
      sqlite3_reset(load_stmt);
      return 0;
    }

    if (value && valueSize == foundSize) {
      loadSucceeded = true;

      if (compressed) {
#if defined(AURORA_CACHE_USE_ZSTD)
        const auto compSize = sqlite3_column_bytes(load_stmt, 0);
        const auto zstdRet = ZSTD_decompress(value, valueSize, foundPtr, compSize);

        if (ZSTD_isError(zstdRet)) {
          Log.error("zstd decompression error: {}", ZSTD_getErrorName(zstdRet));
          foundSize = 0;
          loadSucceeded = false;
        } else if (zstdRet != foundSize) {
          Log.error("zstd decompression size mismatch: expected {}, got {}", foundSize, zstdRet);
          foundSize = 0;
          loadSucceeded = false;
        }
#else
        Log.error("Cache entry is zstd-compressed but zstd support is disabled");
        foundSize = 0;
        loadSucceeded = false;
#endif
      } else {
        if (foundSize != 0 && !foundPtr) {
          Log.error("Cache entry is missing raw value data");
          foundSize = 0;
          loadSucceeded = false;
        } else if (foundSize != 0) {
          std::memcpy(value, foundPtr, foundSize);
        }
      }
    }
  } else if (ret == SQLITE_DONE) {
    // Miss
    foundSize = 0;
  } else {
    Log.error("Looking up cache key failed: {}", sqlite3_errmsg(db));
    sqlite3_reset(load_stmt);
    cache_broken = true;
    write_marker("damaged");
    return 0;
  }

  check(sqlite3_reset(load_stmt));

  if (loadSucceeded) {
    cache_keys_used.push_back(keyHash);
  }

  return foundSize;
}

void store_to_cache(void const* key, size_t keySize, void const* value, size_t valueSize, void*) {
  std::lock_guard lock(cache_mutex);

  if (!cache_init()) {
    return;
  }

  // file is locked for writing, stored again next time it's needed
  if (compacting) {
    return;
  }

  sqlite::Transaction tx(db, Log, true);

  if (!tx) {
    Log.error("Failed to open store transaction");
    return;
  }

  const void* storedValue = value;
  sqlite3_uint64 storedValueSize = valueSize;
  int compressed = 0;
#if defined(AURORA_CACHE_USE_ZSTD)
  const auto bound = ZSTD_compressBound(valueSize);

  if (ZSTD_isError(bound)) {
    Log.error("Failed to calculate ZSTD_compressBound: {}", ZSTD_getErrorName(bound));
    return;
  }

  if (compress_buffer.size() < bound) {
    compress_buffer.resize(bound);
  }

  const auto compressRet = ZSTD_compress(compress_buffer.data(), compress_buffer.size(), value, valueSize, 0);

  if (ZSTD_isError(compressRet)) {
    Log.error("ZSTD compression error: {}", ZSTD_getErrorName(compressRet));
    return;
  }

  if (compressRet < valueSize) {
    storedValue = compress_buffer.data();
    storedValueSize = compressRet;
    compressed = 1;
  }
#endif

  const auto keyHash = XXH128(key, keySize, 0);
  check(sqlite3_bind_blob64(store_stmt, 1, &keyHash, sizeof(keyHash), SQLITE_TRANSIENT));
  check(
      sqlite3_bind_blob64(store_stmt, 2, storedValue, storedValueSize, compressed ? SQLITE_STATIC : SQLITE_TRANSIENT));
  check(sqlite3_bind_int64(store_stmt, 3, static_cast<sqlite3_int64>(valueSize)));
  check(sqlite3_bind_int(store_stmt, 4, compressed));

  const auto ret = sqlite3_step(store_stmt);

  if (ret != SQLITE_DONE) {
    // Error or something
    Log.error("Failed to insert row: {}", sqlite3_errmsg(db));
    return;
  }

  check(sqlite3_reset(store_stmt));
  check(sqlite3_bind_null(store_stmt, 2));
  check(sqlite3_bind_null(store_stmt, 4));

  tx.commit();
  cache_keys_used.push_back(keyHash);
}

// own connection and thread, reads go on meanwhile
static void compact_if_sparse() {
  const auto pages = select_uint64("PRAGMA page_count");
  const auto free = select_uint64("PRAGMA freelist_count");
  const auto pageSize = select_uint64("PRAGMA page_size");

  if (!pages || !free || !pageSize || compactor.thread.joinable() || *free * *pageSize < CompactMinFreeBytes ||
      *free * 100 < *pages * CompactFreePercent) {
    return;
  }

  compacting = true;
  compactor.thread = std::thread([freeMb = *free * *pageSize >> 20] {
    sqlite3* own = nullptr;
    int ret = sqlite3_open(io::fs_path_to_string(cache_path()).c_str(), &own);
    if (ret == SQLITE_OK) {
      Log.info("Compacting the shader cache, {} MB of it is empty", freeMb);
      sqlite3_busy_timeout(own, 2000);
      sqlite3_progress_handler(own, 1000, [](void*) { return compact_stop ? 1 : 0; }, nullptr);
      ret = sqlite::exec(own, "PRAGMA synchronous=NORMAL; VACUUM;");
    }
    if (ret == SQLITE_OK) {
      sqlite::exec(own, "PRAGMA wal_checkpoint(TRUNCATE);");
      Log.info("Shader cache compacted");
    } else if (!compact_stop) {
      Log.warn("Failed to compact the shader cache: {}", sqlite3_errmsg(own));
    }
    sqlite3_close(own);
    compacting = false;
  });
}

void cache_prune() {
  std::lock_guard lock(cache_mutex);

  if (!cache_init()) {
    return;
  }

  if (cache_keys_used.empty()) {
    Log.warn("Skipping Dawn cache prune because no cache keys were used");
    return;
  }

  sqlite3_int64 deletedRows = 0;
  {
    sqlite::Transaction tx(db, Log, true);

    if (!tx) {
      Log.error("Failed to open dawn cache prune transaction");
      return;
    }

    if (!fill_used_key_table(cache_keys_used)) {
      return;
    }

    const auto ret = sqlite::exec(db,
                                  "DELETE FROM cache "
                                  "WHERE NOT EXISTS ("
                                  "  SELECT 1 FROM cache_keys_used WHERE cache_keys_used.key = cache.key"
                                  ")");

    if (ret != SQLITE_OK) {
      Log.error("Failed to prune dawn cache rows: {}", sqlite3_errmsg(db));
      return;
    }

    deletedRows = sqlite3_changes64(db);

    tx.commit();
  }

  if (deletedRows == 0) {
    Log.debug("Dawn cache prune completed; no stale entries found");
  } else {
    Log.info("Pruned {} stale Dawn cache entries", deletedRows);

    if (const auto ret = sqlite::exec(db, "PRAGMA wal_checkpoint(TRUNCATE);"); ret != SQLITE_OK) {
      Log.warn("Failed to checkpoint dawn cache WAL: {}", sqlite3_errmsg(db));
    }
  }

  compact_if_sparse();
}

static std::string shader_identity() {
  return fmt::format("{:x}:{:x} {} | {} gx{} clear{}", g_adapterInfo.vendorID, g_adapterInfo.deviceID,
                     std::string_view{g_adapterInfo.description},
                     magic_enum::enum_name(g_graphicsConfig.surfaceConfiguration.format), gx::GXPipelineConfigVersion,
                     gfx::clear::ClearPipelineConfigVersion);
}

bool boot_shaders_known() {
  std::error_code ec;
  if (cache_broken || !std::filesystem::exists(cache_path(), ec)) {
    return false;
  }
  std::ifstream file(known_path());
  std::string line;
  return std::getline(file, line) && line == shader_identity();
}

void remember_boot_shaders() {
  if (!cache_broken) {
    std::ofstream(known_path(), std::ios::trunc) << shader_identity() << '\n';
  }
}

// sqlite survives the exit itself, only the marker has to go
void cache_release() noexcept {
  compact_stop = true;
  std::unique_lock lock(cache_mutex, std::try_to_lock);
  // never hang the exit on a busy cache
  for (int i = 0; i < 100 && !lock; ++i) {
    std::this_thread::sleep_for(std::chrono::milliseconds(5));
    lock.try_lock();
  }
  if (lock && db != nullptr && !cache_broken) {
    std::error_code ec;
    std::filesystem::remove(marker_path(), ec);
  }
}

void cache_shutdown() {
  compactor.stop();
#if defined(AURORA_CACHE_USE_ZSTD)
  compress_buffer.clear();
#endif
  cache_keys_used.clear();

  if (load_stmt != nullptr) {
    check(sqlite3_finalize(load_stmt));
    load_stmt = nullptr;
  }

  if (store_stmt != nullptr) {
    check(sqlite3_finalize(store_stmt));
    store_stmt = nullptr;
  }

  if (db != nullptr) {
    const bool closed = check(sqlite3_close(db)) == SQLITE_OK;
    db = nullptr;
    if (closed && !cache_broken) {
      std::error_code ec;
      std::filesystem::remove(marker_path(), ec);
    }
  }
}

} // namespace aurora::webgpu
