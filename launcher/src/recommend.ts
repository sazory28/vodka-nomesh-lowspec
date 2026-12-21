import type { Hardware } from './types'

export type ShadowMeshMode = 'off' | 'extended' | 'far'

export interface Recommendation {
  readonly preset: 'ultrasafe' | 'performance' | 'balanced' | 'quality'
  readonly upscaler: 'dlss' | 'fsr'
  readonly upscalerMode: 'balanced' | 'quality'
  readonly sharpening: string
  readonly resolution: '1280x720' | '1664x936' | '1920x1080'
  readonly textureDetail: '2 levels down' | '1 level down' | 'default'
  readonly drawScale: string
  readonly crowdDensity: string
  readonly trafficDensity: string
  readonly budget: number | null
  readonly shadowMesh: ShadowMeshMode
  readonly ambientProfile: 'stock' | 'balanced' | 'performance'
  readonly skipDeadRt: boolean
  readonly minimalBvh: boolean
  readonly amdFastFp: boolean
  readonly streamLargePct: number
  readonly copyCapPct: number
  readonly prefersHlxFsr4: boolean
  readonly limited: boolean
  readonly hasNativeMesh: boolean
  readonly hasNativeRt: boolean
  readonly effectiveVramGb: number
}

export function supportsDlss(hw?: Hardware): boolean {
  return !!hw && (hw.vendorId == null || hw.vendorId === 0x10de) && /\bRTX\b/i.test(hw.gpu ?? '')
}

export function supportsNativeFsr4(hw?: Hardware): boolean {
  return !!hw && (hw.vendorId == null || hw.vendorId === 0x1002) && /\bRX\s*90\d0\b/i.test(hw.gpu ?? '')
}

export function supportsNativeMesh(hw?: Hardware): boolean {
  if (!hw) return false
  if (typeof hw.meshShaders === 'boolean') return hw.meshShaders
  const name = hw.gpu ?? ''
  if (supportsDlss(hw)) return true
  if (/\bGTX\s*16\d0\b/i.test(name)) return true
  if ((hw.vendorId == null || hw.vendorId === 0x1002) && /\bRX\s*(?:6\d{3}|7\d{3}|90\d0)\b/i.test(name)) return true
  if ((hw.vendorId == null || hw.vendorId === 0x8086) && /\bArc\s*[AB]\d{3}/i.test(name)) return true
  return false
}

export function supportsNativeRt(hw?: Hardware): boolean {
  if (!hw) return false
  if (typeof hw.rayTracing === 'boolean') return hw.rayTracing
  const name = hw.gpu ?? ''
  if (supportsDlss(hw)) return true
  if ((hw.vendorId == null || hw.vendorId === 0x1002) && /\bRX\s*(?:6\d{3}|7\d{3}|90\d0)\b/i.test(name)) return true
  if ((hw.vendorId == null || hw.vendorId === 0x8086) && /\bArc\s*[AB]\d{3}/i.test(name)) return true
  return false
}

export function effectiveVramGb(hw?: Hardware): number {
  if (!hw) return 0
  const dedicated = (hw.vramBytes ?? 0) / 2 ** 30
  const budget = (hw.vramBudgetBytes ?? 0) / 2 ** 30
  const ram = (hw.ramBytes ?? 0) / 2 ** 30
  // APUs / UMA handhelds often report 512 MiB–2 GiB dedicated even with 16–32 GiB shared memory.
  if (hw.uma && dedicated < 3.5 && Number.isFinite(ram) && ram >= 14) {
    if (Number.isFinite(budget) && budget >= 3.5) return Math.min(budget, 8)
    return Math.min(ram * 0.4, 6)
  }
  return Number.isFinite(dedicated) ? dedicated : 0
}

