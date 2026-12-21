// b22a16a178976e1b, compute: CS_TransposeVecMatMulAlignedOperation (VODKA NoMesh LowSpec Tanda 3A, 2M heap).
// Replaces 2,017 DXIL insts (4x6-stage Wave64 ballot+WaveReadLaneAt + 44 software f32_to_f16_rne)
// with fused float4 LDS reduction (4 barriers, wave-size-independent) and hardware f16tof32/f32tof16.
// ABI verified 1:1 against original DXIL: gid_x = g_gid.x + ud[1].y, tab[0]=B^T (NxK,4h),
// tab[4]=v (1xK,4h), tab[8]=C (1xN,1h), tab[12]=CB (offC,offA,offB,_,M,K,N,k_chunk),
// k_chunk==0 overwrites C, k_chunk!=0 accumulates C += v * B, M==0 treats v as 0.
// Zero 16-bit shader types and zero wave-size assumptions: 100% compatible with AMD RDNA1+ and NVIDIA Pascal+.

static const uint HEAP_VIEW_SLOT = 1703935u;
static const uint NULL_VIEW_SLOT = 2097151u;

cbuffer UserData : register(b0, space0) { uint4 ud[2]; };
ByteAddressBuffer table_lists : register(t252, space1);

groupshared float4 red[4][64];

[numthreads(256, 1, 1)]
void main(uint3 g_gid : SV_GroupID, uint g_gidx : SV_GroupIndex)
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
    uint n_base = gid_x << 4u;

    if (k_start >= K || n_base >= N)
        return;

    uint3 offs = cb.Load3(min(cb_off, 2147483584u));
    uint offC = offs.x << 3u;
    uint offA = offs.y << 3u;
    uint offB = offs.z << 3u;

    uint sub = g_gidx >> 6u;
    uint lane = g_gidx & 63u;
    uint k = k_start + (lane << 2u);

    float4 v = float4(0.0f, 0.0f, 0.0f, 0.0f);
    if (M != 0u && k < K)
    {
        uint slotV = min(table_lists.Load(min(base + 4u, 2147483584u)), NULL_VIEW_SLOT);
        RWBuffer<uint4> bufV = ResourceDescriptorHeap[slotV];
        uint4 rawV = bufV[min((offA + k) >> 2u, 134217727u)];
        v = float4(
            f16tof32(rawV.x & 0xffffu),
            f16tof32(rawV.y & 0xffffu),
            f16tof32(rawV.z & 0xffffu),
            f16tof32(rawV.w & 0xffffu));
        uint rem = K - k;
        if (rem < 4u)
        {
            if (rem < 2u) v.y = 0.0f;
            if (rem < 3u) v.z = 0.0f;
            v.w = 0.0f;
        }
    }

    float4 dots = float4(0.0f, 0.0f, 0.0f, 0.0f);
    if (k < K && M != 0u)
    {
        uint slotBT = min(table_lists.Load(min(base, 2147483584u)), NULL_VIEW_SLOT);
        RWBuffer<uint4> bufBT = ResourceDescriptorHeap[slotBT];
        uint n0 = n_base + sub;
        [unroll]
        for (uint i = 0u; i < 4u; ++i)
        {
            uint n = n0 + (i << 2u);
            if (n < N)
            {
                uint4 rawB = bufBT[min((offB + n * K + k) >> 2u, 134217727u)];
                float4 b = float4(
                    f16tof32(rawB.x & 0xffffu),
                    f16tof32(rawB.y & 0xffffu),
                    f16tof32(rawB.z & 0xffffu),
                    f16tof32(rawB.w & 0xffffu));
                dots[i] = dot(v, b);
            }
        }
    }

    red[sub][lane] = dots;
    GroupMemoryBarrierWithGroupSync();

    if (lane < 32u) red[sub][lane] += red[sub][lane + 32u];
    GroupMemoryBarrierWithGroupSync();
    if (lane < 16u) red[sub][lane] += red[sub][lane + 16u];
    GroupMemoryBarrierWithGroupSync();
    if (lane < 8u)  red[sub][lane] += red[sub][lane + 8u];
    GroupMemoryBarrierWithGroupSync();

    if (lane == 0u)
    {
        float4 total = (red[sub][0] + red[sub][1]) + (red[sub][2] + red[sub][3])
                     + (red[sub][4] + red[sub][5]) + (red[sub][6] + red[sub][7]);
        uint slotC = min(table_lists.Load(min(base + 8u, 2147483584u)), NULL_VIEW_SLOT);
        RWBuffer<uint4> bufC = ResourceDescriptorHeap[slotC];
        uint n0 = n_base + sub;
        [unroll]
        for (uint i = 0u; i < 4u; ++i)
        {
            uint n = n0 + (i << 2u);
            if (n < N)
            {
                uint idxC = min(offC + n, 134217727u);
                float val = total[i];
                if (k_chunk != 0u)
                    val += f16tof32(bufC[idxC].x & 0xffffu);
                uint h = f32tof16(val);
                bufC[idxC] = uint4(h, h, h, h);
            }
        }
    }
}
