"""Exercise the actual LNbits extension manager in a disposable FakeWallet server."""

import asyncio
import hashlib
import json
import os
from pathlib import Path
import secrets
import socket
import sys
import tempfile
from zipfile import ZipFile
from unittest.mock import patch
import httpx
import uvicorn

ROOT = Path(__file__).resolve().parents[1]
CORE = Path(os.environ["LNBITS_CORE_PATH"]).resolve()
CONFIG = json.loads((ROOT / "config.json").read_text())
EXT, VERSION = (CONFIG["id"], CONFIG["version"])
ZIP = ROOT / "dist" / f"{EXT}-{VERSION}.zip"
REGISTRY = "https://raw.githubusercontent.com/lnbits/lnbits-extensions-wasm/main/extensions-dev.json"
PUBLISHED = False
SOURCE = REGISTRY if PUBLISHED else "https://fixtures.invalid/extensions-dev.json"
ORIGINAL = None
ORIGINAL_MANIFEST = "https://fixtures.invalid/python.json"


def local_artifacts():
    """Only substitute external fixture bytes. The installer checks the digest."""
    from lnbits.core.models import extensions
    from wasmtime import Engine
    from wasmtime.component import Component

    with ZipFile(ZIP) as archive:
        engine = Engine()
        module = Component(engine, archive.read(f"{EXT}/" + CONFIG["wasm"]["module"]))
        exports = module.type.exports(engine)
        for export in CONFIG["wasm"]["exports"]:
            assert export["name"] in exports, export
    archive_url = f"https://fixtures.invalid/{ZIP.name}"
    details_url = "https://fixtures.invalid/config.json"
    release = dict(
        CONFIG,
        archive=archive_url,
        details_link=details_url,
        hash=hashlib.sha256(ZIP.read_bytes()).hexdigest(),
        repo=f"https://github.com/lnbits/{EXT}",
    )
    metadata = {SOURCE: {"extensions": [release]}, details_url: CONFIG}
    archives = {archive_url: ZIP}

    async def fetch(url, error_msg):
        return metadata[url]

    async def download(url, save_path):
        save_path.write_bytes(archives[url].read_bytes())

    extensions.extension_metadata_get = fetch
    extensions.download_url_async = download


