// Jarvis Spotify search proxy.
// GET /search?q=hindia  ->  {"uri":"spotify:track:…","name":"…","artist":"…"}
// Secret: SPOTIFY_CLIENT_ID, SPOTIFY_CLIENT_SECRET (wrangler secret put).
// Hanya mencari lagu (client credentials), tidak menyentuh akun siapa pun.

let token = null; // { value, until } — disimpan selama instance Worker hidup.

const json = (body, status = 200, extra = {}) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json; charset=utf-8", ...extra },
  });

async function getToken(env) {
  if (token && Date.now() < token.until) return token.value;
  const res = await fetch("https://accounts.spotify.com/api/token", {
    method: "POST",
    headers: {
      authorization: "Basic " + btoa(`${env.SPOTIFY_CLIENT_ID}:${env.SPOTIFY_CLIENT_SECRET}`),
      "content-type": "application/x-www-form-urlencoded",
    },
    body: "grant_type=client_credentials",
  });
  if (!res.ok) throw new Error(`token ${res.status}`);
  const data = await res.json();
  token = { value: data.access_token, until: Date.now() + (data.expires_in - 60) * 1000 };
  return token.value;
}

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    if (request.method !== "GET") return json({ error: "method" }, 405);
    if (url.pathname === "/") return json({ ok: true });
    if (url.pathname !== "/search") return json({ error: "not found" }, 404);

    const q = (url.searchParams.get("q") || "").trim().toLowerCase().replace(/\s+/g, " ");
    if (!q || q.length > 100) return json({ error: "q" }, 400);

    // Hasil yang sama disimpan 1 hari: hemat kuota dan cepat.
    const cache = caches.default;
    const key = new Request(`https://cache.jarvis/search?q=${encodeURIComponent(q)}`);
    const hit = await cache.match(key);
    if (hit) return hit;

    const ip = request.headers.get("cf-connecting-ip") || "unknown";
    if (env.LIMITER) {
      const { success } = await env.LIMITER.limit({ key: ip });
      if (!success) return json({ error: "rate limited" }, 429);
    }

    try {
      const t = await getToken(env);
      const api = `https://api.spotify.com/v1/search?type=track&limit=1&market=ID&q=${encodeURIComponent(q)}`;
      let res = await fetch(api, { headers: { authorization: `Bearer ${t}` } });
      if (res.status === 401) {
        token = null;
        res = await fetch(api, { headers: { authorization: `Bearer ${await getToken(env)}` } });
      }
      if (!res.ok) return json({ error: `spotify ${res.status}` }, 502);
      const item = (await res.json())?.tracks?.items?.[0];
      if (!item) return json({ error: "not found" }, 404);
      const out = json(
        { uri: item.uri, name: item.name, artist: item.artists?.[0]?.name || "" },
        200,
        { "cache-control": "public, max-age=86400" },
      );
      ctx.waitUntil(cache.put(key, out.clone()));
      return out;
    } catch (e) {
      return json({ error: String(e.message || e) }, 502);
    }
  },
};
