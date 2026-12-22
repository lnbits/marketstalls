"""Entrypoint used only by the isolated FakeWallet test image."""

import hashlib
import json
import os
from contextlib import asynccontextmanager
from pathlib import Path
from zipfile import ZipFile

import uvicorn
from websockets.asyncio.client import connect

MANIFEST = "https://fixtures.invalid/releases.json"
TARGETS = {
    "wss://first.example/": "ws://relay1:7777",
    "wss://second.example/": "ws://relay2:7777",
}


def local_packages():
    # Use the normal extension manager, including release hash verification,
    # manifest validation, WASM installation, permission checks and migrations.
    from lnbits.core.models import extensions

    releases = []
    documents = {MANIFEST: {"extensions": releases}}
    archives = {}
    for package in Path("/packages").glob("*.zip"):
        with ZipFile(package) as archive:
            extension = package.stem.split("-")[0]
            config = json.loads(archive.read(f"{extension}/config.json"))
        name = config["id"]
        url = f"https://fixtures.invalid/{package.name}"
        details = f"https://fixtures.invalid/{name}/config.json"
        documents[details] = config
        archives[url] = package
        releases.append(
            dict(
                config,
                archive=url,
                hash=hashlib.sha256(package.read_bytes()).hexdigest(),
                details_link=details,
                repo=f"https://github.com/lnbits/{name}",
            )
        )

    async def fetch(url, error_msg):
        return documents[url]

    async def download(url, save_path):
        save_path.write_bytes(archives[url].read_bytes())

    extensions.extension_metadata_get = fetch
    extensions.download_url_async = download


@asynccontextmanager
async def dial(url, **kwargs):
    # Same injection point as MultiRelay's strfry test. Refuse everything
    # outside the two exact test endpoints, including paths and redirects.
    if url not in TARGETS:
        raise OSError("Unconfigured test relay")
    async with connect(TARGETS[url], proxy=None) as socket:
        yield socket


async def price(currency):
    return 100000.0


async def rates(currency):
    return [("fixture", 100000.0)]


def main():
    os.environ.update(
        HOST="0.0.0.0",
        PORT="5000",
        LNBITS_BASEURL="http://127.0.0.1:15000",
        LNBITS_DATA_FOLDER="/app/data",
        LNBITS_EXTENSIONS_PATH="/app/data",
        LNBITS_WASM_EXTENSIONS_PATH="/app/data/wasm_extensions",
        LNBITS_DATABASE_URL="",
        LNBITS_EXTENSIONS_DEFAULT_INSTALL="[]",
        LNBITS_EXTENSIONS_MANIFESTS="[]",
        LNBITS_WASM_EXTENSIONS_MANIFESTS=json.dumps([MANIFEST]),
        LNBITS_BACKEND_WALLET_CLASS="FakeWallet",
        LNBITS_ADMIN_UI="true",
        LNBITS_SCHEDULER_ENABLED="true",
        LNBITS_RATE_LIMIT_NO="3000",
        # Docker Desktop can take over 500ms for real WASM storage work
        # while concurrently recording multiple Chromium videos.
        WASM_RUNTIME_TRANSACTION_TIMEOUT_MS="3000",
        WASM_RUNTIME_MAX_EXECUTION_MS="15000",
        LIGHTNING_INVOICE_EXPIRY="90",
        AUTH_HTTPS_ONLY="false",
        LNBITS_ENABLE_LOG_TO_FILE="false",
        DEBUG="false",
    )
    from lnbits.app import create_app
    from lnbits.core import tasks
    from lnbits.core.wasm_ext.api import outbound_websockets
    from lnbits.utils import exchange_rates

    local_packages()
    outbound_websockets.safe_websocket = dial
    tasks.btc_price_from_aggregator = exchange_rates.btc_price_from_aggregator = price
    tasks.btc_rates = exchange_rates.btc_rates = rates
    uvicorn.run(create_app(), host="0.0.0.0", port=5000, access_log=False)


if __name__ == "__main__":
    main()
