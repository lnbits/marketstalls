// Render against LNbits' own Vue build in memory, without a DOM or external services.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const vm = require('node:vm')
const root = path.resolve(__dirname, '..')
const config = require('../config.json')
const vue = fs.readFileSync(
  path.join(
    process.env.LNBITS_CORE_PATH,
    'lnbits/static/vendor/vue.global.prod.js',
  ),
  'utf8',
)
const script = fs.readFileSync(path.join(root, 'static/app.js'), 'utf8')
async function check(route) {
  const owner = route.auth === 'user'
  const receipt = route.path.includes('/r/')
  let render
  const entry = {
    id: 'fixture',
    title: 'Fixture',
    active: true,
    amount: 10,
    products: [],
    shipping: [],
    currency: 'SAT',
    pubkey: 'pubkey',
    tasks: [],
    reviews: [],
    average: 0,
  }
  const bridge = {
    followTheme: async () => ({
      public: !owner,
      routeParams: owner
        ? {}
        : receipt
          ? { receipt: 'receipt' }
          : { id: entry.id },
    }),
    call: async (url) => {
      if (url === '/dashboard')
        return {
          entries: [entry],
          orders: [{ parent: entry.id, id: 'order', status: 'paid' }],
          wallets: [{ id: 'one', name: 'test', type: 'lightning' }],
        }
      if (url === '/view/fixture') return entry
      if (url === '/receipt/receipt')
        return { status: 'paid', confirmation: 'Confirmed' }
      throw new Error('Unexpected route ' + url)
    },
  }
  const context = vm.createContext({
    window: { portBridge: bridge },
    Quasar: new Proxy({}, { get: (_, key) => String(key) }),
    QrcodeVue: { default: {} },
    location: { href: 'https://example.org/' },
    URL,
    clearTimeout,
  })
  vm.runInContext(vue, context)
  context.Vue.createApp = (component) => ({
    use() {
      return this
    },
    mount() {
      render = component.render
    },
  })
  vm.runInContext(script, context)
  await new Promise((resolve) => setImmediate(resolve))
  const text = []
  function visit(node) {
    if (Array.isArray(node)) node.forEach(visit)
    else if (typeof node === 'string') text.push(node)
    else if (node?.children || node?.props) {
      if (node.props?.label) text.push(node.props.label)
      if (node.children?.default) visit(node.children.default())
      else visit(node.children)
    }
  }
  visit(render())
  if (owner) {
    for (const name of [
      'Orders',
      'Merchant',
      'Shipping',
      'Stalls',
      'Products',
      'Messages',
      'Publish',
      'Direct relay',
      'disconnected',
      'Load Orders',
    ])
      assert.ok(text.includes(name), text.join(' '))
    assert.ok(!text.some((t) => t.includes('pubkey')))
  } else
    assert.ok(text.includes(receipt ? 'Confirmed' : 'Fixture'), text.join(' '))
}
;(async () => {
  for (const r of config.ui_routes) await check(r)
  console.log(
    'Verified Vue render functions',
    config.id,
    config.ui_routes.length,
  )
})().catch((err) => {
  console.error(err)
  process.exitCode = 1
})
