// One order ID and stock reservation span all invoice attempts. An unknown
// issuance result never qualifies for replacement or release.
use super::*;

pub(super) fn superseded(o: &V) -> &[V] {
    o["superseded"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn attempts(o: &V) -> impl Iterator<Item = &str> {
    superseded(o)
        .iter()
        .filter_map(V::as_str)
        .chain(o["hash"].as_str())
}

pub(super) fn require_failed(o: &V) -> Res<()> {
    field(o, "hash")?;
    for hash in attempts(o) {
        let s = invoice_status(o, hash)?;
        if !s.failed || s.paid || s.pending {
            return Err("Check settlement first. Every invoice must have definitively failed.");
        }
    }
    Ok(())
}

pub(super) fn replace(e: &V, v: &V) -> Res {
    let key = field(v, "order")?;
    let o = get(O, key, None)?;
    if o["parent"] != e["id"]
        || o["wallet"] != e["wallet"]
        || o["status"] != "pending"
        || field(v, "expectedHash")? != field(&o, "hash")?
        || e["withdrawn"] == true
    {
        return Err("Check the original pending order before replacing its invoice");
    }
    validate_title(e)?;
    // Bound the entire reconciliation pass below core's wallet call limit.
    if superseded(&o).len() >= 6 {
        return Err("Invoice limit reached. Reconcile this order with the buyer.");
    }
    require_failed(&o)?;
    let next = change(O, key, |row| {
        if *row != o {
            return Err("Order changed");
        }
        let mut old = superseded(row).to_vec();
        old.push(row["hash"].take());
        row["superseded"] = json!(old);
        row["pr"] = V::Null;
        row["provider"] = V::Null;
        row["delivery"] = V::Null;
        row["status"] = json!("issuing");
        Ok(())
    })?;
    issue(e, next)
}

fn bind(o: &mut V, hash: &str) -> Res<()> {
    if superseded(o).contains(&json!(hash)) {
        return Err("That invoice was superseded");
    }
    invoice_status(o, hash)?;
    if !o["hash"].is_string() {
        o["hash"] = json!(hash);
        if o["status"] == "issuing" {
            o["status"] = json!("pending");
        }
        put(O, o, None)?;
    }
    Ok(())
}

pub(super) fn reconcile(e: &V, v: &V) -> Res {
    let key = field(v, "order")?;
    let mut o = get(O, key, None)?;
    if o["parent"] != e["id"] || o["wallet"] != e["wallet"] {
        return Err("Unknown order");
    }
    if !o["hash"].is_string() {
        bind(&mut o, &field(v, "hash")?.to_lowercase())?;
    }
    // Refresh the current invoice (including expiry); older attempts already
    // failed. Recheck all stored statuses below in case an older one settled.
    let hash = field(&o, "hash")?;
    let r = h::refresh_payment(&h::RefreshPaymentRequest {
        wallet_id: field(&o, "wallet")?.into(),
        checking_id: hash.into(),
    });
    if r.payment_hash != hash || r.amount_msat != num(&o, "msat") {
        return Err("Payment mismatch");
    }
    receipt(json!({"id":key}))
}

pub(super) fn settle(event: V) -> Res {
    let key = field(&event["extra"], "source_id")?;
    let mut o = get(O, key, None)?;
    let hash = field(&event, "paymentHash")?;
    // A previous payment may arrive while the current hash is unknown.
    // Never use it to identify the interrupted replacement.
    if !o["hash"].is_string() && !superseded(&o).contains(&event["paymentHash"]) {
        let mut candidate = o.clone();
        candidate["hash"] = json!(hash);
        if !matches(&candidate, &event) {
            return Err("Unrelated payment");
        }
        bind(&mut o, hash)?;
    }
    if !matches(&o, &event) {
        return Err("Unrelated payment");
    }
    fulfill(key, hash)?;
    Ok(json!({"ok":true}))
}

fn record(o: &mut V, hash: &str, timestamp: u64) -> Res<bool> {
    if !attempts(o).any(|h| h == hash) {
        return Err("Unrelated payment");
    }
    if !o["paidHashes"].is_array() {
        // v0.1.0 stored only one hash on a settled order.
        o["paidHashes"] = if matches!(text(o, "status"), "paid" | "shipped" | "late") {
            json!([o["hash"]])
        } else {
            json!([])
        };
    }
    let paid = o["paidHashes"]
        .as_array_mut()
        .ok_or("Missing payment history")?;
    if paid.contains(&json!(hash)) {
        return Ok(false);
    }
    paid.push(json!(hash));
    if paid.len() > 1 {
        return Ok(false);
    }
    if o["status"] == "issuing" {
        // A superseded invoice settled while its successor was interrupted.
        // Keep the new hash absent until it can be independently bound.
        o["status"] = json!("pending");
    }
    let reserved = o["status"] == "pending";
    mark_paid(o, timestamp)?;
    Ok(reserved)
}

fn fulfill(key: &str, hash: &str) -> Res {
    tx(|t| {
        let mut o = get(O, key, Some(t))?;
        if record(&mut o, hash, now())? {
            queue_auto(t, &o)?;
        }
        put(O, &o, Some(t))?;
        Ok(o)
    })
}

pub(super) fn receipt(v: V) -> Res {
    let key = field(&v, "id")?;
    let current = get(O, key, None)?;
    if current["status"] == "archived" {
        return Err("Receipt unavailable");
    }
    let mut o = current.clone();
    let mut failed = false;
    if matches!(text(&o, "status"), "pending" | "released" | "issuing")
        || !superseded(&o).is_empty()
    {
        for hash in attempts(&current) {
            if current["paidHashes"]
                .as_array()
                .is_some_and(|a| a.contains(&json!(hash)))
            {
                continue;
            }
            let s = invoice_status(&current, hash)?;
            if s.paid && !s.failed && !s.pending {
                o = fulfill(key, hash)?;
            } else if current["hash"] == hash && s.failed && !s.pending && !s.paid {
                failed = true;
            }
        }
    }
    if failed && o["status"] == "pending" {
        return Ok(json!({"status":"failed","amount":o["amount"]}));
    }
    let mut out = json!({"status":o["status"],"amount":o["amount"]});
    if o["status"] == "pending" && o["pr"].is_string() {
        out["pr"] = o["pr"].clone();
    }
    if o["status"] == "shipped" {
        out["tracking"] = o["tracking"].clone();
    }
    if o["paidHashes"].as_array().is_some_and(|a| a.len() > 1) {
        out["overpaid"] = json!(true);
    }
    Ok(out)
}

#[test]
fn old_and_new_invoices_share_one_fulfillment() {
    for (first, second) in [("old", "new"), ("new", "old")] {
        let mut o = json!({"status":"pending","hash":"new","superseded":["old"]});
        assert!(record(&mut o, "other", 1).is_err());
        assert!(record(&mut o, first, 1).unwrap());
        assert_eq!(o["status"], "paid");
        o["status"] = json!("shipped");
        assert!(!record(&mut o, first, 2).unwrap());
        assert!(!record(&mut o, second, 3).unwrap());
        assert_eq!(o["status"], "shipped");
        assert_eq!(o["settled"], 1);
        assert_eq!(o["paidHashes"], json!([first, second]));
    }
}
#[test]
fn old_payment_during_interruption_or_after_release() {
    let mut o = json!({"status":"issuing","superseded":["old"]});
    assert!(record(&mut o, "old", 1).unwrap());
    assert!(o["hash"].is_null());
    assert_eq!(o["status"], "paid");
    let mut o = json!({"status":"released","hash":"new","superseded":["old"]});
    assert!(!record(&mut o, "old", 1).unwrap());
    assert_eq!(o["status"], "late");
    assert!(!record(&mut o, "new", 2).unwrap());
    assert_eq!(o["status"], "late");
}
