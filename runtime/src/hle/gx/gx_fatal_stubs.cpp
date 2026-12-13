// Auto-generated GX fatal stubs
#include "hle_stubs.h"
#include "runtime_log.h"

namespace {
[[noreturn]] void HaltGX(uint32_t addr, const char* name) {
    const char* symbol = name ? name : "<unknown GX symbol>";
    RT_LOGF(RT_TAG_GX,
            "unimplemented GX entry point: %s at guest address 0x%08X.\n"
            "[gx] This graphics call has no Aurora implementation bound to it yet, so the\n"
            "[gx] runtime cannot continue without silently dropping GPU state. Bind it in\n"
            "[gx] runtime/src/hle/gx/ and remove the stub from gx_fatal_stubs.cpp.\n",
            symbol, addr);
    std::fflush(stderr);
    char message[512]{};
    std::snprintf(message, sizeof(message),
                  "%s at guest address 0x%08X has no Aurora implementation bound to it, so the "
                  "runtime stopped rather than keep rendering with missing GPU state.",
                  symbol, addr);
    ShowRuntimeFatalPopup("the game called an unimplemented graphics function", message);
    std::abort();
}
} // namespace

// Every fatal stub is the same two statements with the address and the symbol
// name substituted, so the body comes from this macro. The registration is
// deliberately still spelled out per entry so the translator's runtime-native
// index sees the literal PPC_NATIVE_OVERRIDE_VOID invocation. Hiding it inside
// this macro would leave the index unable to associate an address with the stub.
#define GX_FATAL_STUB(addr, sym) \
    extern "C" void gx_stub_##addr(CpuContext* ctx) { (void)ctx; HaltGX(MKW_GADDR(addr), sym); }

