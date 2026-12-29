/**
 * FreeDive Private Two-Way Issue Relay — Cloudflare Worker (Free Tier)
 *
 * Users never need a Discord or GitHub account:
 *   1. POST /report
 *      - Saves report + optional screenshot in Cloudflare KV (REPORTS_KV) with
 *        a per-report `reply_token` returned only to the submitting user.
 *      - Also posts the report to Discord #bugs-and-glitches under an anonymous
 *        username (`Anonymous Diver #XXXX`) if DISCORD_WEBHOOK_URL is set.
 *   2. GET /report/<id>?token=<reply_token>
 *      - Lets the submitting user read maintainer replies directly inside
 *        FreeDive's Reports tab.
 *   3. GET /inbox, POST /inbox/<id>/ack, POST /inbox/<id>/reply, DELETE /inbox/<id>
 *      - Maintainer-only endpoints (Bearer ADMIN_TOKEN).
 *      - Replying saves the reply in KV (for the user's app) AND automatically
 *        posts the reply to Discord #bugs-and-glitches referencing the anonymous
 *        reporter (`Anonymous Diver #XXXX`).
 */

const MAX_BODY_BYTES = 3 * 1024 * 1024; // 3 MiB
const RATE_LIMIT_PER_HOUR = 6;
const TTL_30_DAYS = 30 * 24 * 3600;

function jsonResp(data, status = 200) {
  return new Response(JSON.stringify(data), {
    status,
    headers: { "content-type": "application/json; charset=utf-8" },
  });
}

function randomToken(bytes = 18) {
  const arr = new Uint8Array(bytes);
  crypto.getRandomValues(arr);
  return Array.from(arr, (b) => b.toString(16).padStart(2, "0")).join("");
}

async function sha256Hex(text) {
  const data = new TextEncoder().encode(text);
  const hash = await crypto.subtle.digest("SHA-256", data);
  return Array.from(new Uint8Array(hash), (b) => b.toString(16).padStart(2, "0")).join("");
}

async function resolveClientName(env, ip) {
  const ipHash = (await sha256Hex(`freedive-client-v1:${ip || "unknown"}`)).slice(0, 24);
  const key = `client_ip:${ipHash}`;
  const existing = await env.REPORTS_KV.get(key);
  if (existing) {
    return `Client ${existing}`;
  }
  const cur = Number((await env.REPORTS_KV.get("client_counter")) || "0");
  const next = cur + 1;
  await env.REPORTS_KV.put("client_counter", String(next));
  await env.REPORTS_KV.put(key, String(next));
  return `Client ${next}`;
}

function base64ToBytes(b64) {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function anonLabel(id, clientName) {
  if (clientName) return String(clientName);
  return `Client #${String(id || "0000").slice(-4).toUpperCase()}`;
}

async function postReportToDiscord(webhookUrl, id, report) {
  const anonName = anonLabel(id, report.client_name);
  const title = (report.title || "FreeDive Bug Report").slice(0, 140);
  const threadName = `${anonName} · ${title.slice(0, 78)}`;
  const desc = (report.description || "").slice(0, 1800);
  const diag = (report.diagnostics || "").slice(0, 900);
  const meta = [
    `Version: v${report.app_version || "?"}${report.active_patch ? ` (${report.active_patch})` : ""}`,
    `OS: ${report.os || "?"}`,
    report.provider ? `Provider: ${report.provider}${report.model ? ` · ${report.model}` : ""}` : "",
  ]
    .filter(Boolean)
    .join(" | ");

  const embed = {
    title: `${title} (#${id})`,
    description: desc,
    color: 0x38bdf8,
    fields: [
      { name: "Environment", value: meta || "Unknown", inline: false },
      ...(diag ? [{ name: "Diagnostics (redacted)", value: "```text\n" + diag + "\n```", inline: false }] : []),
    ],
    footer: { text: `Submitted anonymously via FreeDive · ID ${id}` },
    timestamp: report.created_at || new Date().toISOString(),
  };

  const url = `${webhookUrl}${webhookUrl.includes("?") ? "&" : "?"}wait=true`;
  let resp;
  if (report.screenshot_b64) {
    const form = new FormData();
    const fname = (report.screenshot_name || "screenshot.jpg").replace(/[^A-Za-z0-9._-]/g, "_");
    embed.image = { url: `attachment://${fname}` };
    form.append("payload_json", JSON.stringify({ username: anonName, thread_name: threadName, embeds: [embed] }));
    const bytes = base64ToBytes(report.screenshot_b64);
    form.append("files[0]", new Blob([bytes], { type: "image/jpeg" }), fname);
    resp = await fetch(url, { method: "POST", body: form });
  } else {
    resp = await fetch(url, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ username: anonName, thread_name: threadName, embeds: [embed] }),
    });
  }
  if (resp && resp.ok) {
    try {
      const data = await resp.json();
      return String(data?.channel_id || "");
    } catch {
      return "";
    }
  }
  return "";
}

