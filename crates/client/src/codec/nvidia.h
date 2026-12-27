#pragma once
#include <string.h>
#ifdef _WIN32
#include <windows.h>
typedef HMODULE Module;
#define library(name) LoadLibraryExW(name, NULL, LOAD_LIBRARY_SEARCH_SYSTEM32)
#define symbol GetProcAddress
#define unload FreeLibrary
#define ENCODER L"nvEncodeAPI64.dll"
#define DECODER L"nvcuvid.dll"
#define CUDA L"nvcuda.dll"
#else
#include <dlfcn.h>
typedef void *Module;
#define library(name) dlopen(name, RTLD_LOCAL | RTLD_NOW)
#define symbol dlsym
#define unload dlclose
#define ENCODER "libnvidia-encode.so.1"
#define DECODER "libnvcuvid.so.1"
#define CUDA "libcuda.so.1"
#endif

#define LOAD(target, module, name) do { \
    void *ptr = (void *)symbol(module, name); \
    if (!ptr) return -1; \
    memcpy(&target, &ptr, sizeof(target)); \
} while (0)
