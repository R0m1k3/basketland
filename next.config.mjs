/**
 * Interface en fichiers statiques (étape 8b, voir docs/migration-rust.md) :
 * `next build` produit `out/`, servi par le serveur Rust. Chaque page est un
 * composant client qui lit ses données dans `GET /api/pages/…` ; aucun code
 * serveur Next ne tourne à l'exécution.
 *
 * Routes dynamiques (`/matchs/[id]`, `/equipes/[abbr]`) : un seul fichier par
 * route, pour le paramètre de remplacement `_` (`out/matchs/_.html` et
 * `_.txt`), que Rust sert pour tout identifiant ; la page lit le vrai dans
 * l'URL.
 *
 * En développement (`npm run dev`, port 3013), pas d'export : les routes
 * dynamiques acceptent alors tout identifiant (l'export n'accepte que ceux de
 * `generateStaticParams`, et Rust n'y est pas là pour servir la page `_`), et
 * `/api/*` est relayé au serveur Rust (3012, `BL_STATIC_DIR=out` suffit).
 *
 * @type {import('next').NextConfig}
 */
const nextConfig = {
  output: process.env.NODE_ENV === 'development' ? undefined : 'export',
  trailingSlash: false,
  poweredByHeader: false,
  reactStrictMode: true,
  images: { unoptimized: true },
  // Version de l'interface : clé du cache local des pages (V4). Chaque build
  // a la sienne, les données gardées par une version précédente sont ignorées.
  ...(process.env.NODE_ENV === 'development'
    ? { rewrites: async () => [{ source: '/api/:path*', destination: 'http://127.0.0.1:3012/api/:path*' }] }
    : {}),
  env: { NEXT_PUBLIC_APP_BUILD: process.env.GIT_SHA || Date.now().toString(36) },
};

export default nextConfig;
