"""Local hybrid search index powered by SQLite FTS5 + cosine vector reranking.

Indexes FreeDive memory items, clipboard entries, and Downloads filenames/snippets
in a single-file SQLite database at ``~/.cache/freedive/search_index.sqlite3``
(``0o600`` permissions), with zero background daemon and 0% idle CPU.

Disable via ``FREEDIVE_SEMANTIC_SEARCH=0`` (enabled by default).
"""

from __future__ import annotations

from collections import Counter
from collections.abc import Iterable
import json
import math
import os
from pathlib import Path
import re
import sqlite3
import time
from typing import Any

DEFAULT_SEARCH_DB: Path = Path.home() / ".cache" / "freedive" / "search_index.sqlite3"

_TEXT_SNIPPET_EXTS = frozenset(
    {".txt", ".md", ".markdown", ".json", ".csv", ".tsv", ".py", ".log", ".yaml", ".yml", ".toml", ".html", ".htm"}
)
_TOKEN_RE = re.compile(r"[A-Za-z0-9_]+")


def is_enabled() -> bool:
    """Return False only if explicitly disabled via FREEDIVE_SEMANTIC_SEARCH=0."""
    val = os.environ.get("FREEDIVE_SEMANTIC_SEARCH", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def _sanitize_fts_query(query: str) -> str:
    tokens = _TOKEN_RE.findall(query or "")
    if not tokens:
        return ""
    return " OR ".join(f'"{tok}"' for tok in tokens)


def _cosine_dense(a: list[float], b: list[float]) -> float:
    if not a or not b or len(a) != len(b):
        return 0.0
    dot = sum(x * y for x, y in zip(a, b, strict=True))
    na = math.sqrt(sum(x * x for x in a))
    nb = math.sqrt(sum(y * y for y in b))
    if na <= 0.0 or nb <= 0.0:
        return 0.0
    return max(0.0, min(1.0, dot / (na * nb)))


def _char_ngrams(text: str, n: int = 3) -> Counter[str]:
    norm = re.sub(r"\s+", " ", (text or "").lower()).strip()
    if not norm:
        return Counter()
    if len(norm) < n:
        return Counter([norm])
    return Counter(norm[i : i + n] for i in range(len(norm) - n + 1))


def _cosine_ngrams(a_text: str, b_text: str) -> float:
    ca = _char_ngrams(a_text)
    cb = _char_ngrams(b_text)
    if not ca or not cb:
        return 0.0
    dot = sum(v * cb[k] for k, v in ca.items() if k in cb)
    if dot <= 0:
        return 0.0
    na = math.sqrt(sum(v * v for v in ca.values()))
    nb = math.sqrt(sum(v * v for v in cb.values()))
    if na <= 0.0 or nb <= 0.0:
        return 0.0
    return max(0.0, min(1.0, dot / (na * nb)))


def _make_snippet(body: str, max_len: int = 240) -> str:
    compact = re.sub(r"\s+", " ", (body or "")).strip()
    if len(compact) <= max_len:
        return compact
    return compact[: max_len - 1].rstrip() + "…"


class LocalSearchIndex:
    """On-demand SQLite FTS5 + optional cosine vector rerank search index."""

    def __init__(self, db_path: Path | None = None) -> None:
        self.db_path: Path = Path(db_path).expanduser() if db_path is not None else DEFAULT_SEARCH_DB
        self._conn: sqlite3.Connection | None = None

    def _connect(self) -> sqlite3.Connection:
        if self._conn is not None:
            return self._conn
        self.db_path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        conn = sqlite3.connect(str(self.db_path))
        conn.row_factory = sqlite3.Row
        try:
            os.chmod(self.db_path, 0o600)
        except OSError:
            pass
        conn.executescript(
            """
            CREATE VIRTUAL TABLE IF NOT EXISTS docs_fts USING fts5(
                doc_id UNINDEXED,
                source UNINDEXED,
                title,
                body,
                tokenize='porter unicode61'
            );
            CREATE TABLE IF NOT EXISTS docs_meta (
                doc_id TEXT PRIMARY KEY,
                source TEXT NOT NULL,
                title TEXT NOT NULL,
                path TEXT NOT NULL DEFAULT '',
                updated_at REAL NOT NULL,
                vec_json TEXT
            );
            """
        )
        conn.commit()
        self._conn = conn
        return conn

    def close(self) -> None:
        if self._conn is not None:
            self._conn.close()
            self._conn = None

    def __enter__(self) -> LocalSearchIndex:
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        self.close()

    def upsert(
        self,
        doc_id: str,
        source: str,
        title: str,
        body: str,
        *,
        path: str = "",
        embedding: list[float] | None = None,
    ) -> None:
        """Insert or replace a document in both FTS5 and metadata tables."""
        conn = self._connect()
        vec_json = json.dumps([float(x) for x in embedding]) if embedding is not None else None
        now = time.time()
        with conn:
            conn.execute("DELETE FROM docs_fts WHERE doc_id = ?", (doc_id,))
            conn.execute(
                "INSERT INTO docs_fts (doc_id, source, title, body) VALUES (?, ?, ?, ?)",
                (doc_id, source, title, body),
            )
            conn.execute(
                """
                INSERT OR REPLACE INTO docs_meta (doc_id, source, title, path, updated_at, vec_json)
                VALUES (?, ?, ?, ?, ?, ?)
                """,
                (doc_id, source, title, path, now, vec_json),
            )

    def delete(self, doc_id: str) -> bool:
        """Delete a document by ``doc_id``. Returns True if a row was removed."""
        conn = self._connect()
        with conn:
            conn.execute("DELETE FROM docs_fts WHERE doc_id = ?", (doc_id,))
            cur = conn.execute("DELETE FROM docs_meta WHERE doc_id = ?", (doc_id,))
        return cur.rowcount > 0

    def index_sources(
        self,
        *,
        memory_items: Iterable[Any] = (),
        clipboard_items: Iterable[Any] = (),
        downloads_dir: str | Path | None = None,
    ) -> dict[str, int]:
        """Index FreeDive memory items, clipboard entries, and Downloads files."""
        counts = {"memory": 0, "clipboard": 0, "downloads": 0}

        for idx, item in enumerate(memory_items):
            if isinstance(item, dict):
                doc_id = str(item.get("id") or f"memory:{idx}")
                title = str(item.get("title") or item.get("key") or doc_id)
                body = str(item.get("body") or item.get("content") or item.get("text") or item.get("value") or "")
                path = str(item.get("path") or "")
                emb = item.get("embedding")
            else:
                doc_id = f"memory:{idx}"
                title = f"Memory #{idx + 1}"
                body = str(item)
                path = ""
                emb = None
            self.upsert(doc_id, "memory", title, body, path=path, embedding=emb)
            counts["memory"] += 1

        for idx, item in enumerate(clipboard_items):
            if isinstance(item, dict):
                doc_id = str(item.get("id") or f"clipboard:{idx}")
                title = str(item.get("title") or f"Clipboard #{idx + 1}")
                body = str(item.get("body") or item.get("text") or item.get("content") or "")
                path = str(item.get("path") or "")
                emb = item.get("embedding")
            else:
                doc_id = f"clipboard:{idx}"
                title = f"Clipboard #{idx + 1}"
                body = str(item)
                path = ""
                emb = None
            self.upsert(doc_id, "clipboard", title, body, path=path, embedding=emb)
            counts["clipboard"] += 1

        if downloads_dir is not None:
            dpath = Path(downloads_dir).expanduser()
            if dpath.is_dir():
                for entry in sorted(dpath.iterdir(), key=lambda p: p.name.lower()):
                    if not entry.is_file() or entry.name.startswith("."):
                        continue
                    snippet = entry.name
                    if entry.suffix.lower() in _TEXT_SNIPPET_EXTS:
                        try:
                            text = entry.read_text(encoding="utf-8", errors="replace")[:2048]
                            if text.strip():
                                snippet = f"{entry.name}\n{text}"
                        except OSError:
                            pass
                    self.upsert(
                        f"download:{entry.name}",
                        "downloads",
                        entry.name,
                        snippet,
                        path=str(entry),
                    )
                    counts["downloads"] += 1

        counts["total"] = counts["memory"] + counts["clipboard"] + counts["downloads"]
        return counts

    def search(
        self,
        query: str,
        *,
        limit: int = 10,
        source: str | None = None,
        query_embedding: list[float] | None = None,
    ) -> list[dict[str, Any]]:
        """Run FTS5 BM25 lexical search with optional dense or n-gram cosine reranking."""
        if not is_enabled() or limit <= 0 or not (query or "").strip():
            return []

        conn = self._connect()
        fts_query = _sanitize_fts_query(query)
        candidates: dict[str, dict[str, Any]] = {}

        if fts_query:
            pool_limit = max(limit * 4, 40)
            sql = """
                SELECT f.doc_id, f.source, f.title, f.body, m.path, m.updated_at, m.vec_json,
                       bm25(docs_fts) AS rank
                FROM docs_fts f
                JOIN docs_meta m ON m.doc_id = f.doc_id
                WHERE docs_fts MATCH ?
            """
            params: list[Any] = [fts_query]
            if source is not None:
                sql += " AND f.source = ?"
                params.append(source)
            sql += " ORDER BY rank LIMIT ?"
            params.append(pool_limit)

            for row in conn.execute(sql, params):
                rank = float(row["rank"])
                # SQLite FTS5 bm25() is negative for better matches; map to (0, 1].
                lex_score = (-rank) / (1.0 + abs(rank)) if rank < 0 else 1.0 / (1.0 + rank)
                candidates[row["doc_id"]] = {
                    "doc_id": row["doc_id"],
                    "source": row["source"],
                    "title": row["title"],
                    "body": row["body"],
                    "path": row["path"],
                    "updated_at": row["updated_at"],
                    "vec_json": row["vec_json"],
                    "bm25_score": lex_score,
                }

        # When a dense query_embedding is provided, also consider docs with stored vectors
        # so semantic matches without lexical overlap can still surface.
        if query_embedding is not None:
            vec_sql = """
                SELECT f.doc_id, f.source, f.title, f.body, m.path, m.updated_at, m.vec_json
                FROM docs_meta m
                JOIN docs_fts f ON f.doc_id = m.doc_id
                WHERE m.vec_json IS NOT NULL
            """
            vec_params: list[Any] = []
            if source is not None:
                vec_sql += " AND m.source = ?"
                vec_params.append(source)
            for row in conn.execute(vec_sql, vec_params):
                if row["doc_id"] not in candidates:
                    candidates[row["doc_id"]] = {
                        "doc_id": row["doc_id"],
                        "source": row["source"],
                        "title": row["title"],
                        "body": row["body"],
                        "path": row["path"],
                        "updated_at": row["updated_at"],
                        "vec_json": row["vec_json"],
                        "bm25_score": 0.0,
                    }

        scored: list[dict[str, Any]] = []
        for item in candidates.values():
            lex = float(item["bm25_score"])
            vec_score = 0.0
            if query_embedding is not None and item["vec_json"]:
                try:
                    stored_vec = json.loads(item["vec_json"])
                    vec_score = _cosine_dense(query_embedding, stored_vec)
                except (json.JSONDecodeError, TypeError, ValueError):
                    vec_score = 0.0
                final_score = 0.5 * lex + 0.5 * vec_score
            else:
                vec_score = _cosine_ngrams(query, f"{item['title']} {item['body']}")
                final_score = 0.75 * lex + 0.25 * vec_score

            if final_score <= 0.0:
                continue
            scored.append(
                {
                    "doc_id": item["doc_id"],
                    "source": item["source"],
                    "title": item["title"],
                    "snippet": _make_snippet(item["body"]),
                    "path": item["path"],
                    "score": round(final_score, 4),
                    "bm25_score": round(lex, 4),
                    "vector_score": round(vec_score, 4),
                }
            )

        scored.sort(key=lambda r: r["score"], reverse=True)
        return scored[:limit]
