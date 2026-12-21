# Market Stalls 0.2.0 development prerelease

This [Nostr Market](https://github.com/lnbits/nostrmarket) migration supports several stalls per merchant, shared profiles and resumable relay history. Verified merchant snapshots and archived orders stay separate from inventory and settlement. Review a restored profile before applying it.

Merchants can replace a definitively failed or expired invoice without changing the order, amount or stock hold. Check settlement first. A late invoice can settle the order only once. Review extra payments with the buyer and arrange refunds manually. Never replace an invoice whose outcome is unknown.

No new permissions. Migration 3 adds the owner-scoped history table. Existing stalls, keys, orders and invoices remain in place. Requires LNbits 1.8.0-rc1 with the APIs in [tested dev commit 1e194543](https://github.com/lnbits/lnbits/commit/1e19454393f2f3b8479ec2decd1e1ff636c20ea8).

Use isolated FakeWallet instances and disposable identities. Keys are stored online. Live relay coverage, external NIP-15 clients and real payment providers remain unverified. A relay may return partial history. Rebuild inventory from reviewed catalog snapshots before publication.
