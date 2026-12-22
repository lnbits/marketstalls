# Market Stalls 0.3.1 development prerelease

Market Stalls now answers NIP-42 challenges on live merchant connections. After the relay accepts the signed response, the extension subscribes again for encrypted orders. The Connect dialog shows the last rejection reason when the relay provides one.

After upgrading, check that the subscription is active before placing a fresh test order. Catalog acceptance alone does not confirm that the merchant can receive orders.

The simulated relay test covers authentication, resubscription and delivery of an encrypted invoice. Live relay and external marketplace compatibility remain unverified.

No new permissions. No new storage migrations since 0.2.0. Existing stalls, keys, orders and invoices remain in place. Requires LNbits 1.8.0-rc1 with the APIs in [tested dev commit ee04fffe](https://github.com/lnbits/lnbits/commit/ee04fffea46cd28226a02cda88e982569c4bbea7).

Use isolated FakeWallet instances and disposable identities. Keys are stored online. Live relay coverage, external NIP-15 clients and real payment providers remain unverified. A relay may return partial history. Rebuild inventory from reviewed catalog snapshots before publication.
