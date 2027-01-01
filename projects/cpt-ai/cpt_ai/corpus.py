"""Hybrid ASCII + Japanese bigram search index for cpt documentation and schemas."""

from __future__ import annotations

import hashlib
import json
import math
import re
import sqlite3
import tempfile
from collections import Counter
from contextlib import closing, contextmanager
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path
from typing import Iterable

from cpt_ai import cli

ASCII_RE = re.compile(r"[a-zA-Z0-9_./:-]{2,}")
ASCII_SUB_RE = re.compile(r"[a-z0-9]{2,}")
JP_RUN_RE = re.compile(r"[\u3040-\u30ff\u4e00-\u9fffー]+")
HEADING_RE = re.compile(r"^(#{1,4})\s+(.+?)\s*$")
ANCHOR_RE = re.compile(r'<a\s+id="[^"]*">\s*</a>', re.IGNORECASE)

# Plans, decisions, records of changes and the rules for changing CPT itself: true of their day
# or of the repository, not of what CPT does now.
DEVELOPMENT = ("docs/development", "docs/changes/", "docs/formal/", "docs/reviews/", "docs/self-improvement")
KINDS = ("usage", "development")

MAX_CHUNK_CHARS = 1800
TARGET_CHUNK_CHARS = 1200


@dataclass(frozen=True)
class CorpusChunk:
    """A single searchable documentation or schema chunk."""

    source: str
    heading: str
    content: str


def tokenize(text: str) -> list[str]:
    """Tokenize mixed Japanese/English/CLI text into ASCII tokens and JP bigrams."""
    tokens: list[str] = []
    lower = text.lower()

    for match in ASCII_RE.finditer(lower):
        tok = match.group(0).strip(".:/-_")
        if len(tok) >= 2:
            tokens.append(tok)
            if any(ch in tok for ch in ".:/-_"):
                for sub in ASCII_SUB_RE.findall(tok):
                    if sub != tok:
                        tokens.append(sub)

    for run_match in JP_RUN_RE.finditer(text):
        run = run_match.group(0)
        if len(run) == 1:
            tokens.append(run)
        else:
            for i in range(len(run) - 1):
                tokens.append(run[i : i + 2])

    return tokens


def _split_long_block(source: str, heading: str, body: str) -> list[CorpusChunk]:
    """Split an oversized section on paragraph/line boundaries."""
    body = body.strip()
    if not body:
        return []
    if len(body) <= MAX_CHUNK_CHARS:
        return [CorpusChunk(source=source, heading=heading, content=body)]

    paragraphs = re.split(r"\n{2,}", body)
    chunks: list[CorpusChunk] = []
    buf: list[str] = []
    buf_len = 0

    def flush() -> None:
        nonlocal buf, buf_len
        if buf:
            text = "\n\n".join(buf).strip()
            if text:
                part_idx = len(chunks) + 1
                part_heading = f"{heading} (part {part_idx})" if part_idx > 1 else heading
                chunks.append(CorpusChunk(source=source, heading=part_heading, content=text))
            buf = []
            buf_len = 0

    for para in paragraphs:
        para = para.strip()
        if not para:
            continue
        if len(para) > MAX_CHUNK_CHARS:
            flush()
            lines = para.splitlines()
            line_buf: list[str] = []
            line_len = 0
            for line in lines:
                if line_len + len(line) + 1 > TARGET_CHUNK_CHARS and line_buf:
                    part_idx = len(chunks) + 1
                    part_heading = f"{heading} (part {part_idx})" if part_idx > 1 else heading
                    chunks.append(
                        CorpusChunk(
                            source=source,
                            heading=part_heading,
                            content="\n".join(line_buf).strip(),
                        )
                    )
                    line_buf = []
                    line_len = 0
                line_buf.append(line)
                line_len += len(line) + 1
            if line_buf:
                part_idx = len(chunks) + 1
                part_heading = f"{heading} (part {part_idx})" if part_idx > 1 else heading
                chunks.append(
                    CorpusChunk(
                        source=source,
                        heading=part_heading,
                        content="\n".join(line_buf).strip(),
                    )
                )
            continue

        if buf_len + len(para) + 2 > TARGET_CHUNK_CHARS and buf:
            flush()
        buf.append(para)
        buf_len += len(para) + 2

    flush()
    return chunks


