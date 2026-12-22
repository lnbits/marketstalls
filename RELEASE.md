# Market Stalls 0.3.0 development prerelease

The merchant interface restores the Orders, Merchant, Shipping, Stalls and Products tabs, a customer conversation panel and Quasar dialogs. The storefront uses the original Nostr Market cover and a separate cart.

The sandbox blocks remote images and direct browser relay connections. Catalog URLs remain available to Nostr clients. The public page shows one merchant stall per link. Checkout uses the existing Lightning flow. Keys stay in owner storage. Merchant creation includes the first stall and product.

This [Nostr Market](https://github.com/lnbits/nostrmarket) migration supports several stalls per merchant, shared profiles and resumable relay history. Verified merchant snapshots and archived orders stay separate from inventory and settlement. Review a restored profile before applying it.

Merchants can replace a definitively failed or expired invoice without changing the order, amount or stock hold. Check settlement first. A late invoice can settle the order only once. Review extra payments with the buyer and arrange refunds manually. Never replace an invoice whose outcome is unknown.

No new permissions. No new storage migrations since 0.2.0. Existing stalls, keys, orders and invoices remain in place. Requires LNbits 1.8.0-rc1 with the APIs in [tested dev commit ee04fffe](https://github.com/lnbits/lnbits/commit/ee04fffea46cd28226a02cda88e982569c4bbea7).

Use isolated FakeWallet instances and disposable identities. Keys are stored online. Live relay coverage, external NIP-15 clients and real payment providers remain unverified. A relay may return partial history. Rebuild inventory from reviewed catalog snapshots before publication.