async function postReplyToDiscord(webhookUrl, id, record, reply, status) {
  const anonName = anonLabel(id, record.client_name);
  const statusColor = status === "resolved" ? 0x34d399 : 0x38bdf8;
  const embed = {
    title: `Maintainer Reply · ${(record.title || "Bug Report").slice(0, 100)}`,
    description: reply.message.slice(0, 1900),
    color: statusColor,
    fields: [
      { name: "Status", value: status.toUpperCase(), inline: true },
      { name: "Report ID", value: `#${id}`, inline: true },
    ],
    footer: { text: "Maintainer reply · also delivered inside FreeDive's Reports tab" },
    timestamp: reply.created_at || new Date().toISOString(),
  };
  const threadId = String(record.discord_thread_id || "").trim();
  const payload = threadId
    ? { username: anonName, embeds: [embed] }
    : { username: anonName, thread_name: `Reply to ${anonName} (#${id})`.slice(0, 95), embeds: [embed] };
  const targetUrl = threadId
    ? `${webhookUrl}${webhookUrl.includes("?") ? "&" : "?"}thread_id=${encodeURIComponent(threadId)}`
    : webhookUrl;
  await fetch(targetUrl, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(payload),
  });
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (!env.REPORTS_KV) {
      return jsonResp({ error: "REPORTS_KV not bound" }, 500);
    }

    // 1. Public: Submit a new bug report
    if (request.method === "POST" && url.pathname === "/report") {
      const len = Number(request.headers.get("content-length") || "0");
      if (len > MAX_BODY_BYTES) return jsonResp({ error: "Payload too large" }, 413);

      const ip = request.headers.get("cf-connecting-ip") || "unknown";
      const rlKey = `rl:${ip}:${Math.floor(Date.now() / 3600000)}`;
      const count = Number((await env.REPORTS_KV.get(rlKey)) || "0");
      if (count >= RATE_LIMIT_PER_HOUR) {
        return jsonResp({ error: "Rate limit exceeded" }, 429);
      }
      await env.REPORTS_KV.put(rlKey, String(count + 1), { expirationTtl: 3600 });

      let report;
      try {
        report = await request.json();
      } catch {
        return jsonResp({ error: "Invalid JSON" }, 400);
      }
      if (!report || typeof report.description !== "string" || !report.description.trim()) {
        return jsonResp({ error: "Missing description" }, 400);
      }

      const id = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
      const clientName = await resolveClientName(env, ip);
      const replyToken = randomToken(16);
      const createdAt = String(report.created_at || new Date().toISOString());

      const record = {
        id,
        client_name: clientName,
        reply_token: replyToken,
        title: String(report.title || "").slice(0, 140),
        description: String(report.description || "").slice(0, 4000),
        app_version: String(report.app_version || "").slice(0, 32),
        active_patch: String(report.active_patch || "").slice(0, 64),
        os: String(report.os || "").slice(0, 120),
        provider: String(report.provider || "").slice(0, 64),
        model: String(report.model || "").slice(0, 120),
        diagnostics: String(report.diagnostics || "").slice(0, 16000),
        screenshot_b64: typeof report.screenshot_b64 === "string" ? report.screenshot_b64 : "",
        screenshot_name: String(report.screenshot_name || "screenshot.jpg").slice(0, 64),
        created_at: createdAt,
        status: "open",
        replies: [],
      };

      await env.REPORTS_KV.put(`report:${id}`, JSON.stringify(record), {
        expirationTtl: TTL_30_DAYS,
      });

      if (env.DISCORD_WEBHOOK_URL) {
        try {
          const threadId = await postReportToDiscord(env.DISCORD_WEBHOOK_URL, id, record);
          if (threadId) {
            record.discord_thread_id = threadId;
            await env.REPORTS_KV.put(`report:${id}`, JSON.stringify(record), {
              expirationTtl: TTL_30_DAYS,
            });
          }
        } catch {
          // Never fail user submission if Discord is briefly unreachable
        }
      }

      return jsonResp({ ok: true, id, reply_token: replyToken }, 201);
    }

    // 2. User-scoped: Check status & maintainer replies for a report they submitted
    if (request.method === "GET" && url.pathname.startsWith("/report/")) {
      const id = url.pathname.slice("/report/".length).trim();
      const token = (url.searchParams.get("token") || "").trim();
      if (!id || !token) return jsonResp({ error: "Missing id or token" }, 400);
      const raw = await env.REPORTS_KV.get(`report:${id}`);
      if (!raw) return jsonResp({ error: "Report not found" }, 404);
      const record = JSON.parse(raw);
      if (!record.reply_token || record.reply_token !== token) {
        return jsonResp({ error: "Forbidden" }, 403);
      }
      return jsonResp({
        id: record.id,
        title: record.title,
        status: record.status || "open",
        created_at: record.created_at,
        replies: Array.isArray(record.replies) ? record.replies : [],
      });
    }

    // 3. Maintainer-only endpoints (Bearer ADMIN_TOKEN)
    const auth = request.headers.get("authorization") || "";
    if (!env.ADMIN_TOKEN || auth !== `Bearer ${env.ADMIN_TOKEN}`) {
      return jsonResp({ error: "Unauthorized" }, 401);
    }

    if (request.method === "GET" && url.pathname === "/inbox") {
      const includePulled = url.searchParams.get("all") === "1";
      const list = await env.REPORTS_KV.list({ prefix: "report:" });
      const reports = [];
      for (const key of list.keys) {
        const raw = await env.REPORTS_KV.get(key.name);
        if (!raw) continue;
        const rec = JSON.parse(raw);
        if (!includePulled && rec.pulled) continue;
        const { reply_token: _tok, ...safe } = rec;
        reports.push(safe);
      }
      return jsonResp({ reports });
    }

    if (request.method === "POST" && url.pathname.startsWith("/inbox/") && url.pathname.endsWith("/ack")) {
      const id = url.pathname.slice("/inbox/".length, -"/ack".length);
      const raw = await env.REPORTS_KV.get(`report:${id}`);
      if (!raw) return jsonResp({ error: "Not found" }, 404);
      const rec = JSON.parse(raw);
      rec.pulled = true;
      await env.REPORTS_KV.put(`report:${id}`, JSON.stringify(rec), { expirationTtl: TTL_30_DAYS });
      return jsonResp({ ok: true, id });
    }

    // Post a maintainer reply -> saves for user's app AND posts anonymously to Discord
    if (request.method === "POST" && url.pathname.startsWith("/inbox/") && url.pathname.endsWith("/reply")) {
      const id = url.pathname.slice("/inbox/".length, -"/reply".length);
      const raw = await env.REPORTS_KV.get(`report:${id}`);
      if (!raw) return jsonResp({ error: "Not found" }, 404);
      let body;
      try {
        body = await request.json();
      } catch {
        return jsonResp({ error: "Invalid JSON" }, 400);
      }
      const message = String(body?.message || "").trim().slice(0, 4000);
      if (!message) return jsonResp({ error: "Missing reply message" }, 400);
      const status = String(body?.status || "replied").trim().slice(0, 32);

      const rec = JSON.parse(raw);
      if (!Array.isArray(rec.replies)) rec.replies = [];
      const reply = {
        from: "maintainer",
        message,
        created_at: new Date().toISOString(),
      };
      rec.replies.push(reply);
      rec.status = status;
      rec.pulled = true;
      await env.REPORTS_KV.put(`report:${id}`, JSON.stringify(rec), { expirationTtl: TTL_30_DAYS });

      if (env.DISCORD_WEBHOOK_URL) {
        try {
          await postReplyToDiscord(env.DISCORD_WEBHOOK_URL, id, rec, reply, status);
        } catch {
          // Never fail reply if Discord is briefly unreachable
        }
      }

      return jsonResp({ ok: true, id, status, reply });
    }

    if (request.method === "DELETE" && url.pathname.startsWith("/inbox/")) {
      const id = url.pathname.slice("/inbox/".length);
      if (!id) return jsonResp({ error: "Missing id" }, 400);
      await env.REPORTS_KV.delete(`report:${id}`);
      return jsonResp({ ok: true, deleted: id });
    }

    return jsonResp({ error: "Not found" }, 404);
  },
};
