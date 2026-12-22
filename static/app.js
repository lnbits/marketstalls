'use strict'
const { h, ref, createApp } = Vue
const { request, call, followTheme } = window.portBridge
const app = 'marketstalls',
  notice =
    'For testing, use an isolated FakeWallet and a test relay. Published catalogs are public.'
const origin = new URL(location.href).origin
const page = ref({}),
  busy = ref(false),
  error = ref(''),
  result = ref(null)
const view = ref('loading'),
  offset = ref(0)
let key, timer
const url = (id) => origin + '/ext/' + app + '/p/' + id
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
const tab = ref('Orders'),
  selected = ref(''),
  modal = Vue.shallowRef(null),
  search = ref(''),
  paid = ref('All'),
  shipped = ref('All'),
  customerFilter = ref('All')
const tabs = {
  Orders: 'receipt_long',
  Merchant: 'person',
  Shipping: 'local_shipping',
  Stalls: 'store',
  Products: 'inventory_2',
}
const current = () =>
  page.value.entries.find((e) => e.id === selected.value) ||
  page.value.entries[0]
const div = (cls, ...content) => h('div', { class: cls }, content)
const heading = (text) => div('text-h6', text)
const row = (...items) => div('row items-center q-gutter-sm', ...items)
const section = (...items) => h(Quasar.QCardSection, {}, () => items)
const panel = (...items) => h(Quasar.QCard, {}, () => items)
const card = (...items) => panel(section(...items))
const button = (label, fn, props = {}) =>
  h(Quasar.QBtn, {
    label,
    color: 'primary',
    unelevated: true,
    disable: busy.value,
    onClick: () => run(fn),
    ...props,
  })
const icon = (name, label, fn, color = 'primary') =>
  button(undefined, fn, {
    icon: name,
    'aria-label': label,
    title: label,
    round: true,
    flat: true,
    dense: true,
    color,
  })
const badge = (label, color = 'grey') => h(Quasar.QBadge, { label, color })
const line = () => h(Quasar.QSeparator)
function open(title, body) {
  error.value = ''
  modal.value = { title, body }
}
function close() {
  modal.value = null
  error.value = ''
}
const alertBox = () =>
  error.value &&
  h('aside', { role: 'alert', class: 'text-negative q-pa-sm' }, error.value)
