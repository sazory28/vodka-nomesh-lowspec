// fd46520032208bed, compute: CS_ComputeLuminanceBilateralGrid_fd055897_Wrapped
// Builds the 26x15x32 local-exposure log-luminance bilateral grid (64x64 pixel tiles).
//
// Interface (matches translation 1:1):
// - b0, space0: UserData (8 dwords): ud[1].x = tab0, ud[1].y = tab1
// - t252, space1: descriptor table slot lists
// - t253, space1: per-slot raw buffer view byte shifts
// - s0, space0: immediate static sampler
// - ResourceDescriptorHeap:
//     tab0 + 128: expBuf (ByteAddressBuffer, pre-exposure float at raw_shift)
//     tab1 + 0:   lutParamTex (Texture2D<float4>, 5x1: (2,0), (3,0), (4,0))
//     tab1 + 32:  sceneTex (Texture2D<float4>, full-res scene color)
//     tab1 + 64:  blurTex (Texture2D<float4>, half-res blur/DoF color)
//     tab1 + 96:  outGrid (RWTexture3D<float4>, 26x15x32 output bilateral grid)
//     tab1 + 128: cb (CBV, 256 bytes)
//
// Optimizations vs translated DXIL (1,097 insts, 0.401 ms/f on RX 5600 XT):
// - Hoists constant lutParamTex (2,0)/(3,0) loads, expBuf load, invLogRange, and all
//   240 instructions of 3-stop gradient endpoints out of the 64-iteration 8x8 pixel loop.
// - Hoists gradY out of the inner X loop (8x instead of 64x per thread).
// - Replaces 128 per-thread seq_cst LDS atomics (on private per-thread slices) with
//   plain non-atomic writes to bank-conflict-free transposed groupshared [32][65].
// - Reduces the 64 packed 16+16 bins in integer arithmetic before one final float
//   conversion, eliminating 256 uitofp + 256 fmul/fmad + 32-way LDS bank conflicts.

cbuffer UserData : register(b0, space0)
{
    uint4 ud[2];
};

ByteAddressBuffer t_tables : register(t252, space1);
ByteAddressBuffer t_shifts : register(t253, space1);

SamplerState s0 : register(s0, space0);

static const uint HEAP_VIEW_SLOT = 1703935u;
static const uint NULL_VIEW_SLOT = 2097151u;
static const uint SHIFT_MAX_SLOT = 2097151u;
static const uint RAW_MAX_OFFSET = 2147483584u;

ByteAddressBuffer open_cbv_word(uint w, out uint base_off)
{
    bool hi = (w >> 31u) != 0u;
    base_off = select(hi, w << 4u, 0u);
    uint slot = min(select(hi, HEAP_VIEW_SLOT, w), NULL_VIEW_SLOT);
    ByteAddressBuffer buf = ResourceDescriptorHeap[slot];
    return buf;
}

ByteAddressBuffer open_raw_word(uint w, out uint base_off)
{
    bool hi = (w >> 31u) != 0u;
    uint sh = t_shifts.Load(min(w, SHIFT_MAX_SLOT) << 2u);
    base_off = select(hi, w << 4u, sh);
    uint slot = min(select(hi, HEAP_VIEW_SLOT, w), NULL_VIEW_SLOT);
    ByteAddressBuffer buf = ResourceDescriptorHeap[slot];
    return buf;
}

// Transposed [bin][tid] with stride 65 (coprime with 32 LDS banks) avoids bank
// conflicts both during per-thread accumulation and during the 32-thread reduction.
groupshared uint gs_hist[32][65];

