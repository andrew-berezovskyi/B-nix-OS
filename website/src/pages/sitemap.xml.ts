import type { APIRoute } from "astro";
import { page, routes } from "../data/project";
export const GET: APIRoute = ({ site }) => {
  const entries = routes.map(([slug]) => `<url><loc>${new URL(page(slug), site)}</loc></url>`);
  return new Response(
    `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">${entries.join("")}</urlset>\n`,
    { headers: { "Content-Type": "application/xml; charset=utf-8" } }
  );
};