async def run_tests(base):
    manager = "/api/v1/extension"
    endpoint = f"{manager}/{EXT}"
    async with httpx.AsyncClient(base_url=base, timeout=90, trust_env=False) as api:
        password = secrets.token_hex(18)
        login = await api.put(
            "/api/v1/auth/first_install",
            json={
                "username": "extension_admin",
                "password": password,
                "password_repeat": password,
                "first_install_token": "",
            },
        )
        token = login.raise_for_status().json()["access_token"]
        api.headers["Authorization"] = f"Bearer {token}"
        releases = (await api.get(endpoint + "/releases")).raise_for_status().json()
        matches = [
            r
            for r in releases
            if r["version"] == VERSION and r["source_repo"] == SOURCE
        ]
        assert len(matches) == 1, releases
        release = matches[0]
        assert release["hash"] == hashlib.sha256(ZIP.read_bytes()).hexdigest()
        assert {p["id"] for p in release["permissions"]} == {
            p["id"] for p in CONFIG["permissions"]
        }
        response = await api.post(
            manager,
            json={
                "ext_id": EXT,
                "archive": release["archive"],
                "source_repo": SOURCE,
                "version": VERSION,
                "permissions": release["permissions"],
            },
        )
        if response.is_error:
            raise RuntimeError(
                f"Install failed ({response.status_code}) {response.text[:400]}"
            )
        for action in ("deactivate", "activate", "enable"):
            result = await api.put(f"{endpoint}/{action}")
            assert result.raise_for_status().json()["success"], action
        print("Verified installation, permissions and reactivation", EXT, flush=True)
        url = "/api/v1/ext/" + EXT
        wallet = (
            (await api.post("/api/v1/wallet", json={"name": "Test"}))
            .raise_for_status()
            .json()
        )

        async def call(method, route, payload=None):
            result = await api.request(method, url + route, json=payload)
            if result.is_error:
                raise RuntimeError(
                    f"{EXT} {route}: {result.status_code} {result.text[:300]}"
                )
            return result.json()

        board = await call("GET", "/dashboard")
        assert "entries" in board, board
        data = dict(
            action="create",
            title="Fixture",
            wallet=wallet["id"],
            origin=base,
            description="Test",
            price=10,
            relay="wss://relay.example.com",
            stock=5,
        )
        import nostr_sdk as nip
        import time
        from contextlib import asynccontextmanager

        peer = nip.Keys.generate()
        data["peer"] = peer.public_key().to_hex()

        class Relay:
            close_code = None

            def __init__(self):
                self.inbox = asyncio.Queue()
                self.sent = []

            async def recv(self):
                return await self.inbox.get()

            async def send(self, message):
                self.sent.append(json.loads(message))

            async def close(self, *args, **kwargs):
                self.close_code = 1000

        relay = Relay()

        @asynccontextmanager
        async def simulated(url, **kwargs):
            assert url.startswith("wss://relay.example.com")
            yield relay

        from lnbits.core.wasm_ext.api.outbound_websockets import outbound_websockets

        entry = await call("POST", "/manage", data)
        assert entry["active"], entry
        extra = await call(
            "POST",
            "/manage",
            dict(
                action="product",
                id=entry["id"],
                title="Coffee",
                price=20,
                stock=10,
                extra=2,
            ),
        )
        product = extra["products"][1]["id"]
        zones = await call(
            "POST", "/manage", dict(action="zone", id=entry["id"], name="Local", cost=5)
        )
        zone = zones["shipping"][0]["id"]
        items = [
            {"product_id": entry["id"], "quantity": 1},
            {"product_id": product, "quantity": 2},
        ]
        with patch(
            "lnbits.core.wasm_ext.api.outbound_websockets.safe_websocket", simulated
        ):
            try:
                await call("POST", "/manage", dict(action="connect", id=entry["id"]))
                assert relay.sent[0][0] == "REQ"
                signer = nip.NostrSigner.keys(peer)
                target = nip.PublicKey.parse(entry["pubkey"])
                assert [f[1]["kind"] for f in relay.sent[1:]] == [30017, 30018, 30018]
                req = {
                    "id": "order",
                    "type": 0,
                    "items": items,
                    "shipping_id": zone,
                    "address": "test address",
                }
                payload = await signer.nip04_encrypt(target, json.dumps(req))
                kind = 4
                event = (
                    nip.EventBuilder(nip.Kind(kind), payload)
                    .tags([nip.Tag.public_key(target)])
                    .sign_with_keys(peer)
                )
                frame = json.dumps(["EVENT", entry["id"], json.loads(event.as_json())])
                await relay.inbox.put(frame)
                for attempt in range(35):
                    await asyncio.sleep(0.1)
                    orders = (await call("GET", "/dashboard"))["orders"]
                    if orders:
                        break
                assert len(orders) == 1
                for attempt in range(25):
                    if len(relay.sent) > 4:
                        break
                    await asyncio.sleep(0.1)
                message = json.loads(
                    await signer.nip04_decrypt(target, relay.sent[-1][1]["content"])
                )
                assert message["payment_options"][0]["link"].startswith("ln")
                await relay.inbox.put(frame)
                await asyncio.sleep(0.3)
                assert len((await call("GET", "/dashboard"))["orders"]) == 1
                assert orders[0]["amount"] == 59
                payload = await signer.nip04_encrypt(target, json.dumps(req))
                fresh = (
                    nip.EventBuilder(nip.Kind(kind), payload)
                    .tags([nip.Tag.public_key(target)])
                    .sign_with_keys(peer)
                )
                await relay.inbox.put(
                    json.dumps(["EVENT", entry["id"], json.loads(fresh.as_json())])
                )
                async with asyncio.timeout(10):
                    while len(relay.sent) < 6:
                        await asyncio.sleep(0.1)
                repeated = json.loads(
                    await signer.nip04_decrypt(target, relay.sent[-1][1]["content"])
                )
                assert repeated == message
                assert len((await call("GET", "/dashboard"))["orders"]) == 1
                print(
                    "Verified encrypted multi-item order, shipping and replay",
                    flush=True,
                )
                from lnbits.core.crud.scheduler import get_scheduled_jobs_paginated
                from lnbits.core.wasm_ext.wasm.scheduler import dispatch_wasm_schedule

                user = (await api.get("/api/v1/auth")).raise_for_status().json()
                jobs = await get_scheduled_jobs_paginated(
                    "extension:" + EXT, user["id"]
                )
                assert len(jobs.data) == 1
                await outbound_websockets.stop(EXT)
                old_count = len(relay.sent)
                relay.close_code = None
                await dispatch_wasm_schedule(jobs.data[0])
                assert len(relay.sent) > old_count and relay.sent[-1][0] == "REQ"
                await call("POST", "/manage", dict(action="disconnect", id=entry["id"]))
                assert not (
                    await get_scheduled_jobs_paginated("extension:" + EXT, user["id"])
                ).data
                print(
                    "Verified simulated relay, encrypted requests and scheduled reconnection",
                    EXT,
                    flush=True,
                )
            finally:
                await outbound_websockets.stop(EXT)
        path = "/view/" + entry["id"]
        shown = await call("GET", path)
        assert (
            "wallet" not in shown and "secret" not in shown and ("k1" not in shown)
        ), shown
        assert [x["quantity"] for x in shown["products"]] == [4, 8]
        assert "privateKey" not in shown and "socket" not in shown
        for bad in [
            dict(items=items, shipping_id="unknown"),
            dict(items=[items[0], items[0]], shipping_id=zone),
            dict(items=[dict(items[0], quantity=99)], shipping_id=zone),
        ]:
            assert (
                await api.post(
                    url + "/submit/" + entry["id"],
                    json=dict(name="Buyer", address="test", **bad),
                )
            ).status_code == 400
        assert (await call("GET", path))["products"] == shown["products"]
        sale = await call(
            "POST",
            "/submit/" + entry["id"],
            dict(
                items=items,
                shipping_id=zone,
                address="test address",
                tag="sample",
                comment="Good",
                name="buyer",
                email="a@example.org",
                sats=10,
            ),
        )
        assert sale["pr"] and sale["amount"] == 59, sale
        for act in ["release", "ship"]:
            assert (
                await api.post(
                    url + "/manage",
                    json=dict(action=act, id=entry["id"], order=sale["id"]),
                )
            ).status_code == 400
        status = await call("GET", "/receipt/" + sale["id"])
        assert status["status"] == "pending", status
        payer = (
            (await api.post("/api/v1/wallet", json={"name": "Payer"}))
            .raise_for_status()
            .json()
        )
        (
            await api.put(
                "/users/api/v1/balance", json={"id": payer["id"], "amount": 5000}
            )
        ).raise_for_status()
        async with httpx.AsyncClient(
            base_url=base,
            headers={"X-Api-Key": payer["adminkey"]},
            trust_env=False,
            timeout=30,
        ) as buyer:
            (
                await buyer.post(
                    "/api/v1/payments", json={"out": True, "bolt11": sale["pr"]}
                )
            ).raise_for_status()
        for attempt in range(25):
            status = await call("GET", "/receipt/" + sale["id"])
            if status["status"] == "paid":
                break
            await asyncio.sleep(0.1)
        assert status["status"] == "paid", status
        assert status == await call("GET", "/receipt/" + sale["id"])
        shipped = await call(
            "POST",
            "/manage",
            dict(action="ship", id=entry["id"], order=sale["id"], tracking="Ready"),
        )
        assert shipped["status"] == "shipped"
        assert (await call("GET", "/receipt/" + sale["id"]))["tracking"] == "Ready"
        print("Verified settlement and stable receipt", EXT, flush=True)
        print("Verified owner and public routes", EXT, flush=True)
        browser = await asyncio.create_subprocess_exec(
            "node",
            "dev/browser.mjs",
            cwd=ROOT,
            env=dict(
                os.environ, BASE_URL=base, ADMIN_TOKEN=token, ENTRY_ID=entry["id"]
            ),
        )
        if await browser.wait():
            raise RuntimeError("Browser verification failed")