GX_FATAL_STUB(8016b49c, "__GX__DefaultTexRegionCallback_8016b49c") PPC_NATIVE_OVERRIDE_VOID(8016b49c, gx_stub_8016b49c, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016b590, "__GX__DefaultTlutRegionCallback_8016b590") PPC_NATIVE_OVERRIDE_VOID(8016b590, gx_stub_8016b590, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016b5b4, "__GX__Shutdown_8016b5b4") PPC_NATIVE_OVERRIDE_VOID(8016b5b4, gx_stub_8016b5b4, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016c668, "GX__CPInterruptHandler_8016c668") PPC_NATIVE_OVERRIDE_VOID(8016c668, gx_stub_8016c668, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d054, "GX__SetBreakPtCallback_8016d054") PPC_NATIVE_OVERRIDE_VOID(8016d054, gx_stub_8016d054, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d1fc, "__GX__CleanGPFifo_8016d1fc") PPC_NATIVE_OVERRIDE_VOID(8016d1fc, gx_stub_8016d1fc, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d3c0, "GX__SetVtxDesc_switch_8016d3c0") PPC_NATIVE_OVERRIDE_VOID(8016d3c0, gx_stub_8016d3c0, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d3c4, "GX__SetVtxDesc_caseD_0_8016d3c4") PPC_NATIVE_OVERRIDE_VOID(8016d3c4, gx_stub_8016d3c4, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d3d8, "GX__SetVtxDesc_caseD_1_8016d3d8") PPC_NATIVE_OVERRIDE_VOID(8016d3d8, gx_stub_8016d3d8, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d3ec, "GX__SetVtxDesc_caseD_2_8016d3ec") PPC_NATIVE_OVERRIDE_VOID(8016d3ec, gx_stub_8016d3ec, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d400, "GX__SetVtxDesc_caseD_3_8016d400") PPC_NATIVE_OVERRIDE_VOID(8016d400, gx_stub_8016d400, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d414, "GX__SetVtxDesc_caseD_4_8016d414") PPC_NATIVE_OVERRIDE_VOID(8016d414, gx_stub_8016d414, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d428, "GX__SetVtxDesc_caseD_5_8016d428") PPC_NATIVE_OVERRIDE_VOID(8016d428, gx_stub_8016d428, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d43c, "GX__SetVtxDesc_caseD_6_8016d43c") PPC_NATIVE_OVERRIDE_VOID(8016d43c, gx_stub_8016d43c, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d450, "GX__SetVtxDesc_caseD_7_8016d450") PPC_NATIVE_OVERRIDE_VOID(8016d450, gx_stub_8016d450, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d464, "GX__SetVtxDesc_caseD_8_8016d464") PPC_NATIVE_OVERRIDE_VOID(8016d464, gx_stub_8016d464, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d478, "GX__SetVtxDesc_caseD_9_8016d478") PPC_NATIVE_OVERRIDE_VOID(8016d478, gx_stub_8016d478, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d48c, "GX__SetVtxDesc_caseD_a_8016d48c") PPC_NATIVE_OVERRIDE_VOID(8016d48c, gx_stub_8016d48c, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d4c0, "GX__SetVtxDesc_caseD_19_8016d4c0") PPC_NATIVE_OVERRIDE_VOID(8016d4c0, gx_stub_8016d4c0, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d4f4, "GX__SetVtxDesc_caseD_b_8016d4f4") PPC_NATIVE_OVERRIDE_VOID(8016d4f4, gx_stub_8016d4f4, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d508, "GX__SetVtxDesc_caseD_c_8016d508") PPC_NATIVE_OVERRIDE_VOID(8016d508, gx_stub_8016d508, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d51c, "GX__SetVtxDesc_caseD_d_8016d51c") PPC_NATIVE_OVERRIDE_VOID(8016d51c, gx_stub_8016d51c, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d530, "GX__SetVtxDesc_caseD_e_8016d530") PPC_NATIVE_OVERRIDE_VOID(8016d530, gx_stub_8016d530, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d544, "GX__SetVtxDesc_caseD_f_8016d544") PPC_NATIVE_OVERRIDE_VOID(8016d544, gx_stub_8016d544, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d558, "GX__SetVtxDesc_caseD_10_8016d558") PPC_NATIVE_OVERRIDE_VOID(8016d558, gx_stub_8016d558, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d56c, "GX__SetVtxDesc_caseD_11_8016d56c") PPC_NATIVE_OVERRIDE_VOID(8016d56c, gx_stub_8016d56c, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d580, "GX__SetVtxDesc_caseD_12_8016d580") PPC_NATIVE_OVERRIDE_VOID(8016d580, gx_stub_8016d580, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d594, "GX__SetVtxDesc_caseD_13_8016d594") PPC_NATIVE_OVERRIDE_VOID(8016d594, gx_stub_8016d594, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d5a8, "GX__SetVtxDesc_caseD_14_8016d5a8") PPC_NATIVE_OVERRIDE_VOID(8016d5a8, gx_stub_8016d5a8, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d5b8, "GX__SetVtxDesc_caseD_15_8016d5b8") PPC_NATIVE_OVERRIDE_VOID(8016d5b8, gx_stub_8016d5b8, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d814, "__GX__SetVCD_8016d814") PPC_NATIVE_OVERRIDE_VOID(8016d814, gx_stub_8016d814, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016d8c4, "__GX__CalculateVLim_8016d8c4") PPC_NATIVE_OVERRIDE_VOID(8016d8c4, gx_stub_8016d8c4, (CpuContext* ctx), (ctx));
// moved to gx_vertex.cpp: GX__GetVtxDesc_8016d9f0
// moved to gx_vertex.cpp: GX__GetVtxDescv_8016dba4
GX_FATAL_STUB(8016dc94, "GX__SetVtxAttrFmt_switch_8016dc94") PPC_NATIVE_OVERRIDE_VOID(8016dc94, gx_stub_8016dc94, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016dc98, "GX__SetVtxAttrFmt_caseD_9_8016dc98") PPC_NATIVE_OVERRIDE_VOID(8016dc98, gx_stub_8016dc98, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016dcec, "GX__SetVtxAttrFmt_caseD_b_8016dcec") PPC_NATIVE_OVERRIDE_VOID(8016dcec, gx_stub_8016dcec, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016dd00, "GX__SetVtxAttrFmt_caseD_c_8016dd00") PPC_NATIVE_OVERRIDE_VOID(8016dd00, gx_stub_8016dd00, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016dd14, "GX__SetVtxAttrFmt_caseD_d_8016dd14") PPC_NATIVE_OVERRIDE_VOID(8016dd14, gx_stub_8016dd14, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016dd2c, "GX__SetVtxAttrFmt_caseD_e_8016dd2c") PPC_NATIVE_OVERRIDE_VOID(8016dd2c, gx_stub_8016dd2c, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016dd44, "GX__SetVtxAttrFmt_caseD_f_8016dd44") PPC_NATIVE_OVERRIDE_VOID(8016dd44, gx_stub_8016dd44, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016dd5c, "GX__SetVtxAttrFmt_caseD_10_8016dd5c") PPC_NATIVE_OVERRIDE_VOID(8016dd5c, gx_stub_8016dd5c, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016dd74, "GX__SetVtxAttrFmt_caseD_11_8016dd74") PPC_NATIVE_OVERRIDE_VOID(8016dd74, gx_stub_8016dd74, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016dd94, "GX__SetVtxAttrFmt_caseD_12_8016dd94") PPC_NATIVE_OVERRIDE_VOID(8016dd94, gx_stub_8016dd94, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016ddac, "GX__SetVtxAttrFmt_caseD_13_8016ddac") PPC_NATIVE_OVERRIDE_VOID(8016ddac, gx_stub_8016ddac, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016ddc4, "GX__SetVtxAttrFmt_caseD_14_8016ddc4") PPC_NATIVE_OVERRIDE_VOID(8016ddc4, gx_stub_8016ddc4, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016ddd8, "GX__SetVtxAttrFmt_caseD_15_8016ddd8") PPC_NATIVE_OVERRIDE_VOID(8016ddd8, gx_stub_8016ddd8, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016de4c, "GX__SetVtxAttrFmtv_caseD_9_8016de4c") PPC_NATIVE_OVERRIDE_VOID(8016de4c, gx_stub_8016de4c, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016de64, "GX__SetVtxAttrFmtv_caseD_19_8016de64") PPC_NATIVE_OVERRIDE_VOID(8016de64, gx_stub_8016de64, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016dea0, "GX__SetVtxAttrFmtv_caseD_b_8016dea0") PPC_NATIVE_OVERRIDE_VOID(8016dea0, gx_stub_8016dea0, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016deb4, "GX__SetVtxAttrFmtv_caseD_c_8016deb4") PPC_NATIVE_OVERRIDE_VOID(8016deb4, gx_stub_8016deb4, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016dec8, "GX__SetVtxAttrFmtv_caseD_d_8016dec8") PPC_NATIVE_OVERRIDE_VOID(8016dec8, gx_stub_8016dec8, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016dee0, "GX__SetVtxAttrFmtv_caseD_e_8016dee0") PPC_NATIVE_OVERRIDE_VOID(8016dee0, gx_stub_8016dee0, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016def8, "GX__SetVtxAttrFmtv_caseD_f_8016def8") PPC_NATIVE_OVERRIDE_VOID(8016def8, gx_stub_8016def8, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016df10, "GX__SetVtxAttrFmtv_caseD_10_8016df10") PPC_NATIVE_OVERRIDE_VOID(8016df10, gx_stub_8016df10, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016df28, "GX__SetVtxAttrFmtv_caseD_11_8016df28") PPC_NATIVE_OVERRIDE_VOID(8016df28, gx_stub_8016df28, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016df48, "GX__SetVtxAttrFmtv_caseD_12_8016df48") PPC_NATIVE_OVERRIDE_VOID(8016df48, gx_stub_8016df48, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016df60, "GX__SetVtxAttrFmtv_caseD_13_8016df60") PPC_NATIVE_OVERRIDE_VOID(8016df60, gx_stub_8016df60, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016df78, "GX__SetVtxAttrFmtv_caseD_14_8016df78") PPC_NATIVE_OVERRIDE_VOID(8016df78, gx_stub_8016df78, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016df8c, "GX__SetVtxAttrFmtv_caseD_15_8016df8c") PPC_NATIVE_OVERRIDE_VOID(8016df8c, gx_stub_8016df8c, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016dfcc, "__GX__SetVAT_8016dfcc") PPC_NATIVE_OVERRIDE_VOID(8016dfcc, gx_stub_8016dfcc, (CpuContext* ctx), (ctx));
// moved to gx_vertex.cpp: GX__GetVtxAttrFmt_8016e04c
GX_FATAL_STUB(8016e078, "GX__GetVtxAttrFmt_switch_8016e078") PPC_NATIVE_OVERRIDE_VOID(8016e078, gx_stub_8016e078, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016e07c, "GX__GetVtxAttrFmt_caseD_9_8016e07c") PPC_NATIVE_OVERRIDE_VOID(8016e07c, gx_stub_8016e07c, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016e0a4, "GX__GetVtxAttrFmt_caseD_19_8016e0a4") PPC_NATIVE_OVERRIDE_VOID(8016e0a4, gx_stub_8016e0a4, (CpuContext* ctx), (ctx));
// moved to gx_vertex.cpp: GX__GetVtxAttrFmtv_8016e2b8
GX_FATAL_STUB(8016e6e4, "__GX__Abort_8016e6e4") PPC_NATIVE_OVERRIDE_VOID(8016e6e4, gx_stub_8016e6e4, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016e848, "GX__AbortFrame_8016e848") PPC_NATIVE_OVERRIDE_VOID(8016e848, gx_stub_8016e848, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016eb94, "GX__PokeAlphaMode_8016eb94") PPC_NATIVE_OVERRIDE_VOID(8016eb94, gx_stub_8016eb94, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016ebbc, "GX__PokeAlphaUpdate_8016ebbc") PPC_NATIVE_OVERRIDE_VOID(8016ebbc, gx_stub_8016ebbc, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016ebd0, "GX__PokeBlendMode_8016ebd0") PPC_NATIVE_OVERRIDE_VOID(8016ebd0, gx_stub_8016ebd0, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016ec2c, "GX__PokeColorUpdate_8016ec2c") PPC_NATIVE_OVERRIDE_VOID(8016ec2c, gx_stub_8016ec2c, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016ec40, "GX__PokeDstAlpha_8016ec40") PPC_NATIVE_OVERRIDE_VOID(8016ec40, gx_stub_8016ec40, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016ec58, "GX__PokeDither_8016ec58") PPC_NATIVE_OVERRIDE_VOID(8016ec58, gx_stub_8016ec58, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016ec6c, "GX__PokeZMode_8016ec6c") PPC_NATIVE_OVERRIDE_VOID(8016ec6c, gx_stub_8016ec6c, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016f23c, "__GX__SendFlushPrim_8016f23c") PPC_NATIVE_OVERRIDE_VOID(8016f23c, gx_stub_8016f23c, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(8016f414, "__GX__SetGenMode_8016f414") PPC_NATIVE_OVERRIDE_VOID(8016f414, gx_stub_8016f414, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(801724f8, "GX__InitFogAdjTable_801724f8") PPC_NATIVE_OVERRIDE_VOID(801724f8, gx_stub_801724f8, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(80172fd8, "__GX__SetProjection_80172fd8") PPC_NATIVE_OVERRIDE_VOID(80172fd8, gx_stub_80172fd8, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(80173544, "__GX__SetMatrixIndex_80173544") PPC_NATIVE_OVERRIDE_VOID(80173544, gx_stub_80173544, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(801735cc, "GX__SetGPMetric_801735cc") PPC_NATIVE_OVERRIDE_VOID(801735cc, gx_stub_801735cc, (CpuContext* ctx), (ctx));
GX_FATAL_STUB(80173df8, "GX__ClearGPMetric_80173df8") PPC_NATIVE_OVERRIDE_VOID(80173df8, gx_stub_80173df8, (CpuContext* ctx), (ctx));
