# Marketplace checkout with FakeWallet

Run from the MarketStalls repository root with Docker Compose v2, BuildKit,
Bash, curl and tar. The build downloads locked sources, images, WASI SDK,
Cargo crates, npm packages and the LNbits Python environment. Allow several
minutes for the real one-minute maintenance schedules and invoice expiry.

| Command | Effect |
| --- | --- |
| `tests/e2e/run test` | Build and run all browser scenarios, then remove the disposable services and volumes. |
| `tests/e2e/run up` | Start a fresh manual fixture and print its one-time administrator credentials. |
| `tests/e2e/run down` | Remove the manual fixture, including LNbits, wallets and both relay databases. |

Use **only** the generated test identities and FakeWallet balances. For manual
testing, open [the merchant dashboard](http://127.0.0.1:15000/ext/marketstalls)
and log in with the printed credentials. In a separate fresh browser profile
open [the test marketplace](http://127.0.0.1:18080/setup.html). The setup
page writes a new disposable buyer identity and a local market using the
app's saved settings format. It redirects to the original client. To pay, copy
the invoice displayed by the customer into **Send** in the LNbits **Payer**
wallet and confirm. Close the temporary browser profiles after testing.

## Reproducing changes

The `run` script pins exact GitHub revisions for LNbits, MultiRelay and the
marketplace. The current directory supplies MarketStalls. Use absolute paths
to test work in progress, for example

```sh
CORE_PATH="$PWD/../lnbits" MULTIRELAY_PATH="$PWD/../multirelay" \
  CLIENT_PATH="$PWD/../nostr-market-app" tests/e2e/run test
```

The Dockerfile compiles both WASM components with locked dependencies and
builds the Quasar app from its original sources with `npm ci`. The app build
never uses a prebuilt upstream bundle. The Playwright and ZXing versions come
from the core npm lockfile. When updating a core pin, also check the Playwright
image version in `Dockerfile`. All runtime images and Actions use immutable
digests or commits.

## Isolation and checks

* LNbits runs the real installer, permission validation, scheduler, WASM host
  and FakeWallet. The server fixture supplies only the built release archives
  and metadata, an exchange price of 100,000 USD/BTC and the test dialer.
  The fixture sets invoice expiry to 90 seconds. It allows three seconds per
  storage transaction and 15 seconds per invocation to accommodate video
  recording and concurrent browser contexts on Docker Desktop.
* In the test process only, the outbound WebSocket dialer maps two exact
  `wss://*.example/` addresses to two strfry services on separate volumes.
  Every other destination fails. This exercises the internal transport and
  real Nostr traffic. External DNS validation and TLS use the core test suite.
* strfry permits anonymous reads of encrypted kind 4 events in this isolated
  environment. The original marketplace and MultiRelay do not implement
  upstream NIP-42. These tests establish compatibility only with relays that
  accept the subscriptions without authentication.
* The automated Compose network has no public egress. Only manual mode adds
  loopback port bindings on the gateway. A response CSP restricts browser
  connections to the local services. The marketplace always uses the same
  two relay URLs, including during outages.
* The browser creates the merchant and chooses MultiRelay. Setup APIs create
  additional catalog fixtures, fund wallets, approve declared permissions
  and connect the upstream relays. Client purchases go through the cart,
  shipping selection and checkout UI. Each payment decodes the rendered QR,
  checks it against the Lightning link and signed encrypted Nostr reply,
  pays the customer invoice through the wallet UI and checks the incoming
  payment, merchant order, stock, signed status events and automatic buyer
  status. Replays use newly signed encrypted events from the same buyer.
* Coverage also includes address-free pickup, paid shipping, surcharges,
  SAT and USD pricing, chat, auto-replies, insufficient stock, invoice
  expiry, release, replacement, catalog updates, two concurrent merchants
  with identical subscription IDs, relay and LNbits restarts, provider
  changes and permission revocation and restoration.

The unmodified client can group two notifications for the same DM under a
single badge marked “2”. Its `MarketPage.vue` deduplicates stored messages
but handles the structured notification from each relay. The tests compare
signed event IDs across both relay histories for the submitted order, invoice
and status updates. They also check invoice count, settlement and stock.

Successful checkout screenshots are written under `tests/e2e/artifacts/`.
A failed phase also keeps Compose logs, Playwright traces, screenshots and
videos. Treat these as sensitive test data because they can contain disposable
session credentials. Browser artifacts and build caches are independent of
the disposable volumes. The suite does not mount a Docker socket.
