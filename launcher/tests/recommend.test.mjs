import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { runInNewContext } from 'node:vm'
import ts from 'typescript'
import {
  effectiveVramGb,
  recommend,
  supportsDlss,
  supportsNativeFsr4,
  supportsNativeMesh,
  supportsNativeRt,
} from '../src/recommend.ts'

const card = (gpu, gb, threads = 12, ram = 16, vendorId = 0x1002, extra = {}) =>
  ({ gpu, vendorId, vramBytes: gb * 2 ** 30, logicalCores: threads, ramBytes: ram * 2 ** 30, ...extra })

test('RX 5600 XT 6 GB gets the validated LowSpec v1.4.0 profile (Extended shadows + HLX FSR 4 + 3000 MB)', () => {
  const hw = Object.freeze(card('AMD Radeon RX 5600 XT', 6, 12, 15.8, 0x1002, {
    meshShaders: false, rayTracing: false, uma: false, physicalCores: 6,
  }))
  const plan = recommend(hw)
  assert.equal(plan.preset, 'balanced')
  assert.equal(plan.upscaler, 'fsr')
  assert.equal(plan.upscalerMode, 'quality')
  assert.equal(plan.resolution, '1664x936')
  assert.equal(plan.textureDetail, '1 level down')
  assert.equal(plan.drawScale, '80%')
  assert.equal(plan.crowdDensity, '65%')
  assert.equal(plan.trafficDensity, '65%')
  assert.equal(plan.budget, 3000)
  assert.equal(plan.shadowMesh, 'extended')
  assert.equal(plan.ambientProfile, 'balanced')
  assert.equal(plan.skipDeadRt, true)
  assert.equal(plan.minimalBvh, true)
  assert.equal(plan.amdFastFp, true)
  assert.equal(plan.prefersHlxFsr4, true)
  assert.equal(plan.limited, false)
})

test('Pascal cannot be assigned DLSS, even with 11 GiB, and uses Extended NoMesh shadows', () => {
  for (const [gpu, gb] of [['GTX 1060', 6], ['GTX 1070', 8], ['GTX 1080 Ti', 11]]) {
    const hw = card(gpu, gb, 12, 16, 0x10de, { meshShaders: false, rayTracing: false })
    assert.equal(supportsDlss(hw), false)
    assert.equal(supportsNativeMesh(hw), false)
    const plan = recommend(hw)
    assert.equal(plan.upscaler, 'fsr')
    assert.equal(plan.preset, 'balanced')
    assert.equal(plan.shadowMesh, 'extended')
    assert.equal(plan.amdFastFp, false)
  }
})

test('RTX, RDNA2/3/4, 4 GB, UMA APUs, and CPU/RAM limits each pick tailored settings', () => {
  assert.equal(recommend(card('RX 7900 XT', 20, 6)).preset, 'performance')
  assert.equal(recommend(card('RX 7900 XT', 20, 16, 8)).preset, 'performance')
  assert.equal(recommend(card('RX 580', 4)).preset, 'ultrasafe')
  assert.equal(recommend(card('RX 580', 4)).budget, 2500)
  assert.equal(recommend(card('RX 580', 4)).shadowMesh, 'far')
  assert.equal(recommend(card('RX 580', 4)).prefersHlxFsr4, false)
  assert.equal(recommend(card('RX 5600 XT', 6, 4)).budget, 3000)

  const rx7900 = recommend(card('RX 7900 XT', 20, 16, 32, 0x1002, { meshShaders: true, rayTracing: true }))
  assert.equal(rx7900.preset, 'quality')
  assert.equal(rx7900.shadowMesh, 'off')
  assert.equal(rx7900.skipDeadRt, false)
  assert.equal(rx7900.prefersHlxFsr4, true)

  const rx9070 = recommend(card('AMD Radeon RX 9070 XT', 16, 16, 32, 0x1002, { meshShaders: true, rayTracing: true }))
  assert.equal(supportsNativeFsr4(card('AMD Radeon RX 9070 XT', 16)), true)
  assert.equal(rx9070.preset, 'quality')
  assert.equal(rx9070.prefersHlxFsr4, false)

  const rtx3060 = recommend(card('RTX 3060', 12, 12, 16, 0x10de, { meshShaders: true, rayTracing: true }))
  assert.equal(rtx3060.preset, 'balanced')
  assert.equal(rtx3060.upscaler, 'dlss')
  assert.equal(rtx3060.shadowMesh, 'off')
  assert.equal(rtx3060.resolution, '1920x1080')

  const rtx4070 = recommend(card('RTX 4070', 12, 12, 16, 0x10de, { meshShaders: true, rayTracing: true }))
  assert.equal(rtx4070.preset, 'quality')
  assert.equal(rtx4070.upscaler, 'dlss')

  const rtx2060 = recommend(card('RTX 2060', 6, 12, 16, 0x10de, { meshShaders: true, rayTracing: true }))
  assert.equal(rtx2060.upscaler, 'dlss')
  assert.equal(rtx2060.budget, 3000)
  assert.equal(rtx2060.shadowMesh, 'off')
  assert.equal(supportsNativeRt(card('RTX 2060', 6, 12, 16, 0x10de)), true)

  // UMA APU (e.g. Ryzen 780M handheld with 512 MiB dedicated + 16 GiB RAM)
  const apu = card('AMD Radeon 780M Graphics', 0.5, 16, 16, 0x1002, {
    uma: true, vramBudgetBytes: 5.5 * 2 ** 30, meshShaders: true, rayTracing: true,
  })
  assert.ok(effectiveVramGb(apu) >= 5)
  const apuPlan = recommend(apu)
  assert.equal(apuPlan.preset, 'ultrasafe')
  assert.equal(apuPlan.budget, 2500)
})

