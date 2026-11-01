#pragma once

#ifndef MKW_RUNTIME_LOG_H
#define MKW_RUNTIME_LOG_H

#include <atomic>
#include <cstdint>
#include <cstdio>
#include <exception>

#include <cstdio>
#include <iostream>

#include "memory.h"

// Canonical module tags. Use one of these; never write a bare "[...]" prefix
// into a message. (A message whose text spans several output lines repeats the
// tag inline on the continuation lines - the macros only prefix the first.)
#define RT_TAG_RUNTIME "runtime"
#define RT_TAG_CONFIG "runtime-config"
#define RT_TAG_MEMORY "memory"
#define RT_TAG_MOD "mod"
#define RT_TAG_HLE "hle"
#define RT_TAG_OS "os"
#define RT_TAG_GX "gx"
#define RT_TAG_AUDIO "audio"
#define RT_TAG_NET "net"
#define RT_TAG_DVD "dvd"
#define RT_TAG_NAND "nand"
#define RT_TAG_RIIVOLUTION "riivolution"
#define RT_TAG_VI "vi"

// Stream form:  RT_LOG(RT_TAG_OS) << "OSCreateThread failed" << std::endl;
#define RT_LOG(tag) (std::cerr << "[" tag "] ")

// printf form:  RT_LOGF(RT_TAG_GX, "invalid GXTexObj @0x%08X\n", addr);
// `tag` and the format string must both be literals; they are concatenated.
#define RT_LOGF(tag, ...) std::fprintf(stderr, "[" tag "] " __VA_ARGS__)

// Shared epilogue for the `catch (const Memory::AccessViolation& e)` handlers
// spread across the HLE. `who` is the guest function or operation that faulted;
// the tag is its module.
inline void LogMemoryError(const char* tag, const char* who,
                           const ::Memory::AccessViolation& e)
{
    std::cerr << "[" << tag << "] " << who << ": memory error at 0x" << std::hex
              << e.address() << std::dec << " (" << e.reason() << ")" << std::endl;
}

// rate limited per site
#if defined(__FILE_NAME__)
#define RT_FAIL_FILE __FILE_NAME__
#else
#define RT_FAIL_FILE __FILE__
#endif
#define RT_FAIL(tag, fmt, ...) do { \
        static std::atomic<uint32_t> rt_fail_n_{0}; \
        const uint32_t rt_n_ = rt_fail_n_.fetch_add(1, std::memory_order_relaxed) + 1u; \
        if (rt_n_ <= 8u || (rt_n_ & (rt_n_ - 1u)) == 0u) \
            std::fprintf(stderr, "[" tag "] FAIL#%u " fmt " (%s:%d)\n", rt_n_, ##__VA_ARGS__, RT_FAIL_FILE, __LINE__); \
    } while (0)

#define RT_CATCH_FAIL(tag, site) \
    catch (const ::Memory::AccessViolation& rt_e_) { \
        RT_FAIL(tag, "%s: memory error at 0x%08X (%.*s)", site, rt_e_.address(), static_cast<int>(rt_e_.reason().size()), rt_e_.reason().data()); \
    } catch (const std::exception& rt_e_) { \
        RT_FAIL(tag, "%s: exception %s", site, rt_e_.what()); \
    } catch (...) { \
        RT_FAIL(tag, "%s: unknown exception", site); \
    }

#endif // MKW_RUNTIME_LOG_H
