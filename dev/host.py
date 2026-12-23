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

        async def pay(pr):
            async with httpx.AsyncClient(
                base_url=base,
                headers={"X-Api-Key": payer["adminkey"]},
                trust_env=False,
                timeout=30,
            ) as buyer:
                (
                    await buyer.post(
                        "/api/v1/payments", json={"out": True, "bolt11": pr}
                    )
                ).raise_for_status()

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

        merchant = nip.Keys.generate()
        test_key = merchant.secret_key().to_hex()
        imported = dict(data, importKey=test_key)
        entry = await call("POST", "/manage", imported)
        assert entry["pubkey"] == merchant.public_key().to_hex()
        assert entry["relayProvider"] == "direct"
        assert test_key not in json.dumps(entry)
        assert test_key not in json.dumps(await call("GET", "/dashboard"))
        assert test_key not in json.dumps(await call("GET", "/view/" + entry["id"]))
        assert (await api.post(url + "/manage", json=imported)).status_code == 400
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
        additional = await call(
            "POST",
            "/manage",
            dict(action="zone", id=entry["id"], name="Remote", cost=8),
        )
        remote = additional["shipping"][1]["id"]
        await call(
            "POST",
            "/manage",
            dict(
                action="surcharge",
                id=entry["id"],
                product=product,
                zone=remote,
                extra=5,
            ),
        )
        await call(
            "POST",
            "/manage",
            dict(
                action="reply-text",
                id=entry["id"],
                product=product,
                text="Thanks for buying coffee",
            ),
        )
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

                assert "Thanks for buying coffee" not in json.dumps(relay.sent)
                catalog_item = json.loads(relay.sent[-1][1]["content"])
                assert catalog_item["shipping"] == [
                    {"id": zone, "cost": 2},
                    {"id": remote, "cost": 5},
                ]

                async def expect_field(table, field, value):
                    async with asyncio.timeout(10):
                        while (await call("GET", "/dashboard"))[table][0].get(
                            field
                        ) != value:
                            await asyncio.sleep(0.1)

                await expect_field("entries", "catalogState", "awaiting relay")
                await relay.inbox.put(
                    json.dumps(["OK", relay.sent[1][1]["id"], False, "blocked"])
                )
                await expect_field("entries", "catalogState", "rejected")
                # Public catalog writes and encrypted order reads can have different policies.
                await relay.inbox.put(json.dumps(["AUTH", "checkout-challenge"]))
                await relay.inbox.put(
                    json.dumps(["CLOSED", entry["id"], "auth-required: private messages"])
                )
                await expect_field("entries", "subscription", "rejected")
                await expect_field("entries", "relayError", "auth-required: private messages")
                assert relay.sent[-1][0] == "AUTH"
                auth = relay.sent[-1][1]
                assert nip.Event.from_json(json.dumps(auth)).verify()
                assert auth["kind"] == 22242 and auth["pubkey"] == entry["pubkey"]
                assert ["relay", "wss://relay.example.com/"] in auth["tags"]
                assert ["challenge", "checkout-challenge"] in auth["tags"]
                await relay.inbox.put(json.dumps(["OK", auth["id"], True, ""]))
                await expect_field("entries", "subscription", "requested")
                assert relay.sent[-1][:2] == ["REQ", entry["id"]]
                assert relay.sent[-1][2]["#p"] == [entry["pubkey"]]
                assert relay.sent[-1][2]["kinds"] == [4]
                before_order = len(relay.sent)
                await relay.inbox.put(json.dumps(["EOSE", entry["id"]]))
                await expect_field("entries", "subscription", "active")
                req = {
                    "id": "order",
                    "type": 0,
                    "items": items,
                    "shipping_id": zone,
                    "address": None,  # market.nostr.com sends null for pickup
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
                    if len(relay.sent) > before_order:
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
                    while len(relay.sent) < before_order + 2:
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
                await expect_field("entries", "catalogState", "stale")
                await expect_field("orders", "delivery", "awaiting relay")
                await relay.inbox.put(
                    json.dumps(["OK", relay.sent[-1][1]["id"], False, "restricted"])
                )
                await expect_field("orders", "delivery", "rejected")
                await relay.inbox.put(
                    json.dumps(["CLOSED", entry["id"], "closed by relay"])
                )
                await expect_field("entries", "subscription", "rejected")
                before = len(relay.sent)
                await dispatch_wasm_schedule(jobs.data[0])
                assert len(relay.sent) == before + 1 and relay.sent[-1][0] == "REQ"
                await expect_field("entries", "subscription", "requested")
                print(
                    "Verified relay rejection, stale catalog and live socket resubscription",
                    flush=True,
                )
                await outbound_websockets.stop(EXT)
                old_count = len(relay.sent)
                relay.close_code = None
                await dispatch_wasm_schedule(jobs.data[0])
                assert len(relay.sent) > old_count and relay.sent[-1][0] == "REQ"
                await pay(message["payment_options"][0]["link"])
                async with asyncio.timeout(10):
                    while (await call("GET", "/dashboard"))["orders"][0][
                        "status"
                    ] != "paid":
                        await asyncio.sleep(0.1)
                await dispatch_wasm_schedule(jobs.data[0])
                paid_message = json.loads(
                    await signer.nip04_decrypt(target, relay.sent[-2][1]["content"])
                )
                assert (
                    await signer.nip04_decrypt(target, relay.sent[-1][1]["content"])
                    == "Thanks for buying coffee"
                )
                await relay.inbox.put(
                    json.dumps(["OK", relay.sent[-2][1]["id"], True, ""])
                )
                assert paid_message["id"] == "order" and paid_message["paid"]
                assert not paid_message["shipped"]
                await expect_field("orders", "delivery", "awaiting relay")
                await relay.inbox.put(
                    json.dumps(["OK", relay.sent[-1][1]["id"], True, ""])
                )
                await expect_field("orders", "delivery", "accepted")
                count = len(relay.sent)
                await dispatch_wasm_schedule(jobs.data[0])
                assert len(relay.sent) == count
                await call(
                    "POST",
                    "/manage",
                    dict(
                        action="ship",
                        id=entry["id"],
                        order=orders[0]["id"],
                        tracking="Sent",
                    ),
                )
                shipped_message = json.loads(
                    await signer.nip04_decrypt(target, relay.sent[-1][1]["content"])
                )
                assert (
                    shipped_message["shipped"] and shipped_message["message"] == "Sent"
                )
                print(
                    "Verified scheduled paid notification and shipping reply",
                    flush=True,
                )

                async def owner(action, **kwargs):
                    return await call(
                        "POST", "/manage", dict(action=action, id=entry["id"], **kwargs)
                    )

                customer_key = peer.public_key().to_hex()
                plaintext = await signer.nip04_encrypt(
                    target, "Is collection available?"
                )
                chat_event = (
                    nip.EventBuilder(nip.Kind(4), plaintext)
                    .tags([nip.Tag.public_key(target)])
                    .sign_with_keys(peer)
                )
                chat_frame = json.dumps(
                    ["EVENT", entry["id"], json.loads(chat_event.as_json())]
                )
                await relay.inbox.put(chat_frame)
                await relay.inbox.put(chat_frame)
                async with asyncio.timeout(10):
                    while (await owner("customers"))["customers"][0]["unread"] != 3:
                        await asyncio.sleep(0.1)
                await owner("customer", peer=customer_key, label="Buyer")
                history = await owner("thread", peer=customer_key)
                assert (
                    history["customer"]["unread"] == 0
                    and history["customer"]["label"] == "Buyer"
                )
                assert (
                    sum(
                        m["message"] == "Is collection available?"
                        for m in history["messages"]
                    )
                    == 1
                )
                assert (
                    sum(
                        m["message"] == "Thanks for buying coffee"
                        for m in history["messages"]
                    )
                    == 1
                )
                assert (await owner("customers"))["customers"][0]["unread"] == 0
                # Reject an unfulfillable encrypted order once, even when two
                # relays deliver it. Keep the error visible in the owner's inbox.
                refused = dict(
                    req,
                    id="out-of-stock",
                    items=[dict(items[0], quantity=100)],
                    address="private shipping address",
                )
                payload = await signer.nip04_encrypt(target, json.dumps(refused))
                event = (
                    nip.EventBuilder(nip.Kind(4), payload)
                    .tags([nip.Tag.public_key(target)])
                    .sign_with_keys(peer)
                )
                frame = json.dumps(["EVENT", entry["id"], json.loads(event.as_json())])
                before = len(relay.sent)
                await relay.inbox.put(frame)
                await relay.inbox.put(frame)
                async with asyncio.timeout(10):
                    while len(relay.sent) == before:
                        await asyncio.sleep(0.1)
                reply = json.loads(
                    await signer.nip04_decrypt(target, relay.sent[-1][1]["content"])
                )
                assert reply == {
                    "id": refused["id"],
                    "type": 1,
                    "message": "Insufficient stock",
                    "payment_options": [],
                }
                thread = await owner("thread", peer=customer_key)
                failure = thread["messages"][0]
                assert failure["delivery"] == "review order"
                assert failure["orderError"] == "Insufficient stock"
                assert refused["address"] not in json.dumps(thread)
                assert len((await call("GET", "/dashboard"))["orders"]) == 1
                assert len(relay.sent) == before + 1
                manual = await owner(
                    "send", peer=customer_key, message="Yes, from noon"
                )
                assert (
                    await signer.nip04_decrypt(target, relay.sent[-1][1]["content"])
                    == "Yes, from noon"
                )
                assert manual["delivery"] == "awaiting relay"
                await relay.inbox.put(
                    json.dumps(["OK", relay.sent[-1][1]["id"], False, "blocked"])
                )
                async with asyncio.timeout(10):
                    while (await owner("thread", peer=customer_key))["messages"][0][
                        "delivery"
                    ] != "rejected":
                        await asyncio.sleep(0.1)
                retry = await owner("resend", messageId=manual["id"])
                assert retry["delivery"] == "awaiting relay"
                await relay.inbox.put(
                    json.dumps(["OK", relay.sent[-1][1]["id"], True, ""])
                )
                async with asyncio.timeout(10):
                    while (await owner("thread", peer=customer_key))["messages"][0][
                        "delivery"
                    ] != "accepted":
                        await asyncio.sleep(0.1)
                assert (
                    await api.post(
                        url + "/manage",
                        json=dict(
                            action="resend", id=entry["id"], messageId=manual["id"]
                        ),
                    )
                ).status_code == 400
                assert not any(
                    f[0] == "REQ" and f[2].get("kinds") == [0] for f in relay.sent
                )

                async def start_refresh():
                    await owner("refresh-profile", peer=customer_key)
                    op, subscription, query = relay.sent[-1]
                    assert op == "REQ" and query == {
                        "authors": [customer_key],
                        "kinds": [0],
                        "limit": 1,
                    }
                    return subscription

                async def wait_for_profile(state):
                    async with asyncio.timeout(10):
                        c = (await owner("thread", peer=customer_key))["customer"]
                        while c.get("profileState") != state:
                            await asyncio.sleep(0.1)
                            c = (await owner("thread", peer=customer_key))["customer"]
                        return c

                async def metadata(sub, keys, content, created=0, tamper=False):
                    event = nip.EventBuilder(nip.Kind(0), json.dumps(content))
                    if created:
                        event = event.custom_created_at(
                            nip.Timestamp.from_secs(created)
                        )
                    signed = json.loads(event.sign_with_keys(keys).as_json())
                    if tamper:
                        signed["content"] = json.dumps({"name": "Forged"})
                    await relay.inbox.put(json.dumps(["EVENT", sub, signed]))

                sub = await start_refresh()
                await metadata(sub, nip.Keys.generate(), {"name": "Different customer"})
                await metadata(sub, peer, {"name": "Forged signature"}, tamper=True)
                await metadata(sub + "old", peer, {"name": "Different subscription"})
                await metadata(
                    sub,
                    peer,
                    {
                        "name": "Verified buyer",
                        "label": "Fake label",
                        "picture": "https://external.invalid/pixel",
                    },
                )
                c = await wait_for_profile("verified signature")
                assert c["publicProfile"]["name"] == "Verified buyer"
                assert c["label"] == "Buyer"
                assert set(c["publicProfile"]) == {"id", "created", "name"}
                assert relay.sent[-1] == ["CLOSE", sub]
                old_sub = sub
                sub = await start_refresh()
                assert sub != old_sub
                await metadata(old_sub, peer, {"name": "Expired subscription"})
                await metadata(sub, peer, {"name": "Older profile"}, created=1000)
                c = await wait_for_profile("unchanged")
                assert c["publicProfile"]["name"] == "Verified buyer"
                assert relay.sent[-1] == ["CLOSE", sub]
                sub = await start_refresh()
                await relay.inbox.put(json.dumps(["EOSE", sub]))
                c = await wait_for_profile("no matching profile")
                assert relay.sent[-1] == ["CLOSE", sub]
                assert (
                    c["publicProfile"]["name"] == "Verified buyer"
                    and c["label"] == "Buyer"
                )
                print(
                    "Verified opt-in profile signatures, exact peer and subscription, freshness and private labels",
                    flush=True,
                )
                profile = dict(
                    name="Fixture merchant",
                    website="https://merchant.example",
                    about="Pickup available",
                )
                await owner("profile", **profile)
                await owner("connect")
                profile_event = relay.sent[-1][1]
                assert (
                    profile_event["kind"] == 0
                    and json.loads(profile_event["content"]) == profile
                )
                assert nip.Event.from_json(json.dumps(profile_event)).verify()
                assert (
                    await api.post(
                        url + "/manage",
                        json=dict(
                            action="withdraw",
                            id=entry["id"],
                            pubkey=entry["pubkey"],
                            confirm="wrong",
                        ),
                    )
                ).status_code == 400
                await owner("withdraw", confirm="REMOVE", pubkey=entry["pubkey"])
                deletion = relay.sent[-1][1]
                assert (
                    deletion["kind"] == 5
                    and ["e", profile_event["id"]] in deletion["tags"]
                )
                assert nip.Event.from_json(json.dumps(deletion)).verify()
                assert len([tag for tag in deletion["tags"] if tag[0] == "a"]) == 3
                assert (await api.get(url + "/view/" + entry["id"])).status_code == 400
                assert (
                    await api.post(
                        url + "/submit/" + entry["id"],
                        json=dict(
                            name="buyer",
                            items=items,
                            address="test",
                            shipping_id=zone,
                            request=secrets.token_hex(18),
                        ),
                    )
                ).status_code == 400
                assert (await call("GET", "/receipt/" + orders[0]["id"]))[
                    "status"
                ] == "shipped"
                await relay.inbox.put(json.dumps(["OK", deletion["id"], True, ""]))
                await expect_field("entries", "catalogState", "removal accepted")
                await owner("connect")
                public = await call("GET", "/view/" + entry["id"])
                assert public["profile"] == profile
                assert "Thanks for buying coffee" not in json.dumps(public)
                assert "Is collection available?" not in json.dumps(public)
                assert "Verified buyer" not in json.dumps(public)
                print(
                    "Verified private customer inbox, acknowledgments, product replies and signed profile removal",
                    flush=True,
                )
                await call("POST", "/manage", dict(action="disconnect", id=entry["id"]))
                assert not (
                    await get_scheduled_jobs_paginated("extension:" + EXT, user["id"])
                ).data
                original = (await call("GET", "/dashboard"))["entries"][0]
                count = len(relay.sent)
                internal = await owner("edit", relayProvider="multirelay")
                assert internal["relayProvider"] == "multirelay"
                # The MultiRelay extension is deliberately absent in this
                # single-extension host. Never fall back to the old endpoint.
                missing = await api.post(
                    url + "/manage", json=dict(action="connect", id=entry["id"])
                )
                assert missing.status_code == 400
                assert "MultiRelay is missing" in missing.json()["detail"]
                state = (await call("GET", "/dashboard"))["entries"][0]
                assert state["subscription"] == "disconnected"
                assert "MultiRelay is missing" in state["relayError"]
                jobs = await get_scheduled_jobs_paginated(
                    "extension:" + EXT, user["id"]
                )
                assert len(jobs.data) == 1
                await dispatch_wasm_schedule(jobs.data[0])
                assert len(relay.sent) == count
                relay = Relay()
                direct = await owner("edit", relayProvider="direct")
                assert direct["relayProvider"] == "direct"
                assert [f[0] for f in relay.sent] == ["REQ"]
                for field in (
                    "id",
                    "pubkey",
                    "wallet",
                    "products",
                    "shipping",
                    "profile",
                    "relay",
                ):
                    assert direct[field] == internal[field] == original[field]
                assert test_key not in json.dumps([direct, internal, state])
                assert (await call("GET", "/receipt/" + orders[0]["id"]))[
                    "status"
                ] == "shipped"
                # Restarting the host drops in-memory sockets without notifying
                # the guest. Switch before the next maintenance job can run.
                await outbound_websockets.stop(EXT)
                assert not outbound_websockets.connections
                switched = await owner("edit", relayProvider="multirelay")
                assert switched["relayProvider"] == "multirelay"
                assert switched["subscription"] == "disconnected"
                assert "MultiRelay is missing" in switched["relayError"]
                assert switched == (await call("GET", "/dashboard"))["entries"][0]
                assert [f[0] for f in relay.sent] == ["REQ"]
                await owner("disconnect")
                restored = await owner("edit", relayProvider="direct")
                assert restored["relay"] == original["relay"]
                assert restored["subscription"] == "disconnected"
                print(
                    "Verified provider switch with a stale socket, missing target and direct recovery",
                    flush=True,
                )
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
            dict(items=items, shipping_id=zone, expectedTotal=1),
            dict(items=[items[0], items[0]], shipping_id=zone),
            dict(items=[dict(items[0], quantity=99)], shipping_id=zone),
        ]:
            assert (
                await api.post(
                    url + "/submit/" + entry["id"],
                    json=dict(
                        name="Buyer",
                        request=secrets.token_hex(18),
                        address="test",
                        **bad,
                    ),
                )
            ).status_code == 400
        assert (await call("GET", path))["products"] == shown["products"]
        edit = dict(action="edit", id=entry["id"], title="x" * 513)
        assert (await api.post(url + "/manage", json=edit)).status_code == 400
        assert (await call("GET", path))["title"] == "Fixture"
        for index, stock in enumerate([8, 14]):
            p = shown["products"][index]
            change = dict(
                action="product",
                id=entry["id"],
                product=p["id"],
                title=p["name"],
                description=p["description"],
                price=p["price"],
                extra=p["extra"],
                stock=stock,
            )
            assert (
                await api.post(
                    url + "/manage", json=dict(change, expectedStock=p["quantity"] + 1)
                )
            ).status_code == 400
            await call("POST", "/manage", dict(change, expectedStock=p["quantity"]))
        submit = "/submit/" + entry["id"]
        purchase = dict(
            items=items,
            shipping_id=zone,
            address="test address",
            name="buyer",
            contact="contact",
            request=secrets.token_hex(18),
        )
        assert await call(
            "POST", submit, dict(request=purchase["request"], recoverOnly=True)
        ) == {"status": "absent"}
        sale, replay = await asyncio.gather(
            call("POST", submit, purchase), call("POST", submit, purchase)
        )
        assert sale == replay
        assert (await call("GET", path))["products"][0]["quantity"] == 7
        assert len((await call("GET", "/dashboard"))["orders"]) == 2
        for changes in [
            dict(items=items[:1]),
            dict(address="other"),
            dict(name="other"),
        ]:
            assert (
                await api.post(url + submit, json=dict(purchase, **changes))
            ).status_code == 400
        assert (
            await call(
                "POST", submit, dict(request=purchase["request"], recoverOnly=True)
            )
        ) == {"status": "pending", "id": sale["id"]}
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
        await pay(sale["pr"])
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
        # Simulate interruption after the wallet created its invoice, before
        # the component could save its hash. Never create a replacement.
        from lnbits.core.services.payments import create_payment_request
        from lnbits.core.crud.payments import get_standalone_payment

        lost = []

        async def interrupted(*args, **kwargs):
            payment = await create_payment_request(*args, **kwargs)
            lost.append(payment)
            raise ValueError("Simulated interruption after invoice creation")

        async def interrupted_order():
            attempt = dict(purchase, request=secrets.token_hex(18))
            with patch(
                "lnbits.core.services.payments.create_payment_request", interrupted
            ):
                assert (await api.post(url + submit, json=attempt)).is_error
            assert (await api.post(url + submit, json=attempt)).status_code == 400
            saved = await call(
                "POST", submit, dict(request=attempt["request"], recoverOnly=True)
            )
            assert saved["status"] == "issuing", saved
            return dict(action="reconcile", id=entry["id"], order=saved["id"])

        recovery = await interrupted_order()
        previous = next(
            row
            for row in (await call("GET", "/dashboard"))["orders"]
            if row["id"] == sale["id"]
        )
        # An invoice for a different order with the same amount is insufficient.
        assert (
            await api.post(url + "/manage", json=dict(recovery, hash=previous["hash"]))
        ).is_error
        assert (await call("GET", "/receipt/" + recovery["order"]))[
            "status"
        ] == "issuing"
        bound = await call(
            "POST", "/manage", dict(recovery, hash=lost[-1].payment_hash)
        )
        assert bound == {"status": "pending", "amount": 59}
        await pay(lost[-1].bolt11)
        assert (await call("POST", "/manage", recovery))["status"] == "paid"
        # A trusted event can also recover an interrupted payment directly.
        auto = await interrupted_order()
        await pay(lost[-1].bolt11)
        async with asyncio.timeout(10):
            while (await call("GET", "/receipt/" + auto["order"]))["status"] != "paid":
                await asyncio.sleep(0.1)
        assert len(lost) == 2
        print(
            "Verified interrupted issuance, source checks, event and owner recovery",
            flush=True,
        )

        # A simulated definitive wallet failure followed by a real FakeWallet
        # settlement must require a new inventory check before shipping.
        late = await call("POST", submit, dict(purchase, request=secrets.token_hex(18)))
        late_action = dict(id=entry["id"], order=late["id"])
        held = (await call("GET", path))["products"]

        async def failed_status(*args, **kwargs):
            payment = await get_standalone_payment(*args, **kwargs)
            if payment and payment.extra.get("source_id") == late["id"]:
                return payment.model_copy(update={"status": "failed"})
            return payment

        with patch("lnbits.core.crud.payments.get_standalone_payment", failed_status):
            assert (await call("GET", "/receipt/" + late["id"])) == {
                "status": "failed",
                "amount": 59,
            }
            await call("POST", "/manage", dict(late_action, action="release"))
            assert (
                await api.post(
                    url + "/manage", json=dict(late_action, action="release")
                )
            ).status_code == 400
        assert (await call("GET", path))["products"][0]["quantity"] == held[0][
            "quantity"
        ] + 1
        await pay(late["pr"])
        assert (await call("GET", "/receipt/" + late["id"]))["status"] == "late"
        assert (
            await api.post(url + "/manage", json=dict(late_action, action="ship"))
        ).status_code == 400
        await call("POST", "/manage", dict(late_action, action="accept-late"))
        assert (await call("GET", path))["products"] == held
        assert (
            await api.post(
                url + "/manage", json=dict(late_action, action="accept-late")
            )
        ).status_code == 400
        print(
            "Verified failed invoice release and late payment stock guard", flush=True
        )
        print("Verified owner and public routes", EXT, flush=True)
        # Exact major-unit inputs are converted to integer minor units before
        # addition. Existing invoices retain their original price and quantity.
        fiat = await call(
            "POST",
            "/manage",
            dict(data, title="Soda", currency="USD", price=0.1, extra=0.2, stock=10),
        )
        fid = fiat["id"]
        fiat_url = "/submit/" + fid
        view_url = "/view/" + fid
        new_zone = await call(
            "POST", "/manage", dict(action="zone", id=fid, name="Local", cost=0.19)
        )
        first = new_zone["shipping"][0]
        challenge = dict(
            name="Buyer",
            request=secrets.token_hex(18),
            address="Test",
            shipping_id=first["id"],
            items=[dict(product_id=fid, quantity=3)],
            expectedTotal=1.09,
        )
        with patch(
            "lnbits.core.wasm_ext.api.utils.fiat_amount_as_satoshis",
            side_effect=ValueError("Simulated unavailable rate"),
        ):
            assert (await api.post(url + fiat_url, json=challenge)).is_error
        assert (await call("GET", view_url))["products"][0]["quantity"] == 10
        assert await call(
            "POST", fiat_url, dict(request=challenge["request"], recoverOnly=True)
        ) == {"status": "absent"}
        original = await call("POST", fiat_url, challenge)
        assert original["amount"] == 1090
        edit_zone = dict(
            action="zone",
            id=fid,
            zone=first["id"],
            previous=first,
            name="Local pickup",
            countries="US, CA",
            cost=0.29,
        )
        assert (
            await api.post(url + "/manage", json=dict(edit_zone, cost=0.291))
        ).status_code == 400
        assert (await call("GET", view_url))["shipping"] == [first]
        edited_zone = (await call("POST", "/manage", edit_zone))["shipping"][0]
        assert edited_zone == dict(
            first, name="Local pickup", countries=["US", "CA"], cost=0.29
        )
        assert (
            await api.post(url + "/manage", json=dict(edit_zone, cost=0.39))
        ).status_code == 400
        assert (await call("GET", view_url))["shipping"] == [edited_zone]
        assert await call("POST", fiat_url, challenge) == original
        fresh = dict(challenge, request=secrets.token_hex(18))
        assert (await api.post(url + fiat_url, json=fresh)).status_code == 400
        assert (await call("GET", view_url))["products"][0]["quantity"] == 7
        updated = await call("POST", fiat_url, dict(fresh, expectedTotal=1.19))
        assert updated["amount"] == 1190
        assert (await call("GET", view_url))["products"][0]["quantity"] == 4
        saved_orders = {o["id"]: o for o in (await call("GET", "/dashboard"))["orders"]}
        assert saved_orders[original["id"]]["details"]["totalMinor"] == 109
        assert saved_orders[updated["id"]]["details"]["totalMinor"] == 119
        print(
            "Verified decimal quotes, rate failure, stale zone rollback and original invoice preservation",
            flush=True,
        )
        before = (await call("GET", "/dashboard"))["entries"]
        target = nip.PublicKey.parse(entry["pubkey"])
        history = {
            "id": "preexisting",
            "items": [{"product_id": "past", "quantity": 2}],
            "type": 0,
            "paid": True,
        }

        async def old_order(target, order):
            payload = await signer.nip04_encrypt(target, json.dumps(order))
            return (
                nip.EventBuilder(nip.Kind(4), payload)
                .tags([nip.Tag.public_key(target)])
                .custom_created_at(nip.Timestamp.from_secs(entry["created"] - 3600))
                .sign_with_keys(peer)
            ).as_json()

        historical = await old_order(target, history)
        restore = dict(action="restore-order", id=entry["id"], signedEvent=historical)
        async with httpx.AsyncClient(base_url=base, trust_env=False) as guest:
            assert (await guest.post(url + "/manage", json=restore)).status_code in (
                401,
                403,
            )
        forged = dict(json.loads(historical), sig="11" * 64)
        for invalid in [
            json.dumps(forged),
            await old_order(nip.Keys.generate().public_key(), history),
            await old_order(target, dict(history, id="order")),
        ]:
            assert (
                await api.post(url + "/manage", json=dict(restore, signedEvent=invalid))
            ).status_code == 400
        restored = await call("POST", "/manage", restore)
        assert (
            restored["status"] == "archived"
            and restored["details"]["items"] == history["items"]
        )
        assert not any(k in restored for k in ("paid", "wallet", "hash", "pr"))
        assert (await api.post(url + "/manage", json=restore)).status_code == 400
        assert (await api.get(url + "/receipt/" + restored["id"])).is_error
        assert (await call("GET", "/dashboard"))["entries"] == before
        print(
            "Verified merchant key import, redaction and read-only historical order restoration"
        )
        link = await call(
            "POST",
            "/manage",
            dict(data, title="Linked", stock=12, merchant=entry["id"]),
        )
        lid = link["id"]
        assert link["pubkey"] == entry["pubkey"] and link["profile"] == profile
        assert test_key not in json.dumps(link)
        sibling_payload = await signer.nip04_encrypt(
            target, json.dumps(dict(history, id="sibling-live"))
        )
        sibling_event = (
            nip.EventBuilder(nip.Kind(4), sibling_payload)
            .tags([nip.Tag.public_key(target)])
            .custom_created_at(nip.Timestamp.from_secs(entry["created"]))
            .sign_with_keys(peer)
        )
        assert (
            await api.post(
                url + "/manage",
                json=dict(restore, id=lid, signedEvent=sibling_event.as_json()),
            )
        ).status_code == 400
        assert (
            await api.post(url + "/manage", json=dict(imported, merchant=entry["id"]))
        ).status_code == 400
        assert (
            await api.post(url + "/manage", json=dict(data, merchant=lid))
        ).status_code == 400
        await call("POST", "/manage", dict(action="profile", id=lid, name="Shared"))
        assert (await call("GET", path))["profile"]["name"] == "Shared"
        assert not (await call("GET", view_url)).get("profile")
        await owner("profile", **profile)
        assert (await call("GET", "/view/" + lid))["profile"] == profile
        print("Verified linked profiles and independent merchant isolation", flush=True)

        async def stored(order_id):
            for offset in range(0, 100, 10):
                board = await call("GET", f"/dashboard?offset={offset}")
                for row in board["orders"]:
                    if row["id"] == order_id:
                        return row
            raise AssertionError("Order missing")

        async def current_merchant():
            entries = (await call("GET", "/dashboard"))["entries"]
            return next(e for e in entries if e["id"] == entry["id"])

        async def wait_state(state, field="restoreState"):
            async with asyncio.timeout(15):
                while (await current_merchant()).get(field) != state:
                    await asyncio.sleep(0.1)

        async def enqueue(*args):
            await relay.inbox.put(json.dumps(args))

        def merchant_event(kind, content, created, address=None):
            builder = nip.EventBuilder(nip.Kind(kind), json.dumps(content))
            if address is not None:
                builder = builder.tags([nip.Tag.parse(["d", address])])
            return json.loads(
                builder.custom_created_at(nip.Timestamp.from_secs(created))
                .sign_with_keys(merchant)
                .as_json()
            )

        with patch(
            "lnbits.core.wasm_ext.api.outbound_websockets.safe_websocket", simulated
        ):
            try:
                relay = Relay()
                await owner("restore-history")
                assert len(relay.sent) == 1
                op, sub, query = relay.sent[-1]
                assert op == "REQ" and query["authors"] == [entry["pubkey"]]
                assert query["kinds"] == [0, 4, 30017, 30018]
                stamp = entry["created"] - 3600
                latest = merchant_event(0, {"name": "Restored"}, stamp)
                outdated = merchant_event(0, {"name": "Outdated"}, stamp - 1)
                await enqueue("EVENT", sub, latest)
                await enqueue("EVENT", sub, outdated)
                await enqueue("EVENT", sub, latest)
                await enqueue("EVENT", sub, dict(latest, content='{"name":"Forged"}'))
                await enqueue(
                    "EVENT", sub, merchant_event(0, {"name": "Future"}, stamp + 7200)
                )
                await enqueue(
                    "EVENT", sub, merchant_event(30017, {"id": "old"}, stamp, "old")
                )
                await enqueue(
                    "EVENT", sub, merchant_event(30018, {"id": "x"}, stamp, "wrong")
                )
                await enqueue("CLOSED", sub, "fixture interrupted")
                await wait_state("retry scheduled")
                archived = (await owner("history"))["events"]
                assert {r["kind"] for r in archived} == {0, 30017}
                record = next(r for r in archived if r["kind"] == 0)
                assert record["content"] == {"name": "Restored"}
                assert (await call("GET", path))["profile"] == profile

                jobs = await get_scheduled_jobs_paginated(
                    "extension:" + EXT, user["id"]
                )
                assert len(jobs.data) == 1
                await outbound_websockets.stop(EXT)
                relay = Relay()
                await dispatch_wasm_schedule(jobs.data[0])
                op, resumed, query2 = relay.sent[-1]
                assert op == "REQ" and resumed != sub and query == query2
                await enqueue(
                    "EVENT", sub, merchant_event(0, {"name": "Stale socket"}, stamp + 5)
                )
                await enqueue("EVENT", resumed, latest)
                await enqueue(
                    "EVENT",
                    resumed,
                    merchant_event(30018, {"id": "x", "stall_id": "old"}, stamp, "x"),
                )
                reply_body = await nip.NostrSigner.keys(merchant).nip04_encrypt(
                    peer.public_key(),
                    json.dumps({"id": "bulk", "type": 2, "paid": True}),
                )
                report = (
                    nip.EventBuilder(nip.Kind(4), reply_body)
                    .tags([nip.Tag.public_key(peer.public_key())])
                    .custom_created_at(nip.Timestamp.from_secs(stamp))
                    .sign_with_keys(merchant)
                )
                await enqueue("EVENT", resumed, json.loads(report.as_json()))
                await enqueue("EOSE", resumed)
                await wait_state("reading orders")
                op, orders_sub, query = relay.sent[-1]
                assert op == "REQ" and query["#p"] == [entry["pubkey"]]
                broken = json.loads(
                    nip.EventBuilder(nip.Kind(4), "malformed ciphertext")
                    .tags([nip.Tag.public_key(target)])
                    .custom_created_at(nip.Timestamp.from_secs(stamp))
                    .sign_with_keys(peer)
                    .as_json()
                )
                await enqueue("EVENT", orders_sub, broken)
                await wait_state("disconnected", "subscription")
                relay = Relay()
                await dispatch_wasm_schedule(jobs.data[0])
                op, restarted, query2 = relay.sent[-1]
                assert op == "REQ" and query2 == query and restarted != orders_sub
                orders_sub = restarted
                await enqueue("EVENT", orders_sub, broken)
                first = json.loads(await old_order(target, dict(history, id="bulk")))
                conflict = json.loads(
                    await old_order(
                        target,
                        dict(
                            history,
                            id="bulk",
                            items=[{"product_id": "conflict", "quantity": 2}],
                        ),
                    )
                )
                for event in (first, first, conflict, forged, json.loads(historical)):
                    await enqueue("EVENT", orders_sub, event)
                await enqueue("EOSE", orders_sub)
                await wait_state("relay finished")
                assert (await current_merchant())["restorePartial"]
                archive = (await owner("history"))["events"]
                assert len(archive) == 4
                assert {r["kind"] for r in archive} == {0, 4, 30017, 30018}
                assert next(r for r in archive if r["kind"] == 4)["content"][
                    "reportedPaid"
                ]
                assert not (
                    await call("POST", "/manage", dict(action="history", id=fid))
                )["events"]
                select = dict(
                    action="adopt-profile", record=record["id"], event=latest["id"]
                )
                assert (
                    await api.post(url + "/manage", json=dict(select, id=fid))
                ).status_code == 400
                await call("POST", "/manage", dict(select, id=lid))
                assert (await call("GET", path))["profile"] == {"name": "Restored"}
                await owner("profile", **profile)
                all_orders = (await call("GET", "/dashboard"))["orders"]
                bulk = [r for r in all_orders if r["details"]["reference"] == "bulk"]
                assert len(bulk) == 1 and bulk[0]["status"] == "archived"
                assert bulk[0]["details"]["items"] == history["items"]
                assert (await call("GET", path))["products"] == held
                assert not any(f[0] == "EVENT" for f in relay.sent)
                await owner("disconnect")
                await outbound_websockets.stop(EXT)
                print(
                    "Verified signed bulk history, isolation, conflict rejection and interrupted relay sync",
                    flush=True,
                )

                relay = Relay()
                await call("POST", "/manage", dict(action="connect", id=lid))
                for frame in relay.sent[1:]:
                    assert frame[1]["pubkey"] == entry["pubkey"]
                    assert nip.Event.from_json(json.dumps(frame[1])).verify()

                # A replay with a different cart at a linked stall must not create another order.
                async def linked_order(reference):
                    payload = await signer.nip04_encrypt(
                        target,
                        json.dumps(
                            {
                                "id": reference,
                                "type": 0,
                                "items": [{"product_id": lid, "quantity": 1}],
                            }
                        ),
                    )
                    message = (
                        nip.EventBuilder(nip.Kind(4), payload)
                        .tags([nip.Tag.public_key(target)])
                        .sign_with_keys(peer)
                    )
                    await enqueue("EVENT", lid, json.loads(message.as_json()))

                await linked_order("order")
                await linked_order("linked-order")
                async with asyncio.timeout(15):
                    while relay.sent[-1][1]["kind"] != 4:
                        await asyncio.sleep(0.1)
                reply = json.loads(
                    await signer.nip04_decrypt(target, relay.sent[-1][1]["content"])
                )
                assert reply["id"] == "linked-order"
                assert (await call("GET", "/view/" + lid))["products"][0][
                    "quantity"
                ] == 11
                await call(
                    "POST",
                    "/manage",
                    dict(
                        action="withdraw",
                        id=lid,
                        confirm="REMOVE",
                        pubkey=link["pubkey"],
                    ),
                )
                assert not any(t[0] == "e" for t in relay.sent[-1][1]["tags"])
                assert (await call("GET", path))["profile"] == profile
                await call("POST", "/manage", dict(action="connect", id=lid))
                await call("POST", "/manage", dict(action="disconnect", id=lid))
            finally:
                await outbound_websockets.stop(EXT)

        async def new_checkout(title):
            payload = dict(name=title, request=secrets.token_hex(18))
            sale = await call("POST", "/submit/" + lid, payload)
            row = await stored(sale["id"])
            replace = dict(
                action="replace", id=lid, order=sale["id"], expectedHash=row["hash"]
            )
            return sale, payload, replace

        old, basket, replacement = await new_checkout("Late buyer")
        assert (await api.post(url + "/manage", json=replacement)).status_code == 400
        assert (
            await api.post(url + "/manage", json=dict(replacement, id=fid))
        ).status_code == 400
        initial_stock = (await call("GET", "/view/" + lid))["products"]

        async def fail_original(*args, **kwargs):
            payment = await get_standalone_payment(*args, **kwargs)
            if payment and payment.payment_hash == replacement["expectedHash"]:
                return payment.model_copy(update={"status": "failed"})
            return payment

        with patch("lnbits.core.crud.payments.get_standalone_payment", fail_original):
            issued = await asyncio.gather(
                *[api.post(url + "/manage", json=replacement) for _ in range(2)]
            )
            assert sorted(r.status_code for r in issued) == [200, 400]
            newer = next(r.json() for r in issued if r.status_code == 200)
        assert newer["id"] == old["id"] and newer["amount"] == old["amount"]
        assert newer["pr"] != old["pr"]
        assert await call("POST", "/submit/" + lid, basket) == newer
        assert (await call("GET", "/receipt/" + old["id"]))["pr"] == newer["pr"]
        await pay(old["pr"])
        assert (await call("GET", "/receipt/" + old["id"]))["status"] == "paid"
        ship = dict(action="ship", order=old["id"], id=lid)
        assert (await call("POST", "/manage", ship))["status"] == "shipped"
        await pay(newer["pr"])
        receipt = await call("GET", "/receipt/" + old["id"])
        assert (
            receipt["status"] == "shipped"
            and receipt["overpaid"]
            and "pr" not in receipt
        )
        assert len((await stored(old["id"]))["paidHashes"]) == 2
        assert (await api.post(url + "/manage", json=ship)).status_code == 400
        assert (await call("GET", "/view/" + lid))["products"] == initial_stock
        print(
            "Verified concurrent replacement, late settlement and single fulfillment",
            flush=True,
        )

        from datetime import UTC, datetime, timedelta
        from lnbits.core.crud.payments import update_payment

        async def expire(title):
            old, _, replace = await new_checkout(title)
            payment = await get_standalone_payment(
                replace["expectedHash"], incoming=True
            )
            payment.expiry = datetime.now(UTC) - timedelta(seconds=30)
            await update_payment(payment)
            check = dict(action="reconcile", id=lid, order=old["id"])
            assert (await call("POST", "/manage", check))["status"] == "failed"
            return old, replace, check

        expired, replace, check = await expire("Interrupted replacement")
        with patch("lnbits.core.services.payments.create_payment_request", interrupted):
            assert (await api.post(url + "/manage", json=replace)).is_error
        assert (await api.post(url + "/manage", json=replace)).status_code == 400
        assert (
            await api.post(
                url + "/manage", json=dict(check, hash=replace["expectedHash"])
            )
        ).status_code == 400
        assert (await stored(expired["id"]))["status"] == "issuing"
        await pay(lost[-1].bolt11)
        async with asyncio.timeout(15):
            while (await stored(expired["id"]))["status"] != "paid":
                await asyncio.sleep(0.1)
        for width in (1440, 390):
            await expire(f"Expired {width}")
        print(
            "Verified actual LNbits expiry and interrupted replacement recovery",
            flush=True,
        )
        browser = await asyncio.create_subprocess_exec(
            "node",
            "dev/browser.mjs",
            cwd=ROOT,
            env=dict(
                os.environ,
                BASE_URL=base,
                ADMIN_TOKEN=token,
                ENTRY_ID=entry["id"],
                FIAT_ID=fid,
            ),
        )
        if await browser.wait():
            raise RuntimeError("Browser verification failed")
        no_url = dict(data, relayProvider="multirelay")
        del no_url["relay"]
        created = await call("POST", "/manage", no_url)
        assert created["relayProvider"] == "multirelay" and "relay" not in created
        assert "relayProvider" not in await call("GET", "/view/" + created["id"])
        invalid = dict(no_url, relayProvider="unapproved")
        assert (await api.post(url + "/manage", json=invalid)).status_code == 400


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
            # Drive the real schedule dispatcher explicitly at each relay
            # transition. A wall clock tick could otherwise race assertions.
            LNBITS_SCHEDULER_ENABLED="false",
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
