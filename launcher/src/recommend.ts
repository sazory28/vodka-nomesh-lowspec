import type { Hardware } from './types'

export type ShadowMeshMode = 'off' | 'extended' | 'far'

export interface Recommendation {
  readonly preset: 'ultrasafe' | 'performance' | 'balanced' | 'quality'
  readonly upscaler: 'dlss' | 'fsr'
  readonly upscalerMode: 'performance' | 'balanced' | 'quality'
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
  /** Raster speed relative to an RX 5600 XT (1.0): what resolution and detail follow. */
  readonly gpuScore: number
  /** False when the card is not in the table and its speed was guessed. */
  readonly gpuKnown: boolean
  readonly cpu: CpuClass
  /** Less video memory than any profile was tried with (under 3.5 GB). */
  readonly belowMinimum: boolean
}

export type CpuClass = 'weak' | 'older' | 'normal'

export function supportsDlss(hw?: Hardware): boolean {
  return !!hw && (hw.vendorId == null || hw.vendorId === 0x10de) && /\bRTX\b/i.test(hw.gpu ?? '')
}

export function supportsNativeFsr4(hw?: Hardware): boolean {
  return !!hw && (hw.vendorId == null || hw.vendorId === 0x1002) && /\bRX\s*90\d0\b/i.test(hw.gpu ?? '')
}

