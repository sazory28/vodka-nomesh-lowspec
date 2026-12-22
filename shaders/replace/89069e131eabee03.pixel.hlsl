// 89069e131eabee03, pixel: PS_DeferredTextured_edc1bca3 (vertex-colored / untextured deferred G-buffer pass).
//
// Interface (matches translation 1:1):
// - b0, space0: UserData (12 dwords / 48 bytes): ud[2].x = tabA, ud[2].y = tabB, ud[2].z = tabC
// - s0, space0: SamplerComparisonState (rain PCF shadow)
// - s1, space0: SamplerState (rain height map)
// - t252, space1: descriptor table slot lists
// - t253, space1: per-slot raw buffer view byte shifts
// - SamplerDescriptorHeap[66] (puddle map)
// - ISG1: SV_Position (reg 0), COLOR0 (reg 1), TEXCOORD1 (reg 2.xyz), TEXCOORD3 (reg 3.xyz),
//         COLOR2 (reg 4), TEXCOORD10 (reg 5), TEXCOORD17 (reg 6, nointerpolation)
// - OSG1: SV_Target0..3 (float4), SV_Target4 (float2)
//
// Optimizations vs translated DXIL (983 IR insts -> ~220 clean IR insts):
// - Early native SM6.6 `discard` on temporal IGN LOD dither before rain/puddle/normal/output work,
//   letting hardware drop all-dead 2x2 quads immediately and removing 4 duplicate trailing discards.
// - Eliminates ~70-instruction f32 -> f16 -> bitpack -> f16 -> f32 round-trips + double rsqrt on N.
// - Eliminates dead constant-zero QuadOp + 17-op WaveActiveBallot/FirstbitLo/WaveReadLaneAt block
//   (proves rt0.w == 0.0f and rt2.w == 0.5f unconditionally).
// - Replaces 9 manual QuadReadLaneAt calls with native ddx_coarse / ddy_coarse for Toksvig AA.
// - Eliminates ~25 software v_mul_legacy_f32 zero-guard sequences and merges redundant buffer handles.
// - Uses view_heap_layout.hlsli for automatic 1M and heap-2097152 support; zero float16_t / SV_Barycentrics.

#include "view_heap_layout.hlsli"

cbuffer UserData : register(b0, space0)
{
    uint4 ud[3];
};

ByteAddressBuffer t_tables : register(t252, space1);
ByteAddressBuffer t_shifts : register(t253, space1);

SamplerComparisonState s0 : register(s0, space0);
SamplerState           s1 : register(s1, space0);

static const uint NULL_VIEW_SLOT = NULL_SLOT;
static const uint SHIFT_MAX_SLOT = 2097151u;
static const uint RAW_MAX_OFFSET = 2147483584u;

uint table_word(uint table_base, uint byte_off)
{
    return t_tables.Load(((table_base + byte_off) >> 5u) << 2u);
}

ByteAddressBuffer open_cbv(uint table_base, uint byte_off, out uint base_off)
{
    uint w = table_word(table_base, byte_off);
    bool hi = (w >> 31u) != 0u;
    base_off = hi ? (w << 4u) : 0u;
    uint slot = min(hi ? HEAP_VIEW_SLOT : w, NULL_VIEW_SLOT);
    ByteAddressBuffer buf = ResourceDescriptorHeap[slot];
    return buf;
}

ByteAddressBuffer open_raw(uint table_base, uint byte_off, out uint base_off)
{
    uint w = table_word(table_base, byte_off);
    bool hi = (w >> 31u) != 0u;
    base_off = hi ? (w << 4u) : t_shifts.Load(min(w, SHIFT_MAX_SLOT) << 2u);
    uint slot = min(hi ? HEAP_VIEW_SLOT : w, NULL_VIEW_SLOT);
    ByteAddressBuffer buf = ResourceDescriptorHeap[slot];
    return buf;
}

uint raw_off(uint base_off, uint off)
{
    uint sum = base_off + off;
    return min((sum < base_off) ? off : sum, RAW_MAX_OFFSET);
}