def chunk_markdown(source: str, text: str) -> list[CorpusChunk]:
    """Split a Markdown document by headings into ~800-1800 char chunks."""
    chunks: list[CorpusChunk] = []
    stack: list[tuple[int, str]] = []
    current_lines: list[str] = []
    in_code_fence = False

    def current_heading() -> str:
        if not stack:
            return Path(source).name
        return " > ".join(title for _, title in stack)

    def flush() -> None:
        nonlocal current_lines
        body = "\n".join(current_lines).strip()
        current_lines = []
        if body:
            chunks.extend(_split_long_block(source, current_heading(), body))

    for raw_line in text.splitlines():
        stripped = raw_line.strip()
        if stripped.startswith("```"):
            in_code_fence = not in_code_fence
            current_lines.append(raw_line)
            continue

        if not in_code_fence:
            if ANCHOR_RE.fullmatch(stripped):
                continue
            m = HEADING_RE.match(raw_line)
            if m:
                level = len(m.group(1))
                title = m.group(2).strip()
                if level >= 2:
                    flush()
                    while stack and stack[-1][0] >= level:
                        stack.pop()
                    stack.append((level, title))
                else:
                    # Level 1 title updates root breadcrumb without flushing empty intro
                    if current_lines:
                        flush()
                    stack = [(1, title)]
                continue

        current_lines.append(raw_line)

    flush()
    return chunks


def _summarize_schema(source: str, raw_json: str) -> CorpusChunk | None:
    """Create a concise searchable summary chunk for a JSON schema."""
    try:
        data = json.loads(raw_json)
    except json.JSONDecodeError:
        return None
    if not isinstance(data, dict):
        return None

    schema_id = data.get("$id", Path(source).name)
    title = data.get("title", "")
    desc = data.get("description", "")
    required = data.get("required", [])
    props = data.get("properties", {})

    lines = [f"Schema ID: {schema_id}"]
    if title:
        lines.append(f"Title: {title}")
    if desc:
        lines.append(f"Description: {desc}")
    if isinstance(required, list) and required:
        lines.append("Required fields: " + ", ".join(str(x) for x in required))
    if isinstance(props, dict) and props:
        prop_summaries: list[str] = []
        for key, val in list(props.items())[:25]:
            if isinstance(val, dict):
                ptype = val.get("type", val.get("const", "any"))
                pdesc = val.get("description", "")
                if pdesc:
                    prop_summaries.append(f"- {key} ({ptype}): {pdesc}")
                else:
                    prop_summaries.append(f"- {key} ({ptype})")
            else:
                prop_summaries.append(f"- {key}")
        lines.append("Properties:\n" + "\n".join(prop_summaries))

    return CorpusChunk(
        source=source,
        heading=f"Schema: {schema_id}",
        content="\n".join(lines)[:MAX_CHUNK_CHARS],
    )


def chunk_cpt_help(help_text: str) -> list[CorpusChunk]:
    """Chunk `cpt --help` output by top-level sections."""
    chunks: list[CorpusChunk] = []
    section = "Overview"
    buf: list[str] = []

    def flush() -> None:
        nonlocal buf
        body = "\n".join(buf).strip()
        buf = []
        if body:
            chunks.extend(_split_long_block("cpt --help", f"cpt --help > {section}", body))

    for line in help_text.splitlines():
        if line and not line[0].isspace() and line.rstrip().endswith(":"):
            flush()
            section = line.rstrip().rstrip(":")
            continue
        buf.append(line)

    flush()
    return chunks


def _iter_source_files(repo_dir: Path) -> tuple[list[Path], list[Path]]:
    """Return (markdown_files, schema_files) under `repo_dir`."""
    md_files: list[Path] = []
    readme = repo_dir / "README.md"
    if readme.is_file():
        md_files.append(readme)

    docs_dir = repo_dir / "docs"
    if docs_dir.is_dir():
        md_files.extend(sorted(docs_dir.rglob("*.md")))

    kits_dir = repo_dir / "kits"
    if kits_dir.is_dir():
        md_files.extend(sorted(kits_dir.glob("*/README.md")))

    schema_files: list[Path] = []
    schemas_dir = repo_dir / "schemas"
    if schemas_dir.is_dir():
        schema_files.extend(sorted(schemas_dir.glob("*.json")))

    return md_files, schema_files


def _manifest(repo: Path, binary: str | None) -> tuple[str, str]:
    digest = hashlib.sha256(b"cpt-ai-index/2")
    for group in _iter_source_files(repo):
        for path in group:
            digest.update(path.relative_to(repo).as_posix().encode() + b"\0")
            digest.update(hashlib.sha256(path.read_bytes()).digest())
    identity = ""
    if binary:
        path = Path(binary).resolve()
        stat = path.stat()
        identity = json.dumps([str(path), stat.st_size, stat.st_mtime_ns, stat.st_ino])
    return digest.hexdigest(), identity


def is_index_stale(db_path: Path, repo_dir: Path, cpt_bin: str | None = None) -> bool:
    if not db_path.is_file():
        return True
    try:
        with closing(sqlite3.connect(db_path.resolve().as_uri() + "?mode=ro", uri=True)) as conn:
            meta = dict(conn.execute("SELECT key, value FROM meta"))
    except sqlite3.Error:
        return True
    manifest, binary = _manifest(repo_dir, cpt_bin)
    return (meta.get("repo_dir") != str(repo_dir.resolve())
            or meta.get("manifest") != manifest
            or (cpt_bin is not None and meta.get("binary") != binary))


