// e4576c6eca0f8ce3, compute: CS_SmallMatMulOperation (VODKA NoMesh LowSpec Tanda 3A, 2M heap).
// Replaces 7,189 DXIL insts (software f32_to_f16_rne + implicit Wave64 lockstep LDS) with clean
// 32x32 LDS-tiled FP32 FMA + explicit GroupMemoryBarrierWithGroupSync + hardware f16tof32/f32tof16.
// ABI verified 1:1 against original DXIL: tab[0]=A (MxK,1h), tab[4]=B (KxN,1h), tab[8]=C (MxN,1h),
// tab[12]=CB (offC,offA,offB,_,M,K,N,k_chunk), arbitrary unaligned M/K/N, always accumulates C += A*B.
// Zero 16-bit shader types and zero wave-size assumptions: 100% compatible with AMD RDNA1+ and NVIDIA Pascal+.

static const uint HEAP_VIEW_SLOT = 1703935u;
static const uint NULL_VIEW_SLOT = 2097151u;

cbuffer UserData : register(b0, space0) { uint4 ud[2]; };
ByteAddressBuffer table_lists : register(t252, space1);

groupshared uint2 tileA[32][8];
groupshared uint2 tileB[32][8];

float4 unpack4h(uint2 p)
{
    return float4(
        f16tof32(p.x & 0xffffu),
        f16tof32(p.x >> 16u),
        f16tof32(p.y & 0xffffu),
        f16tof32(p.y >> 16u));
}

[numthreads(64, 1, 1)]
void main(uint3 g_gid : SV_GroupID, uint g_gidx : SV_GroupIndex)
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

    uint2 ab_slots = table_lists.Load2(min(base, 2147483584u));
    uint slotA = min(ab_slots.x, NULL_VIEW_SLOT);
    uint slotB = min(ab_slots.y, NULL_VIEW_SLOT);
    uint slotC = min(table_lists.Load(min(base + 8u, 2147483584u)), NULL_VIEW_SLOT);

    RWBuffer<uint4> bufA = ResourceDescriptorHeap[slotA];
    RWBuffer<uint4> bufB = ResourceDescriptorHeap[slotB];

    uint tx = g_gidx & 7u;
    uint ty = g_gidx >> 3u;
    uint r0 = (g_gid.x << 5u) + (ty << 2u);
    uint c0 = (g_gid.y << 5u) + (tx << 2u);

    float4 acc0 = float4(0.0f, 0.0f, 0.0f, 0.0f);
    float4 acc1 = float4(0.0f, 0.0f, 0.0f, 0.0f);
    float4 acc2 = float4(0.0f, 0.0f, 0.0f, 0.0f);
    float4 acc3 = float4(0.0f, 0.0f, 0.0f, 0.0f);

    uint ly = ty << 2u;

    for (uint kb = k_start; kb < k_end; kb += 32u)
    {
        uint kA = kb + (tx << 2u);
        [unroll]
        for (uint r = 0u; r < 4u; ++r)
        {
            uint row = r0 + r;
            uint h0 = 0u, h1 = 0u, h2 = 0u, h3 = 0u;
            if (row < M && kA < k_end)
            {
                uint aBase = offA + row * K + kA;
                uint rem = k_end - kA;
                h0 = bufA[min(aBase, 134217727u)].x & 0xffffu;
                if (rem > 1u) h1 = bufA[min(aBase + 1u, 134217727u)].x & 0xffffu;
                if (rem > 2u) h2 = bufA[min(aBase + 2u, 134217727u)].x & 0xffffu;
                if (rem > 3u) h3 = bufA[min(aBase + 3u, 134217727u)].x & 0xffffu;
            }
            tileA[ly + r][tx] = uint2(h0 | (h1 << 16u), h2 | (h3 << 16u));
        }

        [unroll]
        for (uint i = 0u; i < 4u; ++i)
        {
            uint kB = kb + ly + i;
            uint h0 = 0u, h1 = 0u, h2 = 0u, h3 = 0u;
            if (kB < k_end && c0 < N)
            {
                uint bBase = offB + kB * N + c0;
                uint rem = N - c0;
                h0 = bufB[min(bBase, 134217727u)].x & 0xffffu;
                if (rem > 1u) h1 = bufB[min(bBase + 1u, 134217727u)].x & 0xffffu;
                if (rem > 2u) h2 = bufB[min(bBase + 2u, 134217727u)].x & 0xffffu;
                if (rem > 3u) h3 = bufB[min(bBase + 3u, 134217727u)].x & 0xffffu;
            }
            tileB[ly + i][tx] = uint2(h0 | (h1 << 16u), h2 | (h3 << 16u));
        }

        GroupMemoryBarrierWithGroupSync();

        uint kk_lim = (min(32u, k_end - kb) + 3u) >> 2u;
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
                uint cBase = offC + row * N + c0;
                float4 v = acc[r];
                [unroll]
                for (uint j = 0u; j < 4u; ++j)
                {
                    if (c0 + j < N)
                    {
                        uint idxC = min(cBase + j, 134217727u);
                        float oldVal = f16tof32(bufC[idxC].x & 0xffffu);
                        uint h = f32tof16(oldVal + v[j]);
                        bufC[idxC] = uint4(h, h, h, h);
                    }
                }
            }
        }
    }
}
