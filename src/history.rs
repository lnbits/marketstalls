// Restore into an owner-only archive. Relay contents cannot establish payment,
// reopen a withdrawn catalog, issue an invoice or change live inventory.
use super::*;

pub(super) const PREFIX: &str = "history-";
const TABLE: &str = "history";
const LIMIT: u64 = 100;

pub(super) fn page(e: &V, v: &V) -> Res {
    let events = rows(
        TABLE,
        json!({"parent":merchant_id(e)?}),
        num(v, "offset").min(1_000_000) as u32,
    )?;
    Ok(json!({"events":events}))
}

pub(super) fn profile(e: &V, v: &V) -> Res {
    let item = get(TABLE, field(v, "record")?, None)?;
    if item["parent"] != merchant_id(e)? || item["kind"] != 0 || field(v, "event")? != item["event"]
    {
        return Err("Refresh the archived profile before applying it");
    }
    merchant_profile(&item["content"])
}

pub(super) fn start(e: &V) -> Res {
    if e["restoreRequest"].is_object() {
        return Err("Restoration already running");
    }
    // Avoid publishing a new catalog when recovering a merchant key.
    let mut current = e.clone();
    if e["schedule"].is_null() {
        current["historyOnly"] = json!(true);
    }
    let connected = connect(&current)?;
    let cutoff = now()
        .saturating_sub(301)
        .max(merchant_created(e)?.saturating_sub(1));
    let state = json!({"cutoff":cutoff,"until":cutoff,"incoming":false});
    request(&connected, state)?;
    Ok(json!({"requested":true}))
}

fn request(e: &V, mut state: V) -> Res<()> {
    let subscription = format!("{PREFIX}{}", id());
    let mut filter = json!({"until":state["until"],"limit":LIMIT});
    if state["incoming"] == true {
        filter["#p"] = json!([e["pubkey"]]);
        filter["kinds"] = json!([KIND]);
    } else {
        filter["authors"] = json!([e["pubkey"]]);
        filter["kinds"] = json!([0, KIND, 30017, 30018]);
    }
    let first_page = state.get("subscription").is_none();
    state["subscription"] = json!(subscription);
    state["socket"] = e["socket"].clone();
    state["expires"] = json!(now() + 120);
    state["count"] = json!(0);
    state["oldest"] = state["until"].clone();
    change(E, field(e, "id")?, |row| {
        if first_page {
            row["restorePartial"] = json!(false);
        }
        row["restoreState"] = json!(if state["incoming"] == true {
            "reading orders"
        } else {
            "reading merchant events"
        });
        row["restoreRequest"] = state;
        Ok(())
    })?;
    send(e, json!(["REQ", subscription, filter]))
}

pub(super) fn resume(e: &V) -> Res<()> {
    let r = &e["restoreRequest"];
    if r.is_object() && (r["socket"] != e["socket"] || num(r, "expires") <= now()) {
        if r["socket"] == e["socket"] && r["subscription"].is_string() {
            send(e, json!(["CLOSE", r["subscription"]]))?;
        }
        request(e, r.clone())?;
    }
    Ok(())
}

pub(super) fn frame(socket: &str, frame: &V) -> Res<()> {
    let Some(e) = rows(E, json!({"provider":socket}), 0)?.pop() else {
        return Ok(());
    };
    let mut r = e["restoreRequest"].clone();
    if e["active"] != true
        || e["socket"] != socket
        || r["socket"] != socket
        || r["subscription"] != frame[1]
        || num(&r, "expires") <= now()
    {
        return Ok(());
    }
    let key = field(&e, "id")?;
    match frame[0].as_str() {
        Some("EVENT") => {
            let event = &frame[2];
            let timestamp = num(event, "created_at");
            if num(&r, "count") >= LIMIT
                || timestamp == 0
                || timestamp > num(&r, "until")
                || event.to_string().len() > 16384
                || !belongs_to(&e, event, r["incoming"] == true)
                || !nip::verify_event(&nip::Event {
                    event_json: event.to_string(),
                })
                .valid
            {
                change(E, key, |row| {
                    row["restorePartial"] = json!(true);
                    Ok(())
                })?;
                return Err("Invalid history event");
            }
            // Persist progress before parsing untrusted ciphertext. Until EOSE
            // we replay this entire page on a disconnect or restart.
            change(E, key, |row| {
                let s = &mut row["restoreRequest"];
                s["count"] = json!(num(s, "count") + 1);
                s["oldest"] = json!(num(s, "oldest").min(timestamp));
                Ok(())
            })?;
            let result = if r["incoming"] == true {
                archive(&e, event, true).map(|_| ())
            } else {
                save(&e, event)
            };
            if let Err(reason) = result {
                // Duplicate references never replace a saved order. An
                // unreadable record is visible to the merchant as a partial page.
                if !matches!(reason, "Known order reference" | "Known event") {
                    change(E, key, |row| {
                        row["restorePartial"] = json!(true);
                        Ok(())
                    })?;
                }
                return Err(reason);
            }
        }
        Some("CLOSED") => {
            change(E, key, |row| {
                row["restoreRequest"]["subscription"] = V::Null;
                row["restoreRequest"]["expires"] = json!(0);
                row["restoreState"] = json!("retry scheduled");
                Ok(())
            })?;
        }
        Some("EOSE") => {
            send(&e, json!(["CLOSE", frame[1]]))?;
            let full = num(&r, "count") >= LIMIT;
            if full && num(&r, "oldest") < num(&r, "until") {
                // NIP-01 timestamps are inclusive. Repeat the boundary second
                // so that a page split cannot lose events with the same time.
                r["until"] = r["oldest"].clone();
                request(&e, r)?;
            } else if !full && r["incoming"] != true {
                r["incoming"] = json!(true);
                r["until"] = r["cutoff"].clone();
                request(&e, r)?;
            } else {
                change(E, key, |row| {
                    row["restoreRequest"] = V::Null;
                    row["restoreState"] = json!(if full {
                        "partial – relay page saturated at one timestamp"
                    } else {
                        "relay finished"
                    });
                    Ok(())
                })?;
            }
        }
        _ => (),
    }
    Ok(())
}