@contextmanager
def _index_lock(path: Path):
    # Use a stable sibling for the lock. The index itself is replaced atomically.
    path.parent.mkdir(parents=True, exist_ok=True)
    with closing(sqlite3.connect(path.with_name(path.name + ".lock"), timeout=60)) as lock:
        lock.execute("BEGIN IMMEDIATE")
        yield


@contextmanager
def current_index(repo: Path, binary: str | None, path: Path):
    # Explicit index paths can be shared by two checkouts. Hold through the read.
    with _index_lock(path):
        if is_index_stale(path, repo, binary):
            _rebuild(repo, binary, path)
        yield path


def kind_of(source: str) -> str:
    """Whether a document says how CPT works now (`usage`) or how it is made (`development`)."""
    return "development" if source.startswith(DEVELOPMENT) else "usage"


def search_current(repo: Path, binary: str | None, path: Path, query: str, top_k: int, kind: str = "usage"):
    with current_index(repo, binary, path):
        return search_index(path, query, top_k=top_k, kind=kind)


def collect_corpus_chunks(repo_dir: Path, cpt_bin: str | None = None) -> list[CorpusChunk]:
    """Collect chunks from README, docs, kits, schemas, and live `cpt --help`."""
    chunks: list[CorpusChunk] = []
    md_files, schema_files = _iter_source_files(repo_dir)

    for path in md_files:
        rel = path.relative_to(repo_dir).as_posix()
        text = path.read_text(encoding="utf-8", errors="replace")
        chunks.extend(chunk_markdown(rel, text))

    for path in schema_files:
        rel = path.relative_to(repo_dir).as_posix()
        chunk = _summarize_schema(rel, path.read_text(encoding="utf-8", errors="replace"))
        if chunk is not None:
            chunks.append(chunk)

    if cpt_bin:
        try:
            proc = cli.run(
                [cpt_bin, "--help"],
                capture_output=True,
                text=True,
                timeout=10,
                check=False,
            )
            help_out = (proc.stdout or "") + ("\n" + proc.stderr if proc.stderr else "")
            if help_out.strip():
                chunks.extend(chunk_cpt_help(help_out))
        except (OSError, cli.SubprocessError):
            pass

    return chunks


def build_index(
    repo_dir: Path,
    cpt_bin: str | None,
    db_path: Path,
) -> dict[str, int]:
    """Build or rebuild the SQLite hybrid search index."""
    with _index_lock(db_path):
        return _rebuild(repo_dir, cpt_bin, db_path)


def _rebuild(repo: Path, binary: str | None, path: Path) -> dict[str, int]:
    with tempfile.TemporaryDirectory(dir=path.parent) as folder:
        tmp = Path(folder) / "index.sqlite"
        manifest = _manifest(repo, binary)
        stats = _write_index(repo, binary, tmp, manifest)
        if _manifest(repo, binary) != manifest:
            raise RuntimeError("Sources changed while indexing. Retry the search.")
        tmp.replace(path)
        return stats


def _write_index(repo_dir: Path, cpt_bin: str | None, tmp_path: Path,
                 manifest: tuple[str, str]) -> dict[str, int]:
    chunks = collect_corpus_chunks(repo_dir, cpt_bin)
    conn = sqlite3.connect(str(tmp_path))
    try:
        conn.executescript(
            """
            CREATE TABLE chunks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source TEXT NOT NULL,
                heading TEXT NOT NULL,
                content TEXT NOT NULL,
                token_count INTEGER NOT NULL
            );
            CREATE TABLE postings (
                term TEXT NOT NULL,
                chunk_id INTEGER NOT NULL,
                tf INTEGER NOT NULL,
                PRIMARY KEY (term, chunk_id)
            );
            CREATE INDEX idx_postings_term ON postings(term);
            CREATE TABLE meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            """
        )

        total_tokens = 0
        posting_rows: list[tuple[str, int, int]] = []

        for idx, chunk in enumerate(chunks, start=1):
            combined = f"{chunk.source}\n{chunk.heading}\n{chunk.content}"
            toks = tokenize(combined)
            counts = Counter(toks)
            tok_len = len(toks)
            total_tokens += tok_len
            conn.execute(
                "INSERT INTO chunks (id, source, heading, content, token_count) VALUES (?, ?, ?, ?, ?)",
                (idx, chunk.source, chunk.heading, chunk.content, tok_len),
            )
            for term, tf in counts.items():
                posting_rows.append((term, idx, tf))

        conn.executemany(
            "INSERT INTO postings (term, chunk_id, tf) VALUES (?, ?, ?)",
            posting_rows,
        )

        avg_dl = (total_tokens / len(chunks)) if chunks else 1.0
        meta_rows = [
            ("total_chunks", str(len(chunks))),
            ("total_terms", str(len({t for t, _, _ in posting_rows}))),
            ("avg_dl", f"{avg_dl:.4f}"),
            ("built_at", datetime.now(timezone.utc).isoformat()),
            ("manifest", manifest[0]),
            ("binary", manifest[1]),
            ("repo_dir", str(repo_dir.resolve())),
        ]
        conn.executemany("INSERT INTO meta (key, value) VALUES (?, ?)", meta_rows)
        conn.commit()
    finally:
        conn.close()

    return {
        "chunks": len(chunks),
        "postings": len(posting_rows),
    }