test('unknown resources or unsupported machines get no automatic selection', () => {
  for (const hw of [undefined, {}, card('Intel UHD', 0.5), card('RX', 6, 0), card('RX', 6, 12, 0),
    card('Microsoft Basic Render Driver', 8), card('RX', NaN)]) {
    assert.equal(recommend(hw), null)
  }
})

const main = readFileSync(new URL('../src/main.ts', import.meta.url), 'utf8')
const section = main.slice(main.indexOf('type LowSpecPresetId'), main.indexOf('function renderQuickGraphicsInner'))
const js = ts.transpileModule(section, { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText

function ui(hw) {
  const config = {
    launch: {
      skipIntro: true,
      resolution: '1280x720',
      lowspecShadowMesh: 'far',
      lowspecFsrVariant: 'standard',
      lowspecFramePacing: true,
    },
  }
  const values = { frame_generation: '2x', custom: 'stay' }
  const defaultLaunch = {
    console: 'series-s',
    resolution: '1664x936',
    skipIntro: true,
    streamBudget: null,
    cardBudget: null,
    keptMipsMb: null,
    asyncCompute: true,
    lazyPipelines: true,
    perfOverlay: true,
    useMfgUnlocker: false,
    lowspecSkipDeadRt: true,
    lowspecDedupArgsBarrier: true,
    lowspecAmdFastFp: true,
    lowspecDirectVram: true,
    lowspecMeshOpt: true,
    lowspecAliasTiled: true,
    lowspecMinimalBvh: true,
    lowspecShadowMesh: 'extended',
    lowspecAmbientProfile: 'balanced',
    lowspecMeshSlots: 16,
    lowspecStreamLargePct: 62,
    lowspecCopyCapPct: 45,
    lowspecFsrVariant: 'standard',
    lowspecFramePacing: false,
  }
  const state = {
    config,
    values,
    boot: { defaultLaunch },
    definitions: new Map([['custom', { key: 'custom', launchOnly: false }]]),
    hardware: hw,
    recommend,
    supportsDlss,
    ready: true,
    hardwarePending: false,
    packages: ['fsr', 'helixsr'].map(id => ({ id, status: 'Verified' })),
    pendingSettingWrites: {},
    isBusyProcess: () => false,
    runtimeBusy: false,
    updateInstalling: false,
    isAmdGpu: () => hw.vendorId === 0x1002,
    formatBytes: n => n / 2 ** 30 + ' GB',
    t: s => s,
    tx: s => s,
    esc: s => s,
    icons: {},
    formatChoiceLabel: s => s,
    settingValue: k => values[k] ?? 'default',
    refreshSettingsViewPreservingFocus() {},
    saveConfig: async () => {},
    flushSettingWrites: async () => {},
  }
  runInNewContext(js, state)
  return state
}

test('preview shows HLX FSR 4 Full + Extended shadows, and Reset is unified with PC Recommendation', async () => {
  const s = ui(card('AMD Radeon RX 5600 XT', 6, 12, 16, 0x1002, { meshShaders: false, rayTracing: false }))
  const html = s.renderLowSpecPresetBar()
  assert.match(html, /data-lowspec-preset="pc"/)
  assert.match(html, /1664x936.*HLX FSR 4 Full.*Extended shadows.*80%.*65%/)
  assert.equal(s.config.launch.resolution, '1280x720')
  assert.deepEqual(s.pendingSettingWrites, {})

  await s.applyLowSpecPreset('pc')
  assert.equal(s.values.custom, 'stay')
  assert.equal(s.config.launch.skipIntro, true)
  assert.equal(s.config.launch.streamBudget, 3000)
  assert.equal(s.config.launch.lowspecFsrVariant, 'hlx-full')
  assert.equal(s.config.launch.lowspecShadowMesh, 'extended')
  assert.equal(s.config.launch.lowspecFramePacing, false)
  assert.equal(s.config.launch.lazyPipelines, true)
  assert.equal(s.pendingSettingWrites.frame_generation, 'default')
  assert.equal(s.activeLowSpecPreset(s.pcPreset()), 'pc')

  // Mutate settings, then Reset recommended -> must restore the EXACT PC profile (HLX FSR 4 Full + Extended shadows!)
  s.values.draw_scale = '90%'
  s.config.launch.lowspecFsrVariant = 'standard'
  s.config.launch.lowspecShadowMesh = 'far'
  s.config.launch.lowspecFramePacing = true
  assert.equal(s.activeLowSpecPreset(s.pcPreset()), null)

  await s.resetAllToLowSpecRecommended()
  assert.equal(s.config.launch.lowspecFsrVariant, 'hlx-full')
  assert.equal(s.config.launch.lowspecShadowMesh, 'extended')
  assert.equal(s.config.launch.lowspecFramePacing, false)
  assert.equal(s.config.launch.streamBudget, 3000)
  assert.equal(s.values.upscaler, 'fsr')
  assert.equal(s.values.draw_scale, '80%')
  assert.equal(s.values.custom, undefined)
  assert.equal(s.activeLowSpecPreset(s.pcPreset()), 'pc')
})

test('fall back without verified HLX and never write recommendations while busy', async () => {
  const s = ui(card('RX 5600 XT', 6))
  s.packages = []
  assert.equal(s.pcPreset().launch.lowspecFsrVariant, 'standard')
  s.isBusyProcess = () => true
  await s.applyLowSpecPreset('pc')
  assert.deepEqual(s.pendingSettingWrites, {})
  const pascal = ui(card('GTX 1080', 8, 12, 16, 0x10de))
  await pascal.applyLowSpecPreset('quality')
  assert.notEqual(pascal.values.upscaler, 'dlss')
})

test('all hardware tiers request engine-supported copy budgets and AMD slot counts', async () => {
  for (const hw of [
    card('RX 580', 4),
    card('RX 5600 XT', 6, 4),
    card('RX 5600 XT', 6),
    card('RX 7900 XT', 20),
    card('RTX 4070', 12, 12, 16, 0x10de),
  ]) {
    const s = ui(hw)
    await s.applyLowSpecPreset('pc')
    assert.ok(s.config.launch.lowspecCopyCapPct >= 40 && s.config.launch.lowspecCopyCapPct <= 80)
    assert.equal(s.config.launch.lowspecMeshSlots, 16)
    assert.equal(s.config.launch.useMfgUnlocker, false)
  }
})

test('every hardware tier and LowSpec preset only writes choices valid in crates/larp-game/src/settings.rs', async () => {
  const settingsRs = readFileSync(new URL('../../crates/larp-game/src/settings.rs', import.meta.url), 'utf8')
  const extractConstChoices = name => {
    const m = settingsRs.match(new RegExp(`const ${name}: &\\[Choice\\] = &\\[([\\s\\S]*?)\\];`))
    assert.ok(m, `Expected ${name} in settings.rs`)
    return new Set([...m[1].matchAll(/c\("([^"]+)"/g)].map(x => x[1]))
  }
  const extractSettingChoices = key => {
    const idx = settingsRs.indexOf(`key: "${key}"`)
    assert.ok(idx >= 0, `Expected key "${key}" in settings.rs`)
    const block = settingsRs.slice(idx, idx + 2000)
    const m = block.match(/choices:\s*(?:&\[([\s\S]*?)\]|([A-Z_]+)),/)
    assert.ok(m, `Expected choices for "${key}" in settings.rs`)
    if (m[2]) return extractConstChoices(m[2])
    return new Set([...m[1].matchAll(/c\("([^"]+)"/g)].map(x => x[1]))
  }
  const validByKey = new Map([
    ['upscaler', extractSettingChoices('upscaler')],
    ['upscaler_mode', extractSettingChoices('upscaler_mode')],
    ['upscaler_sharpening', extractSettingChoices('upscaler_sharpening')],
    ['frame_generation', extractSettingChoices('frame_generation')],
    ['frame_generator', extractSettingChoices('frame_generator')],
    ['texture_detail', extractSettingChoices('texture_detail')],
    ['motion_blur', extractSettingChoices('motion_blur')],
    ['depth_of_field', extractSettingChoices('depth_of_field')],
    ['heat_haze', extractSettingChoices('heat_haze')],
    ['draw_scale', extractSettingChoices('draw_scale')],
    ['crowd_density', extractSettingChoices('crowd_density')],
    ['traffic_density', extractSettingChoices('traffic_density')],
  ])
  const validResolutions = extractSettingChoices('resolution')

  const cards = [
    card('RX 580', 4, 12, 16, 0x1002, { meshShaders: false, rayTracing: false }),
    card('AMD Radeon 780M Graphics', 0.5, 16, 16, 0x1002, { uma: true, vramBudgetBytes: 5.5 * 2 ** 30, meshShaders: true, rayTracing: true }),
    card('RX 5600 XT', 6, 4, 16, 0x1002, { meshShaders: false, rayTracing: false }),
    card('RX 5600 XT', 6, 12, 8, 0x1002, { meshShaders: false, rayTracing: false }),
    card('AMD Radeon RX 5600 XT', 6, 12, 16, 0x1002, { meshShaders: false, rayTracing: false }),
    card('RTX 2060', 6, 12, 16, 0x10de, { meshShaders: true, rayTracing: true }),
    card('RX 5700 XT', 8, 12, 16, 0x1002, { meshShaders: false, rayTracing: false }),
    card('GTX 1070', 8, 12, 16, 0x10de, { meshShaders: false, rayTracing: false }),
    card('RX 6600 XT', 8, 12, 16, 0x1002, { meshShaders: true, rayTracing: true }),
    card('RTX 3060', 12, 12, 16, 0x10de, { meshShaders: true, rayTracing: true }),
    card('RTX 4070', 12, 12, 16, 0x10de, { meshShaders: true, rayTracing: true }),
    card('RX 7900 XT', 20, 16, 32, 0x1002, { meshShaders: true, rayTracing: true }),
    card('AMD Radeon RX 9070 XT', 16, 16, 32, 0x1002, { meshShaders: true, rayTracing: true }),
  ]

  for (const hw of cards) {
    const s = ui(hw)
    for (const presetId of ['pc', 'balanced', 'performance', 'quality', 'ultrasafe']) {
      s.pendingSettingWrites = {}
      await s.applyLowSpecPreset(presetId)
      assert.ok(validResolutions.has(s.config.launch.resolution), `${hw.gpu}/${presetId}: invalid resolution ${s.config.launch.resolution}`)
      for (const [key, val] of Object.entries(s.pendingSettingWrites)) {
        if (val === 'default') continue
        const allowed = validByKey.get(key)
        assert.ok(allowed, `Unexpected setting key "${key}" in ${hw.gpu}/${presetId}`)
        assert.ok(allowed.has(val), `${hw.gpu}/${presetId}: invalid value "${val}" for ${key} (allowed: ${[...allowed].join(', ')})`)
      }
    }
  }
})
