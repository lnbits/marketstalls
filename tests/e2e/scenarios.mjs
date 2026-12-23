import assert from 'node:assert/strict'
import {entry, manage, merchantPage, orders, payments, ready, relays, state, wait} from './fixtures.mjs'
import {card, currentOrder, customer, forOrder, history, invoiceFromUI, pay, repeat,
  replies, select, shipped, stock, submit} from './checkout.mjs'
import {resilience} from './resilience.mjs'

async function pickup() {
  await ready()
  const buyer = await customer('pickup')
  for (const merchant of [state.bakery, state.cafe]) {
    const {products} = await entry(merchant.id)
    for (const url of relays) {
      const events = await history(buyer.page, url, {authors: [merchant.pubkey], kinds: [30017, 30018]})
      const stalls = events.filter(e => e.kind === 30017)
      assert.equal(stalls.length, 1)
      assert.equal(JSON.parse(stalls[0].content).id, merchant.id)
      const catalog = events.filter(e => e.kind === 30018)
      assert.equal(catalog.length, products.length)
      for (const {id, name} of products) {
        const event = catalog.find(e => e.tags.some(([k,v]) => k === 'd' && v === id))
        assert.equal(JSON.parse(event.content).name, name)
        await card(buyer.page, name).waitFor()
      }
    }
  }
  assert.ok(await card(buyer.page, 'Sold out').locator('button').first().isDisabled())
  await select(buyer, state.bakery, {Bagel: 1})
  await submit(buyer, 100)
  await pay(buyer)
  const frame = await merchantPage('ship')
  await frame.getByRole('button', {name: 'Open order ' + buyer.order.id}).click()
  await frame.locator('input[name=tracking]').fill('Packed and ready')
  await frame.getByRole('button', {name: 'Mark shipped'}).click()
  await shipped(buyer)
}

export async function run(phase) {
  if (phase === 'pickup') return pickup()
  if (phase === 'shipping') return shipping()
  if (phase === 'inventory') return inventory()
  return resilience(phase)
}

async function shipping() {
  const b = await customer('courier')
  await select(b, state.bakery, {Bagel: 1, Bun: 2}, '123 Test Street')
  await submit(b, 100 + 2 * (75 + 5) + 35)
  assert.equal(b.order.details.items.length, 2)
  assert.equal(b.order.details.items.find(i => i.name === 'Bun').extra, 5)
  await pay(b)
  const automatic = 'Thank you for buying buns'
  await replies(b, m => m === automatic)
  await b.page.locator('button').filter({hasText: /^chat$/}).click()
  await b.page.locator('.q-card__section .q-item.cursor-pointer').first().click()
  await b.page.getByLabel('Write a message').fill('When can I collect?')
  await b.page.getByLabel('Write a message').press('Enter')
  const peer = b.peer
  await wait('merchant receives customer chat exactly once', async () => {
    const {messages} = await manage(state.bakery.id, 'thread', {peer})
    return messages.filter(m => m.message === 'When can I collect?' && m.incoming).length === 1 &&
      messages.filter(m => m.message === automatic && !m.incoming).length === 1
  })
  const message = 'From noon'
  await manage(state.bakery.id, 'send', {peer, message})
  await replies(b, m => m === message)
  // Verify delivery in the buyer's own decrypted message history.
  await b.page.waitForFunction(({merchant, expected}) => {
    const data = JSON.parse(localStorage['nostrmarket.dm.' + merchant].slice(9))
    return expected.every(text => data.events.filter(e => e.content === text).length === 1)
  }, {merchant: state.bakery.pubkey, expected: [automatic, message]})
}

async function expire(b) {
  const [payment] = await forOrder(b)
  const deadline = Date.parse(payment.expiry)
  assert.ok(Number.isFinite(deadline))
  await wait('real pending BOLT11 expires', () => Date.now() > deadline, 130000)
  const result = await manage(b.merchant.id, 'reconcile', {order: b.order.id})
  assert.equal(result.status, 'failed')
  assert.equal((await forOrder(b))[0].status, 'failed')
}

async function inventory() {
  const {bakery} = state
  const holder = await customer('reservation')
  const late = await customer('stale-cart')
  const retry = await customer('replacement')
  const initial = stock(await entry(bakery.id))
  // Both buyers see one remaining item. The second order is submitted
  // after the first invoice reserves it, without editing the client cart.
  for (const b of [holder, late]) await select(b, bakery, {Special: 1})
  await submit(holder, 50)
  const count = (await payments(state.Bakery)).length
  await late.page.getByRole('button', {name: 'Place Order'}).click()
  await late.page.getByText('Insufficient stock', {exact: true}).first().waitFor()
  assert.equal((await payments(state.Bakery)).length, count)
  assert.ok(!(await orders()).some(o => o.details.peer === late.peer))
  const thread = await manage(bakery.id, 'thread', {peer: late.peer})
  assert.ok(thread.messages.some(m => m.delivery === 'review order' && m.orderError === 'Insufficient stock'))
  await repeat(holder)
  await replies(holder, m => m.type === 1 && m.payment_options?.[0]?.link === holder.invoice, 2)
  await repeat(holder, 2)
  await replies(holder, m => m.type === 1 && m.message === 'Order reference already in use')
  assert.equal((await forOrder(holder)).length, 1)
  assert.equal((await orders()).filter(o => o.details.peer === holder.peer).length, 1)
  assert.deepEqual(stock(await entry(bakery.id)), holder.quantities)
  await expire(holder)
  await manage(bakery.id, 'release', {order: holder.order.id})
  assert.equal((await currentOrder(holder)).status, 'released')
  assert.deepEqual(stock(await entry(bakery.id)), initial)

  await select(retry, bakery, {Special: 1})
  await submit(retry, 50)
  await expire(retry)
  const order = retry.order.id
  await manage(bakery.id, 'replace', {order, expectedHash: retry.order.hash})
  await manage(bakery.id, 'notify', {order})
  retry.invoice = await invoiceFromUI(retry.page, retry.invoice)
  retry.replaced = true
  await replies(retry, m => m.type === 1 && m.payment_options?.[0]?.link === retry.invoice)
  await pay(retry)

  const current = await entry(bakery.id)
  const product = current.products.find(p => p.name === 'Sold out')
  const retired = current.products.find(p => p.name === 'Special')
  await manage(bakery.id, 'retire', {product: retired.id})
  await manage(bakery.id, 'product', {
    product: product.id, title: 'Restocked', expectedStock: 0, stock: 5, price: 90
  })
  await manage(bakery.id, 'connect')
  for (const url of relays) {
    await wait('signed updated products and retirement on ' + url, async () => {
      const events = await history(retry.page, url, {authors: [bakery.pubkey], kinds: [30018, 5]})
      const active = events.filter(e => e.kind === 30018).map(e => JSON.parse(e.content))
      return active.some(p => p.id === product.id && p.name === 'Restocked' && p.quantity === 5) &&
        events.some(e => e.kind === 5 && e.tags.some(([k,v]) =>
          k === 'a' && v === '30018:' + bakery.pubkey + ':' + retired.id))
    })
  }
  const fresh = await customer('updated-catalog')
  await card(fresh.page, 'Restocked').waitFor()
  assert.equal(await card(fresh.page, 'Special').count(), 0)
}
