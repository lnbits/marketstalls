use lnbits::extension::host as h;
use serde_json::{Value as V, json};
wit_bindgen::generate!({path:"wasm/marketstalls.wit",world:"marketstalls", generate_all});
type Res<T = V> = Result<T, &'static str>;
const APP: &str = "marketstalls";
const E: &str = "entries";
const O: &str = "orders";
fn id() -> String {
    h::random_id(&h::RandomIdRequest { prefix: "r".into() }).id
}
fn now() -> u64 {
    h::now().timestamp
}
fn text<'a>(v: &'a V, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("").trim()
}
fn field<'a>(v: &'a V, k: &str) -> Res<&'a str> {
    let t = text(v, k);
    if t.is_empty() || t.len() > 2000 {
        return Err("Missing or invalid field");
    }
    Ok(t)
}
fn num(v: &V, k: &str) -> u64 {
    v[k].as_u64()
        .or_else(|| text(v, k).parse().ok())
        .unwrap_or_default()
}
fn bounded(v: &V, k: &str, max: u64) -> Res<u64> {
    let n = num(v, k);
    if n == 0 || n > max {
        Err("Amount out of range")
    } else {
        Ok(n)
    }
}
fn tx<T>(f: impl FnOnce(&str) -> Res<T>) -> Res<T> {
    let t = h::storage_start_transaction();
    match f(&t.tx_id) {
        Ok(x) if h::storage_commit_transaction(&t).ok => Ok(x),
        Ok(_) => Err("Commit uncertain"),
        Err(e) => {
            h::storage_rollback_transaction(&t);
            Err(e)
        }
    }
}
fn decode(row: &V) -> Res {
    serde_json::from_str(text(row, "data_json")).map_err(|_| "Invalid record")
}
fn get(table: &str, key: &str, t: Option<&str>) -> Res {
    if key.is_empty() || key.len() > 128 {
        return Err("Invalid ID");
    }
    let r = h::storage_get(&h::StorageGetRequest {
        table: table.into(),
        id: key.into(),
        tx_id: t.map(Into::into),
    });
    decode(&serde_json::from_str(&r.data_json.ok_or("Not found")?).map_err(|_| "Invalid row")?)
}
fn put(table: &str, v: &V, t: Option<&str>) -> Res<()> {
    let row = json!({"id":field(v,"id")?,"wallet":text(v,"wallet"),"parent":text(v,"parent"),"provider":text(v,"provider"),"data_json":v.to_string()});
    if !h::storage_set(&h::StorageSetRequest {
        table: table.into(),
        data_json: row.to_string(),
        tx_id: t.map(Into::into),
    })
    .ok
    {
        return Err("Storage failed");
    }
    Ok(())
}
fn change(table: &str, key: &str, f: impl FnOnce(&mut V) -> Res<()>) -> Res {
    tx(|t| {
        let mut v = get(table, key, Some(t))?;
        f(&mut v)?;
        put(table, &v, Some(t))?;
        Ok(v)
    })
}
fn rows(table: &str, filter: V, offset: u32) -> Res<Vec<V>> {
    let r = h::storage_get_paginated(&h::StoragePaginatedRequest {
        table: table.into(),
        filters_json: filter.to_string(),
        search: String::new(),
        search_fields: vec![],
        sort_by: "id".into(),
        descending: false,
        limit: 100,
        offset,
        tx_id: None,
    });
    let page: Vec<V> = serde_json::from_str(&r.rows_json).map_err(|_| "Invalid list")?;
    page.iter().map(decode).collect()
}
fn wallet_list() -> Vec<V> {
    h::list_user_wallets(&h::WalletsRequest { wallet_type: None })
        .wallets
        .into_iter()
        .map(|w| json!({"id":w.id,"name":w.name,"type":w.wallet_type,"ready":w.receiving_ready}))
        .collect()
}
fn owner_view(mut v: V) -> V {
    for k in [
        "secret",
        "wrapped",
        "socket",
        "schedule",
        "access",
        "clientSecret",
        "oauth",
        "k1",
        "k2",
        "privateKey",
        "password",
        "token",
        "otp",
        "challenge",
        "statusToken",
    ] {
        v.as_object_mut().unwrap().remove(k);
    }
    v
}
fn dashboard(v: V) -> Res {
    let offset = num(&v, "offset").min(1_000_000) as u32;
    let entries: Vec<_> = rows(E, json!({}), offset)?
        .into_iter()
        .map(owner_view)
        .collect();
    let orders: Vec<_> = rows(O, json!({}), offset)?
        .into_iter()
        .map(owner_view)
        .collect();
    Ok(json!({"entries":entries,"orders":orders,"wallets":wallet_list()}))
}
fn manage(v: V) -> Res {
    match text(&v, "action") {
        "create" => {
            let origin = field(&v, "origin")?;
            let url = url::Url::parse(origin).map_err(|_| "Invalid origin")?;
            if url.origin().ascii_serialization() != origin
                || !(url.scheme() == "https"
                    || url.scheme() == "http"
                        && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
            {
                return Err("Use the LNbits HTTPS origin");
            }
            let wallet = text(&v, "wallet");
            if !wallet_list()
                .iter()
                .any(|w| w["id"] == wallet && w["type"] == "lightning")
            {
                return Err("Select an owned wallet");
            }
            let mut e = json!({"id":id(),"origin":origin,"title":field(&v,"title")?,"description":text(&v,"description"),"wallet":wallet,"active":true,"created":now()});
            configure(&mut e, &v)?;
            put(E, &e, None)?;
            Ok(owner_view(e))
        }
        "edit" => Ok(owner_view(change(E, field(&v, "id")?, |e| {
            e["title"] = json!(field(&v, "title")?);
            e["description"] = json!(text(&v, "description"));

            Ok(())
        })?)),
        "disconnect" => disconnect(&get(E, field(&v, "id")?, None)?),
        "toggle" => {
            let e = change(E, field(&v, "id")?, |e| {
                if !e["privateKey"].is_string() {
                    return Err("Identity retired");
                }
                e["active"] = json!(e["active"] != true);
                Ok(())
            })?;
            if e["active"] == false {
                disconnect(&e)
            } else {
                Ok(owner_view(e))
            }
        }
        _ => admin(v),
    }
}
fn active(key: &str) -> Res {
    let e = get(E, key, None)?;
    if e["active"] != true {
        return Err("Disabled");
    }
    Ok(e)
}
fn public(e: &V) -> V {
    let mut out = json!({});
    for k in ["title", "description", "currency", "pubkey", "shipping"] {
        if !e[k].is_null() {
            out[k] = e[k].clone()
        }
    }
    if let Some(products) = e["products"].as_array() {
        out["products"] = json!(
            products
                .iter()
                .filter(|p| p["active"] == true)
                .collect::<Vec<_>>()
        )
    }
    out
}
struct Port;
fn run(raw: String, f: fn(V) -> Res, lnurl: bool) -> String {
    let result = serde_json::from_str(&raw)
        .map_err(|_| "Invalid JSON")
        .and_then(f);
    let (status, body) = match result {
        Ok(x) => (200, x),
        Err(reason) if lnurl => (200, json!({"status":"ERROR","reason":reason})),
        Err(reason) => (400, json!({"detail":reason})),
    };
    json!({"status":status,"headers":{"cache-control":"private, no-store"},"body":body}).to_string()
}
impl Guest for Port {
    fn manage(s: String) -> String {
        run(s, manage, false)
    }
    fn dashboard(s: String) -> String {
        run(s, dashboard, false)
    }
    fn show(s: String) -> String {
        run(s, show, false)
    }
    fn submit(s: String) -> String {
        run(s, submit, false)
    }
    fn receipt(s: String) -> String {
        run(s, receipt, false)
    }
    fn settle(s: String) -> String {
        run(s, settle, false)
    }
    fn maintain(s: String) -> String {
        run(s, maintain, false)
    }
    fn relay(s: String) -> String {
        run(s, relay, false)
    }
}
export!(Port);
#[test]
fn public_data_omits_keys() {
    let row = json!({"title":"shop","secret":"redact","k1":"redact","wallet":"redact","access":"redact","privateKey":"redact"});
    assert_eq!(public(&row), json!({"title":"shop"}));
}
#[test]
fn rejects_bad_amounts() {
    for x in [
        json!({"n":-1}),
        json!({"n":0}),
        json!({"n":"NaN"}),
        json!({"n":101}),
    ] {
        assert!(bounded(&x, "n", 100).is_err())
    }
    assert_eq!(bounded(&json!({"n":"100"}), "n", 100), Ok(100));
}

const KIND: u64 = 4;
fn product(v: &V, key: &str) -> Res {
    let name = field(v, "title")?;
    let image = text(v, "image");
    if !image.is_empty()
        && !url::Url::parse(image).is_ok_and(|u| {
            u.scheme() == "https"
                && u.host().is_some()
                && u.username().is_empty()
                && u.password().is_none()
        })
    {
        return Err("Use an HTTPS image URL");
    }
    if name.len() > 120 || text(v, "description").len() > 1000 || text(v, "categories").len() > 200
    {
        return Err("Product details too long");
    }
    let extra = num(v, "extra");
    if extra > 1_000_000_000 {
        return Err("Invalid shipping surcharge");
    }
    Ok(
        json!({"id":key,"name":name,"description":text(v,"description"),"price":bounded(v,"price",1_000_000_000)?,
        "quantity":num(v,"stock").min(1_000_000),"active":true,"extra":extra,
        "categories":text(v,"categories").split(',').map(str::trim).filter(|s|!s.is_empty()).collect::<Vec<_>>(),
        "images":if image.is_empty(){vec![]}else{vec![image]}}),
    )
}
fn configure(e: &mut V, v: &V) -> Res<()> {
    let currency = if text(v, "currency").is_empty() {
        "SAT".to_owned()
    } else {
        text(v, "currency").to_uppercase()
    };
    if currency != "SAT"
        && !lnbits::extension::utils_currencies::list_currencies()
            .currencies
            .contains(&currency)
    {
        return Err("Unsupported currency");
    }
    e["currency"] = json!(currency);
    e["products"] = json!([product(v, field(e, "id")?)?]);
    e["shipping"] = json!([]);
    identity(e, v)
}
fn catalog(e: &V) -> Res<&Vec<V>> {
    e["products"].as_array().ok_or("Invalid catalog")
}
fn publish(e: &V) -> Res<()> {
    let mut messages = vec![(
        30017,
        json!({"id":e["id"],"name":e["title"],"description":e["description"],"currency":e["currency"],"shipping":e["shipping"]}),
    )];
    for p in catalog(e)? {
        let mut item = p.clone();
        item["stall_id"] = e["id"].clone();
        item["currency"] = e["currency"].clone();
        item["shipping"] = json!(
            e["shipping"]
                .as_array()
                .ok_or("Invalid shipping")?
                .iter()
                .map(|z| json!({"id":z["id"],"cost":p["extra"]}))
                .collect::<Vec<_>>()
        );
        messages.push((30018, item))
    }
    for (kind, content) in messages {
        let mut tags = vec![json!(["d", content["id"]])];
        if let Some(categories) = content["categories"].as_array() {
            for c in categories {
                tags.push(json!(["t", c]))
            }
        }
        let unsigned = if content["active"] == false {
            json!({"kind":5,"created_at":now(),"tags":[["a",format!("30018:{}:{}",field(e,"pubkey")?,field(&content,"id")?)]],"content":"Product retired"})
        } else {
            json!({"kind":kind,"created_at":now(),"tags":tags,"content":content.to_string()})
        };
        send(e, json!(["EVENT", sign(e, unsigned)?]))?;
    }
    Ok(())
}
fn notify(e: &V, o: &V) -> Res<()> {
    if o["parent"] != e["id"] || !matches!(text(o, "status"), "paid" | "shipped") {
        return Err("Order not paid");
    }
    reply(
        e,
        field(&o["details"], "peer")?,
        json!({"id":o["details"]["reference"],"type":2,"paid":true,"shipped":o["status"]=="shipped","message":o["tracking"]}),
    )?;
    change(O, field(o, "id")?, |row| {
        row["notified"] = row["status"].clone();
        Ok(())
    })?;
    Ok(())
}
fn admin(v: V) -> Res {
    let key = field(&v, "id")?;
    let e = active(key)?;
    match text(&v, "action") {
        "connect" => {
            let entry = connect(&e)?;
            publish(&entry)?;
            Ok(owner_view(entry))
        }
        "product" | "retire" => Ok(owner_view(change(E, key, |row| {
            let list = row["products"].as_array_mut().ok_or("Missing products")?;
            if !text(&v, "product").is_empty() {
                let p = list
                    .iter_mut()
                    .find(|p| p["id"] == v["product"])
                    .ok_or("Unknown product")?;
                if v["action"] == "retire" {
                    p["active"] = json!(false)
                } else {
                    *p = product(&v, field(&v, "product")?)?
                }
            } else if v["action"] == "product" && list.len() < 25 {
                list.push(product(&v, &id())?)
            } else {
                return Err("Invalid product or catalog full");
            }
            Ok(())
        })?)),
        "zone" | "remove-zone" => Ok(owner_view(change(E, key, |row| {
            let zones = row["shipping"].as_array_mut().ok_or("Invalid shipping")?;
            if v["action"] == "remove-zone" {
                zones.retain(|z| z["id"] != v["zone"]);
                return Ok(());
            }
            let cost = v["cost"]
                .as_u64()
                .filter(|n| *n <= 1_000_000_000)
                .ok_or("Invalid cost")?;
            if zones.len() >= 12 || text(&v, "countries").len() > 300 {
                return Err("Shipping limit reached");
            }
            zones.push(json!({"id":id(),"name":field(&v,"name")?,"cost":cost,"countries":text(&v,"countries").split(',').map(str::trim).filter(|x|!x.is_empty()).collect::<Vec<_>>()}));
            Ok(())
        })?)),
        "ship" => {
            let o = change(O, field(&v, "order")?, |o| {
                if o["parent"] != e["id"] || o["status"] != "paid" {
                    return Err("Order not paid");
                }
                o["status"] = json!("shipped");
                o["tracking"] = json!(text(&v, "tracking"));
                Ok(())
            })?;
            if o["details"]["peer"].is_string() && e["socket"].is_string() {
                notify(&e, &o)?
            }
            Ok(owner_view(o))
        }
        "notify" => {
            notify(&e, &get(O, field(&v, "order")?, None)?)?;
            Ok(json!({"sent":true}))
        }
        "release" => release(&e, field(&v, "order")?),
        _ => Err("Unknown action"),
    }
}
fn quote(e: &V, items: &V, zone: &str) -> Res<(u64, Vec<V>)> {
    let list = items
        .as_array()
        .filter(|l| !l.is_empty() && l.len() <= 25)
        .ok_or("Choose at least one product")?;
    let products = catalog(e)?;
    let zones = e["shipping"].as_array().ok_or("Invalid shipping")?;
    let mut total = if zones.is_empty() && zone.is_empty() {
        0
    } else {
        num(
            zones
                .iter()
                .find(|z| z["id"] == zone)
                .ok_or("Choose a shipping zone")?,
            "cost",
        )
    };
    let mut lines: Vec<V> = vec![];
    for item in list {
        let key = field(item, "product_id")?;
        if lines.iter().any(|line| line["product_id"] == key) {
            return Err("Duplicate product");
        }
        let p = products
            .iter()
            .find(|p| p["id"] == key && p["active"] == true)
            .ok_or("Unknown product")?;
        let qty = bounded(item, "quantity", 1000)?;
        if qty > num(p, "quantity") {
            return Err("Insufficient stock");
        }
        let extra = if zone.is_empty() { 0 } else { num(p, "extra") };
        let cost = num(p, "price")
            .checked_add(extra)
            .and_then(|n| n.checked_mul(qty))
            .ok_or("Invalid price")?;
        total = total.checked_add(cost).ok_or("Invalid total")?;
        lines.push(json!({"product_id":key,"name":p["name"],"price":p["price"],"quantity":qty,"extra":extra}));
    }
    Ok((total, lines))
}
fn checkout(e: &V, v: &V, mut details: V) -> Res {
    let zone = text(v, "shipping_id");
    let (price, lines) = quote(e, &v["items"], zone)?;
    if !zone.is_empty() {
        details["address"] = json!(field(v, "address")?)
    }
    details["shipping_id"] = json!(zone);
    details["items"] = json!(lines);
    details["currency"] = e["currency"].clone();
    details["total"] = json!(price);
    let sats = if e["currency"] == "SAT" {
        price
    } else {
        lnbits::extension::utils_currencies::fiat_to_sats(
            &lnbits::extension::utils_currencies::Conversion {
                currency: field(e, "currency")?.into(),
                amount: price as f64,
            },
        )
        .amount_sat
    };
    order(e, sats, details)
}
fn incoming(e: &V, peer: &str, v: &V) -> Res {
    if v["type"] != 0 {
        return Err("Unsupported message");
    }
    let reference = field(v, "id")?;
    if reference.len() > 100 || v["contact"].to_string().len() > 2000 {
        return Err("Order too large");
    }
    let previous = rows(
        "inbox",
        json!({"parent":e["id"],"provider":peer,"wallet":reference}),
        0,
    )?;
    let invoice = if let Some(row) = previous.first() {
        let old = get(O, field(row, "order")?, None)?;
        if old["parent"] != e["id"] || old["details"]["peer"] != peer {
            return Err("Unknown order");
        }
        if matches!(text(&old, "status"), "paid" | "shipped") {
            notify(e, &old)?;
            return Ok(json!({"received":true}));
        }
        if old["status"] != "pending" {
            return Err("Reconcile original order");
        }
        old
    } else {
        checkout(
            e,
            v,
            json!({"reference":reference,"peer":peer,"contact":v["contact"]}),
        )?
    };
    reply(
        e,
        peer,
        json!({"id":reference,"type":1,"message":"Payment requested","payment_options":[{"type":"ln","link":invoice["pr"]}]}),
    )?;
    Ok(json!({"received":true}))
}
fn submit(mut v: V) -> Res {
    let e = active(field(&v, "id")?)?;
    if v["items"].is_null() {
        v["items"] = json!([{"product_id":e["id"],"quantity":1}]);
    }
    checkout(
        &e,
        &v,
        json!({"name":field(&v,"name")?,"contact":text(&v,"contact")}),
    )
}
fn adjust(row: &mut V, o: &V, restore: bool) -> Res<()> {
    for line in o["details"]["items"].as_array().ok_or("Missing items")? {
        let p = row["products"]
            .as_array_mut()
            .ok_or("Missing products")?
            .iter_mut()
            .find(|p| p["id"] == line["product_id"])
            .ok_or("Unknown product")?;
        let stock = num(p, "quantity");
        let qty = num(line, "quantity");
        p["quantity"] = json!(
            if restore {
                stock.checked_add(qty)
            } else {
                stock.checked_sub(qty)
            }
            .ok_or("Stock conflict")?
        );
    }
    Ok(())
}
fn reserve(e: &V, o: &V) -> Res<()> {
    tx(|t| {
        let mut current = get(E, field(e, "id")?, Some(t))?;
        if current != *e || current["active"] != true {
            return Err("Catalog changed, refresh before ordering");
        }
        adjust(&mut current, o, false)?;
        if o["details"]["peer"].is_string() {
            put(
                "inbox",
                &json!({"id":id(),"parent":e["id"],"wallet":o["details"]["reference"],"provider":o["details"]["peer"],"order":o["id"]}),
                Some(t),
            )?;
        }
        put(E, &current, Some(t))?;
        put(O, o, Some(t))
    })
}
fn release(e: &V, key: &str) -> Res {
    let o = get(O, key, None)?;
    if o["parent"] != e["id"] || o["status"] != "pending" {
        return Err("Order not pending");
    }
    let status = h::invoice_status(&h::InvoiceStatusRequest {
        payment_hash: field(&o, "hash")?.into(),
        source_id: key.into(),
    });
    if !status.failed || status.paid || status.pending {
        return Err("Payment not definitively failed");
    }
    tx(|t| {
        let mut current = get(E, field(e, "id")?, Some(t))?;
        let mut saved = get(O, key, Some(t))?;
        if saved != o {
            return Err("Order changed");
        }
        adjust(&mut current, &o, true)?;
        saved["status"] = json!("released");
        put(E, &current, Some(t))?;
        put(O, &saved, Some(t))?;
        Ok(json!({"released":true}))
    })
}
#[test]
fn cart_checks_stock_and_shipping() {
    let mut e = json!({"products":[{"id":"a","active":true,"price":3,"quantity":3,"extra":1},{"id":"b","active":true,"price":5,"quantity":1}],"shipping":[{"id":"z","cost":9}]});
    let items = json!([{"product_id":"a","quantity":2},{"product_id":"b","quantity":1}]);
    let (total, lines) = quote(&e, &items, "z").unwrap();
    assert_eq!(total, 22);
    let o = json!({"details":{"items":lines}});
    let before = e.clone();
    adjust(&mut e, &o, false).unwrap();
    assert!(quote(&e, &items, "z").is_err());
    adjust(&mut e, &o, true).unwrap();
    assert_eq!(e, before);
    assert!(quote(&e, &items, "bad").is_err());
    assert!(quote(&e, &json!([items[0], items[0]]), "z").is_err());
}
#[test]
fn rejects_unknown_product() {
    assert!(
        incoming(
            &json!({"id":"item"}),
            "peer",
            &json!({"type":0,"items":[{"product_id":"other","quantity":1}]})
        )
        .is_err()
    )
}

fn order(e: &V, amount: u64, details: V) -> Res {
    if amount == 0 || amount > 2_100_000_000_000_000 {
        return Err("Invalid invoice amount");
    }
    let mut o = json!({"id":id(),"parent":e["id"],"wallet":e["wallet"],"provider":text(e,"provider"),"amount":amount,"msat":amount*1000,"created":now(),"status":"issuing","details":details});
    reserve(e, &o)?;
    let source_id = field(&o, "id")?.to_owned();
    let memo = field(e, "title")?.to_owned();
    let (hash, pr, msat) = {
        let inv = h::create_invoice_public(&h::InvoicePublicRequest {
            source_id: source_id.clone(),
            amount: amount as f64,
            currency: "sat".into(),
            memo,
            extra: vec![],
            description_hash: None,
            unhashed_description: None,
        });
        (inv.payment_hash, inv.payment_request, amount * 1000)
    };
    if hash.is_empty() || pr.is_empty() || msat == 0 {
        return Err("Invoice binding unavailable");
    }
    o["hash"] = json!(hash);
    o["pr"] = json!(pr);
    o["msat"] = json!(msat);
    o["status"] = json!("pending");
    change(O, &source_id, |r| {
        if r["status"] != "issuing" {
            return Err("Invoice changed");
        }
        *r = o.clone();
        Ok(())
    })?;
    Ok(
        json!({"id":source_id,"pr":pr,"amount":amount,"routes":[],"successAction":{"tag":"url","description":"View receipt","url":format!("{}/ext/{APP}/r/{source_id}",text(e,"origin"))}}),
    )
}
fn matches(o: &V, event: &V) -> bool {
    event["status"] == "success"
        && event["pending"] == false
        && event["extension"] == APP
        && event["walletId"] == o["wallet"]
        && event["paymentHash"] == o["hash"]
        && event["amount"] == o["msat"]
        && event["extra"]["source_id"] == o["id"]
        && num(o, "msat") > 0
        && !text(o, "hash").is_empty()
}
fn settle(event: V) -> Res {
    let key = field(&event["extra"], "source_id")?;
    let o = get(O, key, None)?;
    if !matches(&o, &event) {
        return Err("Unrelated payment");
    }
    fulfill(key)?;
    Ok(json!({"ok":true}))
}
fn fulfill(key: &str) -> Res<()> {
    let changed = tx(|t| {
        let mut o = get(O, key, Some(t))?;
        if o["status"] != "pending" {
            return Ok(None);
        }
        let mut e = get(E, field(&o, "parent")?, Some(t))?;
        o["status"] = json!("paid");
        o["settled"] = json!(now());
        paid(&mut e, &mut o)?;
        put(E, &e, Some(t))?;
        put(O, &o, Some(t))?;
        Ok(Some((e, o)))
    })?;
    if let Some((e, o)) = changed {
        after(&e, &o)?
    }
    Ok(())
}
fn receipt(v: V) -> Res {
    let key = field(&v, "id")?;
    let mut o = get(O, key, None)?;
    if o["status"] == "pending" && text(&o, "provider").is_empty() {
        let s = h::invoice_status(&h::InvoiceStatusRequest {
            payment_hash: field(&o, "hash")?.into(),
            source_id: key.into(),
        });
        if s.paid
            && !s.failed
            && !s.pending
            && i128::from(s.amount_msat) == i128::from(num(&o, "msat"))
        {
            fulfill(key)?;
            o = get(O, key, None)?;
        }
    }
    let mut out = json!({"status":o["status"],"amount":o["amount"]});
    if o["status"] == "shipped" {
        out["tracking"] = o["tracking"].clone();
    }
    Ok(out)
}
#[test]
fn settlement_is_bound_to_the_invoice() {
    let o = json!({"wallet":"w","hash":"h","id":"a","msat":1000});
    let v = json!({"walletId":"w","paymentHash":"h","extension":APP,"status":"success","amount":1000,"pending":false,"extra":{"source_id":"a"}});
    assert!(matches(&o, &v));
    for k in [
        "walletId",
        "paymentHash",
        "extension",
        "status",
        "amount",
        "pending",
        "extra",
    ] {
        let mut bad = v.clone();
        bad[k] = V::Null;
        assert!(!matches(&o, &bad))
    }
}

use lnbits::extension::nostr as nip;
fn identity(e: &mut V, v: &V) -> Res<()> {
    let url = url::Url::parse(field(v, "relay")?).map_err(|_| "Invalid relay")?;
    if url.scheme() != "wss"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_some()
        || url.host().is_none()
    {
        return Err("Use a public WSS relay");
    }
    let keys = nip::generate_keypair();
    e["relay"] = json!(url.as_str());
    e["privateKey"] = json!(keys.private_key);
    e["pubkey"] = json!(keys.public_key);
    Ok(())
}
fn sign(e: &V, event: V) -> Res {
    let result = nip::sign_event(&nip::SignedInput {
        private_key: field(e, "privateKey")?.into(),
        event_json: event.to_string(),
    });
    serde_json::from_str(&result.event_json).map_err(|_| "Invalid signature response")
}
fn send(e: &V, frame: V) -> Res<()> {
    let r = h::websocket_send(&h::Frame {
        connection_id: field(e, "socket")?.into(),
        text: frame.to_string(),
    });
    if r.sent {
        Ok(())
    } else {
        Err("Reconnect the relay")
    }
}

use lnbits::extension::scheduler;
fn maintain(v: V) -> Res {
    let e = get(E, field(&v["data"], "id")?, None)?;
    if e["active"] == true && e["schedule"] == v["scheduleId"] && e["schedule"].is_string() {
        subscribe(&e, false)?;
    }
    Ok(json!({"ok":true}))
}
fn disconnect(e: &V) -> Res {
    let saved = change(E, field(e, "id")?, |row| {
        row["schedule"] = V::Null;
        row["socket"] = V::Null;
        Ok(())
    })?;
    if let Some(job) = e["schedule"].as_str() {
        scheduler::delete_schedule(&scheduler::DeleteRequest {
            id: job.into(),
            scope: "user".into(),
        });
    }
    if let Some(socket) = e["socket"].as_str() {
        h::websocket_close(&h::Connection {
            connection_id: socket.into(),
        });
    }
    Ok(owner_view(saved))
}
fn connect(e: &V) -> Res {
    let key = field(e, "id")?;
    if e["schedule"].is_null() {
        let saved = scheduler::set_schedule(&scheduler::Settings {
            id: None,
            handler: "maintain".into(),
            cron_expression: "* * * * *".into(),
            timezone: "UTC".into(),
            enabled: true,
            scope: "user".into(),
            payload_json: json!({"id":key}).to_string(),
        });
        let job: V =
            serde_json::from_str(&saved.schedule_json).map_err(|_| "Invalid schedule response")?;
        change(E, key, |row| {
            row["schedule"] = json!(field(&job, "id")?);
            Ok(())
        })?;
    }
    subscribe(e, true)
}
fn subscribe(e: &V, force: bool) -> Res {
    let key = field(e, "id")?;
    let c = h::websocket_open(&h::OpenRequest {
        url: field(e, "relay")?.into(),
        name: Some(key.into()),
    });
    if !force && e["socket"] == c.connection_id {
        return Ok(e.clone());
    }
    let mut current = e.clone();
    current["socket"] = json!(c.connection_id);
    send(
        &current,
        json!(["REQ",key,{"kinds":[KIND],"#p":[e["pubkey"]],"since":now().saturating_sub(300)}]),
    )?;
    change(E, key, |entry| {
        entry["socket"] = current["socket"].clone();
        Ok(())
    })
}
fn reply(e: &V, peer: &str, data: V) -> Res<()> {
    let msg = nip::EncryptInput {
        private_key: field(e, "privateKey")?.into(),
        public_key: peer.into(),
        plaintext: data.to_string(),
    };
    let content = if KIND == 4 {
        nip::nip04_encrypt(&msg)
    } else {
        nip::nip44_encrypt(&msg)
    };
    let event = sign(
        e,
        json!({"created_at":now(),"kind":KIND,"content":content.ciphertext,"tags":[["p",peer]]}),
    )?;
    send(e, json!(["EVENT", event]))
}
fn relay(v: V) -> Res {
    if v["type"] == "closed" {
        let socket = field(&v, "connectionId")?;
        for entry in rows(E, json!({}), 0)? {
            if entry["socket"] == socket {
                change(E, field(&entry, "id")?, |row| {
                    row["socket"] = V::Null;
                    Ok(())
                })?;
                break;
            }
        }
        return Ok(json!({}));
    }
    if v["type"] != "message" {
        return Ok(json!({}));
    }
    let frame: V = serde_json::from_str(text(&v, "text")).map_err(|_| "Invalid message")?;
    if frame[0] != "EVENT" {
        return Ok(json!({}));
    }
    let e = active(frame[1].as_str().ok_or("Unknown subscription")?)?;
    let event = &frame[2];
    if field(&v, "connectionId")? != field(&e, "socket")?
        || event["kind"] != KIND
        || num(event, "created_at").abs_diff(now()) > 300
        || !event["tags"]
            .as_array()
            .is_some_and(|tags| tags.iter().any(|t| t[0] == "p" && t[1] == e["pubkey"]))
        || !nip::verify_event(&nip::Event {
            event_json: event.to_string(),
        })
        .valid
    {
        return Err("Untrusted message");
    }
    let peer = field(event, "pubkey")?;
    let data = nip::DecryptInput {
        private_key: field(&e, "privateKey")?.into(),
        public_key: peer.into(),
        ciphertext: event["content"].as_str().ok_or("Invalid content")?.into(),
    };
    let value = if KIND == 4 || data.ciphertext.contains("?iv=") {
        nip::nip04_decrypt(&data)
    } else {
        nip::nip44_decrypt(&data)
    };
    let request: V = serde_json::from_str(&value.plaintext).map_err(|_| "Invalid request")?;
    let event_id = field(event, "id")?;
    tx(|t| {
        if h::storage_get(&h::StorageGetRequest {
            table: "inbox".into(),
            id: event_id.into(),
            tx_id: Some(t.into()),
        })
        .data_json
        .is_some()
        {
            return Err("Duplicate request");
        }
        put("inbox", &json!({"id":event_id,"parent":e["id"]}), Some(t))
    })?;
    incoming(&e, peer, &request)
}

fn show(v: V) -> Res {
    Ok(public(&active(field(&v, "id")?)?))
}
fn paid(_: &mut V, _: &mut V) -> Res<()> {
    Ok(())
}
fn after(e: &V, o: &V) -> Res<()> {
    if o["details"]["peer"].is_string() && e["socket"].is_string() {
        notify(e, o)?
    }
    Ok(())
}
