import statusText from "../../../docs/STATUS.md?raw";
import changeText from "../../../docs/CHANGELOG.md?raw";
import releaseData from "./releases.json";

export const repo = "https://github.com/andrew-berezovskyi/B-nix-OS";
const base = import.meta.env.BASE_URL.replace(/\/$/, "");
export const page = (slug = "") => `${base}/${slug ? slug + "/" : ""}`;
export const asset = (name: string) => `${base}/brand/${name}`;
export const source = (path: string) => `${repo}/blob/main/${path}`;

export const routes = [
  ["", "Home"],
  ["overview", "Overview"],
  ["architecture", "Architecture"],
  ["downloads", "Downloads"],
  ["docs", "Documentation"],
  ["roadmap", "Roadmap"],
  ["release-notes", "Release notes"],
  ["system-requirements", "System requirements"],
  ["about", "About"],
  ["community", "Community"],
] as const;
export const headerRoutes = routes.filter(([slug]) =>
  ["overview", "architecture", "docs", "roadmap", "downloads"].some((item) => item === slug)
);

const stages = [
  ["M0", "Baseline and tooling"],
  ["M1", "Rust UEFI boot"],
  ["M2", "Physical and virtual memory"],
  ["M3", "Isolated userspace"],
  ["M4", "SMP and persistent storage"],
  ["M5", "Graphical desktop"],
  ["M6", "Networking and TLS"],
  ["M7", "Packages and updates"],
  ["M8", "Installer and selected hardware"],
  ["M9", "Graphics acceleration and media"],
  ["M10", "Developer platform"],
  ["M11", "Compatibility research"],
] as const;

const rows = Array.from(statusText.matchAll(/^\|\s*(M\d+(?:[–-]M\d+)?)\s*\|\s*(VERIFIED|IN PROGRESS|PLANNED|BLOCKED)\s*\|\s*(.*?)\s*\|\s*$/gm));
export const milestones = stages.map(([id, title]) => {
  const number = Number(id.slice(1));
  const row = rows.find((entry) => {
    const [start, end = start] = entry[1].split(/[–-]/).map((value) => Number(value.slice(1)));
    return number >= start && number <= end;
  });
  if (!row) throw new Error(`Missing authoritative status row for ${id}`);
  const detail = row[1] === id && !row[3].includes("](") ? row[3].replaceAll("\x60", "") : "";
  return { id, title, state: row[2], detail };
});
export const currentMilestone =
  milestones.find((milestone) => milestone.state === "IN PROGRESS") ??
  milestones.find((milestone) => milestone.state !== "VERIFIED");
export const currentVersion = changeText.match(/^## (\S+)/m)?.[1] ?? "Development";
export const changes = changeText.split("\n").filter((line) => line.startsWith("- ")).map((line) => line.slice(2));

interface ReleaseAsset {
  name: string;
  bytes: number;
  digest?: string | null;
  url: string;
}
interface Release {
  tag: string;
  title: string;
  date: string;
  prerelease: boolean;
  url: string;
  assets: ReleaseAsset[];
}
export const releases: Release[] = releaseData;
export const formatDate = (date: string) =>
  new Intl.DateTimeFormat("en", { dateStyle: "long", timeZone: "UTC" }).format(new Date(date));
export const buildCommand = "cargo xtask fetch\ncargo xtask doctor\ncargo xtask run --memory 1024 --cpus 1";