fn belongs_to(e: &V, event: &V, incoming: bool) -> bool {
    if incoming {
        return event["kind"] == KIND
            && event["pubkey"] != e["pubkey"]
            && event["tags"]
                .as_array()
                .is_some_and(|tags| tags.iter().any(|t| t[0] == "p" && t[1] == e["pubkey"]));
    }
    event["pubkey"] == e["pubkey"] && matches!(event["kind"].as_u64(), Some(0 | 4 | 30017 | 30018))
}

fn tag<'a>(event: &'a V, name: &str) -> Res<&'a str> {
    event["tags"]
        .as_array()
        .and_then(|tags| tags.iter().find(|t| t[0] == name))
        .and_then(|t| t[1].as_str())
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or("Missing event tag")
}

fn newer(event: &V, previous: &V) -> bool {
    let ts = num(event, "created_at");
    ts > num(previous, "created")
        || (ts == num(previous, "created") && text(event, "id") < text(previous, "event"))
}

fn save(e: &V, event: &V) -> Res<()> {
    let kind = event["kind"].as_u64().ok_or("Invalid kind")?;
    let (address, content) = if kind == KIND {
        let peer = tag(event, "p")?;
        customer_key(field(e, "id")?, peer)?;
        let decrypted = decrypt_message(e, event, peer, true)?;
        let data: V = serde_json::from_str(&decrypted).map_err(|_| "Expected order update")?;
        let reference = field(&data, "id")?;
        if reference.len() > 100 || !matches!(data["type"].as_u64(), Some(1 | 2)) {
            return Err("Invalid order update");
        }
        // Never present an old BOLT11 as payable or trust a status DM.
        let summary = json!({"peer":peer,"reference":reference,"type":data["type"],"reportedPaid":data["paid"]==true,"reportedShipped":data["shipped"]==true});
        (format!("{peer}:{}:{reference}", data["type"]), summary)
    } else {
        let value: V =
            serde_json::from_str(text(event, "content")).map_err(|_| "Invalid catalog data")?;
        if kind == 0 {
            ("profile".into(), merchant_profile(&value)?)
        } else {
            let address = tag(event, "d")?;
            if value["id"] != address {
                return Err("Invalid catalog address");
            }
            (address.into(), value)
        }
    };
    let parent = merchant_id(e)?;
    let filter = json!({"parent":parent,"provider":kind.to_string(),"wallet":address});
    let previous = rows(TABLE, filter, 0)?.pop();
    if previous.as_ref().is_some_and(|old| !newer(event, old)) {
        return Ok(());
    }
    let key = previous
        .map(|old| old["id"].clone())
        .unwrap_or_else(|| json!(id()));
    put(
        TABLE,
        &json!({"id":key,"parent":parent,"provider":kind.to_string(),"wallet":address,"kind":kind,
        "event":field(event,"id")?,"created":event["created_at"],"content":content}),
        None,
    )
}
#[test]
fn signed_metadata_has_one_deterministic_winner() {
    let old = json!({"created":20,"event":"b"});
    for (timestamp, id, expected) in [
        (19, "a", false),
        (20, "b", false),
        (20, "c", false),
        (20, "a", true),
        (21, "d", true),
    ] {
        assert_eq!(
            newer(&json!({"created_at":timestamp,"id":id}), &old),
            expected
        );
    }
}
#[test]
fn archive_scope_requires_author_or_recipient() {
    let e = json!({"pubkey":"merchant"});
    let dm = json!({"kind":4,"pubkey":"customer","tags":[["p","merchant"]]});
    assert!(belongs_to(&e, &dm, true));
    assert!(!belongs_to(&e, &dm, false));
    assert!(!belongs_to(&json!({"pubkey":"other"}), &dm, true));
    assert!(belongs_to(
        &e,
        &json!({"kind":30018,"pubkey":"merchant"}),
        false
    ));
    assert!(!belongs_to(
        &e,
        &json!({"kind":30018,"pubkey":"other"}),
        false
    ));
}
