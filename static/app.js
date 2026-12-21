'use strict'
const { h, ref, createApp } = Vue
const { request, call, followTheme } = window.portBridge
const { app, title, fields, customer, notice } = {
  app: 'marketstalls',
  title: 'Market Stalls',
  fields:
    'title description wallet:wallet price:number:100 stock:number:10 relay:url currency:text:SAT importKey:password',
  customer: 'name',
  notice:
    'For testing, use an isolated FakeWallet and a test relay. Published catalogs are public.',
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
  importKey: 'Optional disposable merchant key (hex or nsec)',
  signedEvent: 'Signed NIP-04 order event JSON',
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
  hash: 'Incoming payment hash',
  peer: 'Customer public key (hex)',
  label: 'Private customer label',
  text: 'Message sent after payment',
  display_name: 'Display name',
  nip05: 'NIP-05 address',
  lud16: 'Lightning address',
  confirm: 'Type REMOVE to confirm',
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
            'importKey',
            'label',
            'text',
            'display_name',
            'about',
            'picture',
            'banner',
            'website',
            'nip05',
            'lud16',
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
      if (['price', 'extra', 'cost'].includes(name)) props.step = '0.001'
      const input = options
        ? h(
            'select',
            {
              name,
              'aria-label': labels[name] || name,
              required: true,
              onChange:
                name === 'shipping_id'
                  ? (event) => {
                      selectedZone.value = event.target.value
                    }
                  : undefined,
            },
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
          try {
            await handler(values)
          } finally {
            for (const secret of node.querySelectorAll('input[type=password]'))
              secret.value = ''
          }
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
  result.value =
    data.action === 'reconcile'
      ? { order: data.order, status: res.status }
      : null
  await reload()
}

const mailbox = ref(null)
async function openMailbox(stall, peer = '', offset = 0) {
  const page = await call('/manage', 'POST', {
    action: peer ? 'thread' : 'customers',
    id: stall.id,
    peer,
    offset,
  })
  mailbox.value = { stall, peer, offset, ...page }
}
function messages() {
  const { stall, peer, customer, customers, messages, offset } = mailbox.value
  const post = async (action, values) => {
    await call('/manage', 'POST', { action, id: stall.id, peer, ...values })
    await openMailbox(stall, peer)
  }
  return card(
    h('h2', 'Customer inbox · ' + stall.title),
    button('Back to stalls', async () => {
      mailbox.value = null
      await reload()
    }),
    peer && button('Customers', () => openMailbox(stall)),
    button('Refresh messages', () => openMailbox(stall, peer, offset)),
    offset > 0 &&
      button('Previous', () => openMailbox(stall, peer, offset - 10)),
    (customers || messages).length === 10 &&
      button('Next', () => openMailbox(stall, peer, offset + 10)),
    customers && [
      h('details', [
        h('summary', 'Add or label a customer'),
        form('peer label', 'Save customer', (v) => post('customer', v)),
      ]),
      !customers.length && note('No customers yet.'),
      ...customers.map((c) =>
        h('article', { key: c.id }, [
          c.label && h('strong', c.label),
          note(c.peer),
          button('Open conversation · ' + c.unread + ' unread', () =>
            openMailbox(stall, c.peer),
          ),
        ]),
      ),
    ],
    customer && [
      h('h3', customer.label || 'Conversation'),
      note(peer),
      customer.publicProfile && [
        note('Signed public profile'),
        h(
          'strong',
          customer.publicProfile.display_name ||
            customer.publicProfile.name ||
            'Unnamed',
        ),
        note(customer.publicProfile.about),
      ],
      customer.profileState && note('Last lookup · ' + customer.profileState),
      h('details', [
        h('summary', 'Look up public profile'),
        note(
          'Request this customer’s public key from the connected relay. A signature confirms the key that published the text. Your private label stays separate.',
        ),
        button('Refresh public profile', () => post('refresh-profile', {})),
        note('Choose Refresh messages to check for a reply.'),
      ]),
      note(
        'NIP-04 messages are encrypted in transit. The server stores readable copies. Use test data.',
      ),
      h('div', { key: customer.sequence }, [
        form('message', 'Send encrypted message', (v) => post('send', v)),
      ]),
      ...messages.map((m) =>
        h('article', { key: m.id }, [
          h('strong', m.incoming ? 'Customer' : 'Merchant'),
          note(
            new Date(m.created * 1000).toLocaleString() + ' · ' + m.delivery,
          ),
          m.order && note('Order ' + m.order),
          note(m.message),
          !m.incoming &&
            ['rejected', 'uncertain', 'awaiting relay'].includes(m.delivery) &&
            h('details', [
              h('summary', 'Review delivery'),
              note(
                'The customer may already have this message. Confirm before resending.',
              ),
              button('Resend message', () =>
                post('resend', { messageId: m.id }),
              ),
            ]),
        ]),
      ),
    ],
  )
}

const archive = ref(null)
async function openHistory(stall, offset = 0) {
  const { events } = await call('/manage', 'POST', {
    action: 'history',
    id: stall.id,
    offset,
  })
  archive.value = { stall, offset, events }
}
function historyPage() {
  const { stall, offset, events } = archive.value
  const back = async () => {
    await reload()
    archive.value = null
  }
  return card(
    h('h2', 'Merchant history · ' + stall.title),
    note(stall.pubkey),
    note(
      'Signed snapshots only. Prior invoice and shipping reports do not establish settlement. Archived customer orders are listed under Orders.',
    ),
    button('Back to stalls', back),
    button('Refresh history', () => openHistory(stall, offset)),
    offset > 0 && button('Previous', () => openHistory(stall, offset - 10)),
    events.length === 10 &&
      button('Next', () => openHistory(stall, offset + 10)),
    !events.length && note('No restored merchant events yet.'),
    ...events.map((item) =>
      h('article', { key: item.id }, [
        h(
          'strong',
          {
            0: 'Profile',
            4: 'Reported order update',
            30017: 'Stall',
            30018: 'Product',
          }[item.kind],
        ),
        note(new Date(item.created * 1000).toLocaleString()),
        detail(item.content),
        item.kind === 0 &&
          h('details', [
            h('summary', 'Restore this public profile'),
            note(
              'This replaces the profile on every stall sharing this identity. Review the fields before applying.',
            ),
            button('Apply to all linked stalls', async () => {
              await action({
                action: 'adopt-profile',
                id: stall.id,
                record: item.id,
                event: item.event,
              })
              archive.value = null
            }),
          ]),
      ]),
    ),
  )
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
    note('Subscription · ' + (e.subscription || 'disconnected')),
    e.subscription === 'rejected' &&
      note(
        'The relay closed the subscription. The schedule will request it again.',
      ),
    note('Catalog · ' + (e.catalogState || 'unpublished')),
    ['stale', 'incomplete', 'rejected'].includes(e.catalogState) &&
      note('Review the catalog and publish the latest changes.'),
    button(e.active ? 'Pause' : 'Resume', () => change('toggle')),
    e.active && [
      !e.merchant &&
        h('details', [
          h('summary', 'Add stall for this merchant'),
          note(
            'Share this identity and profile. Each stall has its own wallet, products, shipping and relay connection.',
          ),
          form(
            fields.replace(' importKey:password', ''),
            'Create linked stall',
            (v) => action({ ...v, action: 'create', origin, merchant: e.id }),
            { relay: e.relay, wallet: e.wallet },
          ),
        ]),
      e.merchant && note('Shared merchant · ' + e.merchant),
      h('details', [
        h('summary', 'Restore relay history'),
        note(
          'Request older signed merchant events and encrypted orders from this relay. Nothing will be published, invoiced or reserved by the import. Disconnect to stop.',
        ),
        e.restoreState && note('History · ' + e.restoreState),
        e.restorePartial &&
          note(
            'Partial history. Some events were invalid, conflicting or unreadable. Review missing orders with the customer.',
          ),
        button('Start history sync', () => change('restore-history')),
        button('View merchant history', () => openHistory(e)),
      ]),
      h('details', [
        h('summary', 'Restore an old order'),
        note(
          'Paste a signed customer event from before the original merchant stall was created. Restored orders are read-only and have no verified payment or stock reservation.',
        ),
        form('signedEvent', 'Restore order', (data) =>
          change('restore-order', data),
        ),
      ]),
      e.withdrawn &&
        note('Storefront withdrawn. Republishing reopens checkout.'),
      button(e.withdrawn ? 'Republish and reopen' : 'Connect and publish', () =>
        change('connect'),
      ),
      button('Customer inbox', () => openMailbox(e)),
      button('Disconnect', () => change('disconnect')),
      h('details', [
        h('summary', 'Share catalog'),
        note(url(e.id)),
        qr(url(e.id)),
      ]),
      h('details', [
        h('summary', 'Public merchant profile'),
        note(
          'This profile is shared across all stalls with the same merchant key. Changes appear on their storefronts and in future catalog publications.',
        ),
        form(
          'name display_name about picture:url banner:url website:url nip05 lud16',
          'Save profile',
          (data) => change('profile', data),
          e.profile || {},
        ),
      ]),
      h('details', [
        h('summary', 'Withdraw catalog'),
        note(
          'Close this storefront and request relay removal of the stall and products. Shared profiles are retained. The relay can keep copies.',
        ),
        form('confirm', 'Request removal', (data) =>
          change('withdraw', { ...data, pubkey: e.pubkey }),
        ),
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
            (data) =>
              change('product', {
                ...data,
                product: p.id,
                expectedStock: p.quantity,
              }),
            {
              ...p,
              title: p.name,
              stock: p.quantity,
              image: p.images[0],
              categories: p.categories.join(', '),
            },
          ),
          h('details', [
            h('summary', 'Automatic Nostr reply'),
            note(
              'Send once per paid order containing this product. Leave blank to disable.',
            ),
            form(
              'text',
              'Save reply',
              (data) => change('reply-text', { ...data, product: p.id }),
              { text: e.replies?.[p.id] || '' },
            ),
          ]),
          ...(e.shipping || []).map((z) =>
            h('details', [
              h('summary', 'Shipping · ' + z.name),
              form(
                'extra:number:0',
                'Set zone price',
                (data) =>
                  change('surcharge', { ...data, zone: z.id, product: p.id }),
                { extra: p.shippingCosts?.[z.id] ?? p.extra },
              ),
              p.shippingCosts?.[z.id] !== undefined &&
                button('Use default shipping', () =>
                  change('surcharge', {
                    zone: z.id,
                    product: p.id,
                    inherit: true,
                  }),
                ),
            ]),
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
          h('details', [
            h('summary', 'Edit zone · ' + z.name),
            form(
              'name cost:number countries',
              'Save shipping zone',
              (data) => change('zone', { ...data, zone: z.id, previous: z }),
              { ...z, countries: z.countries.join(', ') },
            ),
          ]),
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
  if (o.status === 'archived')
    return card(
      h('strong', 'Archived order · ' + o.details.reference),
      note('Payment unverified · No stock reserved'),
      note(new Date(o.created * 1000).toLocaleString()),
      h('details', [h('summary', 'Original order'), detail(o.details)]),
    )
  const change = (actionName, data = {}) =>
    action({ action: actionName, id: o.parent, order: o.id, ...data })
  return card(
    h('strong', o.details?.name || o.details?.reference || o.id),
    note(o.status + ' · ' + o.amount + ' sats'),
    note('Order ' + o.id),
    ...(o.details?.items || []).map((line) =>
      note(
        line.quantity +
          ' × ' +
          line.name +
          ' · ' +
          (line.subtotal ?? (line.price + line.extra) * line.quantity) +
          ' ' +
          o.details.currency,
      ),
    ),
    o.tracking && note('Fulfillment · ' + o.tracking),
    o.details &&
      h('details', [
        h('summary', 'Customer and order details'),
        o.details.address && note(o.details.address),
        o.details.contact &&
          (typeof o.details.contact === 'string'
            ? note(o.details.contact)
            : detail(o.details.contact)),
        o.details.peer && note('Buyer key · ' + o.details.peer),
        note('Reference · ' + o.details.reference),
        o.details.shipping_id && note('Zone · ' + o.details.shipping_id),
        note('Total · ' + o.details.total + ' ' + o.details.currency),
      ]),
    o.delivery && note('Relay notification · ' + o.delivery),
    o.superseded?.length > 0 && [
      note('Replaced invoices · ' + o.superseded.length),
      h('details', [
        h('summary', 'Invoice history'),
        note('Superseded payment hashes'),
        detail(o.superseded),
        o.hash && note('Latest · ' + o.hash),
        o.paidHashes?.length && note('Settled · ' + o.paidHashes.join(', ')),
      ]),
    ],
    o.paidHashes?.length > 1 &&
      note(
        'Multiple payments received. Fulfill only once. Verify the extra payment with the buyer before arranging a refund.',
      ),
    (o.status === 'issuing' || (!o.hash && o.superseded?.length)) && [
      note(
        'Issuance interrupted. Match the source ID in the wallet before binding this invoice.',
      ),
      form('hash', 'Reconcile invoice', (data) => change('reconcile', data)),
    ],
    (['pending', 'released'].includes(o.status) ||
      (o.hash && o.superseded?.length > 0)) &&
      button('Check settlement', () => change('reconcile')),
    result.value?.order === o.id && note('Last check · ' + result.value.status),
    o.status === 'pending' && [
      h('details', [
        h('summary', 'Replace failed invoice'),
        note(
          'Check settlement first to detect expiry. Only definitively failed invoices can be replaced. The amount, stock reservation and receipt stay the same. Ask the buyer to refresh their receipt, or resend the new invoice through Nostr.',
        ),
        button('Issue replacement', () =>
          change('replace', { expectedHash: o.hash }),
        ),
      ]),
      button('Release failed order', () => change('release')),
    ],
    o.status === 'late' && [
      note(
        'Paid after release. Review availability before reserving this stock again.',
      ),
      button('Reserve for late payment', () => change('accept-late')),
    ],
    o.status === 'paid' &&
      form('tracking', 'Mark shipped', (data) => change('ship', data)),
    o.details?.peer &&
      ['pending', 'paid', 'shipped'].includes(o.status) &&
      button(o.status === 'pending' ? 'Resend invoice' : 'Send status', () =>
        change('notify'),
      ),
  )
}
function owner() {
  if (mailbox.value) return messages()
  if (archive.value) return historyPage()
  const { entries, orders } = page.value
  return [
    button('Refresh', reload),
    offset.value > 0 &&
      button('Previous', () => {
        offset.value -= 10
        return reload()
      }),
    Math.max(entries.length, orders.length) === 10 &&
      button('Next', () => {
        offset.value += 10
        return reload()
      }),
    h('div', { class: 'columns' }, [
      h('div', [
        card(
          h('details', { open: !entries.length }, [
            h('summary', 'New stall with first product'),
            note(
              'Leave the key blank to generate a merchant identity. A supplied test key is stored online in owner storage. Disable management request-body logging before import.',
            ),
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
const checkout = ref(null)
const warning = ref('')
const receiptUrl = () => origin + '/ext/' + app + '/r/' + checkout.value.id

async function saveCheckout(next) {
  checkout.value = next
  try {
    await request({
      action: next ? 'storage.local.set' : 'storage.local.remove',
      key: 'checkout',
      value: JSON.stringify(next),
    })
  } catch {
    warning.value =
      'Browser storage unavailable. Save your private receipt before paying.'
  }
}
async function poll() {
  clearTimeout(timer)
  const status = await call('/receipt/' + checkout.value.id)
  page.value = status
  if (status.status === 'pending') timer = setTimeout(() => run(poll), 3000)
}
async function recover() {
  if (!checkout.value.id) {
    const saved = await call('/submit/' + key, 'POST', {
      request: checkout.value.request,
      recoverOnly: true,
    })
    if (saved.status === 'absent') {
      await saveCheckout(null)
      await reload()
      warning.value =
        'No invoice was found. Review the cart before checking out again.'
      return
    }
    await saveCheckout({ id: saved.id })
  }
  view.value = 'receipt'
  page.value = {}
  await poll()
}
async function order(values) {
  if (checkout.value) return recover()
  if (
    !values.items.length ||
    values.items.some((i) => !Number.isInteger(i.quantity))
  )
    throw new Error('Choose a whole number of products.')
  const reference = crypto.randomUUID()
  // Persist the opaque reference before submitting, never shipping details.
  await saveCheckout({ request: reference })
  const sale = await call('/submit/' + key, 'POST', {
    ...values,
    request: reference,
  })
  await saveCheckout({ id: sale.id })
  await recover()
}
function receipt() {
  const s = page.value
  return card(
    h('h2', s.status || 'Checking payment'),
    s.amount && note(s.amount + ' sats'),
    s.status === 'pending' &&
      s.pr && [
        qr(s.pr),
        note('Pay with Lightning'),
        h('details', [h('summary', 'Invoice'), h('code', s.pr)]),
      ],
    (s.status === 'issuing' || (s.status === 'pending' && !s.pr)) &&
      note(
        'Invoice interrupted. Ask the merchant to reconcile this order before paying.',
      ),
    s.status === 'late' &&
      note(
        'Payment received after stock was released. Contact the merchant for fulfillment.',
      ),
    s.overpaid &&
      note(
        'More than one payment received. Contact the merchant about the extra payment.',
      ),
    s.status === 'failed' &&
      note(
        'Ask the merchant to replace the failed invoice. Check payment here for a replacement before paying.',
      ),
    s.status === 'released' &&
      note(
        'The invoice failed. Check your wallet before making a new purchase.',
      ),
    button('Check payment', poll),
    note('Private receipt link'),
    h('code', receiptUrl()),
    s.confirmation && h('h2', s.confirmation),
    s.tracking && note(s.tracking),
    key &&
      ['paid', 'shipped', 'released'].includes(s.status) &&
      button('New purchase', async () => {
        await saveCheckout(null)
        cart.value = {}
        view.value = 'public'
        await reload()
      }),
  )
}
const selectedZone = ref(null)
const cart = ref({})
function customerPage() {
  if (checkout.value)
    return card(
      note(
        'An earlier checkout needs review. Recover it before placing another order.',
      ),
      button('Recover checkout', recover),
    )
  const p = page.value
  const zone =
    p.shipping?.find((z) => z.id === selectedZone.value) ?? p.shipping?.[0]
  const shipping = (x) => (zone ? (x.shippingCosts?.[zone.id] ?? x.extra) : 0)
  const lines = (p.products || [])
    .map((x) => ({ product_id: x.id, quantity: cart.value[x.id] || 0 }))
    .filter((l) => l.quantity > 0)
  const unit = p.scale || 1
  const minor = (value) => Math.round(value * unit)
  const subtotal = (p.products || []).reduce(
    (sum, x) =>
      sum + (minor(x.price) + minor(shipping(x))) * (cart.value[x.id] || 0),
    0,
  )
  const price = subtotal / unit
  const total = (subtotal + minor(zone?.cost ?? 0)) / unit
  return [
    card(
      h('h2', p.title),
      note(p.description),
      p.profile && [
        h('strong', p.profile.display_name || p.profile.name),
        note(p.profile.about),
        note(p.profile.website),
      ],
      ...(p.products || []).map((x) =>
        h('article', { key: x.id }, [
          h('strong', x.name),
          note(x.description),
          note(x.price + ' ' + p.currency + ' · ' + x.quantity + ' left'),
          shipping(x) > 0 &&
            note('Shipping per item · ' + shipping(x) + ' ' + p.currency),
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
      note('Total · ' + total + ' ' + p.currency),
      form(
        'name contact' + (p.shipping?.length ? ' shipping_id address' : ''),
        'Create invoice',
        (v) => order({ ...v, items: lines, expectedTotal: total }),
        { shipping_id: zone?.id },
      ),
    ),
  ]
}
createApp({
  render: () =>
    h('main', [
      h('small', 'LNbits · Market Stalls'),
      h('h1', title),
      view.value === 'owner' && note(notice),
      warning.value && note(warning.value),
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
  if (!context.public) {
    page.value = await call('/dashboard')
    view.value = 'owner'
    return
  }
  key = context.routeParams?.id
  view.value = 'public'
  if (context.routeParams?.receipt) {
    checkout.value = { id: context.routeParams.receipt }
    return recover()
  }
  try {
    const saved = await request({
      action: 'storage.local.get',
      key: 'checkout',
    })
    if (saved.value) checkout.value = JSON.parse(saved.value)
  } catch {
    warning.value =
      'Browser storage unavailable. Save your private receipt before paying.'
  }
  if (checkout.value) return recover()
  page.value = await call('/view/' + key)
})
