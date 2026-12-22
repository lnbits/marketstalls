import assert from 'node:assert/strict'
import {randomBytes, randomUUID} from 'node:crypto'
import {readFileSync, writeFileSync} from 'node:fs'
import {expect, chromium} from '@playwright/test'

export const core = 'http://127.0.0.1:15000'
export const market = 'http://127.0.0.1:18080'
export const relays = ['ws://127.0.0.1:17771', 'ws://127.0.0.1:17772']
export const targets = ['wss://first.example/', 'wss://second.example/']
export const phase = process.argv[2]
const filename = '/state/run.json'
export const state = phase === 'init' ? {} : JSON.parse(readFileSync(filename))
const browser = await chromium.launch()
const contexts = new Map()
const blocked = new Set()
const auth = '/api/v1/auth'
const manager = '/api/v1/extension'
const stalls = '/api/v1/ext/marketstalls'
const relay = '/api/v1/ext/multirelay'
let token

export async function api(path, body, method = body ? 'POST' : 'GET', key) {
  const headers = {'Content-Type': 'application/json'}
  if (key) headers['X-Api-Key'] = key
  else if (token) headers.Authorization = 'Bearer ' + token
  const request = () => fetch(core + path, {
    method, headers, body: JSON.stringify(body), signal: AbortSignal.timeout(90000)
  })
  let response = await request()
  // Core can apply admission backpressure while two callbacks and a job
  // are running. Retry only reads, and only the explicit capacity response.
  if (method === 'GET' && response.status === 400) {
    await wait('read admission', async () => {
      if (!(await response.clone().text()).includes('too many active invocations')) return true
      response = await request()
      return response.status !== 400
    })
  }
  if (!response.ok) throw Error(method + ' ' + path + ' failed (' + response.status + ')')
  return response.json()
}

export const dashboard = () => api(stalls + '/dashboard')
export async function orders() {
  const rows = []
  for (let offset = 0; ; offset += 10) {
    const {orders} = await api(stalls + '/dashboard?offset=' + offset)
    rows.push(...orders)
    if (orders.length < 10) return rows
  }
}
export const entry = async id => (await dashboard()).entries.find(e => e.id === id)
export const manage = (id, action, data = {}) => api(stalls + '/manage', {id, action, ...data})
export const status = () => api(relay + '/status')
export const toggleRelay = action => api(manager + '/multirelay/' + action, undefined, 'PUT')
export const permissions = allowed => api(manager + '/marketstalls/permissions', {
  permissions: state.grants.filter(g => allowed || g.id !== 'websocket.connect_internal')
}, 'PUT')
export const payments = async wallet => (await api('/api/v1/payments/paginated?limit=100', undefined, 'GET', wallet.inkey)).data
export const wait = (message, probe, timeout = 30000) =>
  expect.poll(probe, {message, timeout, intervals: [100, 250, 500, 1000]}).toBeTruthy()

export async function ready(upstreams = 2, clients = 2) {
  await wait('scheduled upstream connections and internal clients', async () => {
    const s = await status()
    return s.relays.filter(r => r.connected).length === upstreams &&
      (s.internalClients?.marketstalls || 0) === clients
  }, 165000)
  if (upstreams && clients) {
    await wait('all scheduled subscriptions active', async () =>
      (await dashboard()).entries.every(e => e.subscription === 'active' && !e.upstreamError), 165000)
  }
}

export async function pageFor(label, admin = false) {
  const context = await browser.newContext({
    viewport: {width: 1440, height: 980},
    recordVideo: {dir: '/artifacts/video'},
    serviceWorkers: 'block'
  })
  contexts.set(context, label)
  if (admin) {
    await context.addCookies([
      {name: 'cookie_access_token', value: token, url: core},
      {name: 'is_lnbits_user_authorized', value: 'true', url: core}
    ])
    await context.addInitScript(() => {
      if (self === top) localStorage.setItem('lnbits.disclaimerShown', 'true')
    })
  }
  await context.route('**/*', route =>
    new URL(route.request().url()).origin === (admin ? core : market)
      ? route.continue() : route.abort())
  await context.tracing.start({screenshots: true, snapshots: true})
  const page = await context.newPage()
  page.setDefaultTimeout(25000)
  page.on('websocket', socket => {
    const url = new URL(socket.url())
    if (admin ? url.origin !== core.replace('http:', 'ws:') : !relays.includes(url.origin))
      blocked.add(url.origin)
  })
  return page
}

