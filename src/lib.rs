use lnbits::extension::host as h;
mod history;
mod invoices;
mod provider;
use invoices::*;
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
    let index = if table == E {
        text(v, "socket")
    } else {
        text(v, "provider")
    };
    let row = json!({"id":field(v,"id")?,"wallet":text(v,"wallet"),"parent":text(v,"parent"),"provider":index,"data_json":v.to_string()});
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
        descending: table == M && filter["wallet"].is_string(),
        limit: 10,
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
    if v["products"].is_array() && v.get("relayProvider").is_none() {
        v["relayProvider"] = json!("direct");
    }
    for k in [
        "secret",
        "wrapped",
        "socket",
        "catalogEvents",
        "refresh",
        "restoreRequest",
        "autoReplies",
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
        "pendingAuth",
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
        "edit" => provider::edit(&v).map(owner_view),
        "disconnect" => disconnect(&get(E, field(&v, "id")?, None)?),
        "toggle" => {
            let e = change(E, field(&v, "id")?, |e| {
                if !e["privateKey"].is_string() && !e["merchant"].is_string() {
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
    for k in [
        "title",
        "description",
        "currency",
        "pubkey",
        "shipping",
        "profile",
    ] {
        if !e[k].is_null() {
            out[k] = e[k].clone()
        }
    }
    if let Some(products) = e["products"].as_array() {
        out["scale"] = json!(scale(e));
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
fn validate_title(v: &V) -> Res<&str> {
    let name = field(v, "title")?;
    if name.len() > 120 || text(v, "description").len() > 1000 {
        return Err("Title or description too long");
    }
    Ok(name)
}
// Keep catalog and NIP-15 prices in the selected major unit. Match the
// zero/three-place exceptions from LNbits' fiat adapter for arithmetic.
fn scale(e: &V) -> u64 {
    match text(e, "currency") {
        "" | "SAT" | "BIF" | "CLP" | "DJF" | "GNF" | "JPY" | "KMF" | "KRW" | "MGA" | "PYG"
        | "RWF" | "VND" | "VUV" | "XAF" | "XOF" | "XPF" | "ISK" | "UGX" => 1,
        "BHD" | "JOD" | "KWD" | "OMR" | "TND" => 1000,
        _ => 100,
    }
}
fn minor(value: &V, unit: u64) -> Res<u64> {
    let raw = match value {
        V::String(s) => s.clone(),
        V::Number(n) => n.to_string(),
        _ => return Err("Use a decimal amount"),
    };
    let (main, fraction) = raw.split_once('.').unwrap_or((&raw, ""));
    let fraction = fraction.trim_end_matches('0');
    let digits = unit.ilog10() as usize;
    if main.is_empty()
        || fraction.len() > digits
        || !main
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err("Invalid amount or too many decimal places");
    }
    let sub = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u64>().map_err(|_| "Invalid fraction")?
            * 10u64.pow((digits - fraction.len()) as u32)
    };
    main.parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(unit))
        .and_then(|n| n.checked_add(sub))
        .ok_or("Amount too large")
}
fn nominal(amount: u64, unit: u64) -> V {
    if amount.is_multiple_of(unit) {
        json!(amount / unit)
    } else {
        json!(amount as f64 / unit as f64)
    }
}
fn catalog_price(v: &V, unit: u64, allow_zero: bool) -> Res {
    let n = minor(v, unit)?;
    if n > 1_000_000_000 * unit || (!allow_zero && n == 0) {
        return Err("Price out of range");
    }
    Ok(nominal(n, unit))
}
#[test]
fn currency_arithmetic_uses_exact_minor_units() {
    let e = json!({"currency":"USD","products":[{"id":"a","active":true,"price":0.1,"quantity":3,"extra":0.2}],"shipping":[{"id":"z","cost":0.19}]});
    let (n, _) = quote(&e, &json!([{"product_id":"a","quantity":3}]), "z").unwrap();
    assert_eq!(n, 109);
    assert_eq!(nominal(n, 100), json!(1.09));
    assert_eq!(
        minor(&json!(1.005), scale(&json!({"currency":"KWD"}))),
        Ok(1005)
    );
    assert!(minor(&json!(0.1), scale(&json!({"currency":"JPY"}))).is_err());
    assert!(minor(&json!(1.1), scale(&json!({"currency":"SAT"}))).is_err());
    for x in [
        json!("NaN"),
        json!("1e6"),
        json!(-1),
        json!(1.234),
        json!(u64::MAX),
    ] {
        assert!(minor(&x, 100).is_err());
    }
}
fn product(v: &V, key: &str, unit: u64) -> Res {
    let name = validate_title(v)?;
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
    if image.len() > 512 || text(v, "categories").len() > 200 {
        return Err("Product details too long");
    }
    let extra = if v["extra"].is_null() {
        json!(0)
    } else {
        catalog_price(&v["extra"], unit, true)?
    };
    Ok(
        json!({"id":key,"name":name,"description":text(v,"description"),"price":catalog_price(&v["price"],unit,false)?,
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
    e["products"] = json!([product(v, field(e, "id")?, scale(e))?]);
    e["shipping"] = json!([]);
    catalog_changed(e);
    identity(e, v)
}
fn catalog(e: &V) -> Res<&Vec<V>> {
    e["products"].as_array().ok_or("Invalid catalog")
}
fn catalog_changed(e: &mut V) {
    e["catalogState"] = json!("stale");
    e["catalogEvents"] = json!([]);
}
fn shipping_cost(p: &V, zone: &str) -> V {
    if zone.is_empty() {
        json!(0)
    } else if !p["shippingCosts"][zone].is_null() {
        p["shippingCosts"][zone].clone()
    } else if p["extra"].is_null() {
        json!(0)
    } else {
        p["extra"].clone()
    }
}
fn publish(e: &V) -> Res {
    let key = field(e, "id")?;
    change(E, key, |row| {
        row["catalogState"] = json!("incomplete");
        row["catalogEvents"] = json!([]);
        Ok(())
    })?;
    let mut pending = vec![];
    let mut messages = vec![(
        30017,
        json!({"id":e["id"],"name":e["title"],"description":e["description"],"currency":e["currency"],"shipping":e["shipping"]}),
    )];
    for p in catalog(e)? {
        let mut item = p.clone();
        item.as_object_mut()
            .ok_or("Invalid product")?
            .remove("shippingCosts");
        item["stall_id"] = e["id"].clone();
        item["currency"] = e["currency"].clone();
        item["shipping"] = json!(
            e["shipping"]
                .as_array()
                .ok_or("Invalid shipping")?
                .iter()
                .map(|z| json!({"id":z["id"],"cost":shipping_cost(p,text(z,"id"))}))
                .collect::<Vec<_>>()
        );
        messages.push((30018, item))
    }
    if e["profile"].is_object() {
        messages.push((0, e["profile"].clone()));
    }
    for (kind, content) in messages {
        let mut tags = if kind == 0 {
            vec![]
        } else {
            vec![json!(["d", content["id"]])]
        };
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
        let event = sign(e, unsigned)?;
        pending.push(field(&event, "id")?.to_owned());
        if kind == 0 {
            change(E, key, |row| {
                row["profileEvent"] = event["id"].clone();
                Ok(())
            })?;
        }
        send(e, json!(["EVENT", event]))?;
    }
    change(E, key, |row| {
        row["withdrawn"] = json!(false);
        row["catalogEvents"] = json!(pending);
        row["catalogState"] = json!("awaiting relay");
        Ok(())
    })
}
fn notification(o: &mut V) {
    if o["details"]["peer"].is_string() {
        o["provider"] = json!("notify");
        o["delivery"] = json!("queued");
    }
}
fn notify(e: &V, o: &V) -> Res<()> {
    if o["parent"] != e["id"] {
        return Err("Unknown order");
    }
    let reference = field(&o["details"], "reference")?;
    let message = match text(o, "status") {
        "pending" => {
            if !superseded(o).is_empty() && receipt(json!({"id":o["id"]}))?["status"] != "pending" {
                return Err("Check settlement before sending a replacement");
            }
            let status = invoice_status(o, field(o, "hash")?)?;
            if !status.pending || status.failed || status.paid || !o["pr"].is_string() {
                return Err("Reconcile original order");
            }
            json!({"id":reference,"type":1,"message":"Payment requested","payment_options":[{"type":"ln","link":o["pr"]}]})
        }
        "paid" | "shipped" => {
            json!({"id":reference,"type":2,"paid":true,"shipped":o["status"]=="shipped","message":o["tracking"]})
        }
        _ => return Err("Reconcile original order"),
    };
    let peer = field(&o["details"], "peer")?;
    field(e, "socket").map_err(|_| "Reconnect the relay")?;
    // Claim before sending. A trap after the host accepts a message must
    // leave a visible uncertain delivery for manual review, never a retry.
    change(O, field(o, "id")?, |row| {
        row["provider"] = V::Null;
        row["delivery"] = json!("uncertain");
        Ok(())
    })?;
    let sent = reply(e, peer, message)?;
    change(O, field(o, "id")?, |row| {
        row["provider"] = json!(sent);
        row["delivery"] = json!("awaiting relay");
        Ok(())
    })?;
    Ok(())
}
const C: &str = "customers";
const M: &str = "messages";

fn customer_key(stall: &str, peer: &str) -> Res<String> {
    if peer.len() != 64
        || !peer.bytes().all(|b| b.is_ascii_hexdigit())
        || peer.bytes().all(|b| b == b'0')
    {
        return Err("Use a customer hex public key");
    }
    Ok(format!("{stall}_{}", peer.to_lowercase()))
}

fn customer(t: &str, stall: &str, peer: &str) -> Res {
    let key = customer_key(stall, peer)?;
    let r = h::storage_get(&h::StorageGetRequest {
        table: C.into(),
        id: key.clone(),
        tx_id: Some(t.into()),
    });
    if let Some(data) = r.data_json {
        return decode(&serde_json::from_str(&data).map_err(|_| "Invalid customer")?);
    }
    Ok(json!({"id":key,"parent":stall,"peer":peer,"unread":0,"sequence":0}))
}

fn write_message(t: &str, c: &mut V, body: &str, state: &str, order: &str) -> Res {
    let n = num(c, "sequence") + 1;
    c["sequence"] = json!(n);
    let incoming = matches!(state, "received" | "review order");
    if incoming {
        c["unread"] = json!(num(c, "unread") + 1);
    }
    let message = json!({
        "id":format!("{n:016}_{}",field(c,"id")?),
        "parent":c["parent"],"wallet":c["peer"],"order":order,
        "message":body,"incoming":incoming,"created":now(),"delivery":state,
        "provider":if state=="queued" {"queue"} else {""}
    });
    put(M, &message, Some(t))?;
    Ok(message)
}

fn queue_auto(t: &str, o: &V) -> Res<()> {
    let Some(messages) = o["autoReplies"].as_array().filter(|v| !v.is_empty()) else {
        return Ok(());
    };
    let mut c = customer(t, field(o, "parent")?, field(&o["details"], "peer")?)?;
    for message in messages {
        write_message(
            t,
            &mut c,
            message.as_str().ok_or("Invalid reply")?,
            "queued",
            field(o, "id")?,
        )?;
    }
    put(C, &c, Some(t))
}

fn send_message(e: &V, m: &V) -> Res {
    if m["parent"] != e["id"]
        || m["incoming"] != false
        || !matches!(
            text(m, "delivery"),
            "queued" | "rejected" | "uncertain" | "awaiting relay"
        )
    {
        return Err("Message unavailable");
    }
    let key = field(m, "id")?;
    let peer = field(m, "wallet")?;
    field(e, "socket").map_err(|_| "Connect the relay first")?;
    // Claim a single message before touching the network. A lost send
    // response must be reviewed by the owner before another attempt.
    change(M, key, |row| {
        row["provider"] = V::Null;
        row["delivery"] = json!("uncertain");
        Ok(())
    })?;
    let event = send_text(e, peer, field(m, "message")?)?;
    change(M, key, |row| {
        row["provider"] = json!(event);
        row["delivery"] = json!("awaiting relay");
        Ok(())
    })
}

const PROFILE_PREFIX: &str = "profile-";
fn request_profile(e: &V, peer: &str) -> Res {
    let key = field(e, "id")?;
    let socket = field(e, "socket").map_err(|_| "Connect the relay first")?;
    let r = &e["refresh"];
    if r.is_object() {
        if num(r, "expires") > now() && r["socket"] == socket {
            return Err("A profile refresh is already pending");
        }
        finish_profile(e, None, "expired", r["socket"] == socket)?;
    }
    let subscription = format!("{PROFILE_PREFIX}{}", id());
    let ckey = customer_key(key, peer)?;
    tx(|t| {
        let mut current = get(E, key, Some(t))?;
        let mut c = get(C, &ckey, Some(t))?;
        if c["peer"] != peer || c["parent"] != key || current["socket"] != socket {
            return Err("Customer or connection changed");
        }
        current["refresh"] =
            json!({"subscription":subscription,"peer":peer,"socket":socket,"expires":now()+60});
        c["profileState"] = json!("requested");
        put(C, &c, Some(t))?;
        put(E, &current, Some(t))
    })?;
    send(
        e,
        json!(["REQ",subscription,{"kinds":[0],"authors":[peer],"limit":1}]),
    )?;
    Ok(json!({"requested":true}))
}

fn finish_profile(e: &V, profile: Option<V>, state: &str, close: bool) -> Res<()> {
    let r = &e["refresh"];
    let key = field(e, "id")?;
    let ckey = customer_key(key, field(r, "peer")?)?;
    tx(|t| {
        let mut current = get(E, key, Some(t))?;
        if current["refresh"] != *r {
            return Err("Refresh changed");
        }
        let mut c = get(C, &ckey, Some(t))?;
        c["profileState"] = json!(state);
        if let Some(new) = profile {
            let previous = &c["publicProfile"];
            let timestamp = num(&new, "created");
            let prior = num(previous, "created");
            if previous.is_null()
                || timestamp > prior
                || (timestamp == prior && text(&new, "id") < text(previous, "id"))
            {
                c["publicProfile"] = new;
            } else {
                c["profileState"] = json!("unchanged");
            }
        }
        current["refresh"] = V::Null;
        put(C, &c, Some(t))?;
        put(E, &current, Some(t))
    })?;
    if close {
        send(e, json!(["CLOSE", r["subscription"]]))?;
    }
    Ok(())
}

fn profile_frame(socket: &str, frame: &V) -> Res<()> {
    let Some(e) = rows(E, json!({"provider":socket}), 0)?.pop() else {
        return Ok(());
    };
    let r = &e["refresh"];
    if e["active"] != true
        || e["socket"] != socket
        || r["socket"] != socket
        || r["subscription"] != frame[1]
    {
        return Ok(());
    }
    if num(r, "expires") <= now() {
        return finish_profile(&e, None, "expired", true);
    }
    match frame[0].as_str() {
        Some("CLOSED") => finish_profile(&e, None, "rejected by relay", false),
        Some("EOSE") => finish_profile(&e, None, "no matching profile", true),
        Some("EVENT") => {
            let event = &frame[2];
            if event["kind"] != 0
                || event["pubkey"] != r["peer"]
                || !event["created_at"]
                    .as_u64()
                    .is_some_and(|ts| ts > 0 && ts <= now() + 300)
                || event["content"].as_str().is_none_or(|s| s.len() > 8192)
                || !nip::verify_event(&nip::Event {
                    event_json: event.to_string(),
                })
                .valid
            {
                return Err("Untrusted profile event");
            }
            let content: V = serde_json::from_str(text(event, "content"))
                .map_err(|_| "Invalid public profile")?;
            if !content.is_object() {
                return Err("Invalid public profile");
            }
            // Keep only short display text, never remote images, links or
            // private labels supplied by the relay.
            let mut profile = json!({"id":field(event,"id")?,"created":event["created_at"]});
            for key in ["name", "display_name", "about"] {
                let value = text(&content, key);
                if !value.is_empty() && value.len() <= if key == "about" { 512 } else { 120 } {
                    profile[key] = json!(value);
                }
            }
            finish_profile(&e, Some(profile), "verified signature", true)
        }
        _ => Ok(()),
    }
}

fn chat(e: &V, v: &V) -> Res {
    let stall = field(e, "id")?;
    let offset = num(v, "offset").min(1_000_000) as u32;
    if v["action"] == "customers" {
        return Ok(json!({"customers":rows(C,json!({"parent":stall}),offset)?}));
    }
    if v["action"] == "resend" {
        let message = get(M, field(v, "messageId")?, None)?;
        return send_message(e, &message);
    }
    let peer = field(v, "peer")?.to_lowercase();
    let key = customer_key(stall, &peer)?;
    if e["pubkey"] == peer {
        return Err("Use the customer's public key");
    }
    match text(v, "action") {
        "refresh-profile" => request_profile(e, &peer),
        "customer" => tx(|t| {
            let mut c = customer(t, stall, &peer)?;
            if text(v, "label").len() > 100 {
                return Err("Customer label too long");
            }
            c["label"] = json!(text(v, "label"));
            put(C, &c, Some(t))?;
            Ok(c)
        }),
        "thread" => {
            let messages = rows(M, json!({"parent":stall,"wallet":peer}), offset)?;
            let c = change(C, &key, |row| {
                if offset == 0 {
                    row["unread"] = json!(0);
                }
                Ok(())
            })?;
            Ok(json!({"customer":c,"messages":messages}))
        }
        "send" => {
            let body = field(v, "message")?;
            field(e, "socket").map_err(|_| "Connect the relay first")?;
            let m = tx(|t| {
                let mut c = customer(t, stall, &peer)?;
                let m = write_message(t, &mut c, body, "uncertain", "")?;
                put(C, &c, Some(t))?;
                Ok(m)
            })?;
            send_message(e, &m)
        }
        _ => Err("Unknown customer operation"),
    }
}

fn merchant_profile(v: &V) -> Res {
    let mut profile = json!({});
    field(v, "name")?;
    for key in [
        "name",
        "display_name",
        "about",
        "picture",
        "banner",
        "website",
        "nip05",
        "lud16",
    ] {
        let value = text(v, key);
        if value.is_empty() {
            continue;
        }
        if value.len()
            > match key {
                "about" => 1000,
                "picture" | "banner" | "website" => 512,
                _ => 120,
            }
        {
            return Err("Profile field too long");
        }
        if matches!(key, "picture" | "banner" | "website")
            && !url::Url::parse(value).is_ok_and(|url| {
                url.scheme() == "https"
                    && url.host().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
            })
        {
            return Err("Use HTTPS profile URLs without credentials");
        }
        profile[key] = json!(value);
    }
    Ok(profile)
}
fn withdraw_catalog(e: &V, v: &V) -> Res {
    let key = field(e, "id")?;
    let author = field(e, "pubkey")?;
    if v["confirm"] != "REMOVE" || v["pubkey"] != author {
        return Err("Confirm the selected merchant with REMOVE");
    }
    field(e, "socket").map_err(|_| "Connect the relay first")?;
    let mut tags = vec![
        json!(["a", format!("30017:{author}:{key}")]),
        json!(["k", "30017"]),
        json!(["k", "30018"]),
    ];
    for item in catalog(e)? {
        tags.push(json!([
            "a",
            format!("30018:{author}:{}", field(item, "id")?)
        ]));
    }
    if let Some(profile) = e["profileEvent"].as_str()
        && rows(E, json!({"parent":author}), 0)?.len() == 1
    {
        tags.push(json!(["e", profile]));
        tags.push(json!(["k", "0"]));
    }
    let event = sign(
        e,
        json!({"kind":5,"created_at":now(),"tags":tags,"content":"Merchant requested removal"}),
    )?;
    change(E, key, |row| {
        row["withdrawn"] = json!(true);
        row["catalogState"] = json!("removal uncertain");
        row["catalogEvents"] = json!([event["id"]]);
        Ok(())
    })?;
    send(e, json!(["EVENT", event]))?;
    change(E, key, |row| {
        row["catalogState"] = json!("removal awaiting relay");
        Ok(())
    })
}

#[test]
fn merchant_fields_and_customer_separation() {
    let v = json!({"name":"stall","privateKey":"never","website":"https://example.test"});
    assert_eq!(
        merchant_profile(&v).unwrap(),
        json!({"name":"stall","website":"https://example.test"})
    );
    assert!(merchant_profile(&json!({"name":"s","picture":"javascript:alert(1)"})).is_err());
    let peer = "c".repeat(64);
    assert_ne!(customer_key("a", &peer), customer_key("b", &peer));
    assert!(customer_key("a", "bad").is_err());
}

fn admin(v: V) -> Res {
    let key = field(&v, "id")?;
    let e = get(E, key, None)?;
    if e["active"] != true && !matches!(text(&v, "action"), "reconcile" | "release" | "accept-late")
    {
        return Err("Disabled");
    }
    match text(&v, "action") {
        "profile" => update_profile(&e, merchant_profile(&v)?),
        "restore-history" => history::start(&e),
        "history" => history::page(&e, &v),
        "adopt-profile" => update_profile(&e, history::profile(&e, &v)?),
        "replace" => replace(&e, &v),
        "withdraw" => Ok(owner_view(withdraw_catalog(&e, &v)?)),
        "restore-order" => restore_order(&e, &v),
        "reply-text" => Ok(owner_view(change(E, key, |row| {
            let product = field(&v, "product")?;
            if !catalog(row)?.iter().any(|p| p["id"] == product) {
                return Err("Unknown product");
            }
            let message = text(&v, "text");
            if message.len() > 512 {
                return Err("Reply too long");
            }
            row["replies"][product] = json!(message);
            Ok(())
        })?)),
        "customer" | "customers" | "thread" | "send" | "resend" | "refresh-profile" => chat(&e, &v),
        "connect" => {
            let mut live = e.clone();
            live["historyOnly"] = json!(false);
            let entry = connect(&live)?;
            Ok(owner_view(publish(&entry)?))
        }
        "product" | "retire" => Ok(owner_view(change(E, key, |row| {
            catalog_changed(row);
            let list = row["products"].as_array_mut().ok_or("Missing products")?;
            if !text(&v, "product").is_empty() {
                let p = list
                    .iter_mut()
                    .find(|p| p["id"] == v["product"])
                    .ok_or("Unknown product")?;
                if v["action"] == "retire" {
                    p["active"] = json!(false)
                } else {
                    if v["expectedStock"] != p["quantity"] {
                        return Err("Stock changed, refresh before saving");
                    }
                    let mut replacement = product(&v, field(&v, "product")?, scale(&e))?;
                    replacement["shippingCosts"] = p["shippingCosts"].clone();
                    *p = replacement;
                }
            } else if v["action"] == "product" && list.len() < 25 {
                list.push(product(&v, &id(), scale(&e))?)
            } else {
                return Err("Invalid product or catalog full");
            }
            Ok(())
        })?)),
        "surcharge" => Ok(owner_view(change(E, key, |row| {
            let zone = field(&v, "zone")?;
            if !row["shipping"]
                .as_array()
                .is_some_and(|zones| zones.iter().any(|z| z["id"] == zone))
            {
                return Err("Unknown zone");
            }
            let p = row["products"]
                .as_array_mut()
                .and_then(|list| list.iter_mut().find(|p| p["id"] == v["product"]))
                .ok_or("Unknown product")?;
            if v["inherit"] == true {
                if let Some(costs) = p["shippingCosts"].as_object_mut() {
                    costs.remove(zone);
                }
            } else {
                p["shippingCosts"][zone] = catalog_price(&v["extra"], scale(&e), true)?;
            }
            catalog_changed(row);
            Ok(())
        })?)),
        "zone" | "remove-zone" => Ok(owner_view(change(E, key, |row| {
            catalog_changed(row);
            let zones = row["shipping"].as_array_mut().ok_or("Invalid shipping")?;
            if v["action"] == "remove-zone" {
                let zone = field(&v, "zone")?;
                zones.retain(|z| z["id"] != zone);
                for p in row["products"].as_array_mut().ok_or("Missing products")? {
                    if let Some(costs) = p["shippingCosts"].as_object_mut() {
                        costs.remove(zone);
                    }
                }
                return Ok(());
            }
            let cost = catalog_price(&v["cost"], scale(&e), true)?;
            if text(&v, "name").len() > 120 || text(&v, "countries").len() > 300 {
                return Err("Shipping details too long");
            }
            let mut zone = json!({"name":field(&v,"name")?,"cost":cost,"countries":text(&v,"countries").split(',').map(str::trim).filter(|x|!x.is_empty()).collect::<Vec<_>>()});
            if !v["zone"].is_null() {
                let current = zones
                    .iter_mut()
                    .find(|z| z["id"] == v["zone"])
                    .ok_or("Unknown shipping zone")?;
                if *current != v["previous"] {
                    return Err("Shipping zone changed, refresh before saving");
                }
                zone["id"] = current["id"].clone();
                *current = zone;
            } else {
                if zones.len() >= 12 {
                    return Err("Shipping limit reached");
                }
                zone["id"] = json!(id());
                zones.push(zone);
            }
            Ok(())
        })?)),
        "ship" => {
            let o = change(O, field(&v, "order")?, |o| {
                if o["parent"] != e["id"] || o["status"] != "paid" {
                    return Err("Order not paid");
                }
                if text(&v, "tracking").len() > 1000 {
                    return Err("Tracking message too long");
                }
                o["status"] = json!("shipped");
                notification(o);
                o["tracking"] = json!(text(&v, "tracking"));
                Ok(())
            })?;
            if o["details"]["peer"].is_string() && provider::ready(&e) {
                notify(&e, &o)?
            }
            Ok(owner_view(o))
        }
        "notify" => {
            notify(&e, &get(O, field(&v, "order")?, None)?)?;
            Ok(json!({"sent":true}))
        }
        "release" => release(&e, field(&v, "order")?),
        "reconcile" => reconcile(&e, &v),
        "accept-late" => accept_late(&e, field(&v, "order")?),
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
    let unit = scale(e);
    let mut total = if zones.is_empty() && zone.is_empty() {
        0
    } else {
        let zone = zones
            .iter()
            .find(|z| z["id"] == zone)
            .ok_or("Choose a shipping zone")?;
        minor(&zone["cost"], unit)?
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
        let extra = shipping_cost(p, zone);
        let cost = minor(&p["price"], unit)?
            .checked_add(minor(&extra, unit)?)
            .and_then(|n| n.checked_mul(qty))
            .ok_or("Invalid price")?;
        total = total.checked_add(cost).ok_or("Invalid total")?;
        // Preserve precision through the browser and the host f64 conversion.
        if total > (1u64 << 52) - 1 {
            return Err("Total too large");
        }
        lines.push(json!({"product_id":key,"name":p["name"],"price":p["price"],"quantity":qty,"extra":extra,"subtotal":nominal(cost,unit)}));
    }
    Ok((total, lines))
}
// NIP-15 allows a buyer to omit the address (for example, local pickup).
// Keep the storefront's existing requirement and reject malformed values.
fn shipping_address(v: &V, nostr: bool) -> Res<&str> {
    if nostr
        && (v["address"].is_null() || v["address"].as_str().is_some_and(|s| s.trim().is_empty()))
    {
        return Ok("");
    }
    field(v, "address")
}

#[test]
fn optional_nostr_address() {
    for v in [json!({}), json!({"address":null}), json!({"address":"  "})] {
        assert_eq!(shipping_address(&v, true), Ok(""));
        assert!(shipping_address(&v, false).is_err());
    }
    assert_eq!(
        shipping_address(&json!({"address":" Main St "}), true),
        Ok("Main St")
    );
    assert!(shipping_address(&json!({"address":42}), true).is_err());
    assert!(shipping_address(&json!({"address":"a".repeat(2001)}), true).is_err());
}

fn checkout(e: &V, v: &V, mut details: V) -> Res {
    let zone = text(v, "shipping_id");
    if e["withdrawn"] == true {
        return Err("Catalog withdrawn");
    }
    let (price, lines) = quote(e, &v["items"], zone)?;
    let unit = scale(e);
    if !v["expectedTotal"].is_null() && minor(&v["expectedTotal"], unit)? != price {
        return Err("Price changed, refresh before ordering");
    }
    if !zone.is_empty() {
        details["address"] = json!(shipping_address(v, details["peer"].is_string())?)
    }
    details["shipping_id"] = json!(zone);
    details["items"] = json!(lines);
    details["currency"] = e["currency"].clone();
    details["totalMinor"] = json!(price);
    details["scale"] = json!(unit);
    details["total"] = nominal(price, unit);
    let sats = if e["currency"] == "SAT" {
        price
    } else {
        lnbits::extension::utils_currencies::fiat_to_sats(
            &lnbits::extension::utils_currencies::Conversion {
                currency: field(e, "currency")?.into(),
                amount: price as f64 / unit as f64,
            },
        )
        .amount_sat
    };
    order(e, sats, details)
}
fn reference_owner(details: &V) -> &str {
    details["peer"].as_str().unwrap_or("browser")
}
fn same_cart(o: &V, v: &V, customer: &V) -> bool {
    let details = &o["details"];
    let Some(lines) = details["items"].as_array() else {
        return false;
    };
    let Some(items) = v["items"].as_array() else {
        return false;
    };
    lines.len() == items.len()
        && lines.iter().zip(items).all(|(line, item)| {
            line["product_id"] == item["product_id"]
                && num(line, "quantity") == num(item, "quantity")
        })
        && text(details, "shipping_id") == text(v, "shipping_id")
        && (text(details, "shipping_id").is_empty()
            || text(details, "address") == text(v, "address"))
        && ["name", "contact", "peer"]
            .into_iter()
            .all(|k| details[k] == customer[k])
}
fn previous(e: &V, customer: &V) -> Res<Option<V>> {
    let peer = reference_owner(customer);
    let reference = field(customer, "reference")?;
    let scope = if customer["peer"].is_string() {
        merchant_id(e)?
    } else {
        field(e, "id")?
    };
    let records = rows(
        "inbox",
        json!({"parent":scope,"provider":peer,"wallet":reference}),
        0,
    )?;
    let Some(row) = records.first() else {
        return Ok(None);
    };
    let old = get(O, field(row, "order")?, None)?;
    if old["parent"] != e["id"]
        || reference_owner(&old["details"]) != peer
        || old["details"]["reference"] != reference
    {
        return Err("Unknown order");
    }
    Ok(Some(old))
}
// A restored DM is evidence of a customer's order, never of settlement.
// Keep its reference reserved and outside the live checkout state machine.
fn restore_order(e: &V, v: &V) -> Res {
    let raw = v["signedEvent"]
        .as_str()
        .filter(|s| s.len() <= 16384)
        .ok_or("Expected signed event JSON")?;
    let event: V = serde_json::from_str(raw).map_err(|_| "Invalid event JSON")?;
    if event["kind"] != KIND
        || num(&event, "created_at") == 0
        || num(&event, "created_at") >= merchant_created(e)?
        || !event["tags"]
            .as_array()
            .is_some_and(|tags| tags.iter().any(|t| t[0] == "p" && t[1] == e["pubkey"]))
        || !nip::verify_event(&nip::Event {
            event_json: event.to_string(),
        })
        .valid
    {
        return Err("Expected an older signed order addressed to this merchant");
    }
    archive(e, &event, false)
}
fn archive(e: &V, event: &V, relay: bool) -> Res {
    let peer = field(event, "pubkey")?;
    let plaintext = decrypt_message(e, event, peer, relay)?;
    let request: V = serde_json::from_str(&plaintext).map_err(|_| "Expected an encrypted order")?;
    let reference = field(&request, "id")?;
    let items = request["items"].as_array().ok_or("Missing order lines")?;
    if request["type"] != 0
        || reference.len() > 100
        || items.is_empty()
        || items.len() > 25
        || items.iter().any(|item| {
            field(item, "product_id").is_err() || bounded(item, "quantity", 1_000_000).is_err()
        })
    {
        return Err("Invalid order");
    }
    let details = json!({"peer":peer,"reference":reference,"items":items,"shipping_id":request["shipping_id"],"address":request["address"],"contact":request["contact"]});
    if previous(e, &details)?.is_some() {
        return Err("Known order reference");
    }
    let event_id = field(event, "id")?;
    let archived = json!({"id":id(),"parent":e["id"],"created":event["created_at"],"status":"archived","details":details,"event":event_id});
    tx(|t| {
        if h::storage_get(&h::StorageGetRequest {
            table: "inbox".into(),
            id: event_id.into(),
            tx_id: Some(t.into()),
        })
        .data_json
        .is_some()
        {
            return Err("Known event");
        }
        put(
            "inbox",
            &json!({"id":event_id,"parent":merchant_id(e)?,"wallet":reference,"provider":peer,"order":archived["id"]}),
            Some(t),
        )?;
        put(O, &archived, Some(t))?;
        Ok(owner_view(archived))
    })
}
fn matches_catalog(e: &V, request: &V) -> bool {
    let Some(items) = request["items"].as_array() else {
        return false;
    };
    let Ok(products) = catalog(e) else {
        return false;
    };
    (request["stall_id"].is_null() || request["stall_id"] == e["id"])
        && !items.is_empty()
        && items.len() <= 25
        && items.iter().all(|i| {
            products
                .iter()
                .any(|product| product["id"] == i["product_id"])
        })
}
fn incoming(e: &V, peer: &str, v: &V) -> Res {
    if v["type"] != 0 {
        return Err("Unsupported message");
    }
    let reference = field(v, "id")?;
    if reference.len() > 100 || v["contact"].to_string().len() > 2000 {
        return Err("Order too large");
    }
    let details = json!({"reference":reference,"peer":peer,"contact":v["contact"]});
    let invoice = if let Some(old) = previous(e, &details)? {
        if !same_cart(&old, v, &details) {
            return Err("Order reference already in use");
        }
        old
    } else {
        let issued = checkout(e, v, details)?;
        get(O, field(&issued, "id")?, None)?
    };
    notify(e, &invoice)?;
    Ok(json!({"received":true}))
}
// Only report definite cart rejections to the buyer. An interrupted invoice or
// an uncertain send must be reconciled before the customer tries again.
fn rejection(reason: &str) -> Option<&'static str> {
    match reason {
        "Insufficient stock" => Some("Insufficient stock"),
        "Unknown product" | "Catalog withdrawn" => Some("Product unavailable"),
        "Order reference already in use" => Some("Order reference already in use"),
        "Choose a shipping zone" => Some("Choose a shipping zone"),
        "Amount out of range" | "Duplicate product" | "Order too large" => Some("Invalid order"),
        _ => None,
    }
}
fn submit(mut v: V) -> Res {
    let e = get(E, field(&v, "id")?, None)?;
    let reference = field(&v, "request")?;
    if !(32..=64).contains(&reference.len())
        || !reference
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err("Invalid checkout reference");
    }
    if text(&v, "name").len() > 120 || text(&v, "contact").len() > 2000 {
        return Err("Customer details too long");
    }
    let details =
        json!({"reference":reference,"name":text(&v,"name"),"contact":text(&v,"contact")});
    if v["items"].is_null() {
        v["items"] = json!([{"product_id":e["id"],"quantity":1}]);
    }
    let old = previous(&e, &details)?;
    // Recovery needs only the private random reference. No customer data
    // needs to survive a reload and this branch can never start a purchase.
    if v["recoverOnly"] == true {
        return Ok(match old {
            Some(o) => json!({"id":o["id"], "status":o["status"]}),
            None => json!({"status":"absent"}),
        });
    }
    if let Some(old) = old {
        if !same_cart(&old, &v, &details) {
            return Err("Checkout reference already in use");
        }
        return invoice_response(&e, &old);
    }
    if e["active"] != true {
        return Err("Disabled");
    }
    field(&v, "name")?;
    checkout(&e, &v, details)
}
fn adjust(row: &mut V, o: &V, restore: bool) -> Res<()> {
    catalog_changed(row);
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
        // All exports share the owner lock. Commit the reference alongside
        // the inventory change before invoking the invoice host.
        put(
            "inbox",
            &json!({"id":id(),"parent":if o["details"]["peer"].is_string() {merchant_id(e)?} else {field(e,"id")?},"wallet":o["details"]["reference"],"provider":reference_owner(&o["details"]),"order":o["id"]}),
            Some(t),
        )?;
        put(E, &current, Some(t))?;
        put(O, o, Some(t))
    })
}
fn release(e: &V, key: &str) -> Res {
    let o = get(O, key, None)?;
    if o["parent"] != e["id"] || o["status"] != "pending" {
        return Err("Order not pending");
    }
    require_failed(&o)?;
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
    let mut e = json!({"catalogState":"stale","catalogEvents":[],"products":[{"id":"a","active":true,"price":3,"quantity":3,"extra":1},{"id":"b","active":true,"price":5,"quantity":1}],"shipping":[{"id":"z","cost":9}]});
    let items = json!([{"product_id":"a","quantity":2},{"product_id":"b","quantity":1}]);
    let (total, lines) = quote(&e, &items, "z").unwrap();
    assert_eq!(total, 22);
    let mut other = e.clone();
    other["products"][0]["shippingCosts"]["z"] = json!(7);
    assert_eq!(quote(&other, &items, "z").unwrap().0, 34);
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
    validate_title(e)?;
    if o["details"]["peer"].is_string() {
        let replies = o["details"]["items"]
            .as_array()
            .ok_or("Missing products")?
            .iter()
            .filter_map(|line| {
                e["replies"][text(line, "product_id")]
                    .as_str()
                    .filter(|s| !s.is_empty())
            })
            .collect::<Vec<_>>();
        o["autoReplies"] = json!(replies);
    }
    reserve(e, &o)?;
    issue(e, o)
}
fn issue(e: &V, mut o: V) -> Res {
    let source_id = field(&o, "id")?.to_owned();
    let amount = num(&o, "amount");
    let memo = validate_title(e)?.to_owned();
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
    if hash.is_empty() || pr.is_empty() || msat == 0 || superseded(&o).contains(&json!(hash)) {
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
    invoice_response(e, &o)
}
fn invoice_response(e: &V, o: &V) -> Res {
    if !superseded(o).is_empty()
        && o["status"] == "pending"
        && receipt(json!({"id":o["id"]}))?["status"] != "pending"
    {
        return Err("Check the original receipt before paying");
    }
    match text(o, "status") {
        "pending" if o["pr"].is_string() => Ok(
            json!({"id":o["id"],"pr":o["pr"],"amount":o["amount"],"routes":[],"successAction":{"tag":"url","description":"View receipt","url":format!("{}/ext/{APP}/r/{}",text(e,"origin"),text(o,"id"))}}),
        ),
        "paid" | "shipped" => Ok(json!({"id":o["id"],"status":o["status"],"amount":o["amount"]})),
        _ => Err("Check the original order with the merchant before retrying"),
    }
}
fn matches(o: &V, event: &V) -> bool {
    event["status"] == "success"
        && event["pending"] == false
        && event["extension"] == APP
        && event["walletId"] == o["wallet"]
        && (event["paymentHash"] == o["hash"] || superseded(o).contains(&event["paymentHash"]))
        && event["amount"] == o["msat"]
        && event["extra"]["source_id"] == o["id"]
        && num(o, "msat") > 0
        && !text(event, "paymentHash").is_empty()
}
fn invoice_status(o: &V, hash: &str) -> Res<h::InvoiceStatusResponse> {
    if hash.len() != 64
        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
        || (o["hash"].is_string() && o["hash"] != hash && !superseded(o).contains(&json!(hash)))
    {
        return Err("Invalid invoice reference");
    }
    // Host verifies extension, owner, wallet and source against the incoming
    // invoice. A matching amount alone cannot identify an interrupted sale.
    let s = h::invoice_status(&h::InvoiceStatusRequest {
        payment_hash: hash.to_lowercase(),
        source_id: field(o, "id")?.into(),
    });
    if num(o, "msat") == 0 || i128::from(s.amount_msat) != i128::from(num(o, "msat")) {
        return Err("Payment amount mismatch");
    }
    Ok(s)
}
fn mark_paid(o: &mut V, timestamp: u64) -> Res<()> {
    match text(o, "status") {
        "pending" => {
            o["status"] = json!("paid");
            notification(o);
        }
        // The invoice settled after the stock had already been restored.
        // Never ship from another customer's reservation.
        "released" => o["status"] = json!("late"),
        "paid" | "shipped" | "late" => return Ok(()),
        _ => return Err("Invoice is unbound"),
    }
    o["settled"] = json!(timestamp);
    Ok(())
}
fn accept_late(e: &V, key: &str) -> Res {
    tx(|t| {
        let mut current = get(E, field(e, "id")?, Some(t))?;
        let mut o = get(O, key, Some(t))?;
        if o["parent"] != e["id"] || o["status"] != "late" {
            return Err("No late payment to accept");
        }
        adjust(&mut current, &o, false)?;
        o["status"] = json!("paid");
        notification(&mut o);
        queue_auto(t, &o)?;
        put(E, &current, Some(t))?;
        put(O, &o, Some(t))?;
        Ok(owner_view(o))
    })
}
#[test]
fn repeated_checkout_is_bound_to_the_original_customer_and_basket() {
    let items = json!([{"product_id":"a","quantity":2}]);
    let details =
        json!({"name":"buyer","contact":"email","items":items,"shipping_id":"z","address":"here"});
    let o = json!({"details":details});
    assert!(same_cart(&o, &details, &details));
    for field in ["contact", "name", "items", "shipping_id", "address"] {
        let mut changed = details.clone();
        changed[field] = V::Null;
        assert!(!same_cart(&o, &changed, &changed));
    }
}
#[test]
fn settlement_never_requeues_or_fulfills_released_stock() {
    let mut o = json!({"details":{"peer":"p"},"status":"pending"});
    mark_paid(&mut o, 1).unwrap();
    assert_eq!(o["delivery"], "queued");
    o["delivery"] = json!("sent");
    mark_paid(&mut o, 2).unwrap();
    assert_eq!(o["settled"], 1);
    assert_eq!(o["delivery"], "sent");
    o["status"] = json!("released");
    mark_paid(&mut o, 3).unwrap();
    assert_eq!(o["status"], "late");
    o["status"] = json!("issuing");
    assert!(mark_paid(&mut o, 4).is_err());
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
    provider::configure(e, v)?;
    let private = text(v, "importKey");
    if !text(v, "merchant").is_empty() {
        let root = get(E, field(v, "merchant")?, None)?;
        if !private.is_empty() || !root["privateKey"].is_string() || root["active"] != true {
            return Err("Choose an active merchant instead of importing a key");
        }
        // Keep shared profile edits bounded and transactional.
        if rows(E, json!({"parent":root["pubkey"]}), 0)?.len() >= 10 {
            return Err("This merchant already has ten stalls");
        }
        e["merchant"] = root["id"].clone();
        e["pubkey"] = root["pubkey"].clone();
        e["profile"] = root["profile"].clone();
        e["imported"] = json!(true);
    } else if private.is_empty() {
        let keys = nip::generate_keypair();
        e["privateKey"] = json!(keys.private_key);
        e["pubkey"] = json!(keys.public_key);
    } else {
        let public = nip::get_public_key(&nip::Secret {
            private_key: private.into(),
        })
        .public_key;
        // Link explicitly to an existing identity. Never duplicate its secret.
        if !rows(E, json!({"parent":public}), 0)?.is_empty() {
            return Err("Merchant key already used by another stall");
        }
        e["privateKey"] = json!(private);
        e["pubkey"] = json!(public);
        e["imported"] = json!(true);
    }
    e["parent"] = e["pubkey"].clone();
    Ok(())
}
fn merchant_id(e: &V) -> Res<&str> {
    field(
        e,
        if e["merchant"].is_string() {
            "merchant"
        } else {
            "id"
        },
    )
}
fn merchant_created(e: &V) -> Res<u64> {
    // A linked stall must not claim messages still eligible for live
    // checkout at an older sibling.
    if e["merchant"].is_string() {
        return Ok(num(&get(E, merchant_id(e)?, None)?, "created"));
    }
    Ok(num(e, "created"))
}
fn signing_key(e: &V) -> Res<String> {
    if e["merchant"].is_string() {
        let root = get(E, merchant_id(e)?, None)?;
        if root["pubkey"] != e["pubkey"] {
            return Err("Merchant changed");
        }
        return Ok(field(&root, "privateKey")?.to_owned());
    }
    Ok(field(e, "privateKey")?.to_owned())
}
fn update_profile(e: &V, profile: V) -> Res {
    let mut group = rows(E, json!({"parent":field(e,"pubkey")?}), 0)?;
    let root = merchant_id(e)?;
    tx(|t| {
        for stall in &mut group {
            if merchant_id(stall)? != root {
                return Err("Merchant changed");
            }
            stall["profile"] = profile.clone();
            catalog_changed(stall);
            put(E, stall, Some(t))?;
        }
        Ok(json!({"updated":group.len()}))
    })
}
fn sign(e: &V, event: V) -> Res {
    let result = nip::sign_event(&nip::SignedInput {
        private_key: signing_key(e)?,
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
        let connected = subscribe(&e, Subscribe::Maintain)?;
        history::resume(&connected)?;
        if connected["historyOnly"] == true || !provider::ready(&connected) {
            return Ok(json!({"ok":true}));
        }
        let r = &connected["refresh"];
        if r.is_object() && (num(r, "expires") <= now() || r["socket"] != connected["socket"]) {
            finish_profile(
                &connected,
                None,
                "expired",
                r["socket"] == connected["socket"],
            )?;
        }
        // The invoice event cannot use owner sockets. Drain a bounded batch
        // from the user schedule, which can send on this named connection.
        for o in rows(O, json!({"parent":e["id"],"provider":"notify"}), 0)?
            .iter()
            .take(2)
        {
            notify(&connected, o)?;
        }
        for m in rows(M, json!({"parent":e["id"],"provider":"queue"}), 0)?
            .iter()
            .take(2)
        {
            send_message(&connected, m)?;
        }
    }
    Ok(json!({"ok":true}))
}
fn disconnect(e: &V) -> Res {
    if e["refresh"].is_object() {
        finish_profile(e, None, "disconnected", false)?;
    }
    let saved = change(E, field(e, "id")?, |row| {
        provider::reset(row);
        row["schedule"] = V::Null;
        Ok(())
    })?;
    if let Some(job) = e["schedule"].as_str() {
        scheduler::delete_schedule(&scheduler::DeleteRequest {
            id: job.into(),
            scope: "user".into(),
        });
    }
    provider::close(e);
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
            row["historyOnly"] = json!(e["historyOnly"] == true);
            row["schedule"] = json!(field(&job, "id")?);
            Ok(())
        })?;
    }
    subscribe(e, Subscribe::Connect)
}
enum Subscribe {
    Connect,
    Edit,
    Maintain,
}
fn subscribe(e: &V, action: Subscribe) -> Res {
    let key = field(e, "id")?;
    let socket = match provider::open(e, key) {
        Ok(socket) => socket,
        Err(reason) => {
            let saved = change(E, key, |entry| {
                provider::closed(entry, 1008);
                entry["relayError"] = json!(reason);
                Ok(())
            })?;
            // An edit already saved the new provider. Show it and its error
            // on the dashboard instead of leaving the old provider visible.
            return match action {
                Subscribe::Edit => Ok(saved),
                _ => Err(reason),
            };
        }
    };
    let stale =
        e["subscription"] == "requested" && now().saturating_sub(num(e, "requestedAt")) > 90;
    if matches!(action, Subscribe::Maintain)
        && !stale
        && e["socket"] == socket
        && e["subscription"] != "rejected"
    {
        return Ok(e.clone());
    }
    // Admission can finish while this invocation is still running. Persist
    // the ID first so even an interrupted send can receive its close event.
    let current = change(E, key, |entry| {
        if entry["socket"] != socket {
            entry["pendingAuth"] = V::Null;
            entry["relayError"] = V::Null;
            entry["upstreamError"] = V::Null;
        }
        entry["socket"] = json!(socket);
        entry["historyOnly"] = json!(e["historyOnly"] == true);
        entry["requestedAt"] = json!(now());
        entry["subscription"] = json!(if e["historyOnly"] == true {
            "history only"
        } else {
            "requested"
        });
        Ok(())
    })?;
    if current["historyOnly"] != true {
        request_orders(&current)?;
    }
    Ok(current)
}
fn reply(e: &V, peer: &str, data: V) -> Res<String> {
    send_text(e, peer, &data.to_string())
}
fn send_text(e: &V, peer: &str, body: &str) -> Res<String> {
    let msg = nip::EncryptInput {
        private_key: signing_key(e)?,
        public_key: peer.into(),
        plaintext: body.to_owned(),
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
    send(e, json!(["EVENT", event]))?;
    Ok(field(&event, "id")?.to_owned())
}
fn catalog_ack(e: &mut V, event: &str, accepted: bool) -> bool {
    let Some(ids) = e["catalogEvents"].as_array_mut() else {
        return false;
    };
    let Some(index) = ids.iter().position(|id| id == event) else {
        return false;
    };
    ids.remove(index);
    let complete = ids.is_empty();
    if !accepted {
        e["catalogState"] = json!("rejected");
    } else if complete && e["catalogState"] == "awaiting relay" {
        e["catalogState"] = json!("accepted");
    } else if complete && e["catalogState"] == "removal awaiting relay" {
        e["catalogState"] = json!("removal accepted");
    }
    true
}
fn orders_subscription(e: &V) -> Res<&str> {
    // Each stall has its own connection. MultiRelay scopes a short, stable
    // subscription ID to that client without needing a private storage ID.
    if e["relayProvider"] == "multirelay" {
        Ok("orders")
    } else {
        field(e, "id")
    }
}
fn request_orders(e: &V) -> Res<()> {
    send(
        e,
        json!(["REQ",orders_subscription(e)?,{"kinds":[KIND],"#p":[e["pubkey"]],"since":now().saturating_sub(300),"limit":100}]),
    )
}

fn auth_request(e: &V, challenge: &V, timestamp: u64) -> Option<V> {
    let value = challenge.as_str()?;
    if !provider::direct(e)
        || e["historyOnly"] == true
        || e["active"] != true
        || value.is_empty()
        || value.len() > 1024
    {
        return None;
    }
    // Bind the signature to the configured endpoint, never a URL supplied by the relay.
    Some(json!({"kind":22242,"created_at":timestamp,"content":"",
        "tags":[["relay",e["relay"]],["challenge",value]]}))
}

fn relay_reason(reason: &V) -> String {
    reason
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect()
}

fn auth_result(e: &mut V, frame: &V) -> Option<bool> {
    if !e["pendingAuth"].is_string() || e["pendingAuth"] != frame[1] {
        return None;
    }
    let accepted = frame[2].as_bool()?;
    e["pendingAuth"] = V::Null;
    if !accepted {
        e["relayError"] = json!(format!(
            "Authentication failed: {}",
            relay_reason(&frame[3])
        ));
    }
    Some(accepted)
}

fn relay_control(socket: &str, frame: &V) -> Res<()> {
    let Some(mut e) = rows(E, json!({"provider":socket}), 0)?.pop() else {
        return Ok(());
    };
    if e["socket"] != socket {
        return Ok(());
    }
    match frame[0].as_str() {
        Some("AUTH") => {
            let Some(unsigned) = auth_request(&e, &frame[1], now()) else {
                return Ok(());
            };
            let signed = sign(&e, unsigned)?;
            e["pendingAuth"] = json!(field(&signed, "id")?);
            send(&e, json!(["AUTH", signed]))?;
        }
        Some("NOTICE") if e["relayProvider"] == "multirelay" => {
            if !provider::notice(&mut e, &frame[1]) {
                return Ok(());
            }
        }
        Some("CLOSED") if frame[1] == orders_subscription(&e)? => {
            provider::rejected(&mut e, &frame[2]);
        }
        Some("EOSE")
            if frame[1] == orders_subscription(&e)? && e["subscription"] == "requested" =>
        {
            e["relayError"] = V::Null;
            e["subscription"] = json!("active");
        }
        Some("OK") => {
            let Some(event) = frame[1]
                .as_str()
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            else {
                return Ok(());
            };
            let Some(accepted) = frame[2].as_bool() else {
                return Ok(());
            };
            if let Some(authenticated) = auth_result(&mut e, frame) {
                if authenticated && e["historyOnly"] != true && e["active"] == true {
                    request_orders(&e)?;
                    e["requestedAt"] = json!(now());
                    e["subscription"] = json!("requested");
                }
            } else if !catalog_ack(&mut e, event, accepted) {
                for table in [O, M] {
                    if let Some(mut o) =
                        rows(table, json!({"parent":e["id"],"provider":event}), 0)?.pop()
                        && o["parent"] == e["id"]
                        && o["provider"] == event
                    {
                        o["provider"] = V::Null;
                        o["delivery"] = json!(if accepted { "accepted" } else { "rejected" });
                        put(table, &o, None)?;
                        break;
                    }
                }
                return Ok(());
            }
        }
        None if frame["type"] == "closed" => provider::closed(&mut e, num(frame, "code")),
        _ => return Ok(()),
    }
    put(E, &e, None)
}
#[test]
fn catalog_acceptance_requires_all_current_events() {
    let mut e = json!({"catalogEvents":["a","b"],"catalogState":"awaiting relay"});
    assert!(!catalog_ack(&mut e, "unrelated", false));
    assert!(catalog_ack(&mut e, "a", true));
    assert_eq!(e["catalogState"], "awaiting relay");
    assert!(catalog_ack(&mut e, "b", true));
    assert_eq!(e["catalogState"], "accepted");
    e["catalogEvents"] = json!(["c", "d"]);
    e["catalogState"] = json!("awaiting relay");
    assert!(catalog_ack(&mut e, "c", false));
    assert!(catalog_ack(&mut e, "d", true));
    assert_eq!(e["catalogState"], "rejected");
    e["catalogEvents"] = json!(["e"]);
    catalog_changed(&mut e);
    assert!(!catalog_ack(&mut e, "e", true));
    assert_eq!(e["catalogState"], "stale");
}
// A signed event can still contain invalid ciphertext. A host decryption
// failure traps the invocation and closes the socket. Keep an owner-scoped
// marker across that boundary so reconnecting cannot trap on the same event
// forever. A manual import can still retry after an interrupted host call.
fn decrypt_message(e: &V, event: &V, peer: &str, relay: bool) -> Res<String> {
    let data = nip::DecryptInput {
        private_key: signing_key(e)?,
        public_key: peer.into(),
        ciphertext: event["content"].as_str().ok_or("Invalid content")?.into(),
    };
    let key = format!("decrypt-{}-{}", merchant_id(e)?, field(event, "id")?);
    if relay {
        if h::storage_get(&h::StorageGetRequest {
            table: "inbox".into(),
            id: key.clone(),
            tx_id: None,
        })
        .data_json
        .is_some()
        {
            return Err("Previous decryption interrupted");
        }
        put("inbox", &json!({"id":key,"parent":merchant_id(e)?}), None)?;
    }
    let plaintext = nip::nip04_decrypt(&data).plaintext;
    if relay
        && !h::storage_delete(&h::StorageDeleteRequest {
            table: "inbox".into(),
            id: key,
            tx_id: None,
        })
        .ok
    {
        return Err("Could not clear decryption marker");
    }
    Ok(plaintext)
}
fn relay(v: V) -> Res {
    if v["type"] == "closed" {
        relay_control(field(&v, "connectionId")?, &v)?;
        return Ok(json!({}));
    }
    if v["type"] != "message" {
        return Ok(json!({}));
    }
    let frame: V = serde_json::from_str(text(&v, "text")).map_err(|_| "Invalid message")?;
    if !frame.is_array() {
        return Err("Invalid relay frame");
    }
    if frame[1]
        .as_str()
        .is_some_and(|s| s.starts_with(history::PREFIX))
    {
        history::frame(field(&v, "connectionId")?, &frame)?;
        return Ok(json!({}));
    }
    if frame[1]
        .as_str()
        .is_some_and(|s| s.starts_with(PROFILE_PREFIX))
    {
        profile_frame(field(&v, "connectionId")?, &frame)?;
        return Ok(json!({}));
    }
    if frame[0] != "EVENT" {
        relay_control(field(&v, "connectionId")?, &frame)?;
        return Ok(json!({}));
    }
    let socket = field(&v, "connectionId")?;
    let e = rows(E, json!({"provider":socket}), 0)?
        .pop()
        .ok_or("Unknown connection")?;
    let event = &frame[2];
    if socket != field(&e, "socket")?
        || e["active"] != true
        || frame[1] != orders_subscription(&e)?
        || e["historyOnly"] == true
        || event["kind"] != KIND
        || (e["imported"] == true && num(event, "created_at") < num(&e, "created"))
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
    let plaintext = decrypt_message(&e, event, peer, true)?;
    let request: V = serde_json::from_str(&plaintext).unwrap_or_default();
    let order = request["type"] == 0;
    let message = if order {
        // Linked stalls may receive the same DM. Only the matching catalog
        // may claim its event ID or record the buyer in its inbox.
        if !matches_catalog(&e, &request) {
            return Err("Order belongs to another catalog");
        }
        let reference = field(&request, "id")?;
        if reference.len() > 100 {
            return Err("Invalid order reference");
        }
        format!("Order {reference}")
    } else {
        if plaintext.trim().is_empty() || plaintext.len() > 2000 {
            return Err("Invalid customer message");
        }
        plaintext
    };
    let event_id = field(event, "id")?;
    let saved = tx(|t| {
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
        let mut c = customer(t, field(&e, "id")?, peer)?;
        // A host trap can interrupt conversion, issue or delivery. Commit a
        // visible warning alongside the event claim before any of those calls.
        let state = if order { "review order" } else { "received" };
        let saved = write_message(t, &mut c, &message, state, "")?;
        put(C, &c, Some(t))?;
        put("inbox", &json!({"id":event_id,"parent":e["id"]}), Some(t))?;
        Ok(saved)
    })?;
    if !order {
        return Ok(json!({"received":true}));
    }
    let result = incoming(&e, peer, &request);
    change(M, field(&saved, "id")?, |m| {
        match &result {
            Ok(_) => m["delivery"] = json!("received"),
            Err(reason) => {
                m["delivery"] = json!("review order");
                m["orderError"] = json!(reason);
            }
        }
        Ok(())
    })?;
    if let Err(reason) = &result
        && let Some(message) = rejection(reason)
    {
        reply(
            &e,
            peer,
            json!({"id":request["id"], "type":1, "message":message, "payment_options":[]}),
        )?;
    }
    result
}

fn show(v: V) -> Res {
    let e = active(field(&v, "id")?)?;
    if e["withdrawn"] == true {
        return Err("Catalog withdrawn");
    }
    Ok(public(&e))
}

#[test]
fn linked_stalls_accept_only_their_own_orders() {
    let a = json!({"id":"a","products":[{"id":"coffee"}]});
    let b = json!({"id":"b","merchant":"a","products":[{"id":"tea"}]});
    assert_eq!(merchant_id(&a).unwrap(), merchant_id(&b).unwrap());
    let req = json!({"items":[{"product_id":"tea"}]});
    assert!(!matches_catalog(&a, &req));
    assert!(matches_catalog(&b, &req));
    assert!(!matches_catalog(
        &b,
        &json!({"stall_id":"a","items":req["items"]})
    ));
    assert!(!matches_catalog(
        &b,
        &json!({"items":[{"product_id":"coffee"},{"product_id":"tea"}]})
    ));
}

#[test]
fn relay_auth_is_bound_to_the_live_merchant_and_acknowledged_once() {
    let mut e = json!({"active":true,"relay":"wss://relay.example/","pendingAuth":"a","subscription":"rejected"});
    assert_eq!(
        auth_request(&e, &json!("token"), 123).unwrap(),
        json!({
            "kind":22242,"created_at":123,"content":"","tags":[["relay","wss://relay.example/"],["challenge","token"]]
        })
    );
    assert!(auth_request(&e, &json!(""), 123).is_none());
    assert!(auth_request(&e, &json!("x".repeat(1025)), 123).is_none());
    assert_eq!(auth_result(&mut e, &json!(["OK", "other", true])), None);
    assert_eq!(auth_result(&mut e, &json!(["OK", "a", true])), Some(true));
    assert_eq!(auth_result(&mut e, &json!(["OK", "a", true])), None);
    e["pendingAuth"] = json!("b");
    assert_eq!(
        auth_result(&mut e, &json!(["OK", "b", false, "blocked"])),
        Some(false)
    );
    assert_eq!(e["relayError"], "Authentication failed: blocked");
    e["historyOnly"] = json!(true);
    assert!(auth_request(&e, &json!("token"), 123).is_none());
}