def search_index(
    db_path: Path,
    query: str,
    top_k: int = 5,
    kind: str = "usage",
) -> list[dict[str, object]]:
    """Search the documents of one `kind` using hybrid BM25 + heading/source boost."""
    if kind not in KINDS:
        raise ValueError(f"kind is one of {', '.join(KINDS)}, not {kind!r}")
    if not db_path.is_file():
        raise FileNotFoundError(f"Index not found: {db_path}")

    q_tokens = tokenize(query)
    if not q_tokens:
        return []

    unique_terms = list(dict.fromkeys(q_tokens))
    ascii_q = [t.lower() for t in ASCII_RE.findall(query) if len(t) >= 2]
    jp_q = [m.group(0) for m in JP_RUN_RE.finditer(query) if len(m.group(0)) >= 2]

    conn = sqlite3.connect(f"{db_path.resolve().as_uri()}?mode=ro", uri=True, timeout=5.0)
    try:
        meta = dict(conn.execute("SELECT key, value FROM meta").fetchall())
        total_docs = max(1, int(meta.get("total_chunks", "1")))
        avg_dl = max(1.0, float(meta.get("avg_dl", "100.0")))

        placeholders = ",".join("?" for _ in unique_terms)
        rows = conn.execute(
            f"SELECT term, chunk_id, tf FROM postings WHERE term IN ({placeholders})",
            unique_terms,
        ).fetchall()
        if not rows:
            return []

        df_rows = conn.execute(
            f"SELECT term, COUNT(*) FROM postings WHERE term IN ({placeholders}) GROUP BY term",
            unique_terms,
        ).fetchall()
        df_map = {term: cnt for term, cnt in df_rows}

        candidate_ids = list({cid for _, cid, _ in rows})
        id_placeholders = ",".join("?" for _ in candidate_ids)
        chunk_rows = conn.execute(
            f"SELECT id, source, heading, content, token_count FROM chunks WHERE id IN ({id_placeholders})",
            candidate_ids,
        ).fetchall()
        chunk_map = {
            cid: {
                "id": cid,
                "source": source,
                "heading": heading,
                "content": content,
                "token_count": tc,
            }
            for cid, source, heading, content, tc in chunk_rows
        }

        k1 = 1.5
        b = 0.75
        scores: dict[int, float] = {}
        for term, cid, tf in rows:
            df = df_map.get(term, 1)
            idf = math.log(1.0 + (total_docs - df + 0.5) / (df + 0.5))
            dl = max(1, int(chunk_map[cid]["token_count"]))
            denom = tf + k1 * (1.0 - b + b * (dl / avg_dl))
            scores[cid] = scores.get(cid, 0.0) + idf * ((tf * (k1 + 1.0)) / denom)

        for cid, info in chunk_map.items():
            head_lower = f"{info['source']} {info['heading']}".lower()
            boost = 0.0
            for tok in ascii_q:
                if tok in head_lower:
                    boost += 2.0
            for run in jp_q:
                if run in str(info["heading"]):
                    boost += 2.5
                elif run in str(info["content"]):
                    boost += 0.5
            scores[cid] = scores.get(cid, 0.0) + boost

        wanted = ((cid, score) for cid, score in scores.items() if kind_of(chunk_map[cid]["source"]) == kind)
        ranked = sorted(wanted, key=lambda x: x[1], reverse=True)[:top_k]
        results: list[dict[str, object]] = []
        for cid, score in ranked:
            info = chunk_map[cid]
            results.append(
                {
                    "source": info["source"],
                    "heading": info["heading"],
                    "content": info["content"],
                    "score": round(score, 3),
                }
            )
        return results
    finally:
        conn.close()


def iter_all_chunks(db_path: Path) -> Iterable[CorpusChunk]:
    """Iterate over all stored chunks in an index."""
    conn = sqlite3.connect(f"{db_path.resolve().as_uri()}?mode=ro", uri=True, timeout=5.0)
    try:
        for source, heading, content in conn.execute(
            "SELECT source, heading, content FROM chunks ORDER BY id"
        ):
            yield CorpusChunk(source=source, heading=heading, content=content)
    finally:
        conn.close()
