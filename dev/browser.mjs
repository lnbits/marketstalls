import assert from 'node:assert/strict'
import { createRequire } from 'node:module'

const { chromium } = createRequire(
  process.env.LNBITS_CORE_PATH + '/package.json',
)('playwright')
const config = createRequire(import.meta.url)('../config.json')
const { BASE_URL: base, ADMIN_TOKEN: token, ENTRY_ID: id } = process.env
assert.equal(new URL(base).hostname, '127.0.0.1')
const browser = await chromium.launch()
const errors = []

async function visit(path, width, owner, exercise) {
  const context = await browser.newContext({
    viewport: { width, height: width === 390 ? 844 : 960 },
  })
  try {
    if (owner)
      await context.addCookies([
        { name: 'cookie_access_token', value: token, url: base },
        { name: 'is_lnbits_user_authorized', value: 'true', url: base },
      ])
    await context.route('**/*', (route) =>
      new URL(route.request().url()).origin === base
        ? route.continue()
        : route.abort(),
    )
    const page = await context.newPage()
    page.setDefaultTimeout(20000)
    await page.addInitScript(() => {
      if (window === window.top)
        localStorage.setItem('lnbits.disclaimerShown', 'true')
    })
    page.on('pageerror', (err) => errors.push(err.message))
    page.on('console', (msg) => {
      if (/content security policy|violates.*directive/i.test(msg.text()))
        errors.push(msg.text())
    })
    await page.goto(base + path + '?dark=' + (width === 390))
    const frame = page.frameLocator('iframe.wasm-extension-frame')
    await exercise(frame, width, page)
    await frame
      .locator('body')
      .evaluate(() => document.fonts.ready.then(() => true))
    assert.ok(
      await frame
        .locator('html')
        .evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
      'Horizontal overflow at ' + width,
    )
    assert.equal(await frame.getByRole('alert').count(), 0)
    if (process.env.SCREENSHOTS)
      await page.screenshot({
        path: 'dist/' + (owner ? 'owner' : 'public') + '-' + width + '.png',
      })
  } finally {
    await context.close()
  }
}

async function management(frame, width) {
  const tab = (name) =>
    frame.getByRole('tab', { name: new RegExp(name, 'i') }).click()
  const btn = (name) => frame.getByRole('button', { name, exact: true })
  await tab('Stalls')
  const fixture = frame
    .getByRole('row')
    .filter({ has: frame.getByText('Fixture', { exact: true }) })
  await fixture.waitFor()
  const select = frame.locator('.q-select').filter({ hasText: 'Stall' }).first()
  await select.click()
  await frame
    .getByRole('option')
    .filter({ hasText: /^Fixture$/ })
    .click()
  await btn('Refresh messages').click()
  await frame
    .locator('.q-select')
    .filter({ hasText: 'Select Customer' })
    .click()
  await frame.getByRole('option').filter({ hasText: 'Buyer' }).first().click()
  await frame.getByText('Buyer', { exact: true }).first().waitFor()
  await frame.getByText('Verified buyer', { exact: true }).waitFor()
  await frame.getByText('Is collection available?', { exact: true }).waitFor()
  await frame.getByText('Thanks for buying coffee', { exact: true }).waitFor()
  await btn('Customers').click()
  await fixture
    .getByRole('button', { name: 'Pause', exact: true })
    .first()
    .click()
  await fixture
    .getByRole('button', { name: 'Resume', exact: true })
    .first()
    .click()
  await fixture
    .getByRole('button', { name: 'Pause', exact: true })
    .first()
    .waitFor()
  await frame.getByText('Restore Stall', { exact: true }).click()
  await frame.getByText('View merchant history', { exact: true }).click()
  await frame
    .getByText('Reported order update', { exact: true })
    .first()
    .waitFor()
  await frame.getByText('Restored', { exact: false }).first().waitFor()
  await frame.getByText('Back to stalls', { exact: true }).click()
  await frame.getByText('New Stall', { exact: true }).click()
  const linked = frame.locator('.editor-card')
  await linked.locator('input[name=title]').fill('Shared ' + width)
  assert.deepEqual(
    await linked
      .locator(':invalid')
      .evaluateAll((nodes) => nodes.map((node) => node.name)),
    [],
  )
  await linked.getByRole('button', { name: 'Create linked stall' }).click()
  await linked.waitFor({ state: 'hidden' })
  assert.equal(await frame.getByRole('alert').count(), 0)
  await frame
    .getByText('Shared ' + width, { exact: true })
    .first()
    .waitFor()
  await tab('Orders')
  const expired = frame.getByText('Expired ' + width, { exact: true })
  if (!(await expired.count())) {
    await frame.getByRole('button', { name: 'Next', exact: true }).click()
    await expired.waitFor()
  }
  await expired.locator('xpath=ancestor::tr').locator('button').first().click()
  const order = frame.locator('.editor-card')
  await order.getByRole('button', { name: 'Check settlement' }).click()
  await order.getByText('Last check · failed', { exact: true }).waitFor()
  await order.getByText('Replace failed invoice', { exact: true }).click()
  await order.getByRole('button', { name: 'Issue replacement' }).click()
  await order.getByText('Replaced invoices · 1', { exact: true }).waitFor()
  await order.getByRole('button', { name: 'Check settlement' }).click()
  await order.getByText('Last check · pending', { exact: true }).waitFor()
}