export function isRdna1(hw?: Hardware): boolean {
  if (!hw || hw.vendorId !== 0x1002 || hw.meshShaders === true) return false
  return /\bRX\s*(?:5300|5500|5600|5700)M?\b/i.test(hw.gpu ?? '')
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

// Raster speed relative to an RX 5600 XT = 1.0, the card the 6 GB profile was
// validated on. Rounded estimates from public relative-performance charts, not
// measurements of this game: only the tier they fall in matters.
const GPU_SCORES: Record<string, number> = {
  // NVIDIA
  'GTX 950': 0.3, 'GTX 960': 0.38, 'GTX 970': 0.58, 'GTX 980': 0.67, 'GTX 980 TI': 0.85,
  'GTX 1050': 0.3, 'GTX 1050 TI': 0.37, 'GTX 1060': 0.63, 'GTX 1070': 0.83, 'GTX 1070 TI': 0.94,
  'GTX 1080': 1.0, 'GTX 1080 TI': 1.28,
  'GTX 1630': 0.3, 'GTX 1650': 0.48, 'GTX 1650 TI': 0.52, 'GTX 1650 SUPER': 0.65,
  'GTX 1660': 0.72, 'GTX 1660 SUPER': 0.81, 'GTX 1660 TI': 0.83,
  'RTX 2050': 0.45, 'RTX 2060': 0.97, 'RTX 2060 SUPER': 1.12, 'RTX 2070': 1.14, 'RTX 2070 SUPER': 1.28,
  'RTX 2080': 1.36, 'RTX 2080 SUPER': 1.45, 'RTX 2080 TI': 1.68,
  'RTX 3050': 0.7, 'RTX 3050 TI': 0.72, 'RTX 3060': 1.05, 'RTX 3060 TI': 1.4, 'RTX 3070': 1.6, 'RTX 3070 TI': 1.7,
  'RTX 3080': 2.1, 'RTX 3080 TI': 2.35, 'RTX 3090': 2.4, 'RTX 3090 TI': 2.65,
  'RTX 4050': 0.95, 'RTX 4060': 1.25, 'RTX 4060 TI': 1.55, 'RTX 4070': 2.0, 'RTX 4070 SUPER': 2.35,
  'RTX 4070 TI': 2.5, 'RTX 4070 TI SUPER': 2.7, 'RTX 4080': 3.2, 'RTX 4080 SUPER': 3.25, 'RTX 4090': 4.0,
  'RTX 5050': 1.1, 'RTX 5060': 1.5, 'RTX 5060 TI': 1.75, 'RTX 5070': 2.4, 'RTX 5070 TI': 3.0,
  'RTX 5080': 3.4, 'RTX 5090': 5.0,
  // AMD
  'RX 460': 0.27, 'RX 470': 0.52, 'RX 480': 0.58, 'RX 550': 0.16, 'RX 560': 0.29, 'RX 570': 0.52,
  'RX 580': 0.6, 'RX 590': 0.66, 'RX VEGA 56': 0.9, 'RX VEGA 64': 1.0,
  'RX 5300': 0.5, 'RX 5500': 0.62, 'RX 5500 XT': 0.66, 'RX 5600': 0.9, 'RX 5600 XT': 1.0,
  'RX 5700': 1.12, 'RX 5700 XT': 1.25,
  'RX 6300': 0.25, 'RX 6400': 0.42, 'RX 6500 XT': 0.5, 'RX 6600': 1.05, 'RX 6600 XT': 1.25, 'RX 6650 XT': 1.28,
  'RX 6700': 1.45, 'RX 6700 XT': 1.6, 'RX 6750 XT': 1.7, 'RX 6750 GRE': 1.5, 'RX 6800': 2.0, 'RX 6800 XT': 2.4,
  'RX 6900 XT': 2.6, 'RX 6950 XT': 2.8,
  'RX 7600': 1.35, 'RX 7600 XT': 1.42, 'RX 7650 GRE': 1.4, 'RX 7700': 1.75, 'RX 7700 XT': 2.0, 'RX 7800 XT': 2.35,
  'RX 7900 GRE': 2.55, 'RX 7900 XT': 3.1, 'RX 7900 XTX': 3.6,
  'RX 9060': 1.5, 'RX 9060 XT': 1.75, 'RX 9070 GRE': 2.5, 'RX 9070': 2.9, 'RX 9070 XT': 3.2,
  // Intel
  'ARC A310': 0.35, 'ARC A380': 0.45, 'ARC A580': 0.95, 'ARC A750': 1.1, 'ARC A770': 1.2,
  'ARC B570': 1.2, 'ARC B580': 1.4,
}

// Graphics built into a processor share system memory, so the memory they can
// use says nothing about their speed.
const IGPU_SCORES: readonly (readonly [RegExp, number])[] = [
  [/\b8060S\b/i, 0.95], [/\b8050S\b/i, 0.8], [/\b8040S\b/i, 0.5],
  [/\b890M\b/i, 0.42], [/\b880M\b/i, 0.38], [/\b780M\b/i, 0.36], [/\bZ[12]\b/i, 0.34],
  [/\bArc\b.*\b1[34]0[VT]\b/i, 0.38], [/\b860M\b/i, 0.3], [/\b760M\b/i, 0.3], [/\b680M\b/i, 0.3],
  [/\bArc\b/i, 0.3], [/\b840M\b/i, 0.2], [/\b740M\b/i, 0.2], [/\b660M\b/i, 0.2],
]

export function gpuPerformance(hw?: Hardware): { readonly score: number, readonly known: boolean } {
  if (!hw?.gpu) return { score: 0, known: false }
  const name = hw.gpu.replace(/\((?:R|TM|C)\)/gi, ' ').replace(/\s+/g, ' ')
  const model = name.match(
    /\b(GTX|RTX|RX|ARC)\s*(VEGA\s*(?:56|64)|[AB]?\d{3,4})(M|S)?(?:\s*(TI\s*SUPER|TI|SUPER|XTX|XT|GRE)\b)?/i,
  )
  if (model) {
    const [, family, number, letter, suffix] = model
    const base = `${family} ${number}`.toUpperCase().replace(/\s+/g, ' ')
    const full = suffix ? `${base} ${suffix.toUpperCase().replace(/\s+/g, ' ')}` : base
    // An unlisted variant (a "RX 6500 M") counts as its plain model, or its XT.
    const score = GPU_SCORES[full] ?? GPU_SCORES[base] ?? GPU_SCORES[`${base} XT`]
    if (score !== undefined) {
      const mobile = !!letter || /\b(?:Laptop|Mobile|Max-Q)\b/i.test(name)
      return { score: mobile ? score * 0.8 : score, known: true }
    }
  }
  if (hw.uma) {
    const igpu = IGPU_SCORES.find(([pattern]) => pattern.test(name))
    return igpu ? { score: igpu[1], known: true } : { score: 0.2, known: false }
  }
  // A card not in the table (new, or a workstation one): a cautious guess.
  const vram = effectiveVramGb(hw)
  const modern = supportsNativeMesh(hw)
  const score = vram >= 15 ? (modern ? 1.9 : 1) : vram >= 10.5 ? (modern ? 1.4 : 0.9)
    : vram >= 7.5 ? (modern ? 1.1 : 0.7) : vram >= 5 ? (modern ? 0.8 : 0.6) : 0.4
  return { score, known: false }
}

/**
 * What the processor carries. Its name only marks old designs, which do less
 * per core than their core count says; without a name the counts decide.
 */
export function cpuClass(hw: Hardware): CpuClass {
  const cores = hw.physicalCores ?? Math.ceil(hw.logicalCores / 2)
  const name = (hw.cpu ?? '').replace(/\((?:R|TM|C)\)/gi, ' ').replace(/\s+/g, ' ')
  const intel = name.match(/\bi[3579][- ](\d{3,5})/i)?.[1]
  const generation = intel === undefined ? undefined
    : intel.length === 3 ? 1 : Number(intel.length === 4 && !/^1[0-4]/.test(intel) ? intel[0] : intel.slice(0, 2))
  const ryzen = name.match(/\bRyzen\s+(?:Threadripper\s+|[3579]\s+)(?:PRO\s+)?(\d)\d{3}/i)?.[1]
  const old = /\bFX[- ]*\d{4}\b/i.test(name) || (generation !== undefined && generation <= 7)
    || (ryzen !== undefined && Number(ryzen) <= 2)
  if (cores < 4 || (hw.logicalCores < 8 && cores < 6) || (old && cores < 6)) return 'weak'
  return old || cores < 6 || hw.logicalCores < 8 ? 'older' : 'normal'
}

const PERCENT = (value: number): string => `${value}%`

/**
 * A starting point for this PC, each part decided by what limits it:
 * the card's speed sets resolution, upscaling, shadows and distance; its memory
 * sets textures and budgets; processor and RAM set crowds, traffic and a cap
 * on distance, and never lower the resolution, which would not help them.
 */
export function recommend(hw?: Hardware): Recommendation | null {
  if (!hw?.gpu || !Number.isInteger(hw.logicalCores) || hw.logicalCores < 1) return null
  if (/basic render|microsoft basic|virtual|remote display/i.test(hw.gpu)) return null

  const vram = effectiveVramGb(hw)
  const ram = (hw.ramBytes ?? 0) / 2 ** 30
  // 2.7: what a 3 GB card reports. Under it nothing would fit.
  if (!Number.isFinite(vram) || vram < 2.7 || !Number.isFinite(ram) || ram < 7) return null

  const isAmd = hw.vendorId === 0x1002 || (hw.vendorId == null && /\b(?:AMD|Radeon)\b/i.test(hw.gpu))
  const hasNativeMesh = supportsNativeMesh(hw)
  const hasNativeRt = supportsNativeRt(hw)
  const upscaler: 'dlss' | 'fsr' = supportsDlss(hw) ? 'dlss' : 'fsr'
  const { score, known } = gpuPerformance(hw)
  const cpu = cpuClass(hw)
  const limited = cpu === 'weak' || ram < 14

  // 1080p starts later where mesh shaders are emulated: that costs GPU time.
  // Speed, held back where the memory cannot carry the picture that goes with it.
  const speed = score < 0.5 ? 0 : score < 0.85 ? 1 : score < (hasNativeMesh ? 1.2 : 1.3) ? 2 : score < 1.9 ? 3 : 4
  const room = vram < 5 ? 0 : vram < 7.5 ? 2 : vram < 9 ? 3 : 4
  const tier = Math.min(speed, room)

  // RX 5600 XT, 1664x936: tier 2 is the validated 6 GB profile.
  const drawByGpu = [60, 70, 80, hasNativeMesh ? 90 : 80, 90][tier]
  const crowdByGpu = [50, 50, 65, hasNativeMesh ? 75 : 65, 75][tier]
  const drawByCpu = limited ? 70 : cpu === 'older' ? 80 : 100
  const crowdByCpu = limited ? 50 : cpu === 'older' ? 65 : 100
  const draw = PERCENT(Math.min(drawByGpu, drawByCpu))
  const crowd = PERCENT(Math.min(crowdByGpu, crowdByCpu))

  const shared = hw.uma === true
  const memory: Pick<Recommendation, 'textureDetail' | 'budget' | 'streamLargePct' | 'copyCapPct'> =
    vram < 5 || (shared && vram < 6)
      ? { textureDetail: '2 levels down', budget: vram < 3.5 ? 2000 : 2500, streamLargePct: 52, copyCapPct: 40 }
      : vram < 7.5 || shared
        ? { textureDetail: '1 level down', budget: 3000, streamLargePct: limited ? 58 : 62, copyCapPct: limited ? 40 : 45 }
        : {
            textureDetail: 'default',
            budget: null,
            streamLargePct: limited ? 70 : hasNativeMesh ? 85 : 75,
            copyCapPct: limited ? 50 : hasNativeMesh ? 65 : 55,
          }

  // GTX 10 and older have no native 16-bit shader math, which HLX FSR 4 is
  // built on, and on slow cards it costs more than it gives.
  const hlxCapable = !/\bGTX\s*(?:9|10)\d{2}\b/i.test(hw.gpu)

  return {
    preset: (['ultrasafe', 'performance', 'balanced', 'balanced', 'quality'] as const)[tier],
    upscaler,
    upscalerMode: tier < 2 ? 'balanced' : 'quality',
    sharpening: tier === 4 ? '0.3' : tier === 2 && vram < 7.5 ? '0.5' : '0.4',
    resolution: tier === 0 ? '1280x720' : tier < 3 ? '1664x936' : '1920x1080',
    ...memory,
    drawScale: draw,
    crowdDensity: crowd,
    trafficDensity: crowd,
    shadowMesh: tier < 2
      ? (hasNativeMesh ? 'extended' : 'far')
      : hasNativeMesh ? 'off' : limited ? 'far' : 'extended',
    ambientProfile: hasNativeRt ? 'stock' : tier < 2 || limited ? 'performance' : 'balanced',
    skipDeadRt: !hasNativeRt,
    minimalBvh: !hasNativeRt,
    amdFastFp: isAmd,
    prefersHlxFsr4: upscaler === 'fsr' && !supportsNativeFsr4(hw) && tier >= 2 && hlxCapable,
    limited,
    hasNativeMesh,
    hasNativeRt,
    effectiveVramGb: vram,
    gpuScore: score,
    gpuKnown: known,
    cpu,
    belowMinimum: vram < 3.5,
  }
}

const DENSITY_STEPS = [40, 50, 65, 75]
const SHADOW_STEPS = ['far', 'extended', 'off'] as const

/**
 * One step from the recommendation towards speed or towards the picture. What
 * the card's memory decided (textures, budgets) stays: going past it stutters.
 */
export function tune(plan: Recommendation, towards: 'performance' | 'quality'): Recommendation {
  const by = towards === 'quality' ? 1 : -1
  const step = <T>(steps: readonly T[], now: T): T =>
    steps[Math.max(0, Math.min(steps.length - 1, steps.indexOf(now) + by))]
  const crowd = PERCENT(step(DENSITY_STEPS, parseInt(plan.crowdDensity)))
  const vram = plan.effectiveVramGb
  return {
    ...plan,
    upscalerMode: by > 0 ? 'quality' : plan.upscalerMode === 'quality' ? 'balanced' : 'performance',
    drawScale: PERCENT(Math.max(50, Math.min(100, parseInt(plan.drawScale) + by * 10))),
    crowdDensity: crowd,
    trafficDensity: crowd,
    shadowMesh: step(SHADOW_STEPS, plan.shadowMesh),
    ambientProfile: by < 0 && plan.ambientProfile === 'balanced' ? 'performance' : plan.ambientProfile,
    resolution: by < 0 ? plan.resolution
      : plan.resolution === '1280x720' && vram >= 3.5 ? '1664x936'
      : plan.resolution === '1664x936' && vram >= 7.5 ? '1920x1080' : plan.resolution,
  }
}

export type MemoryFit = 'light' | 'fits' | 'tight' | 'over'

/**
 * How heavy the chosen settings are on the card's memory, against what the
 * recommendation fits to it. Not gigabytes: the game streams until it has
 * filled what the card gives it (about 5 of 6 GB on the RX 5600 XT, with one
 * or two texture levels less alike), so a figure per option would mislead.
 */
export function memoryFit(plan: Recommendation, chosen: {
  resolution: string, textureDetail: string, seriesX: boolean, frameGeneration: boolean,
}): MemoryFit {
  const pixels = (size: string): number => size.split('x').map(Number).reduce((a, b) => a * b, 1)
  const levels = (detail: string): number => parseInt(detail) || 0
  const ratio = pixels(chosen.resolution) / pixels(plan.resolution)
  const vram = plan.effectiveVramGb
  const load = (ratio > 2 ? 2 : ratio > 1.2 ? 1 : ratio < 0.8 ? -1 : 0)
    + Math.max(-1, levels(plan.textureDetail) - levels(chosen.textureDetail))
    + (chosen.seriesX ? 1 : 0) + (chosen.frameGeneration ? 1 : 0)
  if (load <= 0) return load < 0 ? 'light' : 'fits'
  const spare = vram >= 15 ? 2 : vram >= 10.5 ? 1 : 0
  return load <= spare ? 'fits' : load === spare + 1 ? 'tight' : 'over'
}
