use super::*;

impl ExternalServer {
    pub(super) fn work_write(&self, live: &Live, args: &Value) -> Result<String, CptError> {
        const MAX_WORK_DEPTH: usize = 16;
        self.require_action(live, "work_write", "write")?;
        self.require_egress(live, "work_write", &Origin::new())?;
        let raw_path = args["path"].as_str().ok_or_else(|| CptError::usage("missing 'path'"))?;
        if !crate::name::line_ok(raw_path, 4096) {
            return Err(CptError::usage("path must be a non-empty single line without control characters"));
        }
        let content_opt = match args.get("content") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_str().ok_or_else(|| CptError::usage("content must be a string"))?),
        };
        let old_text_opt = match args.get("old_text") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_str().ok_or_else(|| CptError::usage("old_text must be a string"))?),
        };
        let new_text_opt = match args.get("new_text") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_str().ok_or_else(|| CptError::usage("new_text must be a string"))?),
        };
        let append = match args.get("append") {
            None | Some(Value::Null) => false,
            Some(v) => v.as_bool().ok_or_else(|| CptError::usage("append must be a boolean"))?,
        };
        let overwrite_explicit = match args.get("overwrite") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_bool().ok_or_else(|| CptError::usage("overwrite must be a boolean"))?),
        };
        let expected_sha256 = match args.get("expected_sha256") {
            None | Some(Value::Null) => None,
            Some(v) => {
                let h =
                    v.as_str().filter(|s| cpt_client::is_sha256(s)).ok_or_else(|| CptError::usage("expected_sha256 must be 64 lowercase hex characters"))?;
                Some(h)
            }
        };

        enum WriteMode<'a> {
            Replace { content: &'a str, overwrite: bool },
            Edit { old_text: &'a str, new_text: &'a str },
            Append { content: &'a str },
        }

        let has_edit = old_text_opt.is_some() || new_text_opt.is_some();
        let mode = if has_edit {
            if content_opt.is_some() || append {
                return Err(CptError::usage("use either old_text/new_text, append+content, or content alone"));
            }
            if overwrite_explicit == Some(false) {
                return Err(CptError::usage("old_text/new_text edits modify an existing file and cannot use overwrite: false"));
            }
            let (Some(old_text), Some(new_text)) = (old_text_opt, new_text_opt) else {
                return Err(CptError::usage("old_text and new_text must both be provided for partial edit"));
            };
            if old_text.is_empty() || old_text.len() > MAX_PERCEIVE_OUTPUT_BYTES || new_text.len() > MAX_PERCEIVE_OUTPUT_BYTES {
                return Err(CptError::usage(format!(
                    "old_text must be non-empty and old_text/new_text must each be at most {} KiB",
                    MAX_PERCEIVE_OUTPUT_BYTES >> 10
                )));
            }
            WriteMode::Edit { old_text, new_text }
        } else if append {
            let content = content_opt.ok_or_else(|| CptError::usage("append requires 'content'"))?;
            if content.len() > MAX_PERCEIVE_OUTPUT_BYTES {
                return Err(CptError::usage(format!("content exceeds {} KiB", MAX_PERCEIVE_OUTPUT_BYTES >> 10)));
            }
            if overwrite_explicit == Some(false) {
                return Err(CptError::usage("append cannot be combined with overwrite: false"));
            }
            WriteMode::Append { content }
        } else {
            let content = content_opt.ok_or_else(|| CptError::usage("missing 'content'"))?;
            if content.len() > MAX_PERCEIVE_OUTPUT_BYTES {
                return Err(CptError::usage(format!("content exceeds {} KiB", MAX_PERCEIVE_OUTPUT_BYTES >> 10)));
            }
            let overwrite = overwrite_explicit.unwrap_or(false);
            if expected_sha256.is_some() && !overwrite {
                return Err(CptError::usage("expected_sha256 requires overwrite: true"));
            }
            WriteMode::Replace { content, overwrite }
        };

        let me = &live.grant.compartment;
        let (target, d) = crate::access::judge(Some(me), cpt_adapter::Access::Write, Path::new(raw_path), &live.dir)?;
        if !d.allowed || target.location.root() != Some(live.grant.root.as_path()) || target.location.compartment() != Some(me) {
            let reason = if d.allowed { format!("work_write writes only inside compartment '{me}'") } else { d.reason };
            let _ = self.audit(live, "work_write", "write", false, Some(&reason), json!({ "path": target.path }));
            return Err(CptError::refused(reason));
        }
        let work_dir = live.dir.join(crate::life::WORK);
        let rel_work = target.path.strip_prefix(&work_dir).ok().filter(|p| !p.as_os_str().is_empty()).ok_or_else(|| {
            let msg = "work_write writes only inside this compartment's work/ folder";
            let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
            CptError::refused(msg)
        })?;
        let mut depth = 0usize;
        for comp in rel_work.components() {
            depth += 1;
            if depth > MAX_WORK_DEPTH {
                let msg = format!("work_write path depth exceeds {MAX_WORK_DEPTH}");
                let _ = self.audit(live, "work_write", "write", false, Some(&msg), json!({ "path": target.path }));
                return Err(CptError::refused(msg));
            }
            match comp {
                std::path::Component::Normal(part) if !part.to_string_lossy().starts_with('.') => {}
                _ => {
                    let msg = "work_write refuses hidden files, dotfiles, and parent traversal inside work/";
                    let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
                    return Err(CptError::refused(msg));
                }
            }
        }
        if !self.role_allows_write(live, &target.path)? {
            let msg = "role does not allow writing this path";
            let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
            return Err(CptError::refused(msg));
        }
        let lock_dir = live.grant.root.join(crate::audit::AUDIT_DIR).join("work-writes");
        crate::platform::create_private_dir(&lock_dir).map_err(|e| CptError::from(cpt_client::files::failed("create", &lock_dir)(e)))?;
        let lock_key = crate::audit::sha256_hex(json!([me.as_str(), rel_work.to_string_lossy().replace('\\', "/")]).to_string().as_bytes());
        let _lock = crate::platform::lock_file(&lock_dir.join(lock_key))?;
        let mut origins = crate::origin::of_session(&live.grant.root, &format!("grant:{}", live.grant.id))?;
        let read_existing_utf8 = |path: &Path| -> Result<(String, String), CptError> {
            let file = crate::platform::open_in_place(path).map_err(|e| CptError::refused(format!("cannot read existing file: {e}")))?;
            if !file.metadata().is_ok_and(|m| m.is_file()) {
                return Err(CptError::refused("work_write refuses to write over a symlink or directory"));
            }
            let bytes = cpt_client::files::read_at_most(file, MAX_PERCEIVE_OUTPUT_BYTES as u64)
                .map_err(|e| CptError::refused(format!("cannot read existing file within {} KiB: {e}", MAX_PERCEIVE_OUTPUT_BYTES >> 10)))?;
            let text = String::from_utf8(bytes).map_err(|_| CptError::refused("existing file is not valid UTF-8"))?;
            let hash = crate::audit::sha256_hex(text.as_bytes());
            Ok((text, hash))
        };

        let (final_bytes, do_overwrite, mode_name) = match std::fs::symlink_metadata(&target.path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    let msg = "work_write refuses to write over a symlink or directory";
                    let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
                    return Err(CptError::refused(msg));
                }
                let existing_origins = crate::origin::of_path(&live.grant.root, &target.path)?;
                self.require_egress(live, "work_write", &existing_origins)?;
                origins.extend(existing_origins);
                match mode {
                    WriteMode::Replace { content, overwrite } => {
                        if !overwrite {
                            let msg = "file already exists; pass overwrite: true to replace it";
                            let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
                            return Err(CptError::refused(msg));
                        }
                        if let Some(expected) = expected_sha256 {
                            let mut file =
                                crate::platform::open_in_place(&target.path).map_err(|e| CptError::refused(format!("cannot verify existing file: {e}")))?;
                            if !file.metadata().is_ok_and(|m| m.is_file()) {
                                let msg = "work_write refuses to write over a symlink or directory";
                                let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
                                return Err(CptError::refused(msg));
                            }
                            let mut hasher = cpt_client::Sha256::new();
                            std::io::copy(&mut file, &mut hasher).map_err(|e| CptError::refused(format!("cannot verify existing file: {e}")))?;
                            if hasher.finish_hex() != expected {
                                let msg = "existing file sha256 does not match expected_sha256";
                                let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
                                return Err(CptError::refused(msg));
                            }
                        }
                        (content.to_owned(), true, "write")
                    }
                    WriteMode::Edit { old_text, new_text } => {
                        let (existing, hash) = read_existing_utf8(&target.path)?;
                        if let Some(expected) = expected_sha256 {
                            if hash != expected {
                                let msg = "existing file sha256 does not match expected_sha256";
                                let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
                                return Err(CptError::refused(msg));
                            }
                        }
                        let mut matches = existing.match_indices(old_text);
                        let Some((start, _)) = matches.next() else {
                            let msg = "old_text was not found in file";
                            let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
                            return Err(CptError::refused(msg));
                        };
                        if matches.next().is_some() {
                            let msg = "old_text matches multiple locations; provide more context for a unique match";
                            let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
                            return Err(CptError::refused(msg));
                        }
                        let new_len = existing.len() - old_text.len() + new_text.len();
                        if new_len > MAX_PERCEIVE_OUTPUT_BYTES {
                            let msg = format!("resulting file exceeds {} KiB", MAX_PERCEIVE_OUTPUT_BYTES >> 10);
                            let _ = self.audit(live, "work_write", "write", false, Some(&msg), json!({ "path": target.path }));
                            return Err(CptError::refused(msg));
                        }
                        let mut updated = String::with_capacity(new_len);
                        updated.push_str(&existing[..start]);
                        updated.push_str(new_text);
                        updated.push_str(&existing[start + old_text.len()..]);
                        (updated, true, "edit")
                    }
                    WriteMode::Append { content } => {
                        let (existing, hash) = read_existing_utf8(&target.path)?;
                        if let Some(expected) = expected_sha256 {
                            if hash != expected {
                                let msg = "existing file sha256 does not match expected_sha256";
                                let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
                                return Err(CptError::refused(msg));
                            }
                        }
                        let new_len = existing.len() + content.len();
                        if new_len > MAX_PERCEIVE_OUTPUT_BYTES {
                            let msg = format!("resulting file exceeds {} KiB", MAX_PERCEIVE_OUTPUT_BYTES >> 10);
                            let _ = self.audit(live, "work_write", "write", false, Some(&msg), json!({ "path": target.path }));
                            return Err(CptError::refused(msg));
                        }
                        let mut updated = String::with_capacity(new_len);
                        updated.push_str(&existing);
                        updated.push_str(content);
                        (updated, true, "append")
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if expected_sha256.is_some() {
                    return Err(CptError::refused("expected_sha256 requires an existing file"));
                }
                match mode {
                    WriteMode::Replace { content, overwrite } => (content.to_owned(), overwrite, "write"),
                    WriteMode::Append { content } => (content.to_owned(), false, "append"),
                    WriteMode::Edit { .. } => {
                        let msg = "cannot apply old_text/new_text edit: file does not exist";
                        let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
                        return Err(CptError::refused(msg));
                    }
                }
            }
            Err(e) => return Err(CptError::from(cpt_client::files::failed("inspect", &target.path)(e))),
        };
        origins.retain(|s| &s.owner != me);
        let sha256 = crate::audit::sha256_hex(final_bytes.as_bytes());
        self.audit(
            live,
            "work_write",
            "write",
            true,
            None,
            json!({
                "path": target.path,
                "content_sha256": sha256,
                "bytes": final_bytes.len(),
                "overwrite": do_overwrite,
                "mode": mode_name,
                "derived_from": origins,
            }),
        )?;
        crate::platform::write_work_file(&live.grant.root, &work_dir, &target.path, final_bytes.as_bytes(), do_overwrite)
            .map_err(cpt_client::files::failed("write", &target.path))?;
        let rel = target.path.strip_prefix(&live.dir).unwrap_or(&target.path).to_string_lossy().replace('\\', "/");
        Ok(pretty(&json!({
            "path": rel,
            "bytes": final_bytes.len(),
            "sha256": sha256,
            "mode": mode_name,
            "derived_from": origins,
        })))
    }
}
