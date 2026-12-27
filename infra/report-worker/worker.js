/**
 * FreeDive Dual Issue Relay — Cloudflare Worker (Free Tier)
 *
 * Receives anonymous, zero-account bug reports from the FreeDive app and:
 *   1. Stores every report + screenshot in Cloudflare KV (REPORTS_KV) so your
 *      PC can pull them anytime via `scripts/pull_reports.py` (works 24/7 even
 *      when your PC is off).
 *   2. Immediately forwards a formatted notification + embedded screenshot to
 *      your private Discord `#bug-reports` webhook (DISCORD_WEBHOOK_URL secret).
 *
 * Secrets (set via `wrangler secret put`, NEVER committed to git):
 *   - ADMIN_TOKEN         : Bearer token used by `scripts/pull_reports.py`
 *   - DISCORD_WEBHOOK_URL : Optional Discord channel webhook URL
 *
 * KV binding (wrangler.toml):
 *   - REPORTS_KV
 */

const MAX_BODY_BYTES = 3 * 1024 * 1024; // 3 MiB
const RATE_LIMIT_PER_HOUR = 5;

function jsonResp(data, status = 200) {
  return new Response(JSON.stringify(data), {
    status,
    headers: { "content-type": "application/json; charset=utf-8" },
  });
}

function base64ToBytes(b64) {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

async function sendToDiscord(webhookUrl, id, report) {
  const title = (report.title || "FreeDive Bug Report").slice(0, 140);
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
    title: `Bug Report #${id}: ${title}`,
    description: desc,
    color: 0x38bdf8,
    fields: [
      { name: "Environment", value: meta || "Unknown", inline: false },
      ...(diag ? [{ name: "Diagnostics (redacted)", value: "```text\n" + diag + "\n```", inline: false }] : []),
    ],
    timestamp: report.created_at || new Date().toISOString(),
  };

  const anonTag = String(id || "0000").slice(-4).toUpperCase();
  const anonName = `Anonymous Diver #${anonTag}`;

  if (report.screenshot_b64) {
    const form = new FormData();
    const fname = (report.screenshot_name || "screenshot.jpg").replace(/[^A-Za-z0-9._-]/g, "_");
    embed.image = { url: `attachment://${fname}` };
    form.append("payload_json", JSON.stringify({ username: anonName, embeds: [embed] }));
    const bytes = base64ToBytes(report.screenshot_b64);
    form.append("files[0]", new Blob([bytes], { type: "image/jpeg" }), fname);
    await fetch(webhookUrl, { method: "POST", body: form });
  } else {
    await fetch(webhookUrl, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ username: anonName, embeds: [embed] }),
    });
  }
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);

    // 1. Public endpoint: POST /report (called by FreeDive desktop app)
    if (request.method === "POST" && url.pathname === "/report") {
      const len = Number(request.headers.get("content-length") || "0");
      if (len > MAX_BODY_BYTES) return jsonResp({ error: "Payload too large" }, 413);

      const ip = request.headers.get("cf-connecting-ip") || "unknown";
      if (env.REPORTS_KV) {
        const rlKey = `rl:${ip}:${Math.floor(Date.now() / 3600000)}`;
        const count = Number((await env.REPORTS_KV.get(rlKey)) || "0");
        if (count >= RATE_LIMIT_PER_HOUR) {
          return jsonResp({ error: "Rate limit exceeded" }, 429);
        }
        await env.REPORTS_KV.put(rlKey, String(count + 1), { expirationTtl: 3600 });
      }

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
      const record = {
        id,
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
        created_at: String(report.created_at || new Date().toISOString()),
      };

      // Option 1: Save to 24/7 private PC inbox (KV, kept 30 days until pulled)
      if (env.REPORTS_KV) {
        await env.REPORTS_KV.put(`report:${id}`, JSON.stringify(record), {
          expirationTtl: 30 * 24 * 3600,
        });
      }

      // Option 2: Forward immediately to Discord #bug-reports (if configured)
      if (env.DISCORD_WEBHOOK_URL) {
        try {
          await sendToDiscord(env.DISCORD_WEBHOOK_URL, id, record);
        } catch {
          // Don't fail the user's submission if Discord is briefly unreachable
        }
      }

      return jsonResp({ ok: true, id }, 201);
    }

    // 2. Maintainer-only inbox endpoints (used by scripts/pull_reports.py)
    const auth = request.headers.get("authorization") || "";
    if (!env.ADMIN_TOKEN || auth !== `Bearer ${env.ADMIN_TOKEN}`) {
      return jsonResp({ error: "Unauthorized" }, 401);
    }
    if (!env.REPORTS_KV) {
      return jsonResp({ error: "REPORTS_KV not bound" }, 500);
    }

    if (request.method === "GET" && url.pathname === "/inbox") {
      const list = await env.REPORTS_KV.list({ prefix: "report:" });
      const reports = [];
      for (const key of list.keys) {
        const raw = await env.REPORTS_KV.get(key.name);
        if (raw) reports.push(JSON.parse(raw));
      }
      return jsonResp({ reports });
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
