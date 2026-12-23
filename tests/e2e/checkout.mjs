import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import {readBarcodesFromImageFile, setZXingModuleOverrides} from 'zxing-wasm/reader'
import {core, market, state, relays, wait, pageFor, orders, entry, payments} from './fixtures.mjs'

setZXingModuleOverrides({
  wasmBinary: readFileSync(new URL(import.meta.resolve('zxing-wasm/reader/zxing_reader.wasm')))
})
const shot = (page, name) => page.screenshot({path: '/artifacts/' + name + '.png', fullPage: true})
const button = (page, name) => page.getByRole('button', {name, exact: true})
export const card = (page, name) => page.locator('.card--product').filter({
  has: page.locator('.text-subtitle2').filter({hasText: name})
})

export async function customer(label, live = relays) {
  const page = await pageFor(label)
  const subscriptions = new Map()
  page.on('websocket', socket => {
    socket.on('framesent', ({payload}) => {
      const [op, , ...filters] = JSON.parse(payload)
      if (op === 'REQ' && filters.some(f => f['#p'])) {
        const url = new URL(socket.url()).origin
        subscriptions.set(url, (subscriptions.get(url) || 0) + 1)
      }
    })
  })
  await page.goto(market + '/setup.html')
  await page.waitForURL(url => url.pathname === '/')
  const peer = await page.evaluate(() =>
    JSON.parse(localStorage['nostrmarket.account'].slice(9)).pubkey)
  // The client queries history, then creates the live subscription.
  await wait('live customer subscriptions', () => live.every(url => subscriptions.get(url) >= 2))
  return {page, peer, label, live}
}

// Query actual independent relay databases. Never read or alter app component
// state. Use the same disposable buyer identity to decrypt signed events.
export async function history(page, url, filter) {
  return page.evaluate(async ({url, filter}) => {
    const tools = window.NostrTools
    const account = JSON.parse(localStorage['nostrmarket.account'].slice(9))
    const relay = tools.relayInit(url)
    try {
      await relay.connect()
      const events = await relay.list([filter])
      return await Promise.all(events.map(async event => {
        if (tools.getEventHash(event) !== event.id || !tools.verifySignature(event))
          throw Error('Invalid event signature')
        if (event.kind !== 4) return event
        const recipient = event.tags.find(tag => tag[0] === 'p')[1]
        if (account.pubkey !== recipient && account.pubkey !== event.pubkey)
          throw Error('Unexpected DM recipient')
        const peer = recipient === account.pubkey ? event.pubkey : recipient
        const data = await tools.nip04.decrypt(account.privkey, peer, event.content)
        let content
        try { content = JSON.parse(data) } catch { content = data }
        return {id: event.id, content}
      }))
    } finally { relay.close() }
  }, {url, filter})
}

export async function replies(buyer, predicate, count = 1) {
  const {page, peer, merchant, destinations} = buyer
  const ids = new Set()
  for (const url of destinations) {
    await wait('signed encrypted merchant replies on ' + url, async () => {
      const events = await history(page, url, {kinds: [4], authors: [merchant.pubkey], '#p': [peer]})
      const matching = events.filter(e => predicate(e.content))
      if (matching.length !== count) return false
      for (const event of matching) ids.add(event.id)
      return true
    })
  }
  assert.equal(ids.size, count, 'same signed merchant replies on every relay')
}

// A normal browser order generates a new reference. Exercise retries with the
// very same customer, reference and cart in a newly signed NIP-04 envelope.
export async function repeat(buyer, quantity) {
  const {page, merchant, request, live} = buyer
  await page.evaluate(async ({merchant, request, quantity, live}) => {
    const tools = window.NostrTools
    const {privkey, pubkey} = JSON.parse(localStorage['nostrmarket.account'].slice(9))
    if (quantity) request.items[0].quantity = quantity
    const event = {
      pubkey, kind: 4, created_at: Math.floor(Date.now() / 1000), tags: [['p', merchant]],
      content: await tools.nip04.encrypt(privkey, merchant, JSON.stringify(request))
    }
    event.id = tools.getEventHash(event)
    event.sig = await tools.signEvent(event, privkey)
    for (const url of live) {
      const relay = tools.relayInit(url)
      await relay.connect()
      try {
        await new Promise((resolve, reject) => {
          const timer = setTimeout(() => reject(Error('Order replay timed out')), 15000)
          const pub = relay.publish(event)
          pub.on('ok', () => { clearTimeout(timer); resolve() })
          pub.on('failed', () => { clearTimeout(timer); reject(Error('Order replay rejected')) })
        })
      } finally { relay.close() }
    }
  }, {merchant: merchant.pubkey, request, quantity, live})
}

export async function select(buyer, merchant, items, address = '') {
  const {page} = buyer
  buyer.merchant = merchant
  buyer.destinations = merchant.relayProvider === 'direct' ? [relays[0]] : buyer.live
  buyer.wallet = merchant.id === state.bakery.id ? state.Bakery : state.Cafe
  buyer.address = address
  for (const [name, quantity] of Object.entries(items))
    for (let n = 0; n < quantity; n++)
      await card(page, name).locator('button').filter({hasText: 'shopping_cart'}).click()
  await page.locator('button').filter({hasText: 'shopping_cart'}).first().click()
  await button(page, 'Proceed to Checkout').click()
  await page.locator('.q-btn-dropdown.bg-secondary').click()
  await page.locator('.q-menu').getByText(address ? 'Courier' : 'Pickup', {exact: true}).click()
  await button(page, 'Confirm').click()
  const field = page.getByLabel('Address (optional)')
  if (address) await field.fill(address)
  else assert.equal(await field.inputValue(), '')
  if (buyer.label === 'pickup') await shot(page, 'checkout')
}

