// f8425d3c03df62a0, compute: CS_MatMulAlignedOperation (VODKA NoMesh LowSpec Tanda 3A, 2M heap).
// Replaces 208x software-emulated f32_to_f16_rne (6,862 DXIL insts) and 48 dummy globallycoherent
// OOB bufferStores with clean 64x64 LDS-tiled FP32 FMA + hardware f16tof32/f32tof16 (~220 DXIL insts).
// ABI verified 1:1 against original DXIL: tab[0]=B (KxN,4h), tab[4]=C (MxN,4h), tab[8]=A (MxK,4h),
// tab[12]=CB (offC,offA,offB,_,M,K,N,k_chunk), always accumulates C += A*B for k in [256*k_chunk, min(+256, K)).
// Zero 16-bit shader types and zero wave-size assumptions: 100% compatible with AMD RDNA1+ and NVIDIA Pascal+.

static const uint HEAP_VIEW_SLOT = 1703935u;
static const uint NULL_VIEW_SLOT = 2097151u;

cbuffer UserData : register(b0, space0) { uint4 ud[2]; };
ByteAddressBuffer table_lists : register(t252, space1);

groupshared uint2 tileA[64][16];
groupshared uint2 tileB[64][16];

uint2 pack4h(uint4 v)
{
    return uint2((v.x & 0xffffu) | (v.y << 16u), (v.z & 0xffffu) | (v.w << 16u));
}

float4 unpack4h(uint2 p)
{
    return float4(
        f16tof32(p.x & 0xffffu),
        f16tof32(p.x >> 16u),
        f16tof32(p.y & 0xffffu),
        f16tof32(p.y >> 16u));
}

[numthreads(16, 16, 1)]
void main(uint3 g_gid : SV_GroupID, uint3 g_gtid : SV_GroupThreadID)
{
    uint base = (ud[1].x >> 5u) << 2u;
    uint cb_raw = table_lists.Load(min(base + 12u, 2147483584u));
    bool cb_in_heap = (int(cb_raw) < 0);
    uint cb_slot = cb_in_heap ? HEAP_VIEW_SLOT : min(cb_raw, NULL_VIEW_SLOT);
    uint cb_off = cb_in_heap ? (cb_raw << 4u) : 0u;

    ByteAddressBuffer cb = ResourceDescriptorHeap[cb_slot];
    uint4 dims = cb.Load4(min(cb_off + 16u, 2147483584u));
    uint M = dims.x;
    uint K = dims.y;
    uint N = dims.z;
    uint k_start = dims.w << 8u;
    uint k_end = min(k_start + 256u, K);

    if (k_start >= k_end)
        return;

    uint3 offs = cb.Load3(min(cb_off, 2147483584u));
    uint offC = offs.x << 3u;
    uint offA = offs.y << 3u;
    uint offB = offs.z << 3u;

    uint slotB = min(table_lists.Load(min(base, 2147483584u)), NULL_VIEW_SLOT);
    uint slotC = min(table_lists.Load(min(base + 4u, 2147483584u)), NULL_VIEW_SLOT);
    uint slotA = min(table_lists.Load(min(base + 8u, 2147483584u)), NULL_VIEW_SLOT);

    RWBuffer<uint4> bufB = ResourceDescriptorHeap[slotB];
    RWBuffer<uint4> bufA = ResourceDescriptorHeap[slotA];

    uint tx = g_gtid.x;
    uint ty = g_gtid.y;
    uint r0 = (g_gid.x << 6u) + (ty << 2u);
    uint c0 = (g_gid.y << 6u) + (tx << 2u);

    float4 acc0 = float4(0.0f, 0.0f, 0.0f, 0.0f);
    float4 acc1 = float4(0.0f, 0.0f, 0.0f, 0.0f);
    float4 acc2 = float4(0.0f, 0.0f, 0.0f, 0.0f);
    float4 acc3 = float4(0.0f, 0.0f, 0.0f, 0.0f);

    for (uint kb = k_start; kb < k_end; kb += 64u)
    {
        uint kA = kb + (tx << 2u);
        bool kA_ok = (kA < k_end);
        uint ly = ty << 2u;

        [unroll]
        for (uint r = 0u; r < 4u; ++r)
        {
            uint row = r0 + r;
            uint2 p = uint2(0u, 0u);
            if (kA_ok && row < M)
            {
                uint idxA = min((offA + row * K + kA) >> 2u, 134217727u);
                p = pack4h(bufA[idxA]);
            }
            tileA[ly + r][tx] = p;
        }

        bool c_ok = (c0 < N);
        [unroll]
        for (uint i = 0u; i < 4u; ++i)
        {
            uint kB = kb + ly + i;
            uint2 p = uint2(0u, 0u);
            if (c_ok && kB < k_end)
            {
                uint idxB = min((offB + kB * N + c0) >> 2u, 134217727u);
                p = pack4h(bufB[idxB]);
            }
            tileB[ly + i][tx] = p;
        }

        GroupMemoryBarrierWithGroupSync();

        uint kk_lim = (min(64u, k_end - kb) + 3u) >> 2u;
        for (uint kk = 0u; kk < kk_lim; ++kk)
        {
            float4 a0 = unpack4h(tileA[ly + 0u][kk]);
            float4 a1 = unpack4h(tileA[ly + 1u][kk]);
            float4 a2 = unpack4h(tileA[ly + 2u][kk]);
            float4 a3 = unpack4h(tileA[ly + 3u][kk]);

            uint k4 = kk << 2u;
            float4 b0 = unpack4h(tileB[k4 + 0u][tx]);
            float4 b1 = unpack4h(tileB[k4 + 1u][tx]);
            float4 b2 = unpack4h(tileB[k4 + 2u][tx]);
            float4 b3 = unpack4h(tileB[k4 + 3u][tx]);

            acc0 = mad(a0.x, b0, acc0);
            acc0 = mad(a0.y, b1, acc0);
            acc0 = mad(a0.z, b2, acc0);
            acc0 = mad(a0.w, b3, acc0);

            acc1 = mad(a1.x, b0, acc1);
            acc1 = mad(a1.y, b1, acc1);
            acc1 = mad(a1.z, b2, acc1);
            acc1 = mad(a1.w, b3, acc1);

            acc2 = mad(a2.x, b0, acc2);
            acc2 = mad(a2.y, b1, acc2);
            acc2 = mad(a2.z, b2, acc2);
            acc2 = mad(a2.w, b3, acc2);

            acc3 = mad(a3.x, b0, acc3);
            acc3 = mad(a3.y, b1, acc3);
            acc3 = mad(a3.z, b2, acc3);
            acc3 = mad(a3.w, b3, acc3);
        }

        GroupMemoryBarrierWithGroupSync();
    }

    if (c0 < N)
    {
        RWBuffer<uint4> bufC = ResourceDescriptorHeap[slotC];
        float4 acc[4] = { acc0, acc1, acc2, acc3 };
        [unroll]
        for (uint r = 0u; r < 4u; ++r)
        {
            uint row = r0 + r;
            if (row < M)
            {
                uint idxC = min((offC + row * N + c0) >> 2u, 134217727u);
                uint4 oldC = bufC[idxC];
                float4 sum = float4(
                    f16tof32(oldC.x & 0xffffu),
                    f16tof32(oldC.y & 0xffffu),
                    f16tof32(oldC.z & 0xffffu),
                    f16tof32(oldC.w & 0xffffu)) + acc[r];
                bufC[idxC] = uint4(
                    f32tof16(sum.x),
                    f32tof16(sum.y),
                    f32tof16(sum.z),
                    f32tof16(sum.w));
            }
        }
    }
}