export async function finish(failed) {
  for (const [context, label] of contexts) {
    const path = '/artifacts/' + phase + '-' + label
    const videos = context.pages().map(page => page.video())
    if (failed) {
      for (const page of context.pages())
        await page.screenshot({path: path + '.png', timeout: 5000}).catch(() => {})
    }
    await context.tracing.stop(failed ? {path: path + '.zip'} : {})
    await context.close()
    if (!failed) await Promise.all(videos.map(v => v.delete()))
  }
  await browser.close()
  assert.equal(blocked.size, 0, 'Unexpected WebSocket origin')
}

export async function signIn() {
  if (phase === 'init') {
    state.password = randomBytes(20).toString('hex')
    const result = await api(auth + '/first_install', {
      username: 'test_admin', password: state.password,
      password_repeat: state.password, first_install_token: ''
    }, 'PUT')
    token = result.access_token
  } else {
    token = (await api(auth, {username: 'test_admin', password: state.password})).access_token
  }
  assert.equal((await api('/api/v1/status')).funding_source, 'FakeWallet')
}

async function install(ext_id) {
  const endpoint = manager + '/' + ext_id
  const releases = await api(endpoint + '/releases')
  const release = releases.find(r => r.source_repo === 'https://fixtures.invalid/releases.json')
  assert.ok(release, 'Packaged release ' + ext_id)
  const {archive, version, permissions, source_repo} = release
  await api(manager, {ext_id, archive, version, permissions, source_repo})
  for (const action of ['activate', 'enable'])
    assert.ok((await api(endpoint + '/' + action, undefined, 'PUT')).success)
  if (ext_id === 'marketstalls') state.grants = permissions
}

export async function merchantPage(label) {
  const page = await pageFor(label, true)
  await page.goto(core + '/ext/marketstalls')
  return page.frameLocator('iframe.wasm-extension-frame')
}

export async function setup() {
  await install('multirelay')
  await install('marketstalls')
  for (const url of targets)
    for (const action of ['add', 'connect'])
      assert.notEqual((await api(relay + '/settings', {action, url})).ok, false)
  await ready(2, 0)
  for (const name of ['Bakery', 'Cafe', 'Payer', 'Payer2'])
    state[name] = await api('/api/v1/wallet', {name})
  for (const {id} of [state.Payer, state.Payer2])
    assert.ok((await api('/users/api/v1/balance', {id, amount: 100000}, 'PUT')).success)

  const frame = await merchantPage('create')
  await frame.getByRole('button', {name: 'Generate New Key'}).click()
  const form = frame.locator('.editor-card')
  await form.locator('input[name=title]').fill('Bagel')
  await form.locator('input[name=stock]').fill('30')
  for (const [label, value] of [['Wallet', 'Bakery'], ['Relay provider', 'MultiRelay']]) {
    await form.locator('.q-select').filter({hasText: label}).click()
    await frame.getByRole('option').filter({hasText: value}).click()
  }
  await form.getByRole('button', {name: 'Create Merchant'}).click()
  await form.waitFor({state: 'hidden'})
  const [bakery] = (await dashboard()).entries
  assert.equal(bakery.wallet, state.Bakery.id)
  assert.equal(bakery.relayProvider, 'multirelay')
  const cafe = await manage(undefined, 'create', {
    title: 'Coffee', wallet: state.Cafe.id, relayProvider: 'multirelay',
    origin: core, price: 0.25, currency: 'USD', stock: 10
  })
  assert.notEqual(bakery.pubkey, cafe.pubkey)
  state.bakery = bakery
  state.cafe = cafe
  for (const merchant of [bakery, cafe])
    await manage(merchant.id, 'zone', {name: 'Pickup', cost: 0})
  const zones = await manage(bakery.id, 'zone', {name: 'Courier', cost: 35})
  const products = await manage(bakery.id, 'product', {title: 'Bun', price: 75, stock: 6})
  const product = products.products[1].id
  await manage(bakery.id, 'surcharge', {product, zone: zones.shipping[1].id, extra: 5})
  await manage(bakery.id, 'reply-text', {product, text: 'Thank you for buying buns'})
  await manage(bakery.id, 'product', {title: 'Sold out', price: 75, stock: 0})
  await manage(bakery.id, 'product', {title: 'Special', price: 50, stock: 1})
  for (const merchant of [bakery, cafe]) await manage(merchant.id, 'connect')
  writeFileSync(filename, JSON.stringify(state), {mode: 0o600})
  await ready()
  writeFileSync('/state/password', state.password + '\n', {mode: 0o600})
  writeFileSync('/public/market.json', JSON.stringify({
    d: randomUUID(), pubkey: '', relays, selected: true,
    opts: {name: 'Local market', merchants: [bakery.pubkey, cafe.pubkey], ui: {}}
  }))
}
