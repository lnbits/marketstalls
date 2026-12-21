# Market Stalls

Rust WASM migration of [lnbits/nostrmarket](https://github.com/lnbits/nostrmarket/tree/50e5e00e7449582257d2dbb6c59ea88f342a1f68) for LNbits [dev 1e194543](https://github.com/lnbits/lnbits/commit/1e19454393f2f3b8479ec2decd1e1ff636c20ea8). Use an isolated FakeWallet instance and disposable test data. This is a development prerelease. It does not import Python databases.

## Stalls and orders

Create a stall with a Lightning wallet and an initial product. Add product descriptions, prices, quantities, categories and image URLs. Each shipping zone has a base fee. A product can have a default per-unit surcharge and a separate override for each zone. The storefront shows the selected total, and the server computes the price independently before reserving stock. Editing a zone preserves its ID and product overrides. Stale stock and zone edits are rejected.

Prices and shipping charges use the stall currency. The extension adds integer minor units, checks the customer's total and converts the final amount once using the LNbits exchange rate. SAT and whole-unit currencies require integer prices. Most fiat currencies use two decimal places. BHD, JOD, KWD, OMR and TND allow three. Orders keep the original amount, line items and invoice even if a zone, price or exchange rate changes later. A failed conversion reserves no inventory.

By default the extension generates a new online merchant key. To use an existing test identity, disable management request-body logging, then provide the disposable merchant key on creation. Keep an independent backup. Use **Add stall for this merchant** on the original stall to share the signing key and profile across up to ten stalls. Linked stalls reference the original identity in owner storage. Each stall has its own wallet, catalog, shipping, relay selection and pause control. Pausing one stall leaves the others running. The private key is held online in owner-scoped storage without a separate encrypted vault and is excluded from management responses and public pages.

Under **Restore an old order**, paste a signed NIP-04 customer order event that predates the original merchant stall. The extension verifies its signature and recipient, decrypts the message and checks the original reference. A restored order is a private read-only record. It creates no invoice, takes no stock and makes no claim about payment or shipment. For a live order, follow the recovery instructions below.

**Restore relay history** requests signed profile, stall and product snapshots, reported order updates and encrypted customer orders. Starting from a disconnected stall opens a history-only connection without publishing a catalog. History covers events from before the original merchant stall’s creation or older than the five-minute live-order window. A scheduled job repeats the interrupted page after a rejected subscription, a timeout or reconnection. Interrupted decryptions leave a private event marker to avoid replay loops. Partial history warnings indicate invalid or unreadable messages. Check missing orders with the customer and use manual restoration for valid signed orders predating the original stall. Each page requests 100 events. A page saturated at one timestamp stops with a partial-history warning. Select **Disconnect** when finished to remove the job. A relay may omit events or enforce a lower limit.

Open **View merchant history** to review snapshots. The freshest signed event for each address wins, with the lowest event ID breaking timestamp ties. Apply a reviewed profile explicitly to update the shared merchant. Restored products and historical payment reports are private reference records. Rebuild live inventory after checking stock and ownership. Restored orders are read-only and appear under **Orders** on the stall that initiated restoration. Historical product IDs may differ from the live catalogs, so the extension does not redistribute archived orders among linked stalls. Conflicting references cannot overwrite an existing order or reserve inventory.

Choose **Connect and publish** to send the signed stall and product catalog to the configured public WSS relay. A user schedule restores the named connection and requests a new subscription after a relay closes one. **Disconnect** removes the schedule. When several linked stalls receive a NIP-15 order, only the matching product catalog can claim it. An order must contain products from one stall. The dashboard distinguishes outstanding messages from positive and negative relay acknowledgments. A positive acknowledgment confirms relay acceptance only. Changes to products, stock and shipping mark the catalog stale. Review the changes and publish again.

## Merchant and customers

Save the public merchant profile before publication to include a signed kind-0 event. To close the storefront, type `REMOVE` under **Withdraw catalog**. This sends a signed kind-5 removal request for the stall and products, including the profile only when no other stall shares it. A relay may retain copies. Existing orders, receipts, conversations and local keys stay available. Republishing opens checkout again.

**Customer inbox** groups verified messages by stall and customer public key. Owners can label customers, view unread counts and reply over NIP-04. The server stores readable messages in owner-scoped tables. Use only disposable test data. Review rejected or uncertain messages before manually resending. Configure a private **Automatic Nostr reply** per product to queue one message when a matching Nostr order is paid. The order snapshots these replies at checkout. The schedule sends up to two queued messages each minute alongside payment updates.

Under **Look up public profile**, request the selected customer's kind-0 metadata from the connected relay. This opt-in request discloses the customer's public key to the relay. The subscription accepts a signed event only from that key on the same connection and expires after 60 seconds. Only the name, display name and about text are shown. New metadata cannot replace private labels. A signature identifies the publishing key and does not establish a real-world identity.

## Checkout and recovery

The storefront stores a private checkout reference through LNbits' browser bridge. Reloading recovers the original invoice or receipt without storing the customer's address in that browser record. Keep the receipt link private. If browser storage is unavailable, save the link manually. A checkout reference is bound to the stall, customer details, cart and shipping choice. Reusing the reference with different details is rejected. Encrypted NIP-15 orders are also bound to the sender's public key and order reference.

The extension commits the order, reference and inventory reservation together before requesting an invoice. An interrupted attempt stays reserved. Match the order ID to the incoming payment's source in the wallet and enter its hash under **Reconcile invoice**. LNbits checks the extension, owner, wallet and source binding, and the extension checks the amount. A trusted payment event can also recover the order. The extension never issues another invoice to resolve an uncertain result. If no matching payment exists, the merchant must investigate the held reservation. A recovered hash alone cannot reconstruct a lost BOLT11 invoice.

Use **Check settlement** for an owner-initiated wallet refresh, including expiry. After a definitive failure, choose **Replace failed invoice** to issue a fresh invoice for the same order, original satoshi amount, receipt and inventory reservation. Ask the customer to check the original receipt again or use **Resend invoice** for the Nostr order. The extension requires every previous invoice to have failed before another replacement or stock release. The limit is six replacements per order. An interrupted replacement stays reserved and requires reconciliation of the new hash.

The first verified payment, including a late original, fulfills one order. If another invoice settles, review the additional paid hash with the customer and arrange a refund separately. **Release failed order** returns stock after a definitive failure. A later payment is flagged for review and cannot be shipped until the owner reserves available stock again. The owner's schedule sends queued encrypted confirmations, up to two per minute per connected stall. A shipment can include tracking information. Check rejected or uncertain delivery attempts before using **Resend invoice** or **Send status**.

## Test coverage and limits

A simulated relay and SDK client check imported merchant keys, historical order restoration, duplicate and forged order rejection, signed catalogs, profiles and removal requests, encrypted multi-item orders, replay, rejection, acknowledgments, scheduled reconnection, private conversations, signed profile lookup with forged, wrong-key and stale event rejection, product replies and encrypted payment and shipping updates. FakeWallet tests exercise concurrent checkout, fractional USD totals, simulated rate failure, stale zone rollback, preserved invoices and stock guards, lost invoice responses, wrong-source rejection, owner and event recovery, failure, late settlement and shipment. Chromium checks the owner page, customer conversation, cart, shipping totals in sats and USD, receipt reload and direct receipt link at 1440 and 390 pixels.

Regression checks exercise linked and independent merchants, signed archive conflicts, interrupted restoration, encrypted orders for linked stalls, expired checkouts, simultaneous replacement requests, interrupted replacement, duplicate settlement and ship-once behavior. Browser tests open the archive, create a linked stall and replace a failed invoice at both viewport sizes.

Version 0.2.0 adds the private history table in migration 3. Existing stalls keep their keys and profiles. Orders keep the original hash. Replacement history is added on demand. No additional permissions are required.

Each stall has one configured relay. Core defaults allow four active socket connections and the manifest permits four recovery jobs per owner. Use disposable keys only. Catalogs support 25 products and 12 shipping zones. After an uncertain payment, review the original order before accepting another checkout. The extension requires admin approval for outbound WebSockets. Live relays, independent marketplace clients and external currency rates remain unverified.

## Build and verification

Use Rust 1.96.1, Node.js 24 and Python 3.12. Set `LNBITS_CORE_PATH` to an absolute path to the clean LNbits checkout linked above. In that checkout, run `uv sync --locked`, `npm ci --ignore-scripts` and `npx playwright install chromium`. From this repository run

    rustup target add wasm32-wasip2
    make check
    make test-integration PYTHON="$LNBITS_CORE_PATH/.venv/bin/python"
    (cd dist && shasum -a 256 -c SHA256SUMS)

The CI verify job checks formatting, Clippy on native and WASI targets, Rust tests, the release component, ZIP integrity, Wasmtime exports, manifest permissions and activation on a disposable LNbits host. Chromium exercises the LNbits wrapper at 1440 and 390 pixels. The harness adapts code from LNbits OfflinePOS and Twenty One. See the included licenses. The original tile image is from the linked Python extension.