async function customer(frame, width, page) {
  await frame.getByText('Fixture merchant', { exact: true }).waitFor()
  await frame.getByLabel('Quantity for Fixture').fill('1')
  await frame.getByLabel('Quantity for Coffee').fill('1')
  await frame.getByText('Subtotal · 32 SAT').waitFor()
  await frame.getByText('Checkout', { exact: true }).click()
  const shipping = frame
    .locator('.q-select')
    .filter({ hasText: 'Shipping zone' })
  await shipping.click()
  await frame.getByRole('option').nth(1).click()
  await frame.getByText('Total · 43 SAT', { exact: true }).waitFor()
  await shipping.click()
  await frame.getByRole('option').first().click()
  await frame.getByText('Total · 37 SAT', { exact: true }).waitFor()
  await frame.getByLabel('Name', { exact: true }).fill('Customer')
  await frame.getByLabel('Shipping address').fill('Test address')
  await frame.getByRole('button', { name: 'Create invoice' }).click()
  const pay = frame.getByText('Pay with Lightning', { exact: true })
  await pay.waitFor()
  const bolt11 = await frame.locator('details code').textContent()
  const receipt = await frame.locator('code').last().textContent()
  assert.equal(new URL(receipt).origin, base)
  assert.ok(new URL(receipt).pathname.startsWith('/ext/marketstalls/r/'))
  await page.reload()
  await pay.waitFor()
  assert.equal(await frame.locator('details code').textContent(), bolt11)
  assert.equal(await frame.locator('code').last().textContent(), receipt)
  await page.goto(receipt)
  await pay.waitFor()
  assert.equal(await frame.locator('details code').textContent(), bolt11)
  await frame.getByText('37 sats', { exact: true }).waitFor()
}

async function fiat(frame) {
  await frame.getByLabel('Quantity for Soda').fill('1')
  await frame.getByText('Subtotal · 0.3 USD', { exact: true }).waitFor()
  await frame.getByText('Total · 0.59 USD', { exact: true }).waitFor()
  await frame.getByText('Checkout', { exact: true }).click()
  await frame.getByLabel('Name', { exact: true }).fill('USD buyer')
  await frame.getByLabel('Shipping address').fill('US')
  await frame.getByRole('button', { name: 'Create invoice' }).click()
  await frame.getByText('590 sats', { exact: true }).waitFor()
}
try {
  for (const width of [1440, 390]) {
    const prefix = '/ext/' + config.id
    await visit(prefix, width, true, management)
    await visit(prefix + '/p/' + process.env.FIAT_ID, width, false, fiat)
    if (config.ui_routes.some((route) => route.path.includes('/p/')))
      await visit(prefix + '/p/' + id, width, false, customer)
  }
  assert.deepEqual(errors, [])
  console.log('Verified desktop and mobile LNbits frames', config.id)
} finally {
  await browser.close()
}
