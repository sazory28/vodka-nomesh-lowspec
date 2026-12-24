import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import { setImmediate as tick } from 'node:timers/promises'
import { Script } from 'node:vm'
import ts from 'typescript'

// Exercise the launcher handlers with deferred IPC and no native dialogs or file access.
const main = ts.createSourceFile('main.ts', readFileSync(new URL('../src/main.ts', import.meta.url), 'utf8'), ts.ScriptTarget.Latest)
const names = ['refreshSetup', 'refreshPcChecks', 'refreshSaveSources', 'renderSaves', 'setNotice', 'runAction', 'changePath', 'savePath']
const handlers = main.statements.filter(node => ts.isFunctionDeclaration(node) && names.includes(node.name?.text))
assert.equal(handlers.length, names.length)
const script = new Script(ts.transpileModule(handlers.map(node => node.getText(main)).join('\n'), {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
}).outputText, { filename: 'main.ts:save-picker' })

const automatic = { dataDir: 'source', label: 'Automatic', slots: 1, chosen: false }
const chosen = { ...automatic, label: 'Chosen folder', chosen: true }

function fixture() {
  const requests = []
  const state = {
    config: { paths: { dataDir: 'A' }, launch: {} }, tab: 'Setup', requests,
    setupLoading: false, setupBusy: null, setupResults: {}, saveSources: [automatic],
    savesExtra: null, saveSourcesRequest: 0, saveSourcesNotice: undefined, notice: undefined,
    updateInstalling: false, updateRevision: 0, cacheEdit: undefined, pathStates: { cacheDir: { state: 'ok' } },
    settingsRequest: 0, pathFields: [], icons: {},
    bindingsRevision: 0, bindingsState: { keys: {} }, bindingsSource: { path: 'A/bindings.ini' },
    bindingsLoading: false, capturingBind: null, bindingsReloads: 0,
    settingValue: () => '', recommendedPreset: () => null, t: key => 'translated ' + key, tx: key => key, esc: String, backendText: String,
    el() {}, renderNotice() {}, updateSetupBadge() {}, flushPendingWrites() {}, saveConfig() {},
    refreshSavesOffer() {},
    refreshSettings() {}, refreshReady() {}, renderPane() { state.html = state.renderSaves() },
    refreshBindings() { state.bindingsReloads++ },
    open: async () => state.pick,
    invoke(command, args) {
      const request = Promise.withResolvers()
      requests.push({ command, args, ...request })
      return request.promise
    },
  }
  script.runInNewContext(state)
  state.renderPane()
  return state
}

async function browse(s, path) {
  s.pick = path
  const done = s.runAction('saves-browse')
  await tick()
  const scan = s.requests.at(-1)
  assert.equal(scan.command, 'find_saves')
  assert.equal(scan.args.extra, path)
  assert.doesNotMatch(s.html, /data-action="saves-import"/)
  return { scan, done }
}

test('a pick during startup reports a miss despite automatic saves, then clears only its own warning', async () => {
  const s = fixture()
  const startup = s.refreshSetup()
  const [checks, old] = s.requests
  const bad = await browse(s, 'invalid')
  bad.scan.resolve([automatic])
  await bad.done
  assert.match(s.notice.text, /^translated No saves found in that folder/)
  assert.match(s.html, /Automatic/)
  const good = await browse(s, 'source')
  good.scan.resolve([chosen])
  await good.done
  assert.equal(s.notice, undefined)
  old.resolve([])
  checks.resolve([])
  await startup
  assert.match(s.html, /Chosen folder/)
  assert.equal(s.notice, undefined)

  const stale = await browse(s, 'older')
  const latest = await browse(s, 'newer')
  s.setNotice('unrelated', true)
  latest.scan.resolve([chosen])
  await latest.done
  stale.scan.reject('stale error')
  await stale.done
  assert.equal(s.notice.text, 'unrelated')
  assert.match(s.html, /Chosen folder/)
})

test('validation finishing on Setup replaces the destination immediately and rejects old buttons', async () => {
  const s = fixture()
  s.tab = 'Settings'
  const change = s.changePath('dataDir', 'B')
  s.tab = 'Setup'
  assert.match(s.html, /data-destination="A"/)
  const stale = s.refreshSaveSources()
  const [validation, oldScan] = s.requests
  const save = Promise.withResolvers()
  s.saveConfig = () => save.promise
  validation.resolve()
  await tick()
  assert.match(s.html, />B<\/bdi>/)
  assert.doesNotMatch(s.html, /data-action="saves-import"/)
  const fresh = s.requests.at(-1)
  assert.equal(fresh.command, 'find_saves')
  assert.equal(fresh.args.dataDir, 'B')
  fresh.resolve([automatic])
  await tick()
  oldScan.resolve([])
  await stale
  assert.match(s.html, /data-destination="B"/)
  await s.runAction('saves-import', { dataset: { source: 'source', destination: 'A' } })
  assert.equal(s.requests.length, 3)
  save.resolve()
  await change
})

