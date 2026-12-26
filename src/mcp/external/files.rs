use super::*;

impl ExternalServer {
    pub(super) fn perceive(&self, live: &Live, name: &str, path: &str, args: &Value) -> Result<String, CptError> {
        let me = &live.grant.compartment;
        let (target, d) = crate::access::judge(Some(me), cpt_adapter::Access::Read, Path::new(path), &live.dir)?;
        if !d.allowed || matches!(target.location, crate::locate::Location::Unmanaged) {
            let reason = if d.allowed { format!("{} is outside the managed tree", target.path.display()) } else { d.reason };
            let _ = self.audit(live, name, "read", false, Some(&reason), json!({ "path": target.path }));
            return Err(CptError::refused(reason));
        }
        let mut origins = d.origin;
        if let (Some(agreement), Some(owner)) = (d.agreement, target.location.compartment()) {
            origins.insert(Source { owner: owner.clone(), agreement });
        }
        self.require_egress(live, name, &origins)?;
        let verb: Verb = name.parse()?;
        let who = Who { agent_session: None, run: None, session: Some(me) };
        let env = perceive::Env { config_dir: self.config_dir.as_deref(), state_dir: &self.state_dir };
        let pick = perceive::Pick::default();
        let acted = perceive::act(verb, Path::new(path), None, &live.dir, &who, &env, &pick)?;
        self.audit(live, name, "read", true, None, json!({ "path": target.path, "derived_from": origins }))?;
        if name == "read" {
            return super::super::format_read_output(&acted, args, MAX_PERCEIVE_OUTPUT_BYTES, true);
        }
        let mut text = String::new();
        for p in &acted.results {
            let runs = if p.builtin { "on this machine" } else { "a connection the label allows" };
            text.push_str(&format!("[engine: {} ({runs})]\n{}\n", p.engine, p.text));
        }
        for f in &acted.failed {
            text.push_str(&format!("[engine {} failed: {}]\n", f.engine, f.why));
        }
        let mut text = text.trim_end().to_owned();
        if text.len() > MAX_PERCEIVE_OUTPUT_BYTES {
            let mut cut = MAX_PERCEIVE_OUTPUT_BYTES;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text.truncate(cut);
            text.push_str("\n[... truncated at 256 KiB]");
        }
        Ok(text)
    }