[numthreads(64, 1, 1)]
void main(uint3 gid : SV_GroupID, uint tid : SV_GroupIndex)
{
    const uint t0Base = (ud[1].x >> 5u) << 2u;
    const uint t1Base = (ud[1].y >> 5u) << 2u;

    [unroll]
    for (uint b = 0u; b < 32u; ++b)
    {
        gs_hist[b][tid] = 0u;
    }

    // Batch-load tab1 slots: +0 lutParamTex, +4 sceneTex, +8 blurTex, +12 outGrid, +16 cb.
    uint4 tab1_0 = t_tables.Load4(t1Base);
    uint  cbWord = t_tables.Load(t1Base + 16u);

    Texture2D<float4> lutParamTex = ResourceDescriptorHeap[min(tab1_0.x, NULL_VIEW_SLOT)];
    Texture2D<float4> sceneTex    = ResourceDescriptorHeap[min(tab1_0.y, NULL_VIEW_SLOT)];
    Texture2D<float4> blurTex     = ResourceDescriptorHeap[min(tab1_0.z, NULL_VIEW_SLOT)];

    uint expBase;
    ByteAddressBuffer expBuf = open_raw_word(t_tables.Load(t0Base + 16u), expBase);
    const float expScale = asfloat(expBuf.Load(min(expBase, RAW_MAX_OFFSET)));

    uint cbBase;
    ByteAddressBuffer cb = open_cbv_word(cbWord, cbBase);

    const uint4  r000u = cb.Load4(min(cbBase + 0u, RAW_MAX_OFFSET));
    const float2 r000  = asfloat(r000u.xy);
    const bool   useBlur = (r000u.x != 0u);
    const float4 r010  = asfloat(cb.Load4(min(cbBase + 16u, RAW_MAX_OFFSET)));
    const uint   r020w_u = cb.Load(min(cbBase + 44u, RAW_MAX_OFFSET));
    const float  r020w = asfloat(r020w_u);
    const bool   useVig = (r020w_u != 0u);
    const float4 r030  = asfloat(cb.Load4(min(cbBase + 48u, RAW_MAX_OFFSET)));
    const float4 r040  = asfloat(cb.Load4(min(cbBase + 64u, RAW_MAX_OFFSET)));
    const float4 r050  = asfloat(cb.Load4(min(cbBase + 80u, RAW_MAX_OFFSET)));
    const float4 r060  = asfloat(cb.Load4(min(cbBase + 96u, RAW_MAX_OFFSET)));
    const float4 r070  = asfloat(cb.Load4(min(cbBase + 112u, RAW_MAX_OFFSET)));
    const float4 r080  = asfloat(cb.Load4(min(cbBase + 128u, RAW_MAX_OFFSET)));
    const float4 r090  = asfloat(cb.Load4(min(cbBase + 144u, RAW_MAX_OFFSET)));
    const float4 r0a0  = asfloat(cb.Load4(min(cbBase + 160u, RAW_MAX_OFFSET)));
    const float4 r0b0  = asfloat(cb.Load4(min(cbBase + 176u, RAW_MAX_OFFSET)));
    const float4 r0c0  = asfloat(cb.Load4(min(cbBase + 192u, RAW_MAX_OFFSET)));
    const float4 r0d0  = asfloat(cb.Load4(min(cbBase + 208u, RAW_MAX_OFFSET)));
    const float  gradFloor = asfloat(cb.Load(min(cbBase + 224u, RAW_MAX_OFFSET)));
    const uint4  r0f0u = cb.Load4(min(cbBase + 240u, RAW_MAX_OFFSET));
    const float  invWidth  = asfloat(r0f0u.x);
    const float  invHeight = asfloat(r0f0u.y);
    const uint   imgWidth  = r0f0u.z;
    const uint   imgHeight = r0f0u.w;

    // Load per-frame grading & exposure range parameters ONCE (was loaded 128x per thread).
    const float3 t20 = lutParamTex.Load(int3(2, 0, 0)).rgb;
    const float3 t30 = lutParamTex.Load(int3(3, 0, 0)).rgb;
    const float4 t40 = lutParamTex.Load(int3(4, 0, 0));

    const float EPS8     = 9.9999999392252902907785028219223e-09f;
    const float minLuma  = t40.y;
    const float maxLuma  = t40.z;
    const float logMin   = log2(EPS8 + minLuma);
    const float logMax   = log2(EPS8 + maxLuma);
    const float logRange = max(EPS8, logMax - logMin);
    const float invLogRange = rcp(logRange);

    // Precompute constant 3-stop gradient endpoints ONCE (was 240 insts x 64 iters).
    const float3 yA    = max(gradFloor, mad(r080.z, t20.x, r050.xyz));
    const float3 yB    = max(gradFloor, mad(r080.w, t20.y, r060.xyz));
    const float3 yC    = max(gradFloor, mad(r090.x, t20.z, r070.xyz));
    const float3 yMid  = mad(r0d0.z, mad(yC + yA, 0.5f, -yB), yB);
    const float3 yD0   = yMid - yA;
    const float3 yD1   = yC - yMid;

    const float3 xA    = max(gradFloor, mad(r0c0.w, t30.x, r090.yzw));
    const float3 xB    = max(gradFloor, mad(r0d0.x, t30.y, r0a0.yzw));
    const float3 xC    = max(gradFloor, mad(r0d0.y, t30.z, r0b0.yzw));
    const float3 xMid  = mad(r0d0.w, mad(xC + xA, 0.5f, -xB), xB);
    const float3 xD0   = xMid - xA;
    const float3 xD1   = xC - xMid;

    const uint lx = tid & 7u;
    const uint ly = (tid >> 3u) & 7u;
    const uint baseX = (gid.x << 6u) + lx;
    const uint baseY = (gid.y << 6u) + ly;

    [loop]
    for (uint iy = 0u; iy < 64u; iy += 8u)
    {
        const uint py = baseY + iy;
        if (py >= imgHeight)
        {
            break;
        }

        const float uvY = (float(py) + 0.5f) * invHeight;
        const float tY0 = saturate(r050.w + saturate(r080.y * uvY));
        const float tY1 = saturate(saturate(r080.x * saturate(uvY - r060.w)) - r070.w);
        const float3 yLow  = mad(yD0, tY0, yA);
        const float3 yHigh = mad(yD1, tY1, yMid);
        const float3 gradY = mad(yHigh - yLow, uvY, yLow);
        const float  dyVig = uvY - r010.y;

        [loop]
        for (uint ix = 0u; ix < 64u; ix += 8u)
        {
            const uint px = baseX + ix;
            if (px >= imgWidth)
            {
                break;
            }

            const float uvX = (float(px) + 0.5f) * invWidth;
            const float3 sceneRGB = sceneTex.SampleLevel(s0, float2(uvX, uvY), 0.0f).rgb;

            const float tX0 = saturate(r0a0.x + saturate(r0c0.z * uvX));
            const float tX1 = saturate(saturate(r0c0.y * saturate(uvX - r0b0.x)) - r0c0.x);
            const float3 xLow  = mad(xD0, tX0, xA);
            const float3 xHigh = mad(xD1, tX1, xMid);
            const float3 gradX = mad(xHigh - xLow, uvX, xLow);

            float3 color = (gradY * sceneRGB) * gradX;

            [branch]
            if (useBlur)
            {
                float vigWeight = 0.0f;
                [branch]
                if (useVig)
                {
                    float dxVig = uvX - r010.x;
                    float vx = r010.z * mad(r030.y, dyVig, r030.x * dxVig);
                    float vy = r010.w * mad(r030.w, dyVig, r030.z * dxVig);
                    float dist = max(r040.w * mad(vx, vx, mad(vy, vy, -r040.x)), 0.0f);
                    float falloff;
                    if (dist < 1.0f)
                    {
                        falloff = 1.0f - exp2(-10.0f * dist);
                    }
                    else
                    {
                        falloff = 0.9980499744415283203125f + ((dist > 1.0f) ? exp2(10.0f * (dist - 2.0f)) : 0.0f);
                    }
                    vigWeight = r020w * falloff;
                }
                float3 blurRGB = blurTex.SampleLevel(s0, float2(uvX, uvY), 0.0f).rgb;
                float blendT = saturate(mad(saturate(vigWeight), r000.y, r000.x));
                color = mad(blurRGB - color, blendT, color);
            }

            color *= expScale;
            const float luma = mad(0.07209999859333038330078125f, color.b,
                                   mad(0.2125000059604644775390625f, color.r,
                                       0.7153999805450439453125f * color.g));
            const float clampedLuma = min(max(luma, minLuma), maxLuma);
            const float t = (log2(EPS8 + clampedLuma) - logMin) * invLogRange;
            const float tSat = saturate(t);
            const float binF = 31.0f * tSat;
            const uint  bin0 = min(31u, uint(binF));
            const uint  bin1 = min(31u, bin0 + 1u);
            const float frac1 = min(frac(binF), asfloat(0x3f7fffffu));
            const float frac0 = 1.0f - frac1;

            const float t512 = 512.0f * tSat;
            const uint w0 = uint(512.0f * frac0) & 65535u;
            const uint v0 = uint(t512 * frac0);
            const uint w1 = uint(512.0f * frac1) & 65535u;
            const uint v1 = uint(t512 * frac1);

            gs_hist[bin0][tid] += (v0 << 16u) | w0;
            gs_hist[bin1][tid] += (v1 << 16u) | w1;
        }
    }

    GroupMemoryBarrierWithGroupSync();

    if (tid < 32u)
    {
        uint totalLo = 0u;
        uint totalHi = 0u;
        [unroll]
        for (uint k = 0u; k < 64u; ++k)
        {
            uint h = gs_hist[tid][k];
            totalLo += (h & 65535u);
            totalHi += (h >> 16u);
        }

        const float sumW   = float(totalLo) * 0.001953125f;
        const float sumVal = mad(sumW, logMin, (float(totalHi) * 0.001953125f) * logRange);

        RWTexture3D<float4> outGrid = ResourceDescriptorHeap[min(tab1_0.w, NULL_VIEW_SLOT)];
        outGrid[uint3(gid.x, gid.y, tid)] = float4(sumVal, sumW, sumVal, sumVal);
    }
}