function dialog() {
  const d = modal.value
  return (
    d &&
    h(
      Quasar.QDialog,
      {
        modelValue: true,
        position: 'top',
        persistent: busy.value,
        'onUpdate:modelValue': close,
      },
      () =>
        h(Quasar.QCard, { class: 'editor-card q-pa-lg' }, () => [
          div(
            'row justify-between items-center q-mb-md',
            heading(d.title),
            icon('close', 'Close', close, 'grey'),
          ),
          alertBox(),
          d.body(),
        ]),
    )
  )
}
function choose(label, options, value, update) {
  return h(Quasar.QSelect, {
    class: 'col',
    label,
    options,
    modelValue: value,
    'onUpdate:modelValue': update,
    disable: busy.value,
  })
}
function table(headers, rows) {
  return h(
    Quasar.QMarkupTable,
    { flat: true, dense: true, wrapCells: true },
    () => [
      h(
        'thead',
        h(
          'tr',
          headers.map((t) => h('th', { class: 'text-left' }, t)),
        ),
      ),
      h(
        'tbody',
        rows.length
          ? rows.map((cells) =>
              h(
                'tr',
                cells.map((c) => h('td', { class: 'text-left' }, [c])),
              ),
            )
          : [
              h(
                'tr',
                h('td', { colspan: headers.length }, 'No data available'),
              ),
            ],
      ),
    ],
  )
}
const labels = {
  title: 'Name',
  price: 'Price',
  stock: 'Quantity',
  relayProvider: 'Relay provider',
  relay: 'Relay (wss://)',
  currency: 'Unit',
  wallet: 'Wallet',
  importKey: 'Private Key (hex or nsec)',
  signedEvent: 'Signed NIP-04 order event JSON',
  extra: 'Per-unit shipping',
  image: 'Image URL',
  categories: 'Categories, comma separated',
  countries: 'Countries, comma separated',
  cost: 'Cost of shipping',
  shipping_id: 'Shipping zone',
  address: 'Shipping address',
  tracking: 'Shipping Message',
  hash: 'Incoming payment hash',
  peer: 'Customer public key (hex)',
  label: 'Private customer label',
  text: 'Send a direct message when paid',
  display_name: 'Display Name',
  picture: 'Profile Picture URL',
  banner: 'Banner Image URL',
  nip05: 'NIP-05 Identifier',
  lud16: 'Lightning Address (lud16)',
  confirm: 'Type REMOVE to confirm',
}
// Keep edit buffers local to the mounted dialog. Never put imported secrets in page state.
const Editor = {
  props: ['fields', 'submit', 'save', 'initial'],
  setup(props) {
    const values = Vue.reactive({})
    const inputs = props.fields.split(' ').map((item) => {
      const [name, type = 'text', fallback = ''] = item.split(':')
      const options =
        type === 'wallet'
          ? page.value.wallets
              .filter((w) => w.type === 'lightning')
              .map((w) => [w.id, w.name])
          : name === 'shipping_id'
            ? page.value.shipping.map((z) => [
                z.id,
                z.name + ' · ' + z.cost + ' ' + page.value.currency,
              ])
            : name === 'relayProvider'
              ? [
                  ['direct', 'Direct relay'],
                  ['multirelay', 'MultiRelay'],
                ]
              : null
      values[name] = props.initial[name] ?? options?.[0]?.[0] ?? fallback
      return () => {
        if (name === 'relay' && values.relayProvider === 'multirelay')
          return note(
            'Use the shared upstream relays configured in MultiRelay.',
          )
        const label = labels[name] || name[0].toUpperCase() + name.slice(1)
        const attrs = {
          name,
          label,
          modelValue: values[name],
          disable: busy.value,
          'onUpdate:modelValue': (v) => {
            values[name] = v
            if (name === 'shipping_id') selectedZone.value = v
          },
        }
        if (options)
          return h(Quasar.QSelect, {
            ...attrs,
            options: options.map(([value, label]) => ({ value, label })),
            mapOptions: true,
            emitValue: true,
            filled: true,
            dense: true,
          })
        return h(Quasar.QInput, {
          ...attrs,
          type: ['description', 'about', 'signedEvent'].includes(name)
            ? 'textarea'
            : type,
          autogrow: ['description', 'about', 'signedEvent'].includes(name),
          filled: true,
          dense: true,
          autocomplete: 'off',
          required:
            'title wallet price stock relay currency name cost address hash peer message confirm importKey signedEvent extra'
              .split(' ')
              .includes(name),
          ...(type === 'number'
            ? { min: 0, step: name === 'stock' ? 1 : 0.001 }
            : {}),
        })
      }
    })
    async function submit() {
      const data = { ...values }
      if (data.relayProvider === 'multirelay') delete data.relay
      for (const field of props.fields.split(' ')) {
        const [name, kind] = field.split(':')
        if (kind === 'number') data[name] = Number(data[name])
      }
      if ('importKey' in values) values.importKey = ''
      await props.save(data)
    }
    return () =>
      h('div', { class: 'q-gutter-y-md' }, [
        ...inputs.map((input) => input()),
        div(
          'row justify-between',
          button(props.submit, () => {}, {
            onClick: (event) => {
              for (const field of event.currentTarget.parentElement.parentElement.querySelectorAll(
                'input,textarea',
              ))
                if (!field.reportValidity()) return
              run(submit)
            },
          }),
          modal.value && button('Cancel', close, { flat: true, color: 'grey' }),
        ),
      ])
  },
}
function form(fields, submit, save, initial = {}) {
  return h(Editor, { key: submit, fields, submit, save, initial })
}
function edit(title, fields, submit, handler, initial = {}, hint = '') {
  open(title, () => [
    hint && note(hint),
    form(
      fields,
      submit,
      async (data) => {
        await handler(data)
        close()
      },
      initial,
    ),
  ])
}
function change(e, name, data = {}) {
  return action({ action: name, id: e.id, ...data })
}
function createStall(mode, e) {
  const linked = mode === 'New Stall'
  const fields =
    'title description wallet:wallet currency:text:SAT relayProvider relay:url price:number:100 stock:number:10'
  const imports = mode === 'Import Key'
  edit(
    mode,
    (imports ? 'importKey:password ' : '') + fields,
    linked ? 'Create linked stall' : 'Create Merchant',
    async (data) => {
      await action({
        ...data,
        action: 'create',
        origin,
        ...(linked ? { merchant: e.merchant || e.id } : {}),
      })
      tab.value = 'Stalls'
    },
    linked
      ? { wallet: e.wallet, relayProvider: e.relayProvider, relay: e.relay }
      : {},
    (linked
      ? 'Share this merchant’s identity and profile. '
      : imports
        ? 'Use a disposable key. Disable request-body logging before import. '
        : 'LNbits will generate a new key and store it online. ') +
      'Your first product uses the stall name and description. Set its price and quantity below.',
  )
}
function welcome() {
  return panel(
    section(
      div('text-h4', 'Welcome to Nostr Market!'),
      'In Nostr Market, merchant and customer communicate via NOSTR relays. Use an isolated FakeWallet and a test relay. Published catalogs are public.',
    ),
    section(
      div('text-h4', 'Terms'),
      h(
        'ul',
        [
          ['merchant', 'seller of products with a NOSTR key pair'],
          ['customer', 'buyer of products'],
          ['product', 'item for sale by the merchant'],
          [
            'stall',
            'list of products controlled by a merchant who can have multiple stalls',
          ],
          [
            'marketplace',
            'client software for searching stalls and purchasing products',
          ],
        ].map(([term, text]) => h('li', [h('b', term), ' - ' + text])),
      ),
    ),
    section(
      div(
        'row justify-between q-gutter-y-sm',
        button('Import Key', () => createStall('Import Key')),
        button('Generate New Key', () => createStall('Generate New Key'), {
          color: 'green',
        }),
      ),
    ),
  )
}
function share(e) {
  open('Marketplace', () => [note(url(e.id)), qr(url(e.id))])
}
function merchant(e) {
  const p = e.profile || {}
  return div(
    'row q-col-gutter-md',
    div(
      'col-12 col-md-8',
      panel(
        section(
          div('text-subtitle1 q-mb-md', 'Merchant Profile'),
          row(
            button(
              'Keys',
              () =>
                open('Nostr Keys', () => [
                  note('Public Key (hex)'),
                  h('code', e.pubkey),
                  note('Private keys stay in owner storage.'),
                ]),
              { icon: 'key', outline: true },
            ),
            e.active &&
              button(
                'Edit Profile',
                () =>
                  edit(
                    'Edit Profile',
                    'name display_name about picture:url banner:url website:url nip05 lud16',
                    'Save profile',
                    (data) => change(e, 'profile', data),
                    p,
                    'Changes apply to every stall sharing this identity.',
                  ),
                { icon: 'edit' },
              ),
            button(
              e.active ? 'Orders On' : 'Orders Off',
              () => change(e, 'toggle'),
              {
                color: e.active ? 'green' : 'grey',
                icon: 'power_settings_new',
              },
            ),
            button('Marketplace', () => share(e), {
              icon: 'store',
              outline: true,
            }),
          ),
        ),
        div('q-mx-md bg-grey-3 rounded-borders banner'),
        div(
          'row q-mx-lg profile',
          h(Quasar.QAvatar, { size: '100px', color: 'dark' }, () =>
            h(Quasar.QIcon, { name: 'person', size: '48px', color: 'white' }),
          ),
          div(
            'col q-pl-md q-pt-xl',
            heading(p.display_name || p.name || 'Unnamed merchant'),
            note(p.about),
            note(p.website),
            note(p.nip05),
            note(p.lud16),
          ),
        ),
        section(
          note(e.pubkey),
          note(relayLabel(e)),
          e.active && button('Edit relay provider', () => editRelay(e)),
        ),
      ),
    ),
    div(
      'col-12 col-md-4 q-gutter-y-md',
      button('Import Key', () => createStall('Import Key'), { outline: true }),
      button('Generate New Key', () => createStall('Generate New Key'), {
        color: 'green',
      }),
    ),
  )
}
function restore(e) {
  open('Restore relay history', () => [
    note(
      'Import signed snapshots and encrypted orders without publishing, invoicing or reserving stock. Disconnect to stop.',
    ),
    note(e.restoreState),
    e.restorePartial &&
      note('Partial history. Review missing orders with the customer.'),
    row(
      button('Start history sync', async () => {
        await change(e, 'restore-history')
        close()
      }),
      button('View merchant history', async () => {
        await openHistory(e)
        open('Merchant history', historyPage)
      }),
    ),
    line(),
    heading('Restore an old order'),
    note('Read-only. Payment unverified. No stock reserved.'),
    form('signedEvent', 'Restore order', async (data) => {
      await change(e, 'restore-order', data)
      close()
    }),
  ])
}
function relayLabel(e) {
  return e.relayProvider === 'multirelay'
    ? 'MultiRelay'
    : 'Direct relay · ' + e.relay
}
function editRelay(e) {
  edit(
    'Edit relay provider',
    'relayProvider relay:url',
    'Save relay provider',
    (data) => change(e, 'edit', data),
    e,
    'Changing provider reconnects this stall if scheduled. Publish the catalog again to share it on the new relays.',
  )
}
function connection(e) {
  const enabled = e?.active
  const status = e?.upstreamError
    ? 'offline'
    : e?.subscription || 'disconnected'
  const publish = () =>
    open('Publish NIP-15', () => [
      note(
        'The stall and products will be public on ' +
          relayLabel(e) +
          '. The relay may retain copies.',
      ),
      button(
        e.withdrawn ? 'Republish and reopen' : 'Connect and publish',
        async () => {
          await change(e, 'connect')
          close()
        },
      ),
    ])
  return card(
    e &&
      row(
        h(
          'strong',
          e.relayProvider === 'multirelay' ? 'MultiRelay' : 'Direct relay',
        ),
        badge(status, status === 'active' ? 'green' : 'grey'),
        icon('refresh', 'Refresh connection', reload),
      ),
    e?.upstreamError && note(e.upstreamError),
    e?.relayError && note(e.relayError),
    div(
      'row items-center justify-between q-gutter-y-sm',
      button(
        'Connect',
        () =>
          open('Nostr connection', () => [
            note(relayLabel(e)),
            note('Subscription · ' + status),
            e.upstreamError ? note(e.upstreamError) : null,
            e.relayError ? note('Relay response · ' + e.relayError) : null,
            note('Connecting publishes this catalog.'),
            row(
              button('Connect and publish', publish),
              button('Disconnect', async () => {
                await change(e, 'disconnect')
                close()
              }),
            ),
          ]),
        {
          icon: 'sync',
          iconRight: 'arrow_drop_down',
          disable: !enabled || busy.value,
          color: status === 'active' ? 'green' : 'red',
        },
      ),
      button(
        'Publish',
        () =>
          open('Publishing', () => [
            note(
              e.title +
                ' · ' +
                (e.withdrawn ? 'withdrawn' : e.catalogState || 'unpublished'),
            ),
            row(
              button('Publish NIP-15', publish),
              button('Restore relay history', () => restore(e)),
              button(
                'Withdraw catalog',
                () =>
                  edit(
                    'Withdraw catalog',
                    'confirm',
                    'Request removal',
                    (data) =>
                      change(e, 'withdraw', { ...data, pubkey: e.pubkey }),
                    {},
                    'Close checkout and request removal. Relays may keep copies. Shared profiles are retained.',
                  ),
                { color: 'negative', flat: true },
              ),
            ),
          ]),
        {
          icon: 'publish',
          iconRight: 'arrow_drop_down',
          disable: !enabled || busy.value,
        },
      ),
    ),
    e &&
      div(
        'text-caption q-mt-sm',
        e.title +
          ' · ' +
          (e.subscription || 'disconnected') +
          ' · ' +
          (e.withdrawn ? 'withdrawn' : e.catalogState || 'unpublished'),
        icon('refresh', 'Refresh', reload),
      ),
  )
}
function toolbar(e, label, add) {
  return div(
    'row justify-end items-center q-gutter-sm q-mb-md',
    h(
      Quasar.QInput,
      {
        dense: true,
        placeholder: 'Search by name…',
        class: 'search',
        modelValue: search.value,
        'onUpdate:modelValue': (v) => (search.value = v),
      },
      { prepend: () => h(Quasar.QIcon, { name: 'search' }) },
    ),
    label !== 'Shipping Zone' &&
      button('Restore ' + label, () => restore(e), {
        icon: 'restore',
        outline: true,
        disable: !e.active || busy.value,
      }),
    button('New ' + label, add, {
      icon: 'add',
      disable: !e.active || busy.value,
    }),
  )
}
const matches = (...fields) =>
  fields.join(' ').toLowerCase().includes(search.value.trim().toLowerCase())