// Smart hardware-aware starting point using real D3D12 mesh/RT/UMA capabilities,
// DXGI VRAM budget, system RAM, CPU threads, and validated LowSpec profiles.
export function recommend(hw?: Hardware): Recommendation | null {
  if (!hw?.gpu || !Number.isInteger(hw.logicalCores) || hw.logicalCores < 1) return null
  if (/basic render|microsoft basic|virtual|remote display/i.test(hw.gpu)) return null

  const vram = effectiveVramGb(hw)
  const ram = (hw.ramBytes ?? 0) / 2 ** 30
  if (!Number.isFinite(vram) || vram < 3.5 || !Number.isFinite(ram) || ram < 7) return null

  const isAmd = hw.vendorId === 0x1002 || (hw.vendorId == null && /\b(?:AMD|Radeon)\b/i.test(hw.gpu))
  const rtx = supportsDlss(hw)
  const hasNativeMesh = supportsNativeMesh(hw)
  const hasNativeRt = supportsNativeRt(hw)
  const nativeFsr4 = supportsNativeFsr4(hw)
  const physCores = hw.physicalCores ?? Math.ceil(hw.logicalCores / 2)
  const limited = hw.logicalCores < 8 || physCores < 4 || ram < 14

  const fastHighEnd =
    (rtx && /\bRTX\s*(?:30[789]0|40[6789]0|50[6789]0)\b/i.test(hw.gpu)) ||
    (isAmd && /\bRX\s*(?:6[789]00|7[789]00|90[67]0)\b/i.test(hw.gpu))
  const fast8Gb =
    fastHighEnd ||
    (rtx && /\bRTX\s*(?:20[78]0|3060\s*Ti)\b/i.test(hw.gpu)) ||
    (isAmd && /\bRX\s*(?:5700|66\d0|76\d0)\b/i.test(hw.gpu)) ||
    /\bGTX\s*1080\b/i.test(hw.gpu)

  const upscaler: 'dlss' | 'fsr' = rtx ? 'dlss' : 'fsr'
  const skipDeadRt = !hasNativeRt
  const minimalBvh = !hasNativeRt
  const amdFastFp = isAmd

  // Tier 1: 4 GB cards or tight UMA APUs
  if (vram < 5 || (hw.uma && vram < 6)) {
    return {
      preset: 'ultrasafe',
      upscaler,
      upscalerMode: 'balanced',
      sharpening: '0.4',
      resolution: '1280x720',
      textureDetail: '2 levels down',
      drawScale: '60%',
      crowdDensity: '50%',
      trafficDensity: '50%',
      budget: 2500,
      shadowMesh: hasNativeMesh ? 'extended' : 'far',
      ambientProfile: hasNativeRt ? 'stock' : 'performance',
      skipDeadRt,
      minimalBvh,
      amdFastFp,
      streamLargePct: 52,
      copyCapPct: 40,
      prefersHlxFsr4: false,
      limited,
      hasNativeMesh,
      hasNativeRt,
      effectiveVramGb: vram,
    }
  }

  // Tier 2: CPU or RAM constrained systems (>= 5 GB VRAM)
  if (limited) {
    return {
      preset: 'performance',
      upscaler,
      upscalerMode: 'balanced',
      sharpening: '0.4',
      resolution: '1664x936',
      textureDetail: vram < 7.5 ? '1 level down' : 'default',
      drawScale: '70%',
      crowdDensity: '50%',
      trafficDensity: '50%',
      budget: vram < 7.5 ? 3000 : null,
      shadowMesh: hasNativeMesh ? 'off' : 'far',
      ambientProfile: hasNativeRt ? 'stock' : 'performance',
      skipDeadRt,
      minimalBvh,
      amdFastFp,
      streamLargePct: vram < 7.5 ? 58 : 70,
      copyCapPct: vram < 7.5 ? 40 : 50,
      prefersHlxFsr4: false,
      limited: true,
      hasNativeMesh,
      hasNativeRt,
      effectiveVramGb: vram,
    }
  }

  // Tier 3: 11+ GB high-end native-mesh/fast cards (12+ threads, 16+ GB RAM)
  if (vram >= 10.5 && fastHighEnd && hw.logicalCores >= 12) {
    return {
      preset: 'quality',
      upscaler,
      upscalerMode: 'quality',
      sharpening: '0.3',
      resolution: '1920x1080',
      textureDetail: 'default',
      drawScale: '90%',
      crowdDensity: '75%',
      trafficDensity: '75%',
      budget: null,
      shadowMesh: hasNativeMesh ? 'off' : 'extended',
      ambientProfile: hasNativeRt ? 'stock' : 'balanced',
      skipDeadRt,
      minimalBvh,
      amdFastFp,
      streamLargePct: 85,
      copyCapPct: 65,
      prefersHlxFsr4: upscaler === 'fsr' && !nativeFsr4,
      limited: false,
      hasNativeMesh,
      hasNativeRt,
      effectiveVramGb: vram,
    }
  }

  // Tier 4: 8–12 GB mid-range GPUs (e.g. RX 5700 XT, RX 6600/7600, GTX 1070/1080/1080 Ti, RTX 3060)
  if (vram >= 7.5) {
    const res1080 = fast8Gb || vram >= 10.5
    return {
      preset: 'balanced',
      upscaler,
      upscalerMode: 'quality',
      sharpening: '0.4',
      resolution: res1080 ? '1920x1080' : '1664x936',
      textureDetail: 'default',
      drawScale: hasNativeMesh ? '85%' : '80%',
      crowdDensity: hasNativeMesh ? '75%' : '70%',
      trafficDensity: hasNativeMesh ? '75%' : '70%',
      budget: null,
      shadowMesh: hasNativeMesh ? 'off' : 'extended',
      ambientProfile: hasNativeRt ? 'stock' : 'balanced',
      skipDeadRt,
      minimalBvh,
      amdFastFp,
      streamLargePct: hasNativeMesh ? 85 : 75,
      copyCapPct: hasNativeMesh ? 65 : 55,
      prefersHlxFsr4: upscaler === 'fsr' && !nativeFsr4,
      limited: false,
      hasNativeMesh,
      hasNativeRt,
      effectiveVramGb: vram,
    }
  }

  // Tier 5: 6 GB LowSpec cards (RX 5600 XT 6 GB, GTX 1660 / 1060 6 GB, RTX 2060 6 GB)
  // Validated on RX 5600 XT 6 GB: 1664x936, FSR/DLSS Quality, HLX FSR 4 Full (when verified),
  // Extended shadows (keep=3, 0+1+2), -1 textures, 75%/65%/65%, --stream-budget 3000.
  return {
    preset: 'balanced',
    upscaler,
    upscalerMode: 'quality',
    sharpening: '0.5',
    resolution: '1664x936',
    textureDetail: '1 level down',
    drawScale: '75%',
    crowdDensity: '65%',
    trafficDensity: '65%',
    budget: 3000,
    shadowMesh: hasNativeMesh ? 'off' : 'extended',
    ambientProfile: hasNativeRt ? 'stock' : 'balanced',
    skipDeadRt,
    minimalBvh,
    amdFastFp,
    streamLargePct: 62,
    copyCapPct: 45,
    prefersHlxFsr4: upscaler === 'fsr' && !nativeFsr4,
    limited: false,
    hasNativeMesh,
    hasNativeRt,
    effectiveVramGb: vram,
  }
}