export async function invoiceFromUI(page, prior = '') {
  const link = page.locator('a[href^="lightning:ln"]')
  await link.waitFor()
  await wait('new Lightning link', async () => await link.getAttribute('href') !== 'lightning:' + prior)
  const invoice = (await link.getAttribute('href')).slice('lightning:'.length)
  assert.ok(/^lnbc[0-9a-z]+$/i.test(invoice))
  await wait('customer QR decodes to the same BOLT11 invoice', async () => {
    const image = new Blob([await link.locator('canvas,img').screenshot()], {type: 'image/png'})
    const codes = await readBarcodesFromImageFile(image, {formats: ['QRCode']})
    return codes.length === 1 && codes[0].text === invoice
  })
  return invoice
}

export const forOrder = async (buyer) => (await payments(buyer.wallet))
  .filter(p => p.extra?.source_id === buyer.order.id)
export const currentOrder = async (buyer) => (await orders()).find(o => o.id === buyer.order.id)
export const stock = e => Object.fromEntries(e.products.map(p => [p.id, p.quantity]))

export async function submit(buyer, amount) {
  const {page, peer, merchant} = buyer
  const quantities = stock(await entry(merchant.id))
  await button(page, 'Place Order').click()
  const invoice = await invoiceFromUI(page)
  if (buyer.label === 'pickup') await shot(page, 'customer-invoice')
  const rows = (await orders()).filter(o => o.details.peer === peer)
  assert.equal(rows.length, 1)
  const [order] = rows
  assert.equal(order.parent, merchant.id)
  assert.equal(order.status, 'pending')
  assert.equal(order.amount, amount)
  assert.equal(order.details.address, buyer.address)
  for (const item of order.details.items) quantities[item.product_id] -= item.quantity
  const reference = order.details.reference
  const eventIds = new Set()
  for (const url of buyer.live) {
    let events
    await wait('customer event stored on ' + url, async () => {
      events = await history(page, url, {
        kinds: [4], authors: [peer], '#p': [merchant.pubkey]
      })
      return events.length > 0
    })
    assert.equal(events.length, 1)
    eventIds.add(events[0].id)
    assert.equal(events[0].content.id, reference)
    assert.equal(events[0].content.address, buyer.address || null)
    buyer.request = events[0].content
  }
  assert.equal(eventIds.size, 1, 'same signed order event on every live relay')
  Object.assign(buyer, {invoice, order, reference, quantities})
  await replies(buyer, m => m.type === 1 && m.id === reference && m.payment_options[0]?.link === invoice)
  const received = await forOrder(buyer)
  assert.equal(received.length, 1)
  assert.equal(received[0].amount, amount * 1000)
  assert.equal(received[0].payment_hash, order.hash)
  assert.ok(received[0].bolt11 === invoice, 'customer link matches merchant payment')
  assert.deepEqual(stock(await entry(merchant.id)), quantities)
  console.log('Verified customer invoice for', buyer.label, amount, 'sats')
}

export async function pay(buyer) {
  const {page, invoice, label, merchant, reference, quantities} = buyer
  const payer = await pageFor('wallet-' + label, true)
  // The wallet WebSocket's initial balance refresh closes open dialogs.
  // Wait for that response before opening Send. Never retry a payment.
  const source = buyer.wallet.id === state.Cafe.id ? state.Payer2 : state.Payer
  await Promise.all([
    payer.waitForResponse(r => r.url().endsWith('/api/v1/wallet') &&
      r.request().headers()['x-api-key'] === source.inkey && r.ok()),
    payer.goto(core + '/wallet/' + source.id)
  ])
  await button(payer, /^send$/i).click()
  await payer.locator('.q-dialog textarea').fill(invoice)
  await button(payer, /^read$/i).click()
  const [payment] = await Promise.all([
    payer.waitForResponse(r => r.url().endsWith('/api/v1/payments') && r.request().method() === 'POST'),
    button(payer, /^pay$/i).click()
  ])
  assert.ok(payment.request().postDataJSON().payment_request === invoice)
  assert.equal(payment.status(), 201)
  const paid = await payment.json()
  assert.equal(paid.status, 'success')
  const received = await forOrder(buyer)
  assert.equal(received.length, buyer.replaced ? 2 : 1)
  const successful = received.filter(p => p.status === 'success')
  assert.equal(successful.length, 1)
  assert.ok(successful[0].bolt11 === invoice)
  assert.equal(successful[0].payment_hash, paid.payment_hash)
  await wait('paid merchant order', async () => (await currentOrder(buyer)).status === 'paid')
  // Only the real user schedule can deliver the queued status notification.
  await page.getByText('Order paid', {exact: true}).first().waitFor({timeout: 150000})
  await page.locator('button').filter({hasText: 'receipt_long'}).first().click()
  await page.getByText('Paid', {exact: true}).waitFor()
  await page.getByText('Not Shipped', {exact: true}).waitFor()
  if (label === 'pickup') await shot(page, 'paid-order')
  await replies(buyer, m => m.type === 2 && m.id === reference && m.paid && !m.shipped)
  assert.deepEqual(stock(await entry(merchant.id)), quantities)
  console.log('Verified settlement, signed DM, UI and stock for', label)
}

export async function shipped(buyer) {
  await buyer.page.getByText('Order shipped', {exact: true}).first().waitFor()
  await buyer.page.getByText('Shipped', {exact: true}).waitFor()
  await shot(buyer.page, 'shipped-order')
  assert.equal((await currentOrder(buyer)).status, 'shipped')
  await replies(buyer, m => m.type === 2 && m.id === buyer.reference && m.paid && m.shipped)
}
