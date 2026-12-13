#pragma once

#include <cstdint>

// /dev/net/kd/request and /dev/net/kd/time, offline
int32_t Wc24_HLE_OpenDevice(const char* path);
bool Wc24_HLE_IsFd(uint32_t fd);
int32_t Wc24_HLE_Close(uint32_t fd);
int32_t Wc24_HLE_Ioctl(uint32_t fd, uint32_t cmd, uint32_t inBuf, uint32_t inLen, uint32_t outBuf,
                       uint32_t outLen);
int32_t Wc24_HLE_Ioctlv(uint32_t fd, uint32_t cmd, uint32_t numIn, uint32_t numOut, uint32_t vectorPtr);