test('a data folder change refreshes only bindings that follow the default location', async () => {
  for (const file of ['', 'custom.ini', 'missing.ini']) {
    const s = fixture()
    s.config.paths.bindings = file
    const pinned = file === 'custom.ini'
    if (pinned) s.bindingsSource.path = file
    const initial = s.bindingsState
    const change = s.changePath('dataDir', 'B')
    s.requests.at(-1).resolve()
    assert.ok(await change)
    assert.equal(s.bindingsState, pinned ? initial : undefined)
    assert.equal(s.bindingsReloads, pinned ? 0 : 1)
    s.requests.at(-1).resolve([automatic])
    await tick()
  }
})

test('import success and late errors belong only to the original source and destination', async () => {
  const s = fixture()
  const button = { dataset: { source: 'source', destination: 'A' } }
  const imported = s.runAction('saves-import', button)
  const first = s.requests.at(-1)
  assert.equal(first.command, 'import_saves')
  assert.equal(first.args.dataDir, 'A')
  first.resolve('imported into A')
  await imported
  assert.match(s.html, /imported into A/)
  const late = s.runAction('saves-import', button)
  const second = s.requests.at(-1)
  const change = s.changePath('dataDir', 'B')
  s.requests.at(-1).resolve()
  await change
  s.requests.at(-1).resolve([automatic])
  await tick()
  assert.doesNotMatch(s.html, /imported into A/)
  second.reject('late failure for A')
  await late
  assert.doesNotMatch(s.html, /late failure for A/)
  s.config.paths.dataDir = 'A'
  assert.match(s.renderSaves(), /late failure for A/)
  s.saveSources = [{ ...automatic, dataDir: 'different source' }]
  assert.doesNotMatch(s.renderSaves(), /late failure for A/)
})

test('Play offers earlier saves only while the folder in use has none', async () => {
  const offer = main.statements.filter(node => ts.isFunctionDeclaration(node)
    && ['refreshSavesOffer', 'renderSavesOffer'].includes(node.name?.text))
  assert.equal(offer.length, 2)
  const host = {}
  const state = {
    config: { paths: { dataDir: 'new/data' } }, pathStates: { dataDir: { state: 'ok' } }, currentSaves: null,
    saveSources: [{ dataDir: 'old/data', slots: 3, newest: 1 }], setupBusy: null, isBusyProcess: () => false, icons: {},
    t: key => key, tx: key => key, esc: String, getLanguage: () => 'en', el: () => host,
    replaceContent(target, html) { target.html = html }, count: 0,
    invoke: async (command, args) => {
      assert.equal(command, 'count_saves')
      assert.equal(args.dataDir, 'new/data')
      if (state.count === null) throw new Error('unreadable')
      return state.count
    },
  }
  new Script(ts.transpileModule(offer.map(node => node.getText(main)).join('\n'), {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
  }).outputText).runInNewContext(state)
  assert.equal(state.renderSavesOffer(), '')
  await state.refreshSavesOffer()
  assert.match(host.html, /data-action="saves-import"\s+data-source="old\/data" data-destination="new\/data"/)
  for (const count of [2, null]) {
    state.count = count
    await state.refreshSavesOffer()
    assert.equal(host.html, '')
  }
  state.count = 0
  state.saveSources = []
  await state.refreshSavesOffer()
  assert.match(host.html, /data-action="show-saves"/)
  assert.doesNotMatch(host.html, /saves-import/)
  state.saveSources = null
  await state.refreshSavesOffer()
  assert.equal(host.html, '')
})

