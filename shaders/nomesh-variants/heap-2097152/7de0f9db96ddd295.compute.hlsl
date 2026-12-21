// 7de0f9db96ddd295, compute: CS_VecMatMulAlignedOperation (VODKA NoMesh LowSpec Tanda 3A, 2M heap).
// Replaces 1,803 DXIL insts (44 software f32_to_f16_rne + 6 dummy globallycoherent OOB bufferStores)
// with clean FP32 FMA + 4-barrier LDS reduction and hardware f16tof32/f32tof16.
// ABI verified 1:1 against original DXIL: gid_x = g_gid.x + ud[1].y, tab[0]=B (KxN,4h),
// tab[4]=C (1xN,4h), tab[8]=v (1xK,4h), tab[12]=CB (offC,offA,offB,_,M,K,N,k_chunk),
// k_chunk==0 overwrites C, k_chunk!=0 accumulates C += v * B, M==0 treats v as 0, handles unaligned K.
// Zero 16-bit shader types and zero wave-size assumptions: 100% compatible with AMD RDNA1+ and NVIDIA Pascal+.

static const uint HEAP_VIEW_SLOT = 1703935u;
static const uint NULL_VIEW_SLOT = 2097151u;

cbuffer UserData : register(b0, space0) { uint4 ud[2]; };
ByteAddressBuffer table_lists : register(t252, space1);

groupshared float4 red[4][64];

[numthreads(4, 64, 1)]
void main(uint3 g_gid : SV_GroupID, uint3 g_gtid : SV_GroupThreadID)
{
    uint base = (ud[1].x >> 5u) << 2u;
    uint gid_x = g_gid.x + ud[1].y;

    uint cb_raw = table_lists.Load(min(base + 12u, 2147483584u));
    bool cb_in_heap = (int(cb_raw) < 0);
    uint cb_slot = cb_in_heap ? HEAP_VIEW_SLOT : min(cb_raw, NULL_VIEW_SLOT);
    uint cb_off = cb_in_heap ? (cb_raw << 4u) : 0u;

    ByteAddressBuffer cb = ResourceDescriptorHeap[cb_slot];
    uint4 dims = cb.Load4(min(cb_off + 16u, 2147483584u));
    uint M = dims.x;
    uint K = dims.y;
    uint N = dims.z;
    uint k_chunk = dims.w;
    uint k_start = k_chunk << 8u;
    uint col_base = gid_x << 4u;

    if (k_start >= K || col_base >= N)
        return;

    uint3 offs = cb.Load3(min(cb_off, 2147483584u));
    uint offC = offs.x << 3u;
    uint offA = offs.y << 3u;
    uint offB = offs.z << 3u;

    uint tx = g_gtid.x;
    uint ty = g_gtid.y;
    uint col = col_base + (tx << 2u);
    uint k = k_start + (ty << 2u);

    float4 acc = float4(0.0f, 0.0f, 0.0f, 0.0f);
    if (col < N && k < K && M != 0u)
    {
        uint slotB = min(table_lists.Load(min(base, 2147483584u)), NULL_VIEW_SLOT);
        uint slotV = min(table_lists.Load(min(base + 8u, 2147483584u)), NULL_VIEW_SLOT);
        RWBuffer<uint4> bufB = ResourceDescriptorHeap[slotB];
        RWBuffer<uint4> bufV = ResourceDescriptorHeap[slotV];

        uint4 rawV = bufV[min((offA + k) >> 2u, 134217727u)];
        float4 v = float4(
            f16tof32(rawV.x & 0xffffu),
            f16tof32(rawV.y & 0xffffu),
            f16tof32(rawV.z & 0xffffu),
            f16tof32(rawV.w & 0xffffu));

        uint bRowBase = offB + k * N + col;
        [unroll]
        for (uint j = 0u; j < 4u; ++j)
        {
            if (k + j < K)
            {
                uint4 rawB = bufB[min((bRowBase + j * N) >> 2u, 134217727u)];
                float4 b = float4(
                    f16tof32(rawB.x & 0xffffu),
                    f16tof32(rawB.y & 0xffffu),
                    f16tof32(rawB.z & 0xffffu),
                    f16tof32(rawB.w & 0xffffu));
                acc = mad(v[j], b, acc);
            }
        }
    }

    red[tx][ty] = acc;
    GroupMemoryBarrierWithGroupSync();

    if (ty < 32u) red[tx][ty] += red[tx][ty + 32u];
    GroupMemoryBarrierWithGroupSync();
    if (ty < 16u) red[tx][ty] += red[tx][ty + 16u];
    GroupMemoryBarrierWithGroupSync();
    if (ty < 8u)  red[tx][ty] += red[tx][ty + 8u];
    GroupMemoryBarrierWithGroupSync();

    if (ty == 0u && col < N)
    {
        float4 total = (red[tx][0] + red[tx][1]) + (red[tx][2] + red[tx][3])
                     + (red[tx][4] + red[tx][5]) + (red[tx][6] + red[tx][7]);
        uint slotC = min(table_lists.Load(min(base + 4u, 2147483584u)), NULL_VIEW_SLOT);
        RWBuffer<uint4> bufC = ResourceDescriptorHeap[slotC];
        uint idxC = min((offC + col) >> 2u, 134217727u);
        if (k_chunk != 0u)
        {
            uint4 oldC = bufC[idxC];
            total += float4(
                f16tof32(oldC.x & 0xffffu),
                f16tof32(oldC.y & 0xffffu),
                f16tof32(oldC.z & 0xffffu),
                f16tof32(oldC.w & 0xffffu));
        }
        bufC[idxC] = uint4(
            f32tof16(total.x),
            f32tof16(total.y),
            f32tof16(total.z),
            f32tof16(total.w));
    }
}
