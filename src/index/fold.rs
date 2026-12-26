use super::*;

/// Take in one line (already checked against the chain).
pub(super) fn fold(c: &Connection, l: &Value) -> Result<(), String> {
    let allowed = l["allowed"] == true;
    let access = l["access"].as_str().unwrap_or_default();
    if allowed && access == "write" {
        let tags = sources_of(l)?;
        if let Some(p) = l["path"].as_str() {
            written(c, p, &tags)?;
        }
        // Many files of one shell command, in one line.
        for f in l["files"].as_array().into_iter().flatten() {
            if let Some(p) = f["path"].as_str().or(f.as_str()) {
                written(c, p, &tags)?;
            }
        }
    }
    if let (true, crate::origin::RELEASE, Some(p)) = (allowed, access, l["path"].as_str()) {
        c.execute(
            "INSERT INTO files (path, origin, released) VALUES (?1, '[]', ?2) ON CONFLICT(path) DO UPDATE SET released = excluded.released",
            params![p, l["content_sha256"].as_str()],
        )
        .map_err(sql)?;
    }
    if allowed && access == "read" {
        let mut took = sources_of(l)?;
        if let (Some(a), Some(owner)) = (l["agreement"].as_str(), l["compartment"].as_str()) {
            took.insert(Source { agreement: a.to_owned(), owner: CompartmentId::new(owner)? });
        }
        if !took.is_empty() {
            let grant_key = l["grant"].as_str().map(|g| format!("grant:{g}"));
            for key in [crate::audit::agent_session(l), l["run"].as_str(), grant_key.as_deref()].into_iter().flatten() {
                let mut all = session_in(c, key)?;
                let before = all.len();
                all.extend(took.iter().cloned());
                if all.len() != before {
                    let text = to_text(&all)?;
                    c.prepare_cached("INSERT INTO sessions (key, origin) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET origin = excluded.origin")
                        .and_then(|mut s| s.execute(params![key, text]))
                        .map_err(sql)?;
                }
            }
        }
    }
    if access == "work" {
        c.execute(
            "INSERT OR REPLACE INTO works (seq, compartment, line) VALUES (?1, ?2, ?3)",
            params![l["seq"].as_u64().unwrap_or(0) as i64, l["compartment"].as_str(), l.to_string()],
        )
        .map_err(sql)?;
    }
    if allowed && access == crate::ledger::ACCESS {
        c.execute(
            "INSERT OR REPLACE INTO ledger (seq, compartment, kase, line) VALUES (?1, ?2, ?3, ?4)",
            params![
                l["seq"].as_u64().unwrap_or(0) as i64,
                l["compartment"].as_str().unwrap_or_default(),
                l["case"].as_str().unwrap_or_default(),
                l.to_string()
            ],
        )
        .map_err(sql)?;
    }
    if allowed && access == crate::agenda::ACCESS {
        c.execute(
            "INSERT OR REPLACE INTO agenda (seq, compartment, line) VALUES (?1, ?2, ?3)",
            params![l["seq"].as_u64().unwrap_or(0) as i64, l["compartment"].as_str().unwrap_or_default(), l.to_string()],
        )
        .map_err(sql)?;
    }
    // What cpt capture-audio recorded of an event (starts, segments, screenshots, stops).
    if let (Some(event), Some(event_id), Some(compartment)) = (l["event"].as_str(), l["event_id"].as_str(), l["compartment"].as_str()) {
        if event.starts_with("capture-") {
            c.execute(
                "INSERT OR REPLACE INTO capture (seq, compartment, event_id, line) VALUES (?1, ?2, ?3, ?4)",
                params![l["seq"].as_u64().unwrap_or(0) as i64, compartment, event_id, l.to_string()],
            )
            .map_err(sql)?;
        }
    }
    if allowed && access == crate::matter::ACCESS {
        c.execute(
            "INSERT OR REPLACE INTO matter (seq, compartment, line) VALUES (?1, ?2, ?3)",
            params![l["seq"].as_u64().unwrap_or(0) as i64, l["compartment"].as_str().unwrap_or_default(), l.to_string()],
        )
        .map_err(sql)?;
    }
    if access == "process-evidence" && l["event"] == "recipe-adoption" {
        c.execute(
            "INSERT OR REPLACE INTO recipe_adoptions VALUES (?1,?2,?3,?4)",
            params![l["seq"].as_u64(), l["compartment"].as_str(), l["recipe"].as_str(), l.to_string()],
        )
        .map_err(sql)?;
    }
    let Some(run) = l["run"].as_str() else { return Ok(()) };
    if let (true, Some(conv)) = (l["event"] == "conversation", crate::audit::agent_session(l)) {
        c.execute("INSERT OR IGNORE INTO links (conv, run) VALUES (?1, ?2)", [conv, run]).map_err(sql)?;
    }
    if access == "session" && l["event"] == "start" {
        let e = LaunchEntry { start: l.clone(), ..Default::default() };
        c.execute(
            "INSERT OR REPLACE INTO launches (run, ord, compartment, finished, entry) VALUES (?1, ?2, ?3, 0, ?4)",
            params![run, l["seq"].as_u64().unwrap_or(0) as i64, l["compartment"].as_str(), to_text(&e)?],
        )
        .map_err(sql)?;
        return Ok(());
    }
    // Most lines of a launch change nothing of it: only those that may are read and written.
    let conv = crate::audit::agent_session(l);
    let event = l["event"].as_str();
    let sent = event == Some("sent") && l["tool"] == "cpt talk";
    let matters = conv.is_some() || matches!((access, event), ("session", Some("stop" | "ending" | "end" | "aborted")) | ("usage", _)) || sent;
    if !matters {
        return Ok(());
    }
    let Some(mut e) = get_launch(c, run)? else { return Ok(()) };
    let mut changed = false;
    if let Some(conv) = conv {
        changed |= e.conversations.insert(conv.to_owned());
    }
    match (access, event) {
        ("session", Some("ending")) if e.finished.is_none() => {
            e.pending_end = Some(l["reason"].as_str().unwrap_or("session ended").to_owned());
            changed = true;
        }
        ("session", Some("stop")) => {
            e.stopped = Some(l["reason"].as_str().unwrap_or("stopped").to_owned());
            changed = true;
        }
        ("session", Some(ev @ ("end" | "aborted"))) if e.finished.is_none() => {
            e.finished = Some((ev.to_owned(), l["reason"].as_str().map(str::to_owned)));
            e.ended_at = l["time"].as_str().map(str::to_owned);
            if let Value::Object(m) = &mut e.start {
                m.retain(|k, _| KEPT_OF_START.contains(&k.as_str()));
            }
            changed = true;
        }
        ("usage", _) => {
            let mut u = l.clone();
            if let Value::Object(m) = &mut u {
                m.retain(|k, _| KEPT_OF_USAGE.contains(&k.as_str()));
            }
            e.usage = Some(u);
            changed = true;
        }
        _ if sent => {
            e.talk_sent += 1;
            changed = true;
        }
        _ => {}
    }
    if changed {
        put_launch(c, run, &e)?;
    }
    Ok(())
}