function confirmAction(title, text, handler) {
  open(title, () => [
    note(text),
    row(
      button(
        title,
        async () => {
          await handler()
          close()
        },
        { color: 'negative' },
      ),
      button('Cancel', close, { flat: true }),
    ),
  ])
}
function stalls(e) {
  return [
    toolbar(e, 'Stall', () => createStall('New Stall', e)),
    table(
      ['Name', 'Currency', 'Description', 'Shipping Zones', 'Actions'],
      page.value.entries
        .filter((s) => matches(s.title, s.currency))
        .map((s) => [
          s.title,
          s.currency,
          s.description,
          s.shipping.map((z) => z.name).join(', '),
          row(
            s.active &&
              icon('edit', 'Edit stall', () =>
                edit(
                  'Edit stall',
                  'title description relayProvider relay:url',
                  'Update Stall',
                  (data) => change(s, 'edit', data),
                  s,
                ),
              ),
            icon('inventory_2', 'View products', () => {
              selectStall(s)
              switchTab('Products')
            }),
            icon('qr_code', 'Share catalog', () => share(s)),
            icon(
              s.active ? 'pause' : 'play_arrow',
              s.active ? 'Pause' : 'Resume',
              () => change(s, 'toggle'),
              s.active ? 'negative' : 'positive',
            ),
          ),
        ]),
    ),
  ]
}
function zones(e) {
  function zone(z) {
    edit(
      z ? 'Edit shipping zone' : 'New Shipping Zone',
      'name countries cost:number:0',
      z ? 'Save shipping zone' : 'Add zone',
      (data) =>
        change(e, 'zone', z ? { ...data, zone: z.id, previous: z } : data),
      z ? { ...z, countries: z.countries.join(', ') } : {},
      e.title + ' · ' + e.currency,
    )
  }
  return [
    toolbar(e, 'Shipping Zone', () => zone()),
    table(
      ['Name', 'Countries', 'Cost', 'Currency', 'Actions'],
      e.shipping
        .filter((z) => matches(z.name, ...z.countries))
        .map((z) => [
          z.name,
          z.countries.join(', '),
          z.cost,
          e.currency,
          e.active &&
            row(
              icon('edit', 'Edit zone', () => zone(z)),
              icon(
                'delete',
                'Remove zone',
                () =>
                  confirmAction('Remove zone', z.name, () =>
                    change(e, 'remove-zone', { zone: z.id }),
                  ),
                'negative',
              ),
            ),
        ]),
    ),
  ]
}
function products(e) {
  function product(p) {
    edit(
      p ? 'Edit product' : 'New Product',
      'title description price:number stock:number extra:number:0 categories image:url',
      p ? 'Update Product' : 'Add product',
      (data) =>
        change(
          e,
          'product',
          p ? { ...data, product: p.id, expectedStock: p.quantity } : data,
        ),
      p
        ? {
            ...p,
            title: p.name,
            stock: p.quantity,
            image: p.images[0],
            categories: p.categories.join(', '),
          }
        : {},
      e.title +
        ' · ' +
        e.currency +
        ' · HTTPS images appear in external Nostr clients.',
    )
  }
  function costs(p) {
    open('Custom shipping cost', () =>
      e.shipping.map((z) =>
        section(
          heading(z.name),
          form(
            'extra:number:0',
            'Set zone price',
            async (data) => {
              await change(e, 'surcharge', {
                ...data,
                zone: z.id,
                product: p.id,
              })
              close()
            },
            { extra: p.shippingCosts?.[z.id] ?? p.extra },
          ),
          p.shippingCosts?.[z.id] !== undefined &&
            button(
              'Use default shipping',
              async () => {
                await change(e, 'surcharge', {
                  zone: z.id,
                  product: p.id,
                  inherit: true,
                })
                close()
              },
              { flat: true },
            ),
        ),
      ),
    )
  }
  return [
    toolbar(e, 'Product', () => product()),
    table(
      ['Name', 'Stall', 'Price', 'Quantity', 'Actions'],
      e.products
        .filter((p) => matches(p.name, ...p.categories, e.title))
        .map((p) => [
          p.name,
          e.title,
          p.price + ' ' + e.currency,
          p.active ? p.quantity : badge('Retired'),
          e.active &&
            row(
              icon('edit', 'Edit product', () => product(p)),
              icon('chat', 'Automatic Nostr reply', () =>
                edit(
                  'Automatic Nostr reply',
                  'text',
                  'Save reply',
                  (data) => change(e, 'reply-text', { ...data, product: p.id }),
                  { text: e.replies?.[p.id] || '' },
                  'Send once per paid order. Leave blank to disable.',
                ),
              ),
              e.shipping.length > 0 &&
                icon('local_shipping', 'Custom shipping cost', () => costs(p)),
              p.active &&
                icon(
                  'delete',
                  'Retire product',
                  () =>
                    confirmAction('Retire product', p.name, () =>
                      change(e, 'retire', { product: p.id }),
                    ),
                  'negative',
                ),
            ),
        ]),
    ),
  ]
}
function orders(e) {
  const all = page.value.orders
  const buyer = (o) => o.details?.peer || o.details?.name || ''
  const ternary = (label, filter) =>
    choose(label, ['All', 'Yes', 'No'], filter.value, (v) => (filter.value = v))
  const bool = (v) => (v ? 'Yes' : 'No')
  const visible = all.filter(
    (o) =>
      (customerFilter.value === 'All' || buyer(o) === customerFilter.value) &&
      (paid.value === 'All' ||
        paid.value === bool(['paid', 'shipped', 'late'].includes(o.status))) &&
      (shipped.value === 'All' ||
        shipped.value === bool(o.status === 'shipped')),
  )
  return [
    section(heading('Orders')),
    line(),
    section(
      div(
        'row items-end q-col-gutter-md q-mb-md filters',
        choose(
          'Customer',
          ['All', ...new Set(all.map(buyer).filter(Boolean))],
          customerFilter.value,
          (v) => (customerFilter.value = v),
        ),
        ternary('Paid', paid),
        ternary('Shipped', shipped),
        button('Load Orders', reload, { outline: true, color: undefined }),
        e?.active && icon('restore', 'Restore Orders', () => restore(e)),
      ),
      table(
        [
          '',
          'Order ID',
          'Total Sats',
          'Total Fiat',
          'Paid',
          'Shipped',
          'Customer',
          'Created At',
        ],
        visible.map((o) => [
          button(
            undefined,
            () =>
              open('Order details', () =>
                record(page.value.orders.find((x) => x.id === o.id) || o),
              ),
            {
              icon: 'add',
              round: true,
              dense: true,
              size: 'sm',
              'aria-label': 'Open order ' + o.id,
            },
          ),
          o.id.slice(0, 8),
          o.amount,
          o.details?.currency === 'SAT' ? '—' : o.details?.total,
          badge(
            o.status,
            ['paid', 'shipped'].includes(o.status) ? 'positive' : 'grey',
          ),
          badge(
            bool(o.status === 'shipped'),
            o.status === 'shipped' ? 'positive' : 'grey',
          ),
          o.details?.name || buyer(o).slice(0, 10),
          new Date(o.created * 1000).toLocaleString(),
        ]),
      ),
    ),
  ]
}
function switchTab(name) {
  search.value = ''
  tab.value = name
}
function selectStall(s) {
  if (s.id === current()?.id) return
  selected.value = s.id
  mailbox.value = null
  search.value = ''
}
function inbox(e) {
  const box = mailbox.value
  return panel(
    section(
      div(
        'row items-center text-grey q-gutter-sm',
        h(Quasar.QIcon, { name: 'chat', size: 'sm' }),
        'Messages',
        div('col'),
        icon('refresh', 'Refresh messages', () =>
          openMailbox(e, box?.peer, box?.offset),
        ),
      ),
    ),
    line(),
    section(
      box?.peer
        ? messages()
        : [
            row(
              h(Quasar.QSelect, {
                class: 'col',
                label: 'Select Customer',
                disable: busy.value,
                options: box?.customers || [],
                optionLabel: (c) =>
                  (c.label || c.peer) +
                  (c.unread ? ' · ' + c.unread + ' new' : ''),
                modelValue: null,
                'onUpdate:modelValue': (c) => run(() => openMailbox(e, c.peer)),
              }),
              button('Add', () =>
                edit(
                  'Add customer',
                  'peer label',
                  'Save customer',
                  async (data) => {
                    await call('/manage', 'POST', {
                      action: 'customer',
                      id: e.id,
                      ...data,
                    })
                    await openMailbox(e)
                  },
                ),
              ),
            ),
            box?.offset > 0 &&
              button('Previous', () => openMailbox(e, '', box.offset - 10)),
            box?.customers?.length === 10 &&
              button('Next', () => openMailbox(e, '', box.offset + 10)),
            div('chat-space'),
            h(Quasar.QInput, {
              outlined: true,
              dense: true,
              disable: true,
              label: 'Message',
            }),
          ],
    ),
  )
}
function owner() {
  const { entries, orders: records } = page.value
  const e = current()
  const panels = {
    Orders: orders,
    Shipping: zones,
    Merchant: merchant,
    Stalls: stalls,
    Products: products,
  }
  const move = async (n) => {
    offset.value += n
    try {
      await reload()
    } catch (err) {
      offset.value -= n
      throw err
    }
    selectStall(page.value.entries[0] || {})
    customerFilter.value = 'All'
    switchTab('Orders')
  }
  return div(
    'row q-col-gutter-md',
    div(
      'col-12 col-md-7 col-lg-8 q-gutter-y-md',
      !e && !offset.value
        ? welcome()
        : panel(
            h(
              Quasar.QTabs,
              {
                modelValue: tab.value,
                'onUpdate:modelValue': switchTab,
                align: 'left',
                activeColor: 'primary',
                indicatorColor: 'primary',
                class: 'text-grey',
              },
              () =>
                Object.entries(tabs).map(([name, icon]) =>
                  h(Quasar.QTab, {
                    name,
                    icon,
                    label: name,
                    disable: !e && name !== 'Orders',
                  }),
                ),
            ),
            line(),
            div('q-pa-md', panels[tab.value](e)),
          ),
      row(
        offset.value > 0 && button('Previous', () => move(-10)),
        Math.max(entries.length, records.length) === 10 &&
          button('Next', () => move(10)),
      ),
    ),
    div(
      'col-12 col-md-5 col-lg-4 q-gutter-y-md',
      entries.length > 1 &&
        card(
          h(Quasar.QSelect, {
            label: 'Stall',
            dense: true,
            modelValue: e,
            options: entries,
            optionLabel: 'title',
            'onUpdate:modelValue': selectStall,
            disable: busy.value,
          }),
        ),
      connection(e),
      e?.active && inbox(e),
      panel(
        h(
          Quasar.QExpansionItem,
          { icon: 'info', label: 'Details', headerClass: 'text-grey' },
          () =>
            section(
              heading('Nostr Market'),
              note(notice),
              note(
                'Use Publish to sync a catalog or restore relay history. Messages are encrypted in transit and stored on the server.',
              ),
            ),
        ),
      ),
    ),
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
  if (data.action === 'create') {
    selectStall(res)
  }
}

const mailbox = ref(null)
Vue.watch(
  () => (view.value === 'owner' && current()?.active ? current().id : null),
  async (id) => {
    mailbox.value = null
    if (!id) return
    try {
      await openMailbox(current())
    } catch (e) {
      if (current()?.id === id) error.value = e.message
    }
  },
)
async function openMailbox(stall, peer = '', offset = 0) {
  const page = await call('/manage', 'POST', {
    action: peer ? 'thread' : 'customers',
    id: stall.id,
    peer,
    offset,
  })
  if (current()?.id !== stall.id || !current()?.active) return
  mailbox.value = { stall, peer, offset, ...page }
}

function messages() {
  const { stall, customer, peer, messages, offset } = mailbox.value
  async function post(action, data) {
    await call('/manage', 'POST', { action, id: stall.id, peer, ...data })
    await openMailbox(stall, peer)
  }
  return [
    row(
      icon('arrow_back', 'Customers', () => openMailbox(stall)),
      heading(customer.label || 'Conversation'),
      button(
        'Client Orders',
        () => {
          customerFilter.value = peer
          switchTab('Orders')
        },
        { flat: true },
      ),
    ),
    div('text-caption', peer),
    customer.publicProfile && [
      h(
        'strong',
        customer.publicProfile.display_name || customer.publicProfile.name,
      ),
      note(customer.publicProfile.about),
    ],
    customer.profileState && note(customer.profileState),
    icon('edit', 'Edit label', () =>
      edit(
        'Customer label',
        'label',
        'Save customer',
        (data) => post('customer', data),
        { label: customer.label },
      ),
    ),
    button(
      'Refresh public profile',
      () =>
        confirmAction(
          'Request public profile',
          'Request this public key from the connected relay. Refresh messages to check for a reply.',
          () => post('refresh-profile', {}),
        ),
      { flat: true },
    ),
    row(
      offset > 0 &&
        button('Previous', () => openMailbox(stall, peer, offset - 10)),
      messages.length === 10 &&
        button('Next', () => openMailbox(stall, peer, offset + 10)),
    ),
    div(
      'chat-box',
      ...[...messages].reverse().map((m) =>
        div(
          'q-my-md',
          h(Quasar.QChatMessage, {
            name: m.incoming ? 'Customer' : 'Merchant',
            text: [m.message],
            stamp:
              new Date(m.created * 1000).toLocaleString() + ' · ' + m.delivery,
            sent: !m.incoming,
          }),
          m.order && note('Order ' + m.order),
          m.delivery === 'review order' &&
            div(
              'text-negative',
              m.orderError || 'Processing interrupted.',
              note(
                'Check Client Orders and the wallet before requesting a new checkout.',
              ),
            ),
          !m.incoming &&
            ['rejected', 'uncertain', 'awaiting relay'].includes(m.delivery) &&
            button('Resend message', () =>
              confirmAction(
                'Resend message',
                'The customer may already have this message.',
                () => post('resend', { messageId: m.id }),
              ),
            ),
        ),
      ),
    ),
    div(
      'text-caption q-mb-sm',
      'NIP-04 messages are encrypted in transit. LNbits stores readable copies.',
    ),
    h('div', { key: peer + customer.sequence }, [
      form('message', 'Send encrypted message', (v) => post('send', v)),
    ]),
  ]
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
    close()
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
              close()
            }),
          ]),
      ]),
    ),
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
        inCart.value = false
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
  const count = lines.reduce((n, x) => n + x.quantity, 0)
  const quantity = (x) =>
    h(Quasar.QInput, {
      type: 'number',
      label: 'Quantity for ' + x.name,
      dense: true,
      min: 0,
      max: Math.min(1000, x.quantity),
      modelValue: cart.value[x.id] || 0,
      'onUpdate:modelValue': (v) => {
        const n = Number(v)
        cart.value[x.id] =
          Number.isInteger(n) && n >= 0 && n <= Math.min(1000, x.quantity)
            ? n
            : 0
      },
    })
  const products = p.products || []
  const summary = () => [
    note('Subtotal · ' + price + ' ' + p.currency),
    zone && note(zone.name + ' · ' + zone.cost + ' ' + p.currency),
    heading('Total · ' + total + ' ' + p.currency),
  ]

  const header = [
    row(
      div('market-icon'),
      h(
        Quasar.QInput,
        {
          class: 'col',
          dense: true,
          rounded: true,
          outlined: true,
          placeholder: 'Filter products',
          modelValue: search.value,
          'onUpdate:modelValue': (v) => {
            search.value = v
            inCart.value = false
          },
        },
        { append: () => h(Quasar.QIcon, { name: 'search' }) },
      ),
      icon('store', 'Stall details', () =>
        open(p.title, () => [
          note(p.description),
          note(p.profile?.about),
          note(p.profile?.website),
          note(p.pubkey),
        ]),
      ),
      button(String(count), () => (inCart.value = true), {
        icon: 'shopping_cart',
        flat: true,
        'aria-label': 'Shopping cart',
      }),
    ),
    div('cover rounded-borders'),
    row(
      button(p.title, () => (inCart.value = false), {
        icon: 'home',
        flat: true,
        color: undefined,
      }),
      inCart.value && ' / Shopping cart',
      div('col'),
      p.profile && h('strong', p.profile.display_name || p.profile.name),
    ),
    line(),
  ]
  if (inCart.value)
    return div(
      'market',
      ...header,
      panel(
        section(
          div(
            'row items-center justify-between',
            heading('Shopping cart'),
            button('Clear cart', () => (cart.value = {}), {
              flat: true,
              color: 'negative',
            }),
          ),
        ),
        line(),
        ...products
          .filter((x) => cart.value[x.id])
          .map((x) =>
            section(
              row(
                div('col', x.name, note(x.price + ' ' + p.currency)),
                div('col', quantity(x)),
                icon(
                  'delete',
                  'Remove ' + x.name,
                  () => (cart.value[x.id] = 0),
                ),
              ),
              shipping(x) > 0 &&
                note('Shipping per item · ' + shipping(x) + ' ' + p.currency),
            ),
          ),
        line(),
        section(
          count
            ? div(
                'row q-col-gutter-md',
                div(
                  'col-12 col-sm-6',
                  ...summary(),
                  badge('Lightning Network', 'teal'),
                ),
                div(
                  'col-12 col-sm-6',
                  form(
                    'name contact' +
                      (p.shipping?.length ? ' shipping_id address' : ''),
                    'Create invoice',
                    (v) => order({ ...v, items: lines, expectedTotal: total }),
                    { shipping_id: zone?.id },
                  ),
                ),
              )
            : note('Your cart is empty.'),
        ),
      ),
      button('Continue shopping', () => (inCart.value = false), {
        icon: 'arrow_back',
        flat: true,
      }),
    )
  return div(
    'market',
    ...header,
    div(
      'row q-col-gutter-md',
      ...products
        .filter((x) => matches(x.name, x.description, ...x.categories))
        .map((x) =>
          div(
            'col-12 col-sm-6 col-md-3',
            panel(
              div(
                'product-image',
                h(Quasar.QIcon, {
                  size: '48px',
                  name: 'image',
                  color: 'grey-5',
                }),
              ),
              section(
                div(
                  'row justify-end',
                  button(
                    undefined,
                    () => (cart.value[x.id] = (cart.value[x.id] || 0) + 1),
                    {
                      icon: 'shopping_cart',
                      round: true,
                      size: 'lg',
                      color: 'blue',
                      'aria-label': 'Add ' + x.name + ' to cart',
                      disable:
                        busy.value ||
                        (cart.value[x.id] || 0) >= Math.min(1000, x.quantity),
                    },
                  ),
                ),
                div('text-subtitle2', x.name),
                row(
                  h('strong', x.price + ' ' + p.currency),
                  div('text-positive', x.quantity + ' left'),
                ),
                note(x.description),
                quantity(x),
              ),
              line(),
              button(
                'View Details',
                () =>
                  open(x.name, () => [
                    note(x.description),
                    note(x.categories.join(', ')),
                    ...x.images.map((image) => note(image)),
                    note(x.price + ' ' + p.currency),
                    quantity(x),
                  ]),
                { flat: true },
              ),
            ),
          ),
        ),
    ),
    count > 0 &&
      card(
        ...summary(),
        button('Checkout', () => (inCart.value = true), {
          icon: 'shopping_cart',
        }),
      ),
  )
}
const inCart = ref(false)
createApp({
  render: () =>
    h('main', { class: view.value === 'public' ? 'public-page' : '' }, [
      dialog(),

      warning.value && note(warning.value),
      !modal.value && alertBox(),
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
