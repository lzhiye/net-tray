// 忠实复刻 itdog.rs 的 sync_urls/extract_urls/classify/dedup_family 逻辑，
// 对真实站点跑一遍，验证三组分类与未来站点更新后的抓取行为。
// 用法: node sim-sync.mjs
const UA = "Mozilla/5.0 (Windows NT 10.0; Win64; x64)";
const MARKER = "ipv4.itdog.cn";
const PAGE = "https://www.itdog.cn/localhost/";

async function fetchText(url, retries = 1) {
  for (let i = 0; i < retries; i++) {
    try {
      const res = await fetch(url, {
        headers: { "User-Agent": UA, Accept: "*/*" },
        redirect: "follow",
      });
      if (!res.ok) continue;
      return await res.text();
    } catch (e) {
      /* retry */
    }
  }
  return null;
}

// 复刻 Rust: rest.find(|c| c=='"'||'\''||'`'||'\\'||' '||')') 取最小下标
function urlEnd(rest) {
  let end = rest.length;
  for (const c of ['"', "'", "`", "\\", " ", ")"]) {
    const p = rest.indexOf(c);
    if (p >= 0 && p < end) end = p;
  }
  return end;
}

function extractUrls(js) {
  // 与 itdog.rs 一致：先还原 JSON 内嵌形式的转义斜杠
  js = js.replaceAll("\\/", "/");
  const out = [];
  let i = 0;
  while (i < js.length) {
    if (js[i] === "h" && js.startsWith("http", i)) {
      const rest = js.slice(i);
      const end = urlEnd(rest);
      out.push(rest.slice(0, end));
      i += Math.max(end, 1);
    } else i++;
  }
  return out;
}

function hostOf(u) {
  const rest = u.includes("://") ? u.split("://")[1] : u;
  const m = rest.match(/[\/?#:]/);
  return m ? rest.slice(0, m.index) : rest;
}

function classify(url) {
  let host = url.startsWith("https://") ? url.slice("https://".length) : url;
  if (host.startsWith("http://")) host = host.slice("http://".length);
  host = host.split(/[\/?#]/)[0].toLowerCase();
  if (host.includes("lvhai")) return "google";
  if (host.endsWith(".itdog.cn") || host === "itdog.cn") return "local";
  if (host.endsWith("itdog.plus")) return "gangao";
  return null;
}

function dedupFamily(urls) {
  const has4 = urls.some((u) => hostOf(u).includes("ipv4"));
  const has6 = urls.some((u) => hostOf(u).includes("ipv6"));
  if (has4 && has6) {
    const kept = urls.filter((u) => {
      const h = hostOf(u);
      return h.includes("ipv4") || h.includes("ipv6");
    });
    urls.length = 0;
    urls.push(...kept);
  }
}

const page = await fetchText(PAGE, 3);
if (!page) {
  console.log("PAGE FETCH FAILED");
  process.exit(1);
}
console.log("page bytes:", page.length);

// 复刻 Rust chunk 扫描
const chunks = [];
const pat = "/_next/static/chunks/";
let i = 0;
while (i < page.length) {
  const pos = page.indexOf(pat, i);
  if (pos < 0) break;
  const endRel = page.slice(pos);
  let e = endRel.length;
  for (const c of ['"', "'", "\\", " "]) {
    const p = endRel.indexOf(c);
    if (p >= 0 && p < e) e = p;
  }
  const chunk = page.slice(pos, pos + e);
  if (chunk.endsWith(".js") && !chunks.includes(chunk)) chunks.push(chunk);
  i = pos + Math.max(e, 1);
}
console.log("chunks found:", chunks.length);
console.log(chunks.slice(0, 10).join("\n"));

const local = [], gangao = [], google = [];
let found = false;
const allSeen = [];
for (const chunk of chunks) {
  const url = "https://www.itdog.cn" + chunk;
  let js = null;
  for (let t = 0; t < 3; t++) {
    js = await fetchText(url, 1);
    if (js) break;
  }
  if (!js) continue;
  if (!js.includes(MARKER)) continue;
  found = true;
  console.log("\nMARKER chunk:", chunk, "bytes:", js.length);
  const urls = extractUrls(js);
  for (const u of urls) {
    const kind = classify(u);
    allSeen.push([u, kind]);
    if (kind === "local") { if (!local.includes(u)) local.push(u); }
    else if (kind === "gangao") { if (!gangao.includes(u)) gangao.push(u); }
    else if (kind === "google") { if (!google.includes(u)) google.push(u); }
  }
}
console.log("\nfound marker chunk:", found);
console.log("\nall extracted urls (url -> kind):");
for (const [u, k] of allSeen) console.log("  ", JSON.stringify(u), "->", k);

dedupFamily(local);
dedupFamily(gangao);
dedupFamily(google);
console.log("\nfinal groups:");
console.log("  local :", JSON.stringify(local));
console.log("  gangao:", JSON.stringify(gangao));
console.log("  google:", JSON.stringify(google));

// 自测：JSON 内嵌转义斜杠形式的 URL 不再被截断（加固验证）
const fake = 'a("https:\\/\\/test2.itdog.cn"),b("https://plain.itdog.cn"),c("https:\\/\\/x.itdog.plus")';
const fu = extractUrls(fake);
const okEsc = fu.includes("https://test2.itdog.cn") && fu.includes("https://x.itdog.plus");
console.log("\nescape self-test:", JSON.stringify(fu), okEsc ? "PASS" : "FAIL");