async def test_server(data):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
        base = f"http://127.0.0.1:{port}"
        os.environ.update(
            HOST="127.0.0.1",
            PORT=str(port),
            LNBITS_BASEURL=base,
            LNBITS_BACKEND_WALLET_CLASS="FakeWallet",
            LNBITS_ADMIN_UI="true",
            LNBITS_ALLOW_NEW_ACCOUNTS="true",
            LNBITS_DATA_FOLDER=data,
            LNBITS_DATABASE_URL="",
            LNBITS_EXTENSIONS_PATH=data,
            LNBITS_WASM_EXTENSIONS_PATH=f"{data}/wasm_extensions",
            LNBITS_EXTENSIONS_MANIFESTS=json.dumps(
                [ORIGINAL_MANIFEST] if ORIGINAL else []
            ),
            LNBITS_EXTENSIONS_DEFAULT_INSTALL="[]",
            LNBITS_WASM_EXTENSIONS_MANIFESTS=json.dumps([SOURCE]),
            AUTH_HTTPS_ONLY="false",
            DEBUG="false",
            LNBITS_ENABLE_LOG_TO_FILE="false",
        )
        os.chdir(CORE)
        sys.path.insert(0, str(CORE))
        from lnbits.app import create_app
        from lnbits.settings import settings

        assert Path(settings.lnbits_path).resolve() == CORE / "lnbits"
        assert settings.lnbits_backend_wallet_class == "FakeWallet"
        if not PUBLISHED:
            local_artifacts()
        from lnbits.core import tasks
        from lnbits.utils import exchange_rates

        async def test_price(currency):
            return 100000.0

        async def test_rates(currency):
            return [("fixture", 100000.0)]

        tasks.btc_price_from_aggregator = exchange_rates.btc_price_from_aggregator = (
            test_price
        )
        tasks.btc_rates = exchange_rates.btc_rates = test_rates
        server = uvicorn.Server(uvicorn.Config(create_app(), log_level="warning"))
        serving = asyncio.create_task(server.serve(sockets=[sock]))
        try:
            async with asyncio.timeout(90):
                while not server.started:
                    if serving.done():
                        raise RuntimeError("Core failed to start")
                    await asyncio.sleep(0.05)
            await run_tests(base)
        finally:
            server.should_exit = True
            await asyncio.wait_for(serving, 15)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as data:
        asyncio.run(test_server(data))