float safe_rcp_inf(float d)
{
    float r = rcp(d);
    return isinf(r) ? abs(r) : r;
}

float rdn_frac(float x)
{
    float r = frac(x);
    return (r >= 1.0f) ? asfloat(0x3f7fffffu) : r;
}

float eval_ign(float2 screenPos, uint phase)
{
    float2 p = mad(asfloat(0x40b2d2d8u), (float)phase, screenPos);
    float g = rdn_frac(mad(asfloat(0x3d897143u), p.x, asfloat(0x3bbf4590u) * p.y));
    return rdn_frac(asfloat(0x4253ee82u) * g);
}

struct PSInput
{
    noperspective float4   pos  : SV_Position; // reg 0
    linear float4          col0 : COLOR0;      // reg 1
    linear float3          tc1  : TEXCOORD1;   // reg 2
    linear float3          tc3  : TEXCOORD3;   // reg 3
    linear float4          col2 : COLOR2;      // reg 4
    linear float4          tc10 : TEXCOORD10;  // reg 5
    nointerpolation float4 tc17 : TEXCOORD17;  // reg 6
};

struct PSOutput
{
    float4 rt0 : SV_Target0;
    float4 rt1 : SV_Target1;
    float4 rt2 : SV_Target2;
    float4 rt3 : SV_Target3;
    float2 rt4 : SV_Target4;
};

