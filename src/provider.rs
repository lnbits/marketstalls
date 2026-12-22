// The provider belongs to the stall, like the existing named connection and job.
// Keep order processing, subscriptions and merchant keys independent of transport.
use super::*;

pub(super) fn direct(e: &V) -> bool {
    e.get("relayProvider").is_none() || e["relayProvider"] == "direct"
}

pub(super) fn configure(e: &mut V, v: &V) -> Res<()> {
    let provider = v.get("relayProvider").or_else(|| e.get("relayProvider"));
    match provider {
        Some(p) if p == "multirelay" => {
            // Keep the last direct URL for editing. Never pass it to MultiRelay.
            e["relayProvider"] = json!("multirelay");
            return Ok(());
        }
        Some(p) if p != "direct" => return Err("Unknown relay provider"),
        _ => {}
    }
    let url = url::Url::parse(field(
        if v.get("relay").is_some() { v } else { e },
        "relay",
    )?)
    .map_err(|_| "Invalid relay")?;
    if url.scheme() != "wss"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_some()
        || url.host().is_none()
    {
        return Err("Use a public WSS relay");
    }
    e["relay"] = json!(url.as_str());
    e["relayProvider"] = json!("direct");
    Ok(())
}

pub(super) fn edit(v: &V) -> Res {
    let key = field(v, "id")?;
    let old = get(E, key, None)?;
    let mut entry = old.clone();
    if v.get("title").is_some() {
        entry["title"] = json!(validate_title(v)?);
        entry["description"] = json!(text(v, "description"));
    } else if v.get("relayProvider").is_none() {
        return Err("Missing title or relay provider");
    }
    catalog_changed(&mut entry);
    configure(&mut entry, v)?;
    if direct(&old) == direct(&entry) && old["relay"] == entry["relay"] {
        put(E, &entry, None)?;
        return Ok(entry);
    }
    if old["refresh"].is_object() {
        finish_profile(&old, None, "disconnected", false)?;
        entry["refresh"] = V::Null;
    }
    // Owner exports share the sync lock. Invalidate the old socket before
    // touching the network so late messages or close events cannot win.
    reset(&mut entry);
    put(E, &entry, None)?;
    close(&old);
    if entry["active"] == true && entry["schedule"].is_string() {
        // Keep the original schedule even if the new provider is unavailable.
        // Never publish the catalog to a new destination without confirmation.
        return subscribe(&entry, true);
    }
    Ok(entry)
}

pub(super) fn reset(e: &mut V) {
    closed(e, 1000);
    e["relayError"] = V::Null;
    if e["restoreRequest"].is_object() {
        e["restoreState"] = json!("cancelled");
        e["restoreRequest"] = V::Null;
    }
}

pub(super) fn close(e: &V) {
    if let Some(socket) = e["socket"].as_str() {
        h::websocket_close(&h::Connection {
            connection_id: socket.into(),
        });
    }
}

pub(super) fn closed(e: &mut V, code: u64) {
    e["socket"] = V::Null;
    e["subscription"] = json!("disconnected");
    e["pendingAuth"] = V::Null;
    e["upstreamError"] = V::Null;
    if e["relayProvider"] == "multirelay" {
        e["relayError"] = json!(match code {
            1008 => "MultiRelay refused the connection or access was revoked.",
            1013 => "MultiRelay is at capacity. Reconnection is scheduled.",
            _ => "MultiRelay disconnected. Reconnection is scheduled.",
        });
    }
}

pub(super) fn open(e: &V, key: &str) -> Res<String> {
    let name = Some(key.into());
    if direct(e) {
        return Ok(h::websocket_open(&h::OpenRequest {
            url: field(e, "relay")?.into(),
            name,
        })
        .connection_id);
    }
    if e["relayProvider"] != "multirelay" {
        return Err("Unknown relay provider");
    }
    let result = h::websocket_open_internal(&h::InternalRequest {
        extension_id: "multirelay".into(),
        name,
    });
    if let Some(id) = result.connection_id {
        return Ok(id);
    }
    let reason = match result.error.as_deref() {
        Some("unauthorized") => "Ask an admin to approve the internal connection to MultiRelay.",
        Some("unavailable") => "MultiRelay is missing, disabled or has no permission to listen.",
        Some("limit") => "WebSocket connection limit reached. Disconnect another stall.",
        Some("conflict") => "A previous connection is still closing. Retry shortly.",
        _ => "MultiRelay connection failed. Check the extension and its permissions.",
    };
    change(E, key, |entry| {
        closed(entry, 1008);
        entry["relayError"] = json!(reason);
        Ok(())
    })?;
    Err(reason)
}

