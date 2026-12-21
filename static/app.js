'use strict'
const { h, ref, createApp } = Vue
const { call, followTheme } = window.portBridge
const { app, title, fields, customer, notice } = {
  app: 'marketstalls',
  title: 'Market Stalls',
  fields:
    'title description wallet:wallet price:number:100 stock:number:10 relay:url currency:text:SAT',
  customer: 'name',
  notice:
    'Admin only. Publish test stalls and products to a simulated Nostr relay. Use disposable test data.',
}
const origin = new URL(location.href).origin
const page = ref({}),
  busy = ref(false),
  error = ref(''),
  result = ref(null)
const view = ref('loading'),
  offset = ref(0)
let key, timer
const url = (id) => origin + '/ext/' + app + '/p/' + id
const api = (route) => origin + '/api/v1/ext/' + app + route
const card = (...children) => h('section', children)
const note = (text) => h('p', text)
const detail = (x) => h('pre', JSON.stringify(x, null, 2))
const qr = (value) =>
  h('div', { class: 'qr' }, [
    h(QrcodeVue.default, { value, size: 228, level: 'M' }),
  ])
const link = (href, label = href) =>
  h('a', { href, target: '_blank', rel: 'noreferrer noopener' }, label)
async function run(fn) {
  if (busy.value) return
  busy.value = true
  error.value = ''
  try {
    await fn()
  } catch (e) {
    error.value = e.message || 'Operation failed'
  } finally {
    busy.value = false
  }
}
const button = (label, fn) =>
  h(
    'button',
    { type: 'button', disabled: busy.value, onClick: () => run(fn) },
    label,
  )
const labels = {
  price: 'Unit price',
  stock: 'Available quantity',
  relay: 'Relay (wss://)',
  currency: 'Currency (SAT or fiat code)',
  extra: 'Per-unit shipping',
  image: 'Image URL',
  categories: 'Categories, comma separated',
  countries: 'Countries, comma separated',
  cost: 'Base shipping cost',
  shipping_id: 'Shipping zone',
  address: 'Shipping address',
  tracking: 'Tracking or fulfillment message',
}
function form(spec, submit, handler, initial = {}) {
  const inputs = spec
    .split(' ')
    .filter(Boolean)
    .map((item) => {
      const [name, kind = 'text', fallback = ''] = item.split(':')
      const options =
        kind === 'wallet'
          ? page.value.wallets.map((w) => [w.id, w.name + ' · ' + w.type])
          : name === 'shipping_id'
            ? page.value.shipping.map((z) => [
                z.id,
                z.name + ' · ' + z.cost + ' ' + page.value.currency,
              ])
            : name === 'stage'
              ? ['todo', 'doing', 'done'].map((t) => [t, t])
              : name === 'tag'
                ? (page.value.tags || []).map((t) => [t, t])
                : null
      const props = {
        name,
        type: kind,
        autocomplete: 'off',
        required:
          kind !== 'checkbox' &&
          ![
            'image',
            'categories',
            'countries',
            'contact',
            'tracking',
            'words',
            'description',
            'comment',
            'password',
            'notes',
            'assignee',
            'email',
            'location',
            'starts',
          ].includes(name),
        value: initial[name] ?? fallback,
      }
      if (kind === 'checkbox') props.checked = initial[name] === true
      if (kind === 'number') props.min = 0
      const input = options
        ? h(
            'select',
            { name, required: true },
            options.map(([id, text]) =>
              h('option', { value: id, selected: initial[name] === id }, text),
            ),
          )
        : h('input', props)
      return h('label', [
        labels[name] || name[0].toUpperCase() + name.slice(1),
        input,
      ])
    })
  return h(
    'div',
    {
      class: 'editor',
      onClick: (event) => {
        if (event.target.tagName !== 'BUTTON') return
        event.preventDefault()
        const node = event.currentTarget,
          values = {}
        for (const field of node.querySelectorAll('input,select')) {
          if (!field.reportValidity()) return
          if (field.name)
            values[field.name] =
              field.type === 'checkbox'
                ? field.checked
                : field.type === 'number'
                  ? field.valueAsNumber
                  : field.value
        }
        run(async () => {
          await handler(values)
        })
      },
    },
    [...inputs, h('button', { type: 'button', disabled: busy.value }, submit)],
  )
}
async function reload() {
  page.value = await call(
    view.value === 'owner'
      ? '/dashboard?offset=' + offset.value
      : '/view/' + key + '?offset=' + offset.value,
  )
}
async function action(data) {
  const res = await call(
    view.value === 'owner' ? '/manage' : '/submit/' + key,
    'POST',
    data,
  )
  result.value = res
  await reload()
}

