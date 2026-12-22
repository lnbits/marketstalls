import assert from 'node:assert/strict'
import {randomUUID} from 'node:crypto'
import {
  dashboard, entry, manage, merchantPage, orders, permissions, ready,
  relays, state, status, targets, toggleRelay, wait
} from './fixtures.mjs'
import {customer, forOrder, history, pay, select, stock, submit} from './checkout.mjs'

async function verifyIdentities() {
  for (const original of [state.bakery, state.cafe]) {
    const current = await entry(original.id)
    assert.equal(current.pubkey, original.pubkey)
    assert.equal(current.wallet, original.wallet)
    assert.equal(current.relayProvider, 'multirelay')
  }
}

async function orderBagel(label, live = relays) {
  const buyer = await customer(label, live)
  await select(buyer, await entry(state.bakery.id), {Bagel: 1})
  await submit(buyer, 100)
  await pay(buyer)
}

// Publishing through only the restarted relay distinguishes a restored
// subscription from a working connection to its still-running sibling.
async function probe(url, label) {
  const {page, peer} = await customer(label)
  const message = 'Recovery check ' + randomUUID()
  await page.evaluate(async ({url, to, message}) => {
    const tools = window.NostrTools
    const {privkey, pubkey} = JSON.parse(localStorage['nostrmarket.account'].slice(9))
    const event = {
      pubkey, kind: 4, created_at: Math.floor(Date.now() / 1000), tags: [['p', to]],
      content: await tools.nip04.encrypt(privkey, to, message)
    }
    event.id = tools.getEventHash(event)
    event.sig = await tools.signEvent(event, privkey)
    const relay = tools.relayInit(url)
    await relay.connect()
    try {
      await new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(Error('Recovery publication timed out')), 15000)
        const publication = relay.publish(event)
        publication.on('ok', () => { clearTimeout(timer); resolve() })
        publication.on('failed', () => { clearTimeout(timer); reject(Error('Recovery publication rejected')) })
      })
    } finally { relay.close() }
  }, {url, to: state.bakery.pubkey, message})
  await wait('merchant received the encrypted recovery check', async () => {
    if (!(await customers(state.bakery.id)).includes(peer)) return false
    const thread = await manage(state.bakery.id, 'thread', {peer})
    return thread.messages.filter(m => m.incoming && m.message === message).length === 1
  }, 165000)
  assert.ok(!(await customers(state.cafe.id)).includes(peer))
}

async function customers(id) {
  const peers = []
  for (let offset = 0; ; offset += 10) {
    const {customers} = await manage(id, 'customers', {offset})
    peers.push(...customers.map(c => c.peer))
    if (customers.length < 10) return peers
  }
}

async function disconnected(pattern) {
  await wait('merchant sees disconnected MultiRelay and the cause', async () =>
    (await dashboard()).entries.every(e => e.relayProvider === 'multirelay' &&
      e.subscription === 'disconnected' && pattern.test(e.relayError)), 120000)
}

async function configure() {
  await ready()
  await toggleRelay('deactivate')
  await disconnected(/MultiRelay is missing, disabled/)
  await toggleRelay('activate')
  await ready()
  await verifyIdentities()

  const frame = await merchantPage('provider')
  await frame.getByRole('tab', {name: /merchant/i}).click()
  await frame.locator('.q-select').filter({hasText: 'Stall'}).first().click()
  await frame.getByRole('option').filter({hasText: state.bakery.title}).click()
  const switchTo = async (label, url) => {
    await frame.getByRole('button', {name: 'Edit relay provider'}).click()
    const form = frame.locator('.editor-card')
    await form.locator('.q-select').filter({hasText: 'Relay provider'}).click()
    await frame.getByRole('option', {name: label}).click()
    if (url) await form.locator('input[name=relay]').fill(url)
    else assert.equal(await form.locator('input[name=relay]').count(), 0)
    await form.getByRole('button', {name: 'Save relay provider'}).click()
    await form.waitFor({state: 'hidden'})
  }
  await switchTo('Direct relay', targets[0])
  await ready(2, 1)
  const direct = await entry(state.bakery.id)
  assert.equal(direct.pubkey, state.bakery.pubkey)
  assert.equal(direct.relayProvider, 'direct')
  assert.equal(direct.relay, targets[0])
  await orderBagel('direct')
  await switchTo('MultiRelay')
  await ready()
  await verifyIdentities()

  await permissions(false)
  await ready(2, 0)
  await disconnected(/approve the internal connection/)
  await permissions(true)
  await ready()
  await verifyIdentities()
  await probe(relays[1], 'permission-restored')
}

async function isolation() {
  await ready()
  await verifyIdentities()
  // Both MarketStalls clients issue REQ with the same client-local ID "orders".
  assert.equal((await status()).subscriptions, 2)
  const buyers = await Promise.all([customer('bagel-buyer'), customer('coffee-buyer')])
  const [a, b] = buyers
  assert.notEqual(a.peer, b.peer)
  await Promise.all([
    select(a, state.bakery, {Bagel: 1}),
    select(b, state.cafe, {Coffee: 1})
  ])
  await Promise.all([submit(a, 100), submit(b, 250)])
  assert.notEqual(a.invoice, b.invoice)
  assert.notEqual(a.order.id, b.order.id)
  await Promise.all(buyers.map(pay))
  const rows = await orders()
  for (const [buyer, other] of [[a, b], [b, a]]) {
    const own = rows.filter(o => o.details.peer === buyer.peer)
    assert.equal(own.length, 1)
    assert.equal(own[0].parent, buyer.merchant.id)
    assert.equal(own[0].wallet, buyer.wallet.id)
    assert.equal((await forOrder(buyer)).length, 1)
    assert.deepEqual(stock(await entry(buyer.merchant.id)), buyer.quantities)
    const peers = await customers(buyer.merchant.id)
    assert.ok(peers.includes(buyer.peer))
    assert.ok(!peers.includes(other.peer))
    for (const url of relays) {
      const wrong = await history(buyer.page, url, {
        kinds: [4], authors: [other.merchant.pubkey], '#p': [buyer.peer]
      })
      assert.deepEqual(wrong, [])
    }
  }
}

export async function resilience(phase) {
  switch (phase) {
    case 'second':
    case 'first': {
      await ready(1)
      const index = phase === 'first' ? 0 : 1
      const connected = (await status()).relays.filter(r => r.connected)
      assert.deepEqual(connected.map(r => r.url), [targets[index]])
      return orderBagel(phase, [relays[index]])
    }
    case 'restored':
      await ready()
      return probe(relays[0], phase)
    case 'offline':
      await ready(0)
      await wait('upstream outage shown for both merchants', async () =>
        (await dashboard()).entries.every(e => /no connected upstream relays/.test(e.upstreamError)))
      return
    case 'recovered':
      await ready()
      return probe(relays[1], phase)
    case 'restart':
      await ready()
      await verifyIdentities()
      await probe(relays[0], 'restart-subscription')
      return orderBagel(phase)
    case 'configuration':
      return configure()
    case 'isolation':
      return isolation()
    default:
      throw Error('Unsupported resilience phase ' + phase)
  }
}
