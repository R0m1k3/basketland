# syntax=docker/dockerfile:1
#
# Image de l'application : serveur Rust, interface et scripts, posés sur
# l'image de BASE (Dockerfile.base : système, Ollama, Whisper…,
# plusieurs Go, reconstruite seulement quand elle change). Une mise à jour
# de l'application ne change que les dernières couches (~100 Mo).
# `BASE_IMAGE` : `…/basketland-base:lite` ; la CI passe l'étiquette exacte
# (empreinte).
ARG BASE_IMAGE=ghcr.io/r0m1k3/basketland-base:lite

# ---------------------------------------------------------------- interface
# Export statique de Next (`out/`) : pages en fichiers statiques, servies par
# le serveur Rust. Node ne sert qu'au build ; il n'est pas dans l'image finale.
FROM node:22-bookworm-slim@sha256:bb1bfa8eeb0ecbb463fc52f1b689d147b73f53cc57ab6cf0d22eb27504e27070 AS builder
WORKDIR /app

ENV NEXT_TELEMETRY_DISABLED=1

COPY package.json package-lock.json ./
RUN npm ci

COPY . .
RUN npm run build

# ---------------------------------------------------------------- serveur Rust
# Serveur HTTP (server/) : API, files médias, cron et interface statique.
# Dépendances compilées dans une couche à part : un changement du code seul
# ne refait pas leur compilation.
#
# OCR du bandeau de score (analyse vidéo) : libtesseract 5 natif, lié par son
# API C (fonction cargo `ocr`, voir server/src/media/tesseract.rs).
FROM rust:1.96-slim-bookworm@sha256:e18a79fc84dfcfc3ab5ba72290398a644c135c97eaa881447fddc354ee4701a3 AS rust
RUN apt-get update \
 && apt-get install -y --no-install-recommends libtesseract-dev libleptonica-dev \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /build
COPY server/Cargo.toml server/Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && echo '' > src/lib.rs \
 && cargo build --release --locked --features ocr && rm -rf src
COPY server/src ./src
# Phrases du banc de traduction, intégrées au binaire (include_str!).
COPY server/bench ./bench
RUN touch src/main.rs src/lib.rs && cargo build --release --locked --features ocr \
 && install -m 755 target/release/basketland-server /basketland-server
# Interface précompressée (.br, .gz à côté des fichiers texte), servie selon
# `Accept-Encoding` par le serveur : par le binaire lui-même, sans outil de plus.
COPY --from=builder /app/out /out
RUN /basketland-server precompress /out

# ---------------------------------------------------------------- runtime
FROM ${BASE_IMAGE} AS runner
WORKDIR /app

ENV TZ=Europe/Paris
ENV PORT=3012
# GPU NVIDIA visible du conteneur (avec --runtime=nvidia côté hôte).
ENV NVIDIA_VISIBLE_DEVICES=all
ENV NVIDIA_DRIVER_CAPABILITIES=compute,utility
# Plusieurs cartes (p. ex. RTX 5060 Ti + RTX 3060) : numérotées dans l'ordre
# du bus PCI, comme `nvidia-smi` (CUDA met sinon « la plus rapide » en 0),
# et TOUT le travail (Ollama, Whisper)
# sur la carte 0 seulement. `CUDA_VISIBLE_DEVICES=1`
# choisit l'autre carte ; vide, toutes les cartes sont visibles.
ENV CUDA_DEVICE_ORDER=PCI_BUS_ID
ENV CUDA_VISIBLE_DEVICES=0
# Mémoire : deux zones d'allocation au plus par processus (serveur et
# workers Python) au lieu d'une par cœur et par fil — la glibc gardait sinon
# des centaines de Mo réservés et jamais rendus.
ENV MALLOC_ARENA_MAX=2

# OCR du bandeau de score : libtesseract5 (dans la base) avec le modèle de
# langue `eng.traineddata` 4.0.0_best_int, celui que lisait tesseract.js (paquet
# npm @tesseract.js-data/eng 1.0.0, publié par jsDelivr). Téléchargé ici avec
# son empreinte sha256 : le build échoue si le fichier change.
ADD --checksum=sha256:45b4cb346724ac1774f1c36f42f182b887bcdb28ebe63e6fff90ac41f3fcff91 \
    https://cdn.jsdelivr.net/npm/@tesseract.js-data/eng@1.0.0/4.0.0_best_int/eng.traineddata.gz \
    /usr/share/basketland/tessdata/eng.traineddata.gz
RUN gunzip /usr/share/basketland/tessdata/eng.traineddata.gz
# Un seul fil OpenMP : l'analyse est une tâche de
# fond en priorité basse, elle ne doit pas occuper tous les cœurs du NAS.
ENV TESSDATA_PREFIX=/usr/share/basketland/tessdata
ENV OMP_THREAD_LIMIT=1

# Doublage : DeepFilterNet 3 (binaire autonome, modèle inclus, processeur)
# retire la foule des extraits de voix avant le clonage (scripts/voice_worker.py).
# Version et empreinte fixées : le build échoue si le fichier change.
ADD --chmod=755 --checksum=sha256:70775e251eee44c0f2451a1e833326cf8bcbbe304d3e7cd12851e6fce72ef7da \
    https://github.com/Rikorose/DeepFilterNet/releases/download/v0.5.6/deep-filter-0.5.6-x86_64-unknown-linux-musl \
    /usr/local/bin/deep-filter

# Services embarqués (Ollama, Whisper, voix du doublage) : dans l'image de base, démarrés
# à la demande, jamais exposés hors du conteneur. Modèles téléchargés au
# premier usage dans /data/models (volume persistant), jamais dans l'image.
COPY --from=rust /basketland-server /usr/local/bin/basketland-server

# Interface : export statique de Next (précompressé), servi par le serveur Rust.
# D8 : `out/` et le worker appartiennent à root (lecture seule pour `node`) : un
# serveur compromis ne peut pas réécrire l'interface ni le script qu'il lance.
COPY --from=rust /out ./out
ENV BL_STATIC_DIR=/app/out
COPY scripts/whisper_worker.py scripts/voice_worker.py scripts/bench_voice.py ./scripts/
RUN chmod -R go-w,a+rX /app/out /app/scripts
# Récupération d'accès : docker exec -it basketland basketland-server reset-password <identifiant>  (mot de passe demandé)
COPY --chmod=755 docker-entrypoint.sh /usr/local/bin/docker-entrypoint.sh
RUN mkdir -p /data && chown node:node /data
VOLUME ["/data"]

# Version affichée en bas de la page Paramètres (commit et date de
# l'image, passés par la CI) : pour vérifier qu'un serveur tourne bien sur la
# dernière image. En fin d'étage : un nouveau commit ne refait aucune couche lourde.
ARG GIT_SHA=
ARG BUILD_DATE=
ENV APP_COMMIT=$GIT_SHA APP_BUILT_AT=$BUILD_DATE

# Pas de `USER node` ici : l'entrypoint démarre en root pour rendre le volume
# /data à `node` (le chown du build est perdu au montage), puis lâche les
# privilèges via setpriv avant de lancer le serveur.
EXPOSE 3012

HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
  CMD ["basketland-server", "health"]

# tini (PID 1) récupère les processus enfants terminés (workers, ffmpeg).
ENTRYPOINT ["tini", "--", "docker-entrypoint.sh"]
# Le serveur Rust écoute sur PORT (3012) et sert tout : API, files médias,
# cron et interface (`BL_STATIC_DIR`). Plus de Node dans l'image.
CMD ["basketland-server"]