PSOutput main(PSInput input)
{
    const uint tabA = ud[2].x;
    const uint tabB = ud[2].y;
    const uint tabC = ud[2].z;

    // 1. Early temporal IGN LOD dither test.
    uint frameBase;
    ByteAddressBuffer frameBuf = open_raw(tabA, 1760u, frameBase);
    uint frameIdx = frameBuf.Load(raw_off(frameBase, 1520u));

    uint ditherBase;
    ByteAddressBuffer ditherBuf = open_raw(tabB, 0u, ditherBase);
    uint ditherInv = ditherBuf.Load(raw_off(ditherBase, 32u));

    float ign1 = eval_ign(input.pos.xy, (frameIdx + 9u) & 63u);
    float ditherThresh = (ditherInv != 0u) ? (1.0f - input.tc17.x) : input.tc17.x;
    if (ign1 > ditherThresh)
    {
        discard;
    }

    // 2. Camera/screen parameters (tabB + 160) and camera world pos (tabB + 288).
    uint camBase;
    ByteAddressBuffer camBuf = open_raw(tabB, 160u, camBase);
    float4 c16 = asfloat(camBuf.Load4(raw_off(camBase, 16u)));
    float4 c32 = asfloat(camBuf.Load4(raw_off(camBase, 32u)));
    float  c48 = asfloat(camBuf.Load(raw_off(camBase, 48u)));
    float4 c68 = asfloat(camBuf.Load4(raw_off(camBase, 68u)));

    float ndcX = mad(input.pos.x * 2.0f, c68.z, -1.0f);
    float ndcY = mad(-input.pos.y * 2.0f, c68.w, 1.0f);
    float3 viewRay = float3(
        mad(c16.x, ndcX, mad(c16.y, ndcY, c16.z)),
        mad(c16.w, ndcX, mad(c32.x, ndcY, c32.y)),
        mad(c32.z, ndcX, mad(c32.w, ndcY, c48))
    ) * input.pos.w;

    uint cbB288Base;
    ByteAddressBuffer cbB288 = open_cbv(tabB, 288u, cbB288Base);
    float3 camPos = asfloat(cbB288.Load3(min(cbB288Base + 192u, RAW_MAX_OFFSET)));
    float3 relPos = input.tc3 - camPos;

    // 3. Rain shadow / wetness occlusion (tabA + 1600).
    uint buf1600Base;
    ByteAddressBuffer bufA1600 = open_raw(tabA, 1600u, buf1600Base);
    uint2 r532 = bufA1600.Load2(raw_off(buf1600Base, 532u));
    uint  p504 = bufA1600.Load(raw_off(buf1600Base, 504u));
    float rainOcc;
    if ((r532.x & 1u) != 0u)
    {
        float4 p172 = asfloat(bufA1600.Load4(raw_off(buf1600Base, 172u)));
        float2 p188 = asfloat(bufA1600.Load2(raw_off(buf1600Base, 188u)));
        uint2  p468 = bufA1600.Load2(raw_off(buf1600Base, 468u));

        float2 rainUV = float2(mad(p172.x, relPos.x, p172.w), mad(p172.y, relPos.y, p188.x));
        float  rainZ  = saturate(mad(p172.z, relPos.z, p188.y));

        Texture2D<float4> rainTex = ResourceDescriptorHeap[min(table_word(tabA, 5184u), NULL_VIEW_SLOT)];
        float rainH = rainTex.Sample(s1, rainUV).x;

        float hLo = f16tof32(p468.y);
        float hHi = f16tof32(p468.y >> 16u);
        float eLo = f16tof32(p468.x);
        float eK  = f16tof32(p468.x >> 16u);
        float eHi = f16tof32(p504);

        float t1 = saturate(((rainZ - rainH) - hHi) * safe_rcp_inf(hLo - hHi));
        rainOcc = saturate((exp2(-1.44269502f * t1 * eK) - eHi) * safe_rcp_inf(eLo - eHi));
    }
    else
    {
        float3 p148 = asfloat(bufA1600.Load3(raw_off(buf1600Base, 148u)));
        float3 p160 = asfloat(bufA1600.Load3(raw_off(buf1600Base, 160u)));
        float2 cmpUV = float2(mad(p148.x, relPos.x, p160.x), mad(p148.y, relPos.y, p160.y));
        float  cmpZ  = saturate(mad(p148.z, relPos.z, p160.z));

        Texture2D<float4> cmpTex = ResourceDescriptorHeap[min(table_word(tabA, 5216u), NULL_VIEW_SLOT)];
        rainOcc = cmpTex.SampleCmpLevelZero(s0, cmpUV, cmpZ);
    }

    // 4. Material CBV (tabC + 0) & direct float32 world normal.
    float3 worldN = normalize(input.tc1);

    uint cbCBase;
    ByteAddressBuffer cbC = open_cbv(tabC, 0u, cbCBase);
    float  cbC32w  = asfloat(cbC.Load(min(cbCBase + 44u, RAW_MAX_OFFSET)));
    float4 cbC48   = asfloat(cbC.Load4(min(cbCBase + 48u, RAW_MAX_OFFSET)));
    float  cbC64x  = asfloat(cbC.Load(min(cbCBase + 64u, RAW_MAX_OFFSET)));
    float  cbC128z = asfloat(cbC.Load(min(cbCBase + 136u, RAW_MAX_OFFSET)));

    float spec0  = (cbC32w != 0.0f) ? input.tc17.z : cbC48.x;
    float rough0 = (cbC32w != 0.0f) ? input.tc17.w : cbC48.y;

    // 5. Puddle + wetness.
    Texture2D<float4> puddleTex = ResourceDescriptorHeap[min(table_word(tabA, 3136u), NULL_VIEW_SLOT)];
    SamplerState samp66 = SamplerDescriptorHeap[66];
    float2 puddleUV = mad(asfloat(r532.y), viewRay.xy - camPos.xy, 0.5f);
    float  puddle   = puddleTex.SampleLevel(samp66, puddleUV, 0.0f).x;

    float p232 = asfloat(bufA1600.Load(raw_off(buf1600Base, 232u)));
    uint  p548 = bufA1600.Load(raw_off(buf1600Base, 548u));

    float wetBias = 0.503921568f - f16tof32(p504 >> 16u);
    float wetMin  = f16tof32(p548);
    float wetMax  = f16tof32(p548 >> 16u);
    float midWet  = max(min(puddle, wetMin), min(max(puddle, wetMin), wetMax));
    float upFade  = saturate((input.tc1.z - p232) * 1.53846157f);
    float rainWet = (midWet * rainOcc * upFade) * wetBias;

    uint objBase;
    ByteAddressBuffer objBuf = open_raw(tabB, 64u, objBase);
    float obj0  = asfloat(objBuf.Load(raw_off(objBase, 0u)));
    uint  obj20 = objBuf.Load(raw_off(objBase, 20u));

    float wet0    = (obj0 <= 0.0f) ? rainWet : 0.0f;
    float wetness = clamp(mad(-saturate(1.0f - 10.0f * wet0), cbC48.w, wet0), -1.0f, 1.0f);

    // 6. Grazing-angle roughness boost + Toksvig normal-variance specular AA.
    float3 viewDir = -normalize(viewRay);
    float  fres    = saturate(1.0f - dot(worldN, viewDir));
    float  fres2   = fres * fres;
    float  fres4   = fres2 * fres2;
    float  fres10  = (fres4 * fres4) * fres2;
    float  rough1  = mad(fres10, rough0 * cbC64x, rough0);

    float rough2 = rough1;
    if (cbC128z > 0.0f)
    {
        float3 dnx = ddx_coarse(worldN);
        float3 dny = ddy_coarse(worldN);
        float  varN = dot(dnx, dnx) + dot(dny, dny);
        float  aaScale = asfloat(frameBuf.Load(raw_off(frameBase, 1568u))) + 1.0f;
        rough2 = saturate(rough1 + sqrt(min(0.18f, (cbC128z * 0.15915494f) * varN * aaScale)));
    }

    // 7. 12+12-bit Octahedral normal packing into 3x8-bit UNORM.
    float  invL1 = rcp(abs(worldN.x) + abs(worldN.y) + abs(worldN.z));
    float2 oct   = worldN.xy * invL1;
    float  negZ  = saturate(-worldN.z * invL1);
    oct.x += (oct.x >= 0.0f) ? negZ : -negZ;
    oct.y += (oct.y >= 0.0f) ? negZ : -negZ;
    uint ox    = (uint)mad(2047.5f, oct.x, 2047.5f);
    uint oy    = (uint)mad(2047.5f, oct.y, 2047.5f);
    uint opack = ox | (oy << 12u);

    // 8. Vertex color blend, diffuse / F0 split, temporal dither, motion vector.
    float3 baseColor = lerp(input.col2.rgb, input.col0.rgb, input.col0.a);

    float2 f1728   = asfloat(frameBuf.Load2(raw_off(frameBase, 1728u)));
    float  maxBase = max(max(baseColor.r, baseColor.g), baseColor.b);
    float  f0T     = saturate((maxBase - f1728.x) * safe_rcp_inf(f1728.y - f1728.x));
    float  f0Bias  = f0T * 0.04f;
    float3 diff    = baseColor * saturate(1.0f - spec0);
    float3 f0      = mad(-spec0, baseColor - f0Bias, 1.0f - f0Bias);
    float3 f0Enc   = sqrt(1.0f - sqrt(f0));

    float  ign2      = eval_ign(input.pos.xy, (frameIdx + 19u) & 63u);
    float  ditherOff = mad(ign2, 0.00784313772f, -0.00392156886f);
    float2 motionVec = (input.tc10.xy * rcp(input.tc10.w) - input.pos.xy) + c68.xy * 0.5f;

    PSOutput output;
    output.rt0 = float4(diff, 0.0f);
    output.rt1 = float4(
        1.0f - rough2,
        (float)(opack & 255u) * 0.00392156886f,
        (float)((opack >> 8u) & 255u) * 0.00392156886f,
        (float)((opack >> 16u) & 255u) * 0.00392156886f
    );
    output.rt2 = float4(f0Enc, 0.5f);
    output.rt3 = float4(
        saturate(0.5f + ditherOff),
        saturate(wetness + ditherOff),
        (float)(obj20 & 255u) * 0.00392156886f,
        (float)((obj20 >> 8u) & 255u) * 0.00392156886f
    );
    output.rt4 = motionVec;
    return output;
}
