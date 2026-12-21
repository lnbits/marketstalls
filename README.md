# Market Stalls

Rust WASM migration of [lnbits/nostrmarket](https://github.com/lnbits/nostrmarket/tree/50e5e00e7449582257d2dbb6c59ea88f342a1f68) for LNbits [dev 65ac92cb](https://github.com/lnbits/lnbits/commit/65ac92cb83845e841560c122f2f4f53720c8f9ae). Use an isolated FakeWallet instance and disposable test data. No Python database import, registry change or release is included.

## Stalls and orders

Create a stall with a Lightning wallet and an initial product. Add products with quantities, descriptions, categories, image URLs and per-item shipping costs. Set up shipping zones with a base fee, then connect to publish the stall and active products. Re-publish changes with the same button. A named public WSS connection and a per-user schedule maintain the subscription. Disconnect removes that schedule.

A customer can use the storefront or submit an encrypted NIP-15 order. The server validates all products and the shipping zone, computes the total and reserves stock in a transaction. The saved order identifies the customer and stall. Repeating an encrypted order reference returns its existing pending invoice. Confirmed payments can be marked shipped with a tracking message. Send status repeats the encrypted notification. Only an authoritative failed invoice allows stock release. An interrupted issuing record requires manual reconciliation.

## Test coverage and limits

A simulated relay and SDK client check signed catalog publication, encrypted multi-item orders, shipping totals, replay under the same and a new envelope and scheduler reconnection. FakeWallet and Chromium cover inventory checks, public checkout, settlement and shipment. Live relays, independent marketplace clients and external currency rates remain unverified.

Each stall has its own generated identity in private extension storage and one configured relay. Use disposable keys only. Catalogs support 25 products, 12 shipping zones and whole-unit prices. This version does not implement a separate customer chat inbox, merchant-wide profile synchronization, historic relay import or automatic replies for individual products. Pending stock needs owner review when a payment fails. The extension requires admin approval for outbound WebSockets.

## Build and verification

Use Rust 1.96.1, Node.js 24 and Python 3.12. Set `LNBITS_CORE_PATH` to an absolute path to the clean LNbits checkout linked above. In that checkout, run `uv sync --locked`, `npm ci --ignore-scripts` and `npx playwright install chromium`. From this repository run

    rustup target add wasm32-wasip2
    make check
    make test-integration PYTHON="$LNBITS_CORE_PATH/.venv/bin/python"
    (cd dist && shasum -a 256 -c SHA256SUMS)

The CI verify job checks formatting, Clippy on native and WASI targets, Rust tests, the release component, ZIP integrity, Wasmtime exports, manifest permissions and activation on a disposable LNbits host. Chromium exercises the LNbits wrapper at 1440 and 390 pixels. The harness adapts code from LNbits OfflinePOS and Twenty One. See the included licenses. The original tile image is from the linked Python extension.