function entry(e) {
  const change = (name, data = {}) =>
    action({ action: name, id: e.id, ...data })
  const spec =
    'title description price:number stock:number extra:number:0 image categories'
  return card(
    h('h2', e.title),
    note(e.description),
    note(e.pubkey),
    button(e.active ? 'Pause' : 'Resume', () => change('toggle')),
    e.active && [
      button('Connect and publish', () => change('connect')),
      button('Disconnect', () => change('disconnect')),
      h('details', [
        h('summary', 'Share catalog'),
        note(url(e.id)),
        qr(url(e.id)),
      ]),
      h('details', [
        h('summary', 'Edit stall'),
        form('title description', 'Save', (data) => change('edit', data), e),
      ]),
      h('h3', 'Products · ' + e.currency),
      ...(e.products || []).map((p) =>
        h('details', [
          h(
            'summary',
            p.name +
              ' · ' +
              p.price +
              ' · ' +
              (p.active ? p.quantity + ' left' : 'retired'),
          ),
          form(
            spec,
            'Save product',
            (data) => change('product', { ...data, product: p.id }),
            {
              ...p,
              title: p.name,
              stock: p.quantity,
              image: p.images[0],
              categories: p.categories.join(', '),
            },
          ),
          p.active &&
            button('Retire product', () => change('retire', { product: p.id })),
        ]),
      ),
      h('details', [
        h('summary', 'New product'),
        form(spec, 'Add product', (data) => change('product', data)),
      ]),
      h('h3', 'Shipping zones'),
      ...(e.shipping || []).map((z) =>
        h('div', [
          note(z.name + ' · ' + z.cost + ' ' + e.currency),
          button('Remove zone', () => change('remove-zone', { zone: z.id })),
        ]),
      ),
      h('details', [
        h('summary', 'New zone'),
        form('name cost:number:0 countries', 'Add zone', (data) =>
          change('zone', data),
        ),
      ]),
    ],
  )
}
function record(o) {
  const change = (actionName, data = {}) =>
    action({ action: actionName, id: o.parent, order: o.id, ...data })
  return card(
    h('strong', o.details?.name || o.details?.reference || o.id),
    note(o.status + ' · ' + o.amount + ' sats'),
    detail(o.details),
    o.status === 'pending' && [
      button('Check settlement', async () => {
        await call('/receipt/' + o.id)
        await reload()
      }),
      button('Release failed order', () => change('release')),
    ],
    o.status === 'paid' &&
      form('tracking', 'Mark shipped', (data) => change('ship', data)),
    o.details?.peer &&
      ['paid', 'shipped'].includes(o.status) &&
      button('Send status', () => change('notify')),
  )
}
function owner() {
  const { entries, orders } = page.value
  return [
    button('Refresh', reload),
    offset.value > 0 &&
      button('Previous', () => {
        offset.value -= 100
        return reload()
      }),
    Math.max(entries.length, orders.length) === 100 &&
      button('Next', () => {
        offset.value += 100
        return reload()
      }),
    h('div', { class: 'columns' }, [
      h('div', [
        card(
          h('details', { open: !entries.length }, [
            h('summary', 'New stall with first product'),
            form(fields, 'Create', (v) =>
              action({ ...v, action: 'create', origin }),
            ),
          ]),
        ),
        ...entries.map(entry),
      ]),
      h('div', [h('h2', 'Orders'), ...orders.map(record)]),
    ]),
  ]
}
async function poll() {
  clearTimeout(timer)
  const status = await call('/receipt/' + key)
  page.value = status
  if (status.status === 'pending') timer = setTimeout(() => run(poll), 3000)
}
async function order(values) {
  result.value = await call('/submit/' + key, 'POST', values)
  if (result.value.published) {
    await reload()
    return
  }
  key = result.value.id
  view.value = 'receipt'
  page.value = { status: 'pending' }
  await poll()
}
function receipt() {
  const s = page.value,
    invoice = result.value?.pr
  return card(
    h('h2', s.status || 'Checking payment'),
    s.status === 'pending' && [
      invoice &&
        (invoice.startsWith('https://')
          ? link(invoice, 'Open checkout')
          : invoice.startsWith('bitcoin:')
            ? [qr(invoice), note(invoice)]
            : [
                qr(invoice),
                link('lightning:' + invoice, 'Pay with Lightning'),
                h('details', [h('summary', 'Invoice'), note(invoice)]),
              ]),
      button('Check payment', poll),
    ],
    result.value?.successAction &&
      h('details', [
        h('summary', 'Save receipt link'),
        note(result.value.successAction.url),
      ]),
    s.confirmation && h('h2', s.confirmation),

    s.tracking && note(s.tracking),
  )
}
const cart = ref({})
function customerPage() {
  const p = page.value
  const lines = (p.products || [])
    .map((x) => ({ product_id: x.id, quantity: cart.value[x.id] || 0 }))
    .filter((l) => l.quantity > 0)
  const price = (p.products || []).reduce(
    (sum, x) =>
      sum +
      (x.price + (p.shipping.length ? x.extra : 0)) * (cart.value[x.id] || 0),
    0,
  )
  return [
    card(
      h('h2', p.title),
      note(p.description),
      ...(p.products || []).map((x) =>
        h('article', { key: x.id }, [
          h('strong', x.name),
          note(x.description),
          note(x.price + ' ' + p.currency + ' · ' + x.quantity + ' left'),
          x.extra > 0 &&
            p.shipping.length > 0 &&
            note('Shipping per item · ' + x.extra + ' ' + p.currency),
          h('label', [
            'Quantity for ' + x.name,
            h('input', {
              type: 'number',
              min: 0,
              max: Math.min(1000, x.quantity),
              value: cart.value[x.id] || 0,
              onInput: (ev) => {
                cart.value[x.id] = ev.target.valueAsNumber
              },
            }),
          ]),
        ]),
      ),
      note('Subtotal · ' + price + ' ' + p.currency),
      form(
        'name contact' + (p.shipping?.length ? ' shipping_id address' : ''),
        'Create invoice',
        (v) => order({ ...v, items: lines }),
      ),
    ),
  ]
}
createApp({
  render: () =>
    h('main', [
      h('small', 'LNbits · FakeWallet sandbox'),
      h('h1', title),
      view.value === 'owner' && note(notice),
      error.value && h('aside', { role: 'alert' }, error.value),
      view.value === 'loading'
        ? note('Connecting…')
        : view.value === 'owner'
          ? owner()
          : view.value === 'receipt'
            ? receipt()
            : customerPage(),
    ]),
})
  .use(Quasar)
  .mount('#app')
run(async () => {
  const context = await followTheme()
  key = context.routeParams?.receipt || context.routeParams?.id
  if (context.public && context.routeParams?.receipt) {
    view.value = 'receipt'
    await poll()
    return
  }
  page.value = await call(context.public ? '/view/' + key : '/dashboard')
  view.value = context.public ? 'public' : 'owner'
})
