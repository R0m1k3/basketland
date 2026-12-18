#!/bin/sh
# Un volume monté sur /data REMPLACE le répertoire de l'image : le
# `chown node:node` fait au build est perdu. Sur Unraid, le dossier hôte
# appartient souvent à root (ou à nobody:users), et l'utilisateur `node`
# (uid 1000) ne peut alors ni créer ni ouvrir la base SQLite
# (« unable to open database file »).
#
# Le conteneur démarre donc en root, rend /data à `node`, puis lâche les
# privilèges avant de lancer l'application. Lancé avec `--user`, il ne
# touche à rien et démarre directement.
set -e

DATA="${DATA_DIR:-/data}"

if [ "$(id -u)" = "0" ]; then
  mkdir -p "$DATA"
  # Ne parcourt PAS le volume à chaque démarrage (des dizaines de milliers de
  # fichiers sur Unraid) : la racine de /data est rendue à `node` (non récursif),
  # et le contenu seulement tant que le fichier repère .owner-fixed n'existe pas
  # (première fois, ou volume venu d'une ancienne image qui tournait en root).
  # Fichiers déposés à la main en root plus tard : `chown -R node:node` sur
  # l'hôte, ou supprimer .owner-fixed pour refaire la passe complète.
  MARK="$DATA/.owner-fixed"
  if [ ! -e "$MARK" ]; then
    chown -R node:node "$DATA"
    : > "$MARK"
    chown node:node "$MARK"
  elif [ -n "$(find "$DATA" -maxdepth 0 \( ! -user node -o ! -group node \) -print)" ]; then
    chown node:node "$DATA"
  fi
  # setpriv garde HOME=/root : Ollama y chercherait sa clé (~/.ollama/id_ed25519)
  # et Python son cache, dans un dossier interdit à `node`.
  export HOME=/home/node
  exec setpriv --reuid=node --regid=node --init-groups "$@"
fi

exec "$@"