test('one button installs what is needed and then prepares the shaders, once', async () => {
  const names = ['neededRuntimes', 'renderGetReady', 'updateGetReady', 'getReady']
  const code = main.statements.filter(node => ts.isFunctionDeclaration(node) && names.includes(node.name?.text))
  assert.equal(code.length, names.length)
  const calls = []
  const host = {}
  const pkg = (id, status) => ({ id, title: id, status })
  const state = {
    ready: true, runtimesChecked: true, hardwarePending: false, shadersReady: false, shadersOutdated: false, shadersFastNeeded: false, process: undefined, hardware: {},
    packages: [pkg('agility', 'Missing'), pkg('fsr', 'Verified'), pkg('helixsr', 'Missing')],
    gettingReady: false, runtimeBusy: false, updateInstalling: false, isBusyProcess: () => false, getReadyHtml: new WeakMap(),
    selectedRuntimes: () => ({ pending: state.packages.filter(p => p.id === 'agility' && p.status !== 'Verified') }),
    recommend: () => ({ prefersHlxFsr4: true }), activeLowSpecPreset: () => state.active,
    icons: {}, t: (key, ...args) => key + args.join(), tx: key => key, esc: String, el: () => host,
    replaceContent(target, html) { target.html = html },
    async installRuntimeIds(ids) {
      calls.push(['install', ...ids])
      if (!state.offline) for (const p of state.packages) if (ids.includes(p.id)) p.status = 'Verified'
    },
    async launchProcess(kind) { calls.push([kind]) },
  }
  new Script(ts.transpileModule(code.map(node => node.getText(main)).join('\n'), {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
  }).outputText).runInNewContext(state)
  const ids = () => state.neededRuntimes().map(p => p.id).join()
  assert.equal(ids(), 'agility')
  state.active = 'pc'
  assert.equal(ids(), 'agility,helixsr')

  state.offline = true
  await state.getReady()
  assert.deepEqual(calls.splice(0), [['install', 'agility', 'helixsr']])
  assert.match(host.html, /data-action="get-ready"/)
  state.offline = false
  await state.getReady()
  assert.deepEqual(calls.splice(0), [['install', 'agility', 'helixsr'], ['shaders']])
  assert.match(host.html, /You only need to do this the first time/)
  state.shadersOutdated = true
  state.updateGetReady()
  assert.match(host.html, /This version needs to prepare the shaders again/)
  state.shadersOutdated = false
  state.shadersFastNeeded = true
  state.updateGetReady()
  assert.match(host.html, /Fast mesh path needs shaders prepared again/)
  state.shadersReady = true
  state.shadersFastNeeded = false
  state.updateGetReady()
  assert.equal(host.html, '')
})

test('after an update the shaders are prepared by themselves, once and only when they are of no use', async () => {
  const code = main.statements.find(node => ts.isFunctionDeclaration(node) && node.name?.text === 'prepareAfterUpdate')
  const run = async change => {
    const calls = []
    const state = {
      autoPrepared: false, shadersOutdated: true, ready: true, runtimesChecked: true, hardwarePending: false,
      gettingReady: false, runtimeBusy: false, modsBusy: false, updateInstalling: false, process: undefined,
      isBusyProcess: () => false, neededRuntimes: () => [], t: key => key,
      setNotice: text => calls.push(text),
      async launchProcess(kind) { calls.push(kind); state.process = { active: true } },
      ...change,
    }
    new Script(ts.transpileModule(code.getText(main), {
      compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
    }).outputText).runInNewContext(state)
    await state.prepareAfterUpdate()
    await state.prepareAfterUpdate()
    return calls
  }
  const calls = await run({})
  assert.equal(calls.length, 2)
  assert.equal(calls[0], 'shaders')
  assert.match(calls[1], /started by itself/)
  for (const change of [
    { shadersOutdated: false }, { shadersOutdated: false, shadersFastNeeded: true }, { ready: false }, { runtimesChecked: false }, { hardwarePending: true },
    { runtimeBusy: true }, { updateInstalling: true }, { isBusyProcess: () => true }, { neededRuntimes: () => [{}] },
  ]) assert.deepEqual(await run(change), [], JSON.stringify(change))
})

test('the long wait of the complete loading is told only while it is still ahead', () => {
  const code = main.statements.find(node => ts.isFunctionDeclaration(node) && node.name?.text === 'loadChoiceText')
  const text = change => {
    const state = {
      config: { launch: { pipelineLoad: 'complete' } }, completeLoad: 'first', process: undefined, t: key => key, ...change,
    }
    return new Script(ts.transpileModule(code.getText(main), {
      compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
    }).outputText + ';loadChoiceText()').runInNewContext(state)
  }
  const process = { active: true, kind: 'play' }
  assert.match(text({}), /Only the first time: it can take more than 20 minutes/)
  assert.match(text({ process }), /Do not close the game/)
  assert.match(text({ completeLoad: 'partial' }), /continues where it stopped/)
  for (const change of [{}, { process }]) {
    assert.equal(text({ completeLoad: 'ready', ...change }), 'Complete preparation: ready ✓')
    assert.match(text({ completeLoad: 'driver', ...change }), /driver changed/)
    assert.match(text({ completeLoad: 'update', ...change }), /version changed/)
  }
  assert.match(text({ config: { launch: { pipelineLoad: 'quick' } } }), /used most/)
})
