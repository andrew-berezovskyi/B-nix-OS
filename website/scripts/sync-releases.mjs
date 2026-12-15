import { writeFile } from "node:fs/promises";

const endpoint = "https://api.github.com/repos/andrew-berezovskyi/B-nix-OS/releases?per_page=100";
const headers = { Accept: "application/vnd.github+json" };
if (process.env.GH_TOKEN) headers.Authorization = `Bearer ${process.env.GH_TOKEN}`;
const response = await fetch(endpoint, { headers, signal: AbortSignal.timeout(15_000) });
if (!response.ok) throw new Error(`Release metadata request failed with HTTP ${response.status}`);
const releases = await response.json();
if (!Array.isArray(releases)) throw new Error("Release metadata did not contain a release list");
const published = releases.filter((release) => !release.draft && release.published_at).map((release) => ({
  tag: release.tag_name,
  title: release.name || release.tag_name,
  date: release.published_at,
  prerelease: release.prerelease,
  url: release.html_url,
  assets: release.assets.filter((asset) => asset.state === "uploaded").map((asset) => ({
    name: asset.name,
    bytes: asset.size,
    digest: asset.digest,
    url: asset.browser_download_url,
  })),
}));
await writeFile(new URL("../src/data/releases.json", import.meta.url), JSON.stringify(published, null, 2) + "\n");
console.log(`Recorded ${published.length} published releases`);