    pub(super) fn list(&self, live: &Live, args: &Value) -> Result<String, String> {
        const MAX_ENTRIES: usize = 500;
        let me = &live.grant.compartment;
        let depth = args["depth"].as_u64().unwrap_or(3).clamp(1, 8) as usize;
        let path_arg = match args.get("path") {
            None | Some(Value::Null) => None,
            Some(v) => v.as_str().map(str::to_owned).ok_or_else(|| format!("path must be a string; {}", super::super::search::EXAMPLE)).map(Some)?,
        }
        .filter(|p| !p.trim().is_empty());
        let scope = super::super::search::parse_scope(args)?;
        if path_arg.is_some() && scope.is_some() {
            return Err(format!("give path or scope, not both; {}", super::super::search::EXAMPLE));
        }
        if let Some(scope) = scope {
            self.require_egress(live, "list", &Origin::new())?;
            let asked = std::cell::RefCell::new(std::collections::BTreeMap::<Origin, bool>::new());
            let keep = |origins: &Origin| {
                if let Some(ok) = asked.borrow().get(origins) {
                    return *ok;
                }
                let ok = external::check_destination(&live.grant.root, &live.label, live.grant.role.as_deref(), &live.grant.destination, origins).is_ok();
                asked.borrow_mut().insert(origins.clone(), ok);
                ok
            };
            let (folders, mut truncated) = super::super::search::readable_folders(&live.grant.root, me, scope, &keep)?;
            let mut cache = crate::access::JudgeCache::load(&live.grant.root)?;
            let index = crate::index::load(&live.grant.root)?;
            let (mut sections, mut total_entries, mut skipped, mut hidden) = (Vec::new(), 0usize, 0usize, 0usize);
            let mut listed_tags = Origin::new();
            for (owner, folder) in folders {
                if total_entries >= MAX_ENTRIES {
                    truncated = true;
                    break;
                }
                let Ok((top, d)) = cache.judge_walk(Some(me), &folder, &live.dir) else {
                    skipped += 1;
                    continue;
                };
                if !d.allowed || !top.path.is_dir() {
                    skipped += 1;
                    continue;
                }
                let top_compartment = top.location.compartment().cloned();
                let expected_agreement = d.agreement.clone();
                let same_scope =
                    |v: &crate::locate::Resolved| v.location.root() == Some(live.grant.root.as_path()) && v.location.compartment() == top_compartment.as_ref();
                let mut agreed = Origin::new();
                if let (Some(agreement), Some(comp)) = (&d.agreement, top.location.compartment()) {
                    agreed.insert(Source { owner: comp.clone(), agreement: agreement.clone() });
                }
                let mut entries = Vec::new();
                let mut stack = vec![(top.path.clone(), 0usize)];
                while let Some((dir, level)) = stack.pop() {
                    let Ok(rd) = std::fs::read_dir(&dir) else { continue };
                    let mut items: Vec<_> = rd.flatten().collect();
                    items.sort_by_key(|e| std::cmp::Reverse(e.file_name()));
                    for e in items {
                        let name = e.file_name().to_string_lossy().into_owned();
                        if name.starts_with('.') {
                            continue;
                        }
                        let p = e.path();
                        let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
                        if meta.is_symlink() {
                            continue;
                        }
                        let rpath = super::super::search::relative_from(&live.dir, &p);
                        if meta.is_dir() {
                            let Ok((v, dd)) = cache.judge_walk(Some(me), &p, &live.dir) else {
                                skipped += 1;
                                continue;
                            };
                            if !same_scope(&v) || !dd.allowed || dd.agreement != expected_agreement {
                                skipped += 1;
                                continue;
                            }
                            entries.push(format!("{rpath}/"));
                            total_entries += 1;
                            if level + 1 < depth {
                                stack.push((p, level + 1));
                            }
                        } else if meta.is_file() {
                            let Ok((v, fd)) = cache.judge(Some(me), cpt_adapter::Access::Read, &p, &live.dir) else {
                                hidden += 1;
                                continue;
                            };
                            if !same_scope(&v) || !fd.allowed || fd.agreement != expected_agreement {
                                hidden += 1;
                                continue;
                            }
                            let mut file_tags = agreed.clone();
                            file_tags.extend(crate::origin::of_path_in(&index, &p)?);
                            file_tags.retain(|s| &s.owner != me);
                            if !keep(&file_tags) {
                                // Anti-oracle: omit without naming or counting.
                                continue;
                            }
                            listed_tags.extend(file_tags);
                            entries.push(format!("{rpath}  ({} bytes)", meta.len()));
                            total_entries += 1;
                        }
                        if total_entries >= MAX_ENTRIES {
                            truncated = true;
                            break;
                        }
                    }
                    if total_entries >= MAX_ENTRIES {
                        break;
                    }
                }
                entries.sort();
                let header = format!("[{owner}] {}:", super::super::search::relative_from(&live.dir, &top.path));
                if entries.is_empty() {
                    sections.push(format!("{header}\n(empty)"));
                } else {
                    sections.push(format!("{header}\n{}", entries.join("\n")));
                }
            }
            drop(index);
            self.require_egress(live, "list", &listed_tags)?;
            self.audit(live, "list", "read", true, None, json!({ "derived_from": listed_tags }))?;
            let mut text = if sections.is_empty() { "(no readable folders)".to_owned() } else { sections.join("\n\n") };
            if truncated {
                text.push_str(&format!("\n(stopped at {MAX_ENTRIES} entries: narrow scope or list a folder further down)"));
            }
            if skipped > 0 {
                text.push_str(&format!("\n({skipped} folder(s) you may not read are left out)"));
            }
            if hidden > 0 {
                text.push_str(&format!("\n({hidden} file(s) you may not read are left out)"));
            }
            return Ok(text);
        }
        let path = path_arg.as_deref().unwrap_or(".");
        let mut cache = crate::access::JudgeCache::load(&live.grant.root)?;
        let (top, d) = cache.judge(Some(me), cpt_adapter::Access::Read, Path::new(path), &live.dir)?;
        if !d.allowed {
            self.audit(live, "list", "read", false, Some(&d.reason), json!({ "path": top.path }))?;
            return Err(d.reason);
        }
        let mut top_origins = d.origin;
        if let (Some(agreement), Some(owner)) = (d.agreement, top.location.compartment()) {
            top_origins.insert(Source { owner: owner.clone(), agreement });
        }
        self.require_egress(live, "list", &top_origins)?;
        if !top.path.is_dir() {
            return Err(format!("{} is not a folder: read it with read", top.path.display()));
        }
        let mut out: Vec<String> = Vec::new();
        let (mut skipped, mut hidden, mut truncated) = (0usize, 0usize, false);
        let mut stack = vec![(top.path.clone(), 0usize)];
        while let Some((dir, level)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|e| std::cmp::Reverse(e.file_name()));
            for e in entries {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                let p = e.path();
                let rel = p.strip_prefix(&top.path).unwrap_or(&p).display().to_string();
                let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
                let entry_allowed = |cache: &mut crate::access::JudgeCache, target: &Path| -> bool {
                    let Ok((resolved, d)) = cache.judge(Some(me), cpt_adapter::Access::Read, target, &live.dir) else {
                        return false;
                    };
                    if !d.allowed {
                        return false;
                    }
                    let mut origins = d.origin;
                    if let (Some(agreement), Some(owner)) = (d.agreement, resolved.location.compartment()) {
                        origins.insert(Source { owner: owner.clone(), agreement });
                    }
                    external::check_destination(&live.grant.root, &live.label, live.grant.role.as_deref(), &live.grant.destination, &origins).is_ok()
                };
                if meta.is_dir() {
                    if !entry_allowed(&mut cache, &p) {
                        skipped += 1;
                        continue;
                    }
                    out.push(format!("{rel}/"));
                    if level + 1 < depth {
                        stack.push((p, level + 1));
                    }
                } else if meta.is_file() {
                    if entry_allowed(&mut cache, &p) {
                        out.push(format!("{rel}  ({} bytes)", meta.len()));
                    } else {
                        hidden += 1;
                    }
                }
                if out.len() >= MAX_ENTRIES {
                    break;
                }
            }
            if out.len() >= MAX_ENTRIES {
                truncated = true;
                break;
            }
        }
        self.audit(live, "list", "read", true, None, json!({ "path": top.path, "derived_from": top_origins }))?;
        out.sort();
        let mut text = format!("{}:\n{}", top.path.display(), out.join("\n"));
        if out.is_empty() {
            text.push_str("(empty)");
        }
        if truncated {
            text.push_str(&format!("\n(stopped at {MAX_ENTRIES} entries: list a folder further down)"));
        }
        if skipped > 0 {
            text.push_str(&format!("\n({skipped} folder(s) you may not read are left out)"));
        }
        if hidden > 0 {
            text.push_str(&format!("\n({hidden} file(s) you may not read are left out)"));
        }
        Ok(text)
    }

    pub(super) fn search(&self, live: &Live, args: &Value) -> Result<String, CptError> {
        let parsed = super::super::search::arguments(args).map_err(CptError::usage)?;
        let me = &live.grant.compartment;
        if let Some(path) = &parsed.path {
            // One named folder: refuse the whole search when its origins may
            // not go to this destination, before anything is read.
            let (target, d) = crate::access::judge(Some(me), cpt_adapter::Access::Read, Path::new(path), &live.dir)?;
            if d.allowed {
                let mut top_origins = d.origin;
                if let (Some(agreement), Some(owner)) = (d.agreement, target.location.compartment()) {
                    top_origins.insert(Source { owner: owner.clone(), agreement });
                }
                top_origins.retain(|s| &s.owner != me);
                self.require_egress(live, "search", &top_origins)?;
            } else {
                self.require_egress(live, "search", &Origin::new())?;
            }
        } else {
            // Every readable folder: the destination must be allowed at all,
            // then each hit is kept only when its file's origins may go there.
            self.require_egress(live, "search", &Origin::new())?;
        }
        // Each answer reads every label of the tree, so it is asked once per set
        // of origins; `require_egress` below checks what is returned afresh.
        let asked = std::cell::RefCell::new(std::collections::BTreeMap::<Origin, bool>::new());
        let keep = |origins: &Origin| {
            if let Some(ok) = asked.borrow().get(origins) {
                return *ok;
            }
            let ok = external::check_destination(&live.grant.root, &live.label, live.grant.role.as_deref(), &live.grant.destination, origins).is_ok();
            asked.borrow_mut().insert(origins.clone(), ok);
            ok
        };
        let (text, origins) = super::super::search::search(&live.grant.root, &live.dir, me, None, Some(&live.grant.id), &parsed, &keep)?;
        self.require_egress(live, "search", &origins)?;
        Ok(text)
    }

    pub(super) fn inspect(&self, live: &Live, path: &str) -> Result<String, String> {
        const MAX_BYTES: u64 = 64 << 20;
        let me = &live.grant.compartment;
        let (target, d) = crate::access::judge(Some(me), cpt_adapter::Access::Read, Path::new(path), &live.dir)?;
        let own = d.allowed && d.agreement.is_none();
        if !d.allowed {
            let _ = self.audit(live, "inspect", "read", false, Some(&d.reason), json!({ "path": target.path }));
            return Err(d.reason);
        }
        if !own {
            let msg = "inspect looks only at your compartment's own files: read this one with read".to_owned();
            let _ = self.audit(live, "inspect", "read", false, Some(&msg), json!({ "path": target.path }));
            return Err(msg);
        }
        self.require_egress(live, "inspect", &d.origin)?;
        let meta = std::fs::symlink_metadata(&target.path).map_err(|e| format!("{}: {e}", target.path.display()))?;
        if !meta.is_file() {
            return Err(format!("{} is not a file", target.path.display()));
        }
        let bytes = crate::access::read_judged(&target.path, MAX_BYTES).map_err(|e| match cpt_client::files::too_large(&e) {
            Some(_) => format!("{} is over {} MiB", target.path.display(), MAX_BYTES >> 20),
            None => format!("cannot read {e}"),
        })?;
        self.audit(live, "inspect", "read", true, None, json!({ "path": target.path, "derived_from": d.origin }))?;
        Ok(pretty(&inspect_bytes(&bytes)))
    }
}