pub(super) fn notice(e: &mut V, message: &V) -> bool {
    // Only the two operational notices from MultiRelay affect availability.
    // Avoid displaying arbitrary upstream messages on the dashboard.
    e["upstreamError"] = match message.as_str() {
        Some("error: no upstream relays connected") => {
            json!("MultiRelay has no connected upstream relays.")
        }
        Some("upstream relays connected") => V::Null,
        _ => return false,
    };
    true
}

pub(super) fn ready(e: &V) -> bool {
    e["socket"].is_string()
        && (direct(e)
            || (e["relayProvider"] == "multirelay"
                && e["subscription"] == "active"
                && e["upstreamError"].is_null()))
}

pub(super) fn rejected(e: &mut V, reason: &V) {
    e["subscription"] = json!("rejected");
    e["relayError"] = if direct(e) {
        json!(relay_reason(reason))
    } else if reason == "error: all upstream relays rejected the subscription" {
        json!(
            "All MultiRelay upstreams rejected the order subscription. Check that they allow NIP-04 messages without NIP-42 authentication."
        )
    } else {
        json!("MultiRelay rejected the order subscription.")
    };
}

#[test]
fn rejected_upstreams_require_merchant_attention_without_echoing_payloads() {
    let mut e = json!({"relayProvider":"multirelay","socket":"test","subscription":"active"});
    rejected(
        &mut e,
        &json!("error: all upstream relays rejected the subscription"),
    );
    assert_eq!(e["subscription"], "rejected");
    assert!(text(&e, "relayError").contains("NIP-42"));
    assert!(!ready(&e));
    rejected(&mut e, &json!("untrusted upstream data"));
    assert!(!e.to_string().contains("untrusted upstream data"));
}

#[test]
fn legacy_stalls_use_direct_and_keep_their_url_across_switches() {
    let mut e =
        json!({"relay":"wss://relay.example/","products":[],"privateKey":"hidden","wallet":"w"});
    assert!(direct(&e));
    assert_eq!(owner_view(e.clone())["relayProvider"], "direct");
    configure(&mut e, &json!({"relayProvider":"multirelay"})).unwrap();
    assert!(!direct(&e));
    assert!(auth_request(&e, &json!("challenge"), 1).is_none());
    configure(&mut e, &json!({"relayProvider":"direct"})).unwrap();
    assert_eq!(e["relay"], "wss://relay.example/");
    assert_eq!(e["privateKey"], "hidden");
    assert_eq!(e["wallet"], "w");
}

#[test]
fn provider_is_explicit_and_never_uses_a_private_endpoint() {
    let mut e = json!({"active":true});
    for p in [json!("another"), json!(""), V::Null] {
        assert!(
            configure(
                &mut e,
                &json!({"relayProvider":p,"relay":"wss://relay.example/"})
            )
            .is_err()
        );
    }
    for relay in [
        "",
        "ws://localhost",
        "wss://relay.example/?key=x",
        "wss://u:p@relay.example",
    ] {
        assert!(configure(&mut e, &json!({"relay":relay})).is_err());
    }
    configure(&mut e, &json!({"relayProvider":"multirelay"})).unwrap();
    assert!(e["relay"].is_null());
    assert!(configure(&mut e, &json!({"relayProvider":"direct"})).is_err());
    assert!(auth_request(&e, &json!("challenge"), 1).is_none());
}

#[test]
fn internal_stalls_can_use_identical_local_order_ids() {
    for id in ["one", "two"] {
        let mut stall = json!({"id":id});
        assert_eq!(orders_subscription(&stall), Ok(id));
        configure(&mut stall, &json!({"relayProvider":"multirelay"})).unwrap();
        assert_eq!(orders_subscription(&stall), Ok("orders"));
    }
}

#[test]
fn wait_for_admission_and_upstream_recovery_before_draining_notifications() {
    let mut e = json!({"relayProvider":"multirelay","socket":"test","subscription":"requested","schedule":"job"});
    assert!(!ready(&e));
    e["subscription"] = json!("active");
    assert!(ready(&e));
    assert!(notice(
        &mut e,
        &json!("error: no upstream relays connected")
    ));
    assert!(!ready(&e));
    assert!(!notice(&mut e, &json!("foreign payload")));
    assert!(!e.to_string().contains("foreign payload"));
    assert!(notice(&mut e, &json!("upstream relays connected")));
    assert!(ready(&e));
    closed(&mut e, 1008);
    assert!(!ready(&e));
    assert_eq!(e["schedule"], "job");
    assert!(text(&e, "relayError").contains("refused"));
}
