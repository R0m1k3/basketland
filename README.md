# BasketLand

Application web de replays NBA, conteneurisée pour Unraid : calendrier complet en heure de Paris, replays vidéo en streaming, statistiques de match et de joueurs, et **sous-titres français synchronisés** sur l'audio original de la vidéo.

> **Statut : fonctionnel.** Calendrier, replays, statistiques et VF française sont opérationnels. La spécification d'origine (historique, en partie dépassée) est archivée dans [`docs/archive/SPEC.md`](docs/archive/SPEC.md) ; ce README décrit l'état actuel.

## Ce que fait l'application

| Fonctionnalité | Détail |
|---|---|
| **Calendrier NBA** | Tous les matchs, à venir et terminés, regroupés par date et affichés en **heure de Paris** (Europe/Paris, gestion automatique de l'heure d'été). |
| **Replays** | Streaming HLS des matchs terminés, sans téléchargement, depuis les sources de replays publiques. |
| **Statistiques** | Section « Statistiques du match » affichée **uniquement** quand le match est terminé : boxscore des deux équipes, lignes de chaque joueur (MIN, PTS, FG, 3PT, FT, REB, AST, TO, STL, BLK, OREB, DREB, PF, ±), leaders du match. |
| **VF française synchronisée** | Sous-titres en français calés sur la vidéo, générés à partir du play-by-play et alignés sur l'audio original. Export WebVTT. Ajustement manuel du décalage possible. |
| **Classement** | Classement NBA par conférence. |
| **Diffusion en France** | Sur chaque match : **beIN SPORTS** (avec la chaîne pour les matchs à venir, direct ou différé), lu dans le guide des programmes public [XMLTV Fr](https://xmltvfr.fr) toutes les 4 h, et **Prime Video** (matchs dont Prime Video est diffuseur chez ESPN, matchs joués en Europe). Le guide couvre environ 5 jours : la chaîne d'un match apparaît dans les jours qui précèdent, et reste affichée une fois le match joué. `BL_TV_GUIDE_URL` : autre guide XMLTV (vide : désactivé). |
| **NBA Cup** | Fond doré pour les matchs du tournoi partout dans l'application, et onglet `/nba-cup` : matchs à venir, résultats, classements des groupes (reconstitués d'après les rencontres) et phase finale (quarts, demies, finale, « à déterminer » tant que l'affiche n'est pas connue). L'onglet ne montre que la saison en cours : il repart de zéro chaque saison. |
| **Euroleague** | Onglet `/euroleague` : deux prochaines journées (heure de Paris), résultats des deux dernières journées et classement officiel (zones playoffs et play-in, forme sur 5 matchs). Données lues dans l'API publique de l'Euroleague (`api-live.euroleague.net`), gardées 10 min en cache ; si l'API ne répond pas, le dernier état connu reste affiché. |
| **Page équipe** | `/equipes/[abbr]` : prochain match, derniers résultats, replays disponibles et bilan de la saison. Les noms d'équipes de la fiche match y mènent. |

## Architecture

```
basketland-server (Rust) ── port 3012 : API, files médias, cron, SQLite (/data/basketland.db)
        │                  sert aussi l'interface : export statique Next.js 15
        │                  (React, TypeScript, Tailwind) dans out/
        │
        ├── API ESPN            matchs, calendrier, boxscores, play-by-play
        ├── basketball-video    découverte des replays
        ├── ok.ru (HLS / MP4)   résolution du flux, proxy segmenté, cache de blocs MP4
        ├── XMLTV Fr, Prime FR  chaînes de diffusion en France
        ├── API Euroleague      onglet Euroleague
        │
        └── dans le conteneur (traduction des commentaires, voir plus bas)
              ├── ffmpeg + OCR (Tesseract)   audio, calage du chrono du bandeau
              ├── Parakeet v3 / Whisper      transcription de l'audio anglais
              └── Ollama (Hy-MT3 7B)         traduction en français
```

- **Serveur en Rust** ([`docs/migration-rust.md`](docs/migration-rust.md)) : le binaire `server/` sert toutes les API et l'interface (fichiers statiques produits par Next) ; plus de Node.js dans l'image.
- **Aucun service externe à maintenir** : une seule image Docker, SQLite dans le volume `/data`.
- **Deux chaînes de VF** : la VF « à règles » (play-by-play ESPN → phrases, `sync-subtitles`) est un générateur déterministe, **sans LLM**. La **traduction des commentaires** (la VF affichée par défaut) transcrit l'audio avec Parakeet v3 ou Whisper puis traduit avec un modèle local (Ollama : Hy-MT3 7B par défaut) : elle demande une carte NVIDIA (ou un processeur très patient) et se désactive avec `COMMENTARY_DISABLED=1` ; le reste de l'application n'en dépend pas.
- **Le proxy vidéo re-résout le flux à chaque requête** : les URL de stream signées expirent, elles ne sont jamais stockées.

## Déploiement sur Unraid

L'API GraphQL d'Unraid ne sait pas *créer* de conteneur (elle sait seulement démarrer/arrêter/redémarrer un conteneur existant) : aucune mutation `createContainer` n'existe. Trois chemins possibles : docker compose (recommandé), une commande `docker run` ou l'interface web.

### Prérequis : la carte NVIDIA

La traduction des commentateurs (Parakeet + Hy-MT3) tourne **dans le
conteneur**, sur la carte graphique. Une seule fois sur le NAS :

1. **Apps** → installer le plugin **Nvidia Driver** (ich777), choisir la
   dernière version du pilote, redémarrer le NAS.
2. Vérifier dans **Terminal** : `nvidia-smi` doit afficher la carte.

Sans carte NVIDIA, tout fonctionne aussi, mais la traduction tourne sur le
processeur (bien plus lente : plusieurs heures par match).

**Plusieurs cartes** (p. ex. RTX 5060 Ti + RTX 3060) : par défaut, tout le
travail (Ollama, Parakeet/Whisper) tourne sur **la carte 0**, au sens de `nvidia-smi`
(ordre du bus PCI). Variable `CUDA_VISIBLE_DEVICES` : `0` par défaut, `1` pour
l'autre carte, vide pour les laisser toutes visibles. **Une carte chacun**
(recommandé avec deux cartes : le modèle de traduction a la sienne en entier
et ne déborde pas en RAM) : `CUDA_VISIBLE_DEVICES: '0,1'`,
`OLLAMA_CUDA_DEVICE: '0'`, `WHISPER_CUDA_DEVICE: '1'`. Le journal
`[commentaires] Ollama embarqué prêt (GPU, carte 0, contexte 8192)` et
`[ollama] <modèle> : X Go sur la carte / Y Go (100 %)` confirment où tourne
chacun.

### Recommandé — docker compose

Avec le plugin **Compose Manager** (Apps → « Docker Compose Manager ») :
**Docker → Compose → Add New Stack**, nom `basketland`, puis **Edit Stack**,
collez le fichier ci-dessous et **Compose Up**. Le `docker-compose.yml` du
dépôt ajoute les variables facultatives (`INGEST_TOKEN`, `MINIMAX_API_KEY`). En ligne de commande, `docker compose up -d` dans le
dossier du fichier fait la même chose.

```yaml
services:
  basketland:
    image: ghcr.io/r0m1k3/basketland:latest
    container_name: basketland
    restart: unless-stopped
    runtime: nvidia
    ports:
      - '3012:3012'
    environment:
      TZ: Europe/Paris
      NVIDIA_VISIBLE_DEVICES: all
      # Cartes visibles (numéros `nvidia-smi`), s'il y en a plusieurs ;
      # avec deux cartes : une pour la traduction, une pour la transcription.
      CUDA_VISIBLE_DEVICES: '0,1'
      OLLAMA_CUDA_DEVICE: '0'
      WHISPER_CUDA_DEVICE: '1'
    volumes:
      - /mnt/user/appdata/basketland:/data
```

> **Contrôle de santé** : l'image a le sien (`basketland-server health`, qui interroge
> `/api/health` sur `BL_LISTEN_HOST` et `PORT`). Le `docker-compose.yml` du dépôt déclare
> le même contrôle, c'est donc équivalent : gardez-le tel quel ou retirez le bloc. Un
> ancien contrôle `node -e "fetch(...)"` ne fonctionne plus (Node n'est plus dans
> l'image) : le remplacer par `['CMD', 'basketland-server', 'health']`. Le compose manager
> d'Unraid garde sa propre copie du fichier
> (`/boot/config/plugins/compose.manager/projects/basketland/`) : elle ne suit pas ce
> dépôt, à corriger dans **Docker → Compose → basketland → Edit Stack**. Raison d'un
> échec : `docker inspect --format '{{json .State.Health}}' basketland`.

### Option A — une commande `docker run`

Dans **Unraid → Terminal**, collez :

```bash
mkdir -p /mnt/user/appdata/basketland && \
docker run -d \
  --name basketland \
  --restart unless-stopped \
  --runtime=nvidia \
  -e NVIDIA_VISIBLE_DEVICES=all \
  -p 3012:3012 \
  -e TZ=Europe/Paris \
  -v /mnt/user/appdata/basketland:/data \
  ghcr.io/r0m1k3/basketland:latest
```

> **Mémoire du NAS protégée sans réglage** : une traduction ne
> démarre que s'il reste au moins 1,5 Go (ou 12 % de la RAM) de libre sur le
> NAS, et s'interrompt sous 400 Mo (ou 4 %) — ses processus s'arrêtent, il
> reprend plus tard (`[mémoire] …` dans le journal). Si la mémoire manque
> malgré tout, le noyau arrête d'abord Whisper ou Ollama, jamais
> les services du NAS. `MEM_GUARD=0` désactive l'attente et l'interruption.

> `--runtime=nvidia` et `NVIDIA_VISIBLE_DEVICES=all` donnent la carte au
> conteneur. Parakeet, Whisper et Ollama sont **dans l'image** : rien d'autre à
> installer. Au premier match traduit, les modèles sont téléchargés dans
> `/mnt/user/appdata/basketland/models` (~2,5 Go pour Parakeet, ~8,7 Go
> pour Hy-MT3 7B Q8_0) puis réutilisés.

> Les droits du volume sont gérés automatiquement : au démarrage, le
> conteneur rend `/data` à l'utilisateur `node` (uid 1000) puis lâche les
> privilèges root. Aucun `chown` manuel n'est nécessaire, même si le dossier
> hôte appartient à `root` ou à `nobody:users`.

L'image est **publique** : aucun jeton n'est nécessaire. Le premier
tirage télécharge l'image (une à deux minutes), puis le conteneur démarre.

Vérification :

```bash
docker logs -f basketland          # doit afficher « Ready »
curl -s http://localhost:3012/api/health   # {"ok":true}
```

Puis l'application est accessible sur `http://<IP-DU-NAS>:3012`.

> Si le port 3012 est déjà pris sur le NAS, remplacez `-p 3012:3012` par
> `-p 3013:3012` et accédez à `http://<IP-DU-NAS>:3013`.

### Option B — l'interface web

Dans Unraid : **Docker → Add Container**

| Champ | Valeur |
|---|---|
| Name | `basketland` |
| Repository | `ghcr.io/r0m1k3/basketland` |
| Repository : Access Token | *(vide — l'image est publique)* |
| Network Type | `bridge` |
| Port (HTTP) | `3012` |
| Variable d'environnement | `TZ` = `Europe/Paris` |
| Variable d'environnement | `NVIDIA_VISIBLE_DEVICES` = `all` |
| Variable d'environnement (plusieurs cartes) | `CUDA_VISIBLE_DEVICES` = `0` (numéro `nvidia-smi` de la carte à utiliser) |
| Variable d'environnement (deux cartes, une chacun) | `CUDA_VISIBLE_DEVICES` = `0,1`, `OLLAMA_CUDA_DEVICE` = `0`, `WHISPER_CUDA_DEVICE` = `1` |
| Extra Parameters (vue avancée) | `--runtime=nvidia` |
| Path / Volume | `/mnt/user/appdata/basketland` → `/data` |

Puis **Apply**.

### Image

L'image est construite automatiquement par GitHub Actions à chaque push sur `main` :

```
ghcr.io/r0m1k3/basketland:latest
```

Une seule image : l'application, Ollama 0.40.24 (CUDA 12), Parakeet
(onnx-asr, ONNX Runtime GPU 1.26) et Whisper (faster-whisper 1.2.1,
CTranslate2 4.9.4). Le worker de voix du doublage (Reverb-TTS, `/opt/voice`) vient en plus.
Au démarrage, les modèles retirés restés dans `/data/models` (Qwen3-TTS, Fish
S2 Pro, l'ancien Parakeet v2, empreintes vocales, cache `hf/xet`, Hunyuan-MT 7B
de 2025 sauf si `TRANSLATE_MODEL` le demande) sont effacés (`[serveur] modèles
retirés … effacés` dans le journal) ; les pistes doublées (`/data/dub`) et le
modèle de voix (`/data/models/voice`) sont conservés.

**VF doublée** (voix de synthèse françaises), **à la demande seulement** :
le bouton « Demander la VF doublée » de la fiche du match lance le doublage de
cette vidéo, jamais automatiquement (la traduction est demandée d'abord si elle
manque). Le doublage utilise [Reverb-TTS](https://huggingface.co/software-mansion/Reverb-TTS)
de Software Mansion (CC BY-NC 4.0, usage non commercial). Dans **Paramètres →
Traduction et voix → Voix du doublage**, un administrateur choisit le mode
des prochaines pistes et peut [écouter le duo français](public/duo-francais.mp3).

- **Commentateurs du match** est le mode par défaut. Pour chacun
  des quatre locuteurs au maximum, le serveur cherche un extrait de 3 à 12 s.
  [Whisper Tiny](https://huggingface.co/Systran/faster-whisper-tiny) en vérifie
  la transcription sur le processeur (environ 78 Mo au premier téléchargement).
  Seul le modèle est téléchargé, l’audio reste sur le serveur. Si l’extrait est
  muet, saturé ou mal transcrit, le serveur essaie jusqu’à quatre passages
  distincts de cette personne. Si l’un des deux premiers commentateurs n’a
  pas encore d’extrait utilisable, le doublage attend la suite de la traduction.
  À la reprise, il cherche à nouveau la voix de chaque commentateur qui avait
  dû emprunter celle d’un autre. En dernier recours, il réutilise un clone
  du même match en privilégiant les voix déjà utilisées et l’empreinte
  la plus proche. Si la traduction se termine sans aucun extrait exploitable, la VO et
  les sous-titres restent disponibles. Obtenir l’autorisation des personnes
  avant de reprendre leur timbre.
- **Duo français** utilise directement les voix féminine et masculine fournies
  avec le modèle. Aucun extrait de clonage n’est prélevé. Le premier locuteur
  reçoit la voix masculine, le deuxième la voix féminine, puis elles alternent.
  Si la transcription ne distingue qu’un locuteur, on entend une seule voix.
- **Voix MiniMax** utilise des voix du catalogue MiniMax, plus vives
  ([extrait](public/voix-minimax.mp3)), avec la clé enregistrée sur la même page.
  Le texte français des répliques est envoyé à MiniMax, jamais le son du match.
  La synthèse compte dans le quota du forfait (environ 3 % de la tranche de 5 h
  pour 90 s de commentaire dense) : une fois le quota épuisé, le doublage se met en
  pause, la fiche du match indique l’heure de reprise et la suite se fait seule.
  Un redémarrage du serveur vide la file : relancer alors la demande, les
  passages déjà doublés sont gardés.

Sous **Prononciation des noms**, on peut écouter un nom avant d’enregistrer
sa lecture. **Écouter les suggestions NBA** permet de comparer, avec les deux
voix, la lecture initiale puis une proposition. Les extraits sont inclus
dans l’application. Ajouter un nom ou les noms absents, puis enregistrer.
Pour sa propre suggestion, choisir le nom et la voix, puis **Générer l’essai**.
Le serveur utilise son processeur et peut télécharger le modèle à la première
utilisation. L’essai laisse les pistes et les réglages enregistrés intacts.

Le choix reste attaché à la piste quand la génération reprend. Les questions,
les exclamations et les suspensions de la VO guident la ponctuation envoyée
à Reverb. Les nouvelles répliques gardent le même niveau sonore cible,
y compris sur les actions fortes et aux changements de voix. Pour corriger
une ancienne piste mêlant clones et voix prédéfinies, choisir **Commentateurs
du match** puis **Refaire la VF doublée** sur la fiche du match. Cette action
conserve les sous-titres existants.

Sur le web et Android TV, le son du match reste à 30 % du volume choisi
pendant la VF et remonte progressivement après une demi-seconde de pause.
Dans le lecteur web, **Son de la salle** permet de choisir 15 %, 30 % ou 50 %.
Le public et les commentaires d’origine partagent la même piste. Ce réglage
agit aussi sur les anciennes VF. Sans VF disponible, la VO reprend au volume choisi.

Le doublage utilise la carte de Whisper (`WHISPER_CUDA_DEVICE`) et peut
suivre les sous-titres du même match dès sa première publication. Cela nécessite
Whisper Turbo embarqué, deux GPU distincts configurés par numéro et au moins
11 Gio de mémoire dont 8 Gio libres sur la carte de Whisper au contrôle par
`nvidia-smi`. Sinon la traduction garde la priorité. Le bilan de
chaque match (vitesse, voix clonées, reprises vocales retenues, échecs) est dans
Paramètres. Voir les [essais de traduction et de voix](docs/qualite-vf.md)
pour les mesures, les limites et la méthode de vérification.

**Mises à jour légères** : les couches lourdes (système, Ollama, Python et
CUDA) sont dans une image de base (`Dockerfile.base`) reconstruite seulement
quand elle change. Une nouvelle version de l'application ne change que les
dernières couches (serveur, interface : ~100 Mo) : le NAS garde le reste. Le
tout premier tirage après ce changement télécharge encore la base une fois.

L'image est **publique** : aucun jeton n'est nécessaire sur le NAS, Unraid la
tire directement. (Le dépôt GitHub et le paquet GHCR sont publics, comme les
autres dépôts et paquets du compte.)

### Mettre à jour le conteneur

L'image est reconstruite et republiée automatiquement par la CI à chaque
push sur `main`. Pour reprendre la nouvelle version sur le NAS :

**Avec docker compose** : **Docker → Compose → basketland → Update Stack**,
ou dans **Terminal** :

```bash
cd /boot/config/plugins/compose.manager/projects/basketland && \
docker compose pull && docker compose up -d && docker image prune -f
```

Si vous changez des variables (p. ex. `CUDA_VISIBLE_DEVICES`), modifiez
d'abord le fichier par **Edit Stack** : c'est la copie du Compose Manager
qui compte, pas celle du dépôt.

**Avec `docker run`** :

```bash
docker pull ghcr.io/r0m1k3/basketland:latest && \
docker stop basketland && docker rm basketland && \
docker run -d --name basketland --restart unless-stopped \
  --runtime=nvidia -e NVIDIA_VISIBLE_DEVICES=all \
  -p 3012:3012 -e TZ=Europe/Paris \
  -v /mnt/user/appdata/basketland:/data \
  ghcr.io/r0m1k3/basketland:latest
```

Le volume `/data` (base SQLite, jeton, cache, modèles de traduction) est conservé : `docker rm`
sans `-v` ne touche pas au dossier hôte.

Après une mise à jour, `docker image prune -f` supprime les anciennes
versions de l'image (sinon chacune reste sur le disque du NAS).

### Revenir à une version précédente

Chaque image publiée depuis `main` porte aussi l'étiquette `sha-<commit>`
(7 premiers caractères du commit, visibles dans l'historique GitHub ou sur la page
du paquet GHCR). Pour revenir en arrière, relancer le conteneur avec cette étiquette
à la place de `latest`, par exemple `ghcr.io/r0m1k3/basketland:sha-8e4ba72` (avec compose : ligne `image:` du fichier, puis **Update Stack**).

Avant de revenir en arrière, copier le dossier `/mnt/user/appdata/basketland` :
une version récente peut avoir modifié la base, et une ancienne version ne sait
pas toujours la relire.

> Si tu as installé le conteneur via l'interface Unraid, un **Update** dans
> l'onglet Docker fait la même chose (téléchargement de la nouvelle image
> puis redémarrage), sans ligne de commande. Unraid ne propose « Update »
> qu'après sa vérification des mises à jour (« Check for Updates ») ; à
> défaut, « Force Update » dans le menu du conteneur (mode avancé).

**Vérifier la version en service** : le bas de la page Paramètres affiche
« Version <commit> · image construite le <date> ». Le commit doit être celui
du dernier merge sur `main` (onglet *Actions* du dépôt) ; sinon, le NAS tourne
encore sur l'ancienne image.

## Connexion et utilisateurs

Tout le site (pages et API) est réservé aux comptes connectés. Restent publics :
`/api/health` (healthcheck Docker, répond seulement `{"ok": true|false}` ; le détail
— base, dernières synchronisations — est dans `/api/admin/health`, réservé aux
administrateurs), `/api/ingest` (protégé par son propre jeton) et
`/api/auth/device/start|poll` (connexion d'une TV par code, voir plus bas).

- **Premier démarrage** : tant qu'aucun compte n'existe, toute page mène à
  `/setup`, qui crée le compte **administrateur** (identifiant + mot de passe de
  8 caractères minimum). Cette page disparaît ensuite.
- **Connexion** : `/login`. La session (cookie httpOnly) dure 30 jours et se
  prolonge tant qu'elle sert. 5 échecs sur un compte depuis une même adresse →
  1 minute d'attente pour ce couple adresse + compte, puis 2, 4, 8 et 15 minutes
  en cas de récidive (oublié après 24 h ou une connexion réussie) ; 20 échecs
  depuis une adresse, tous comptes confondus → la même attente pour l'adresse.
  Un tiers ne peut donc pas bloquer votre compte depuis une autre adresse.
  Deux vérifications de mot de passe au plus tournent en même temps ; au-delà
  de 3 s d'attente, la réponse est « Serveur occupé » (429).
- **TV connectée par code** : sa session n'a jamais les droits
  d'administration, même validée par un administrateur. La page `/appareil`
  affiche l'adresse IP de la TV qui demande l'accès.
- **Paramètres** (`/parametres`, icône d'engrenage en haut à droite) : chacun y
  change son mot de passe et se déconnecte, et voit en bas la version en
  service (commit et date de l'image). Un administrateur y gère aussi les
  comptes (ajout, rôle, réinitialisation du mot de passe, suppression — le
  dernier administrateur ne peut être ni supprimé ni rétrogradé).
- **Traduction en ligne (option)** : le moteur par défaut est le local
  (Ollama, Whisper). Un administrateur peut choisir MiniMax (API compatible
  OpenAI : clé et modèle dans Paramètres › « Traduction des commentaires ») ;
  jamais activé par une variable d'environnement. Le fournisseur OpenAI dédié
  est retiré : un ancien moteur « openai » passe en « local » au démarrage et
  la clé OpenAI enregistrée est effacée (la clé MiniMax est conservée).
- **Traduction d'un match** : lancée à la lecture (ou par « Sous-titrer ce
  match »), elle va jusqu'au bout, même si la vidéo est mise en pause ou la
  fiche fermée ; elle ne cède la place qu'à la lecture d'un autre match.
  « Arrêter la traduction » l'interrompt (les sous-titres déjà traduits
  restent) et la lecture ne la relance plus ; « Reprendre la traduction » la
  termine.
- **Moteur de transcription** : dans Paramètres › « Transcription des
  commentateurs », un administrateur choisit **Parakeet v3** (par défaut :
  NVIDIA `parakeet-tdt-0.6b-v3`, export ONNX `istupakov/parakeet-tdt-0.6b-v3-onnx`,
  plusieurs fois plus rapide que Whisper, ne reçoit pas la liste des joueurs :
  les noms sont corrigés ensuite par l'effectif), Whisper turbo (reçoit la
  liste des joueurs) ou Whisper large-v3 complet
  (`Systran/faster-whisper-large-v3`, environ 2 à 3 fois plus lent que turbo).
  Si la foule couvre les voix, essayer d’abord Turbo sur un extrait, puis
  comparer avec Large sur les mêmes actions. Modèle téléchargé au premier
  usage dans `/data/models/whisper`. Si Parakeet ne se charge pas (bibliothèque
  ou carte en cause), **Whisper turbo le remplace pour ce travail**
  (`[commentaires] Parakeet indisponible (…) : repli sur Whisper turbo` dans le
  journal, message dans les Paramètres), sans compter d'échec contre le match ;
  Parakeet est réessayé au travail suivant. **Revenir à Whisper** : choisir
  « Whisper turbo » dans ce menu (ou `TRANSCRIBE_MODEL=deepdml/faster-whisper-large-v3-turbo-ct2`).
  Vaut pour les prochaines traductions (« Relancer la traduction » refait une piste).
- **Moteur de traduction** : dans Paramètres › « Moteur de traduction »,
  Embarqué (Ollama, par défaut) ou MiniMax (seulement si on le choisit), et le modèle embarqué :
  **Hy-MT3 7B** de Tencent (défaut : `hf.co/tencent/Hy-MT3-7B-GGUF:Q8_0`,
  8,7 Go ; version légère `:Q4_K_M`, 5,1 Go), TranslateGemma 12B
  (`translategemma:12b`, 8,1 Go), Gemma 4 E4B, ou tout autre modèle Ollama.
  Au premier usage, BasketLand télécharge le modèle choisi. Hy-MT3 traduit
  phrase par phrase. Il reçoit le contexte du match, les joueurs cités,
  les expressions de basket repérées et jusqu’à une ligne de contexte.
  **Revenir à TranslateGemma** : le choisir dans ce menu (ou
  `TRANSLATE_MODEL=translategemma:12b` sans choix enregistré). Un ancien choix
  Hunyuan-MT 7B (2025, retiré du menu) retombe sur le modèle par défaut. Le
  choix l'emporte sur `TRANSLATE_MODEL` ; un serveur externe (`TRANSLATE_URL`)
  doit avoir le modèle installé.
- **Banc de traduction** : `docker exec -u node basketland basketland-server bench translate`
  traduit 70 phrases de commentaire NBA (`server/bench/translate_phrases.json`,
  avec l'effectif du match) par le même chemin que les matchs et affiche
  phrases/s, jetons/s, sorties invalides et noms propres gardés.
  `--details` affiche les paires anglais/français et les reprises.
  `--seed 42` fixe la graine de Hy-MT3 pour le banc uniquement.
  `--corpus validation` traduit les 30 phrases supplémentaires de
  `server/bench/translate_validation.json`, également intégrées au serveur.
  `--corpus /chemin/phrases.json` accepte une autre série au même format.
  Sans option, le banc utilise le modèle configuré.
  `--models hf.co/tencent/Hy-MT3-7B-GGUF:Q8_0,translategemma:12b` compare
  plusieurs modèles (téléchargés au besoin). À lancer quand aucune traduction
  ne tourne (même carte). Un résultat sans erreur automatique demande encore
  une relecture des actions et des décisions arbitrales.
- **Quota épuisé** (MiniMax) : la file de traduction se met en
  pause `QUOTA_PAUSE_MIN` minutes (60) au lieu
  d'enchaîner les matchs ; la fiche l'indique, et un changement de clé, de
  modèle ou de moteur lève la pause.
- **Mot de passe perdu** : depuis le NAS,

  ```bash
  docker exec -it basketland basketland-server reset-password <identifiant>
  ```

  demande le nouveau mot de passe (saisie masquée, deux fois), le redéfinit (et crée
  le compte en administrateur s'il n'existe pas), puis ferme ses sessions ouvertes.
  Sans terminal (script), le mot de passe se lit sur l'entrée standard :
  `printf '%s\n' "$MDP" | docker exec -i basketland basketland-server reset-password <identifiant>`.
  L'ancienne forme `reset-password <identifiant> <mot-de-passe>` fonctionne encore
  mais affiche un avertissement : un mot de passe en argument se voit dans la liste
  des processus et l'historique du shell.

## Sauvegarde, restauration et entretien

- **Sauvegarde quotidienne** : le serveur copie la base (`VACUUM INTO`, copie cohérente
  pendant que l'appli écrit, contrôlée par `integrity_check`) dans
  `/data/backup/basketland-AAAA-MM-JJ.db`, une par jour, **7 jours gardés**. Elle part 10 min
  après le démarrage puis est revérifiée toutes les 6 h. Dossier : `BACKUP_DIR` ;
  `BACKUP_DAILY=0` la désactive. Le dossier est dans le volume `/data` : pour survivre à la
  perte du disque, montez un second volume sur `/data/backup` (ex.
  `-v /mnt/user/backups/basketland:/data/backup`).
- **Restauration** : arrêter le conteneur, remplacer `/data/basketland.db` par la sauvegarde
  choisie, supprimer `/data/basketland.db-wal` et `/data/basketland.db-shm`, redémarrer.
- **Migrations** : la base porte un numéro de version (`PRAGMA user_version`). Chaque migration
  est une transaction. Le serveur refuse de démarrer (code 1, message dans `docker logs`)
  si une migration échoue ou si la base est plus récente que l'image : après un retour à
  une ancienne image, restaurer une sauvegarde d'avant la mise à jour.
- **Arrêt** : `docker stop` (SIGTERM) arrête le serveur en moins de 8 s ; la traduction en
  cours est interrompue sans compter d'échec et reprend au démarrage.
- **Purge quotidienne** : journal des jobs au-delà de 30 jours, caches `scoreboard:*` et
  `espn-roster:*` non rafraîchis depuis 30 jours.
- **Espace disque** : une traduction ne démarre pas s'il reste moins de `DISK_MIN_FREE_MB`
  (1024 par défaut, `0` = pas de contrôle) Mo libres dans `/data` ; elle est reprise plus tard
  (message « disque presque plein » dans l'état du match), sans compter comme un échec.

### Variables du serveur

Toutes facultatives (celles de la traduction sont dans [Traduction des commentaires](#traduction-des-commentaires)).

| Variable | Défaut | Rôle |
|---|---|---|
| `PORT` | `3012` | Port d'écoute (et du contrôle de santé). |
| `BL_LISTEN_HOST` | `0.0.0.0` | Adresse d'écoute. Le contrôle de santé s'y connecte (bouclage local si l'adresse est `0.0.0.0` ou `::`). |
| `BL_STATIC_DIR` | `/app/out` (image) | Dossier de l'export statique de l'interface ; vide : pas d'interface servie. |
| `DATA_DIR` | `/data` | Dossier des données (base, modèles, sauvegardes, journaux de travail). |
| `DB_PATH` | `$DATA_DIR/basketland.db` | Chemin de la base SQLite. |
| `BACKUP_DIR` | `$DATA_DIR/backup` | Dossier des sauvegardes quotidiennes de la base (7 jours gardés). |
| `BACKUP_DAILY` | activé | `0` : pas de sauvegarde automatique. |
| `DISK_MIN_FREE_MB` | `1024` | Espace libre minimal (Mo) pour démarrer une traduction ou une analyse vidéo ; `0` : pas de contrôle. |
| `INGEST_TOKEN` | généré dans `/data/ingest_token` | Jeton de l'API d'ingestion (`POST /api/ingest`). |
| `BL_ESPN_SITE` | API ESPN publique | Autre adresse de l'API ESPN (tests hors réseau). |
| `BL_PRIME_FR_URL` | page « diffusions » de bleublancdunk.com | Source de la liste Prime Video France ; vide : désactivée. |
| `BL_TV_GUIDE_URL` | XMLTV Fr | Guide XMLTV des chaînes beIN SPORTS ; vide : désactivé. |
| `BV_RATE_MS` | `2000` | Intervalle minimal (ms) entre deux requêtes vers basketball-video.com. |
| `HLS_WARM_START` | activé | `0` : pas de préchargement du premier segment à l'ouverture d'un replay. |
| `SEGMENT_SPLIT_PARTS` / `SEGMENT_SPLIT_MIN_KB` / `SEGMENT_SPLIT_MAX_CONN` | `4` / `256` / `18` | Segments (attendus ou préchargés) téléchargés en plages parallèles : nombre de morceaux, taille minimale du segment (Ko), connexions simultanées au plus. Le préchargement laisse toujours de quoi découper un segment attendu par le lecteur. |
| `WHISPER_LOAD_TIMEOUT_MS` | `1800000` (30 min) | Délai max de chargement d'un modèle de transcription (premier téléchargement compris). |
| `VOICE_VARIANT` | `int8` | Précision des poids téléchargés pour les voix du doublage (Reverb-TTS : `fp32`, `fp16`, `int8`, `int4`) ; modèle ≈ 1,1 Go dans `<MODELS_DIR>/voice`, téléchargé au premier usage ; le worker est `scripts/voice_worker.py` (`/opt/voice`). Poids sous licence CC-BY-NC : usage personnel. |
| `OLLAMA_PORT` | `11434` | Port de l'Ollama embarqué. |
| `TESSDATA_PREFIX` | image | Dossier des données Tesseract (OCR du chrono). |

**Journaux Docker** : le serveur écrit beaucoup au journal pendant une traduction
(`[commentaires] …`). Sans limite, le fichier de journal d'un conteneur grossit sans fin
sur le disque de Docker : bornez-le dans le compose (Docker → Compose → Edit Stack) :

```yaml
    logging:
      driver: json-file
      options:
        max-size: '10m'
        max-file: '3'
```

(ou `--log-opt max-size=10m --log-opt max-file=3` avec `docker run`, ou « Extra Parameters »
dans l'interface Unraid). Une limite ne s'applique qu'à un conteneur recréé.

## Sécurité derrière un proxy HTTPS

L'app est prévue derrière un proxy inverse HTTPS (Nginx Proxy Manager, Caddy,
Traefik…).

- **Adresse du client** : c'est celle de la connexion TCP. Les en-têtes
  `X-Forwarded-For`, `X-Real-IP` et `X-Forwarded-Proto` ne sont lus que si la
  connexion vient d'un proxy de confiance, listé dans `BL_TRUSTED_PROXIES`
  (CIDR ou adresses IPv4/IPv6, séparés par des virgules ; `none` = aucun).
  `X-Forwarded-For` est lu de droite à gauche en sautant les proxys de
  confiance. Par défaut (variable vide) : `127.0.0.0/8, ::1/128, 10.0.0.0/8,
  172.16.0.0/12, 192.168.0.0/16, fc00::/7`, soit un proxy sur le même hôte
  (pont Docker) ou sur le réseau local. Avec ce défaut, une machine du réseau
  local qui joint directement le port 3012 peut annoncer une fausse adresse :
  restreignez la liste à l'adresse du proxy, par exemple
  `BL_TRUSTED_PROXIES=172.17.0.1` (proxy sur le même hôte, pont Docker par
  défaut) ou `BL_TRUSTED_PROXIES=192.168.1.20` (proxy sur une autre machine), et
  liez le port à une seule adresse (`127.0.0.1:3012:3012` ou
  `<IP du NAS>:3012:3012`). Une entrée illisible est signalée au démarrage
  (`docker logs`) et ignorée.
- **Cookie de session `Secure`** : `BL_COOKIE_SECURE=auto` (défaut) le pose
  quand le proxy de confiance annonce HTTPS (`X-Forwarded-Proto: https`) ; `1`
  le pose toujours (la connexion en HTTP simple sur le réseau local ne marche
  plus) ; `0` jamais.
- **En-têtes** sur toutes les réponses : `X-Content-Type-Options: nosniff`,
  `X-Frame-Options: DENY`, `Referrer-Policy: same-origin`, une
  `Content-Security-Policy` (scripts et styles du site seulement, plus les
  scripts en ligne de Next ; vidéo et worker de hls.js en `blob:` ; images du
  site et en HTTPS ; aucune connexion vers un autre site ; pas d'affichage dans
  un cadre), et `Strict-Transport-Security` quand la requête est arrivée en
  HTTPS par le proxy de confiance.
- **Conteneur** : `docker-compose.yml` active `no-new-privileges` et donne,
  en commentaire, les capacités à garder avec `cap_drop: [ALL]` (à essayer
  sur le NAS avant de les activer).

## Application Fire TV

Le dossier `android/` contient l'application Fire TV (`app.basketland`), entièrement
native (Kotlin, Jetpack Compose for TV, Media3) : plus de page web à l'intérieur.
Elle n'appelle que l'API JSON du conteneur (`https://land.vonrodbox.eu/api/…`) avec
sa propre session (cookie `bl_session`, gardé 30 jours). Écrans : connexion par
code, accueil (replays en rangées), calendrier jour par jour, fiche match (VO, VF
sous-titrée, VF doublée quand elle est prête, reprise), lecteur intégré,
classement NBA, Euroleague. L'administration (réglages, lancer une traduction ou un
doublage) reste sur le site. Les scores sont toujours affichés. Conception :
`docs/superpowers/specs/2026-12-19-firetv-native-design.md`.

- **Télécharger** : Paramètres › Mes appareils › « télécharger l'APK », ou
  `https://github.com/R0m1k3/basketland/releases/latest/download/basketland.apk`.
- **Fire TV Cube / Fire TV** : installer l'application *Downloader* (Amazon
  Appstore), puis Paramètres › Ma Fire TV › Options pour les développeurs ›
  Installer des applications inconnues › Downloader : activé. Dans Downloader,
  saisir l'URL ci-dessus.
- **TV TCL / Google TV / Android TV** : même principe avec *Downloader* (Play
  Store) ; autoriser les sources inconnues pour Downloader dans Paramètres ›
  Système › Sécurité (ou Applications › Accès spéciaux).
- **Autre voie** : `adb connect <ip-de-la-tv>` puis `adb install basketland.apk`.
- **Mises à jour** : à chaque ouverture, l'appli cherche la dernière Release
  `android-v*` sur GitHub et propose de l'installer (« Plus tard » : silence d'un
  jour, l'entrée « Mise à jour » du menu reste orange). L'empreinte SHA-256 donnée
  par GitHub est contrôlée avant l'installation. La première fois, la Fire TV
  demande d'autoriser BasketLand : Ma Fire TV, Options pour les développeurs,
  Installer des applis inconnues.

**Connexion de la TV par code** : sur la TV, l'écran de connexion affiche un code
(`ABCD-EFGH`). Sur un téléphone ou un ordinateur déjà connecté, ouvrir
`/appareil`, saisir le code, vérifier le nom de l'appareil, puis « Autoriser » :
la TV se connecte toute seule. Le code vaut 10 minutes et ne sert qu'une fois ;
5 codes faux bloquent 1 minute. Paramètres › Mes appareils liste les sessions
ouvertes (navigateurs, TV) et permet de les déconnecter.

**À la télécommande** : la croix déplace le focus (cadre orange), OK valide.
Le menu de gauche mène à Accueil, Calendrier, Classement, Euroleague, Déconnexion.
Dans le lecteur : OK = pause et commandes, ←/→ = 10 s (appuis réunis en un seul
saut ; appui long : 30 s puis 60 s), ↑/↓ = commandes, Menu (☰) = réglages, Retour =
fermer les réglages, puis les commandes, puis revenir à la fiche (la position est
gardée pour « Reprendre »). Réglages : version (VO, VF sous-titrée, VF doublée), son
de la salle sous la voix française, qualité (Auto : 720p au plus ; 1080p au choix),
taille, position et décalage des sous-titres, vitesse. Ils sont gardés d'un match à
l'autre, sauf la vitesse.

**Publier une version** (CI `.github/workflows/android.yml`) : pousser un tag
`android-vX.Y.Z` ; la CI construit l'APK signé et crée la Release. La clé de
signature est dans les secrets du dépôt (`ANDROID_KEYSTORE_B64`,
`ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`) ; la perdre obligerait à
désinstaller l'appli partout. Construire en local : JDK 17 + SDK Android, puis
`cd android && ./gradlew assembleDebug`.

## Synchronisation des données

Les matchs, statistiques et replays sont récupérés par jobs. Le premier
lancement se fait manuellement :

```bash
# Dans le conteneur (ou via l'API d'ingestion)
curl -X POST http://localhost:3012/api/ingest \
  -H "Authorization: Bearer <INGEST_TOKEN>" \
  -H 'Content-Type: application/json' \
  -d '{"jobs":["sync-schedule","sync-stats","sync-videos"]}'
```

| Job | Rôle |
|---|---|
| `sync-schedule` | Calendrier : matchs à venir et récents (7 jours avant / après). |
| `sync-season` | Saison complète, mois par mois. |
| `sync-stats` | Boxscores, joueurs, leaders et play-by-play des matchs terminés. |
| `sync-videos` | Découvre les replays sur basketball-video.com (toutes les 20 min ; un match fini depuis moins de 12 h est revérifié à chaque passage, les autres toutes les 2 h). La fiche d’un match terminé lance aussi une recherche à l’ouverture et se met à jour seule dès que le replay est trouvé. |
| `sync-subtitles` | Régénère la VF française et recalcule la synchronisation. |

Le jeton d'ingestion est soit défini par la variable d'environnement
`INGEST_TOKEN`, soit généré automatiquement dans `/data/ingest_token`.

### Calibration automatique de la VF

La synchronisation se fait **toute seule**, en tâche de fond, dès que le
replay d'un match (terminé depuis moins de 10 jours) est disponible. Chaque
analyse (3 à 6 min) télécharge le flux en haute qualité et sollicite fort le
processeur, ce qui ferait geler une lecture en cours : elle **se met en
pause tant que quelqu'un regarde une vidéo** et reprend ensuite.
`COMMENTARY_NIGHT_WINDOW=2-6` la limite à la nuit (2 h à 6 h). L'état est affiché sous le lecteur
(« Synchro automatique en cours · 34 % », « VF calée », « Synchro estimée »…).

Le replay coupe une trentaine de minutes de contenu : le décalage entre le
temps réel du match et la position dans la vidéo n'est donc pas uniforme.
L'application le calcule en trois temps :

1. **Ancres** — le bandeau de score est d'abord **localisé** sur quelques
   images (sa position change selon le diffuseur), puis le chrono et la
   période y sont lus par OCR (`tesseract.js`) sur toute la vidéo et recoupés
   avec le play-by-play ESPN. Résultat : des points de calage
   `(période, chrono) → position vidéo` répartis sur les quatre quarts.
2. **Interpolation** — entre deux ancres, le temps de jeu avance à vitesse
   réelle, les temps morts sont comprimés.
3. **Réglage manuel** — si la VF reste décalée, le panneau « La VF est
   décalée ? » sous le lecteur permet de la décaler de ±0,5 à ±5 s, ou
   d'indiquer le chrono affiché à l'écran (« Q2 7:43 ») pour caler la VF à
   cet instant.

Un replay encore en **qualité mobile** (ok.ru n'a pas fini de produire le
HD : il est alors lu en MP4) n'est pas analysé automatiquement — l'image est
trop petite pour lire le chrono. L'analyse part dès que le HD est disponible.
En cas d'échec, les tentatives automatiques sont espacées (1 h, 4 h, 16 h,
24 h).

| Variable | Défaut | Rôle |
|---|---|---|
| `INGEST_TOKEN` | généré dans `/data/ingest_token` | Jeton d'accès à `POST /api/ingest` et aux jobs de synchronisation. |
| `SYNC_WRITE_ORIGINS` | vide | Origines autorisées à modifier la calibration depuis le navigateur, séparées par des virgules (ex. `192.168.1.16,http://nas.local:3012`). **Vide = seule l'origine du serveur est autorisée** (l'en-tête `Host`) : c'est ce qui bloque le CSRF en configuration par défaut. Une origine différente est refusée en 403. |
| `ANALYSIS_MIN_INTERVAL_MS` | `900000` (15 min) | Délai minimum entre deux analyses automatiques d'un même match. Une analyse coûte 5 à 8 min de CPU : ce garde-fou évite de saturer le NAS. |
| `ANALYSIS_MAX_PARALLEL` | `1` | Nombre d'analyses simultanées. |
| `ANALYSIS_TIMEOUT_MS` | `5400000` (90 min) | Durée maximale d'une analyse : au-delà, elle passe en échec et la file continue. |
| `OCR_DISABLED` | — | `1` désactive la phase OCR. |
| `OCR_STEP_SEC` | `105` | Pas du balayage grossier du chrono à l'écran (un affinage suit là où les ancres manquent). |
| `SEGMENT_CACHE_MB` | `192` | Cache mémoire des segments vidéo (0 le désactive). Les segments **à venir** de chaque lecture sont gardés en priorité, les segments déjà lus partent les premiers. 90 s de 1080p pèsent ~70 Mo. |
| `PREFETCH_AHEAD_SEC` | `90` | Avance du préchargement côté serveur, en secondes de vidéo au-delà du dernier segment demandé par le lecteur (lui-même garde 90 à 180 s d'avance). Bornée à 30 segments et à 60 % du cache. Le préchargement suit la qualité réellement lue. 0 le désactive. |
| `PREFETCH_CONCURRENCY` | `3` | Segments préchargés en parallèle depuis ok.ru (1 à 8), en plus de ceux que le lecteur demande. |
| `SEGMENT_STALL_MS` | `5000` | Un téléchargement ok.ru qui ne reçoit plus un octet pendant ce délai (ou dont les en-têtes tardent 1,6 fois plus) est coupé et repris là où il s'était arrêté, sur une connexion neuve, sans que le lecteur voie la coupure. Avant, une connexion bloquée gelait la lecture jusqu'à 60 s. |
| `SEGMENT_RETRIES` | `4` | Reprises au plus par segment (blocage, coupure, erreur réseau ou 5xx ; une signature expirée déclenche en plus une nouvelle résolution du flux). |
| `MP4_PROXY_CACHE` | `1` | Replays encore en MP4 seul (pas de HLS) : fichier servi par blocs de 1 Mo, avec cache et lecture anticipée sur plusieurs connexions (un seul flux bridé par ok.ru hachait la lecture). `0` : ancien relais direct. |
| `MP4_CACHE_MB` | `256` | Cache mémoire des blocs MP4 (32 à 8192) ; doit dépasser la lecture anticipée. |
| `MP4_QUALITY` | `hd` | Qualité MP4 maximale (`full` 1080p ≈ 6 Mb/s, `hd` 720p ≈ 3,5 Mb/s, `sd` 480p ≈ 1,5 Mb/s…) : ok.ru bride chaque connexion à ≈ 2 Mb/s, le 1080p gelait au moindre ralentissement. |
| `VIDEO_CACHE_IDLE_MIN` | `5` | Sans lecture depuis ce nombre de minutes, les caches vidéo (segments et blocs MP4) sont vidés et leur mémoire rendue au système. `0` : jamais. |
| `MP4_PARALLEL` | `12` | Blocs MP4 téléchargés en même temps pour la lecture anticipée (1 à 32), toujours dans l'ordre de lecture : dès qu'un bloc arrive, le premier bloc manquant part. Le bloc attendu par le lecteur passe devant ; au début d'une lecture ou après un saut, les 3 premiers blocs sont téléchargés chacun en 4 morceaux parallèles (≈ 1 s au lieu de 4). |
| `MP4_READAHEAD_BLOCKS` | `48` | Blocs de 1 Mo lus d'avance (0 à 256 ; 48 ≈ 110 s en 720p). |
| `FFMPEG_PATH` | `ffmpeg` | Chemin du binaire ffmpeg. |
| `DISABLE_CRON` | — | `1` désactive les jobs internes. |

## Traduction des commentaires

Les sous-titres français affichés sur le lecteur sont la **traduction de ce
que disent les commentateurs** du replay, produite entièrement en local, **dans
le conteneur**, sur la carte NVIDIA : faster-whisper (transcription) et
Ollama (traduction) sont embarqués dans l'image, démarrés à la demande par
l'application au premier besoin d'un travail, puis arrêtés à la fin. Modèles
téléchargés au premier usage dans `/data/models`. Pour utiliser plutôt des
serveurs externes (speaches, Ollama), définir `TRANSCRIBE_URL` /
`TRANSLATE_URL`.

```
on ouvre un match → travail lancé aussitôt, à partir de la position de lecture :
pour chaque tronçon de 2 min (le passage regardé d'abord, puis la suite) :
   ──ffmpeg──▶ audio du tronçon (Opus mono 16 kHz, 24 kb/s)
   ──Parakeet (ou Whisper)──▶ texte anglais horodaté au mot, + empreinte de la voix de chaque prise de parole
   ──registre des voix du match──▶ n° du commentateur qui parle (le même sur tout le match)
   ──ffmpeg──▶ intensité de la voix, mot par mot (dB par rapport au ton habituel)
   ──filtre des hallucinations, découpage en sous-titres courts calés sur la voix
     (≤ 60 car., 1,2-5 s, coupés sur les respirations, les changements de ton et de commentateur)
   ──Ollama (Hy-MT3 7B) ou API en ligne──▶ français, contrôlé
   ──▶ publiés (commentary_cues + commentary_chunks) ──▶ GET /api/matches/[id]/subtitles
tous les tronçons faits : piste complète (badge « VF », statut « ready »)
```

**Traduction à la demande** : rien n'est traduit pour rien. Ouvrir la fiche
d'un match lance sa traduction dès que la lecture a démarré (le lecteur a
~15 s d'avance chargée, ou au plus tard 20 s après l'ouverture : **la vidéo
passe d'abord**), en mettant en pause un travail de fond éventuel, **à
partir de la position de lecture**, par tronçons de 2 minutes : les premiers sous-titres arrivent ~30-60 s après l'ouverture
(estimation), puis la traduction prend de l'avance sur la lecture (Parakeet
et Hy-MT3 vont plus vite que le temps réel). Un saut dans
la vidéo réoriente le travail : la fiche envoie sa position à chaque
interrogation (`GET /subtitles?t=…`, toutes les 12 s et après chaque saut)
et un signe de vie toutes les 20 s pendant la lecture (`POST /watching`).
Le bandeau sous le lecteur indique l'avance des sous-titres sur la lecture
(« Sous-titres en direct · 2 min d'avance »).

**Affichage de la VF** : une ligne compacte, **en haut de l'image** par
défaut (le bandeau du score, en bas, reste dégagé) ; taille (S à XL) et
position (en haut / en bas) se règlent dans le menu ⚙ du lecteur, ou dans
Paramètres → « Sous-titres » (mêmes réglages, propres au navigateur, avec
« Réinitialiser la synchro »). Les
sous-titres sont **courts et calés sur la voix** : coupés sur les
respirations du commentateur, la ponctuation et les changements nets de ton
(une exclamation a sa propre ligne), jamais au milieu d'un groupe de sens,
et affichés le temps d'être lus quand le commentateur se tait. S'il enchaîne
trop vite, la ligne précédente reste un instant au-dessus, plus petite et
estompée. Les **moments forts** ressortent : quand la voix monte (≥ +3 dB
par rapport au ton habituel du passage), texte appuyé et liseré orange ;
quand elle explose (≥ +6 dB, ou un « ! »), ligne plus grande et plus chaude
qui « claque » à l'entrée.

**Une couleur par commentateur** : comme le sous-titrage télé, chaque
commentateur a sa couleur de texte (jaune, cyan, vert, rose, lavande ; blanc
au-delà de cinq voix, ou quand la voix n'est pas reconnue), et une nouvelle
ligne commence dès que l'autre prend la parole. Pendant la transcription, le
worker Whisper calcule l'**empreinte de la voix** de chaque prise de parole
(modèle WeSpeaker ResNet34, ~26 Mo, téléchargé au premier usage dans
`/data/models/hf`, sur le processeur : ~3 s par tronçon de 2 min) ; le
serveur les regroupe sur tout le match (`server/src/media/voices.rs`,
registre gardé dans `voices.json` du dossier de travail), si bien qu'un
commentateur garde sa couleur d'un bout à l'autre, même quand les tronçons
sont traduits dans le désordre. Le modèle de segmentation
[pyannote 3.0 en ONNX](https://huggingface.co/onnx-community/pyannote-segmentation-3.0)
repère aussi les changements de voix sans pause et les chevauchements. Les
plages mixtes sont exclues des références de clonage. Ce traitement local
conserve une transcription unique. Il ne reconstitue pas les mots couverts
par une autre voix. Le doublage compare les empreintes au registre disponible
et tient compte de la durée de parole de chacun entre le début et le dernier
mot du sous-titre. Une majorité nette peut corriger une attribution erronée
pour la VF sans modifier les sous-titres. Des fragments
qui s’enchaînent au milieu d’une phrase gardent sa première voix reconnue,
même à la jonction de deux tronçons déjà traduits. Une fin de phrase,
une pause nette ou une intervention comme « Yes! » permettent à l’autre
commentateur de reprendre la parole. Les couleurs
n'apparaissent que si deux voix au moins sont reconnues, et se coupent dans
le menu ⚙ du lecteur (« Couleur par commentateur »). Les matchs traduits
avant cette version n'ont pas de couleurs : « Relancer la traduction » les
refait (la transcription est alors refaite aussi, pour les empreintes).

**La lecture reste prioritaire** : ffmpeg, Whisper, Ollama et l'OCR
tournent en priorité processeur basse (`nice` 10, `BACKGROUND_NICE`) ;
l'extraction audio réutilise le flux déjà résolu par le lecteur (pas de
nouvelle résolution ok.ru en pleine lecture) ; le tronçon suivant se
télécharge pendant que le GPU traite le courant, et le modèle de traduction
se charge pendant la première transcription. L'analyse vidéo (repères des
quart-temps) télécharge le flux en haute qualité et sature le processeur
(OCR), ce qui figerait la lecture : elle ne tourne que quand personne ne
regarde.

**Diagnostic des gels** : le lecteur signale chaque gel au serveur, qui
l'écrit dans les journaux du conteneur (`[lecteur] gel de 2.4 s à 31:05 ·
720p (2.8 Mb/s) · débit mesuré … · tampon … s`), ainsi que les segments
vidéo lents à venir d'ok.ru (`[vidéo] segment lent depuis ok.ru …`) : de
quoi distinguer un problème de réseau d'une surcharge du serveur.

**Lecture plus stable** : une connexion ok.ru qui se bloque (plus un octet
pendant 5 s, `SEGMENT_STALL_MS`) est coupée et le segment reprend où il en
était sur une nouvelle connexion (`[vidéo] flux ok.ru … : reprise n° N …`,
jusqu'à `SEGMENT_RETRIES` reprises) ; le serveur précharge ~90 s devant la
position de chaque spectateur, dans la qualité réellement lue
(`PREFETCH_AHEAD_SEC`, 3 téléchargements en parallèle), et son cache
(`SEGMENT_CACHE_MB`, 192 Mo) garde en priorité les segments à venir. Si
`[vidéo] le lecteur rattrape le préchargement` revient souvent, ok.ru est
trop lent pour la qualité choisie (ou le cache trop petit).

**Noms des joueurs** : Parakeet et Whisper écorchent souvent les noms (« Edie » pour
Edey). Avec l'effectif du match (feuille de stats ESPN), sont corrigés avant
la traduction : les écarts d'une ou deux lettres sur le nom de famille, d'une
lettre sur le prénom, les noms composés coupés en deux (« Gilgeous
Alexander »), et, au milieu d'une phrase, les noms qui sonnent pareil
(« Edie » → Edey, « Kata » → Queta). La liste des joueurs est donnée au
modèle de traduction, chargé de remplacer un nom qui ressemble à un joueur
par son orthographe exacte et de ne jamais traduire un nom qui est aussi un
mot anglais (Green, White, Smart…) ; une traduction qui perd un joueur est
reprise.

**Jargon du basket** : les termes que les commentateurs français gardent en
anglais (pick-and-roll, close-out, step-back, catch-and-shoot, switch…,
liste dans `server/src/media/basket_jargon.rs`) sont rappelés au modèle avec
chaque ligne qui les emploie, et ne comptent pas comme « anglais resté ».

**Scores et statistiques**. Un même contrôle vérifie les sorties des moteurs de
traduction et leurs reprises. Il compare les nombres, y compris les petites
valeurs en lettres et les décimales, l’ordre des scores et des bilans de tir,
les unités explicites et les joueurs identifiés. Le modèle reçoit le sens
basket des expressions détectées, par exemple « 12-2 run » pour une série de
points. Si le contrôle échoue, l’application redemande une traduction. En
dernier recours, la ligne reste en anglais et ne passe pas au doublage.
Les aides de prononciation, par exemple « deux sur trois » aux tirs ou le
son final de Jokić, sont réservées à la lecture audio.
Pour adapter d'autres noms ou sigles, ouvrez **Voix du doublage →
Prononciation des noms** et saisissez une lecture par ligne, par exemple
`Wemby = Ouèm-bi`. Utilisez l’orthographe des sous-titres, accents compris.
Un nom complet est prioritaire sur le prénom seul. Une liste vide rétablit
les prononciations automatiques pour les prochaines pistes.

**Corriger une phrase.** À la fin de la traduction, un administrateur peut
ouvrir ce panneau sous le lecteur, chercher un nom ou un score dans les
deux langues et corriger le sous-titre français. **Avec des chiffres** permet
de relire les annonces chiffrées. Quand la piste est prête, **Version originale**
et **VF enregistrée** relancent la même action sans changer la langue préférée
pour les autres matchs. Le bouton **À traduire** retrouve aussi les phrases
écartées par le contrôle automatique. L’enregistrement actualise les
sous-titres et l’export WebVTT pour tous les spectateurs. Le son périmé est
retiré. **Reprendre la VF doublée** refait les passages manquants sans effacer
les autres. Une nouvelle traduction automatique du même passage peut
remplacer la correction.

**Synchro** : la VF s'affiche 0,5 s après l'horodatage de Whisper (qui tombe
un peu avant la voix) ; menu ⚙ du lecteur → « Synchro de la VF » pour
l'avancer ou la retarder par pas de 0,5 s (mémorisé).

**Pause et déchargement** : sans signe de vie de la fiche pendant 3 min, le
travail se met en pause et les modèles sont **déchargés** de la carte
graphique ; à la fin de chaque travail aussi. Ce qui est traduit reste, et la
reprise continue où elle s'était arrêtée.

**Traitement dès que le replay est disponible** : en tâche de fond, chaque
replay trouvé (match terminé depuis ≤ 10 jours) est traduit puis analysé
(repères des quart-temps), un travail à la fois. **Dès que quelqu'un regarde
une vidéo, le travail de fond s'efface** : celui du match regardé passe
devant, les autres se mettent en pause et reprennent une fois la lecture
finie (ou 3 min sans signe de vie). `COMMENTARY_NIGHT_WINDOW=2-6` limite le
travail de fond à la nuit, `off` le supprime (traduction seulement à
l'ouverture d'un match). La page d'accueil montre **la vidéo en cours de
traitement** (traduction ou analyse, avancement, « en pause pendant la
lecture ») et la file d'attente, ainsi que l'état de chaque replay : « VF »
(prête), « VF en cours », « VF 45 % » (en partie traduit).

**Demande explicite** (« Sous-titrer ce match », « Reprendre la
traduction », lancement à la lecture) : elle va jusqu'au bout, même fiche
fermée. Elle ne cède sa place **qu'à un administrateur qui lit un autre
match** (la position de sa vidéo avance), puis reprend juste après. Une fiche
simplement ouverte, un replay trouvé par une autre fiche, ou la lecture d'un
autre utilisateur ne l'interrompent pas.

**Traduction automatique** (Paramètres, administrateurs ; activée par
défaut) : désactivée, plus rien ne part tout seul — ni travail de fond (ceux
déjà en file sont abandonnés), ni lancement à l'ouverture d'un match. La
fiche affiche alors le bouton **« Sous-titrer ce match »** (pour tout
utilisateur connecté). Moins de charge pour le
serveur.

**Mémoire GPU** : pendant un travail, la transcription (Parakeet fp32 :
poids 2,5 Go ; Whisper turbo fp16 ≈ 1,6 Go) et le modèle de traduction
(Hy-MT3 7B Q8_0 : 8,7 Go, plus ≈ 1,1 Go de contexte pour 2 × 8192 jetons)
sont chargés ensemble : une carte chacun (`OLLAMA_CUDA_DEVICE`,
`WHISPER_CUDA_DEVICE`) est recommandée, Hy-MT3 Q8_0 voulant ≈ 10,5 Go à lui
seul. Sur une seule carte de 12 Go : Hy-MT3 version légère (`:Q4_K_M`,
≈ 6,5 Go avec le contexte) ; `TRANSLATE_PARALLEL=1` réduit aussi la mémoire du
contexte. Avec
MiniMax choisi, Ollama n'est pas démarré du tout.

- **Un travail à la fois** (le GPU est partagé).
- **Reprise** : tronçons audio, transcriptions et traductions déjà faites
  sont gardés dans `/data/commentary/<okId>/` jusqu'au succès ; un serveur
  éteint ou un flux coupé ne fait pas tout recommencer. Après le succès, le
  son est effacé mais les transcriptions restent (10 jours) : « Relancer la
  traduction » retraduit tout sans refaire la transcription. Une piste partielle
  (travail interrompu) reste servie mais n'a pas le badge « VF » : le match
  est remis en file pour être terminé.
- **Échecs** : flux vidéo ou service local injoignable → nouvel essai
  automatique rapide (15 min → 6 h) ; autre échec → 1 h, 4 h, 16 h, 24 h puis
  abandon tant que la vidéo ne change pas (bouton « Réessayer » de la fiche,
  `POST /api/matches/[id]/commentary` avec `{"action":"start","manual":true}`).
  Un administrateur peut aussi **refaire** une piste, même terminée :
  « Relancer la traduction » (`{"action":"retry"}`, 403 pour un simple
  utilisateur). Une ligne que le LLM ne
  sait pas traduire est gardée en anglais en base (marquée `untranslated`)
  sans bloquer le match, mais **jamais affichée** (ni sous-titre, ni export
  WebVTT) : pas d'anglais au milieu de la VF. Elle est retentée
  **dès la fin du même travail** (seconde passe, ligne par ligne avec les
  lignes qui précèdent pour le sens, traducteur encore chargé), et une piste complète qui en
  contient encore (publiée avant ce rattrapage) reçoit un **travail court de
  rattrapage** — sans flux vidéo ni Whisper, les lignes retraduites une à
  une ; la fiche reste « prête » pendant ce temps. Un seul rattrapage par
  piste (replay et modèle de traduction).
- **Nouvelle vidéo** (autre identifiant ok.ru) ou **nouveau modèle de
  traduction** (`TRANSLATE_MODEL`) : la piste est refaite (pour les matchs
  des 10 derniers jours).
- Le play-by-play ESPN reste utilisé pour les statistiques, l'onglet
  « Actions » et le calage des actions dans la vidéo ; il ne produit plus les
  sous-titres affichés.

| Variable | Défaut | Rôle |
|---|---|---|
| `TRANSCRIBE_URL` | — (Parakeet embarqué) | Serveur de transcription EXTERNE compatible OpenAI (speaches), ex. `http://192.168.1.16:8000/v1`. Vide : Parakeet (ou Whisper) embarqué dans le conteneur. |
| `TRANSCRIBE_MODEL` | — (choix des Paramètres : Parakeet) | Impose le modèle de transcription (embarqué ou speaches), au-dessus du choix des Paramètres : `nemo-parakeet-tdt-0.6b-v3` (Parakeet), `deepdml/faster-whisper-large-v3-turbo-ct2` (Whisper turbo, aussi le modèle de repli et celui de speaches par défaut), `Systran/faster-whisper-large-v3`. |
| `PARAKEET_QUANTIZATION` | auto | Poids de Parakeet. Auto : fp32 sur carte NVIDIA (2,5 Go), int8 sur processeur (0,64 Go). `fp16` (1,4 Go) ou `int8` pour forcer. |
| `PARAKEET_BATCH_SIZE` | `8` | Passages de parole transcrits ensemble par Parakeet (1 à 64). Parakeet suit aussi `WHISPER_DEVICE`, `WHISPER_CUDA_DEVICE` et les réglages `WHISPER_VAD_*` (découpage de la parole) ; les autres réglages `WHISPER_*` (faisceau, hotwords, précision) ne valent que pour Whisper. |
| `WHISPER_PROMPT` | — | `1` : donne à Whisper les équipes et les effectifs. Désactivé par défaut : mesuré, cela corrige quelques noms mais produit des segments de 30 s. |
| `WHISPER_HOTWORDS` | activé | Donne l'effectif du match à Whisper embarqué (`hotwords`) : banc d'essai sur 11 min de vrais commentaires, noms justes 61 % → 79 % et WER 8,0 → 6,0 % (avec la correction par l'effectif : 85 % et 5,5 %). Les sous-titres étant recoupés sur les mots, les segments plus longs ne gênent pas. `0` désactive. |
| `WHISPER_COMPUTE_TYPE` | auto | Précision de Whisper. Auto : `float16` sur carte NVIDIA (pleine précision, ~1,6 Go pour turbo, ~3 Go pour large-v3), `int8` sur processeur. `int8_float16` : moitié moins de mémoire, un peu moins juste. |
| `TRANSCRIBE_API_KEY` | — | Jeton `Bearer`, si speaches est protégé par `API_KEY`. |
| `TRANSCRIBE_TIMEOUT_MS` | `1200000` (20 min) | Délai max de transcription d'un tronçon. |
| `TRANSLATE_URL` | — (Ollama embarqué) | Ollama EXTERNE, ex. `http://192.168.1.16:11434/v1`. Vide : Ollama embarqué dans le conteneur (127.0.0.1, non exposé). |
| `CUDA_VISIBLE_DEVICES` | `0` | Cartes NVIDIA visibles par les moteurs embarqués (Ollama, Whisper), numérotées comme `nvidia-smi` (`CUDA_DEVICE_ORDER=PCI_BUS_ID` dans l'image). `1` : la deuxième carte ; `0,1` : les deux (avec les deux variables suivantes) ; vide : toutes visibles. |
| `OLLAMA_CUDA_DEVICE` | — | Carte réservée à l'Ollama embarqué (numéro `nvidia-smi` ou UUID), posée dans son seul `CUDA_VISIBLE_DEVICES`. Sans effet sur un Ollama déjà lancé ailleurs (le journal le signale). |
| `WHISPER_CUDA_DEVICE` | — | Carte réservée à Whisper embarqué, même principe. Avec `OLLAMA_CUDA_DEVICE`, chacun a sa carte : la traduction ne partage plus la mémoire avec la transcription. |
| `OLLAMA_CONTEXT_LENGTH` | `2048` en mode `mt`, `4096` en chat court ou `8192` en chat complet | Le serveur embarqué et le préchargement emploient la même fenêtre. Une valeur explicite entre 2048 et 131072 est prioritaire. En mode `mt`, chaque requête traduit une phrase sans historique. Le chat conserve la place nécessaire aux effectifs, à la consigne et au lot complet. |
| `WHISPER_DEVICE` | `auto` | `cuda`, `cpu` ou `auto` (GPU si visible, sinon processeur). |
| `WHISPER_BATCH_SIZE` | `0` | Transcription par lots (mode « batched » de faster-whisper, p. ex. `8` sur GPU, ou `auto` : 8 sur carte NVIDIA, 0 sur processeur) : nettement plus rapide avec le même modèle, **mais** faster-whisper désactive alors le filtre des hallucinations pendant les silences (`hallucination_silence_threshold`) et les nouvelles tentatives à d'autres températures : plus de risque de phrases inventées pendant les pauses. `0` : mode séquentiel (par défaut). |
| `COMMENTARY_SEGMENTATION` | activé | Modèle ONNX de 6 Mo sur CPU avec vérification SHA-256. Si le téléchargement ou le calcul échoue, retour au découpage par pauses. `0` désactive cette étape. Les pistes publiées ne sont pas modifiées. Une relance complète avec cette option active recalcule les anciennes empreintes. |
| `COMMENTARY_VOICES` | activé | Reconnaît les commentateurs (empreinte de la voix de chaque prise de parole, Whisper embarqué seulement) : une couleur par commentateur dans les sous-titres. `0` désactive (plus de calcul d'empreintes, sous-titres sans couleur). |
| `WHISPER_BEAM_SIZE` | `5` | Largeur du faisceau de Whisper (1 à 10). `5` : plus juste quand le public couvre les commentateurs ; `1` (décodage glouton) : 1,5 à 2 fois plus rapide, moins juste sur l'audio bruité. |
| `WHISPER_VAD_THRESHOLD` | `0.35` | Seuil de détection de la parole (Silero VAD, 0,5 par défaut chez faster-whisper) : plus bas, moins de passages couverts par le public écartés comme « pas de parole ». |
| `WHISPER_VAD_MIN_SILENCE_MS` | `1000` | Silence (ms) qui sépare deux passages de parole. |
| `WHISPER_VAD_PAD_MS` | `400` | Marge (ms) gardée autour de chaque passage de parole. |
| `MODELS_DIR` | `/data/models` | Dossier des modèles Parakeet, Whisper (`whisper/`) et Ollama (`ollama/`). |
| `TRANSLATE_MODEL` | `hf.co/tencent/Hy-MT3-7B-GGUF:Q8_0` | Modèle Ollama de traduction quand aucun n'est choisi dans les Paramètres (téléchargé au premier usage par l'Ollama embarqué, `/api/pull` accepte les noms `hf.co/…`). Par défaut **Hy-MT3 7B** Q8_0 (8,7 Go, voir plus bas) ; `hf.co/tencent/Hy-MT3-7B-GGUF:Q4_K_M` (5,1 Go) plus léger. Alternatives : `translategemma:12b` (défaut précédent), `gemma4:e4b`, `gemma4:12b`, `mistral-nemo:12b` ; `hf.co/mradermacher/MiLMMT-46-4B-v1.0-GGUF:Q8_0` reste possible (moteur `mt`). |
| `TRANSLATE_ENGINE` | auto | `mt` (modèle de traduction pur : gabarit officiel, une phrase à la fois) ou `chat` (LLM généraliste : lots JSON + prompt système). Auto : `mt` si le nom du modèle contient « milmmt », « hy-mt » ou « hunyuan-mt », sinon `chat`. |
| `TRANSLATE_PARALLEL` | `2` (`8` en ligne) | Lots (ou phrases en mode `mt`) traduits en même temps : 2 avec Ollama (embarqué ou externe), 8 avec une API en ligne (MiniMax ; 1 à 16). L'Ollama embarqué règle `OLLAMA_NUM_PARALLEL` pareil ; pour un Ollama externe, le régler soi-même. Avec Ollama, c'est aussi le nombre de lots en cours **tous tronçons confondus** (les autres attendent leur tour dans Basketland, pas dans la file d'Ollama où l'attente comptait dans `TRANSLATE_TIMEOUT_MS`). Sur une carte de 12 Go ou plus avec `gemma4:e4b`, `4` accélère encore nettement. La réflexion des modèles (Gemma 4, Qwen 3) est coupée (`think: false`) : inutile pour traduire, elle ajoutait des centaines de jetons cachés à chaque lot et pouvait tronquer la réponse (`num_predict`). |
| `OLLAMA_FLASH_ATTENTION` | `1` | Ollama embarqué : attention « flash » (moins de mémoire pour le contexte). |
| `OLLAMA_KV_CACHE_TYPE` | `q8_0` | Ollama embarqué : cache du contexte en 8 bits, moitié moins de mémoire qu'en `f16` ; le modèle a moins de risque de déborder de la carte vers la RAM du NAS. Le journal `[ollama] … offloaded N/M layers to GPU` dit où il est chargé (N < M : une partie tourne sur le processeur, en RAM). |
| `OLLAMA_MAX_LOADED_MODELS` | `1` | Ollama embarqué : un seul modèle en mémoire à la fois. |
| `TRANSLATE_BATCH` | `14` (`28` avec MiniMax) | Sous-titres par lot (1 à 60). Avec un modèle local, 12 à 15 recommandé : au-delà, il fusionne ou décale plus souvent des lignes. En ligne, chaque lot repaie toute la consigne : 28 donne la même qualité (mesurée avec DeepSeek Flash) avec 39 % de jetons envoyés en moins. |
| `MINIMAX_RPM` | `55` | Requêtes de traduction envoyées à MiniMax par minute, au plus. Le forfait mesuré en accepte 60, tous modèles de texte confondus ; au-delà il répond 429 (code 2062) jusqu'à la minute suivante, et la traduction attend au lieu d'échouer. |
| `TRANSLATE_JSON_SCHEMA` | auto | `1` / `0` : impose ou non le schéma JSON de sortie (Ollama embarqué). Auto : oui pour Gemma 4 E2B/E4B, non sinon (Gemma 4 12B décale des lignes sous schéma imposé ; TranslateGemma passe par son gabarit brut, sans schéma). |
| `TRANSLATE_PROMPT_FILE` | — | Fichier texte remplaçant le prompt système par défaut (prompt du dépôt : `server/src/media/translate_prompt.txt`, version courte : `translate_prompt_short.txt`). Il doit demander la sortie `{"t":[{"i":<id>,"fr":"…"}]}`. |
| `TRANSLATE_API_KEY` | — | Jeton `Bearer` éventuel du serveur de traduction. |
| `TRANSLATE_TIMEOUT_MS` | `300000` (5 min) | Délai max d'une requête de traduction ; chaque dépassement (et chaque nouvel essai) est écrit au journal `[commentaires] requête de traduction échouée …`. |
| `WHISPER_REQUEST_TIMEOUT_MS` | 3 × le tronçon, 10 min au moins | Délai max d'une transcription par le Whisper embarqué. Passé ce délai (processus figé, carte bloquée), la session est arrêtée et le travail repart comme après une panne du service, sans compter d'échec contre le match. Un Whisper tué (mémoire épuisée) est traité de la même façon. |
| `DUB_DISABLED` | — | `1` coupe la VF doublée (la fiche affiche « désactivé »). |
| `VOICE_PYTHON` / `VOICE_WORKER` | `/opt/voice/bin/python` / `./scripts/voice_worker.py` | Python et script du worker de voix (Reverb-TTS). Sans eux, la VF doublée est indisponible. |
| `VOICE_DEVICE` | `cuda` | `cuda` ou `cpu` pour le worker de voix (la carte est celle de `WHISPER_CUDA_DEVICE`). |
| `VOICE_BATCH_SIZE` | `4` sur CUDA, `1` sur CPU | Nombre maximal de répliques générées ensemble, de 1 à 8 sur CUDA. La valeur `0` rétablit le protocole individuel. Si un lot échoue, le tronçon repasse en mode individuel. Chaque réplique peut être reprise une fois si le signal ou la durée pose problème. |
| `DUB_AAC_KBPS` | `96` | Débit cible des nouveaux tronçons en AAC mono 24 kHz. Les valeurs `80`, `64` et `48` (ancien débit) en kbit/s réduisent la taille des fichiers. |
| `VOICE_LOAD_TIMEOUT_MS` | `1800000` (30 min) | Délai max de chargement du modèle de voix (premier téléchargement compris). |
| `VOICE_REQUEST_TIMEOUT_MS` | `300000` (5 min) | Délai max d'une opération du worker de voix (clonage, synthèse d'une réplique). |
| `DUB_OVERLAP` | automatique | `0` impose de finir la traduction avant la VF. `COMMENTARY_OVERLAP=0` coupe aussi le doublage en parallèle. Le moteur de voix est libéré après deux minutes sans nouveau tronçon. |
| `DUB_TIMEOUT_MS` | `21600000` (6 h) | Durée max d'un doublage complet : au-delà, il est interrompu et la file continue. |
| `DUB_REPUMP_MS` | `20000` | Délai avant de réessayer un doublage mis en attente (carte occupée). |
| `OLLAMA_PULL_IDLE_MS` | `60000` | Silence toléré pendant le téléchargement d'un modèle Ollama : au-delà, le téléchargement est abandonné (panne du service, repris au prochain essai) au lieu de bloquer la file. |
| — | — | **Paramètres → Vitesse de traduction** permet de choisir le nombre de requêtes simultanées, le prompt et le format du chat. La valeur enregistrée prime sur `TRANSLATE_PARALLEL`. Le bilan des travaux enregistre `firstChunkSeconds` pour le premier tronçon publié et `mtHits` pour les phrases réutilisées. Le bilan vocal distingue `computeSeconds` et `mixSeconds`, avec `batches` et `batchFallbacks`. |
| — | — | Fin de chaque travail, au journal : `[commentaires] match N : bilan — …` donne la vitesse (fois la lecture), le nombre de requêtes et de reprises (lot entier, ciblée, lot coupé, texte brut, réparation) et, avec l'Ollama embarqué, le débit du modèle en jetons/s et le temps passé à lire le prompt (élevé = le cache du prompt ne joue pas). C'est la mesure à regarder avant de changer de modèle, `TRANSLATE_PARALLEL` ou `TRANSLATE_BATCH`. |
| `COMMENTARY_CHUNK_SEC` | `120` | Durée d'un tronçon audio (s) : plus court = premiers sous-titres plus tôt, plus long = moins de requêtes et plus de contexte pour Whisper. |
| `COMMENTARY_NIGHT_WINDOW` | `always` | Travail de fond (traduction et analyse vidéo des replays disponibles), toujours en pause pendant une lecture : `always` = dès que le replay est disponible, `2-6` = seulement de 2 h à 6 h (heure de Paris), `off` = jamais (seulement à l'ouverture d'un match). |
| `COMMENTARY_MAX_LEAD_SEC` | `0` | Avance maximale de la traduction sur la lecture (s). `0` (défaut) : aucune, la traduction va au bout du match d'une traite. Une valeur, p. ex. `300` : pendant la lecture, la traduction attend quand elle a cette avance. |
| `COMMENTARY_OVERLAP` | `1` | Le tronçon suivant est transcrit pendant que le courant se traduit (la transcription n'attend plus le traducteur). `0` : l'un après l'autre. |
| `TRANSLATE_REPAIR_MODEL` | `MiniMax-M4` (MiniMax) | Modèle qui reprend une à une les lignes que le modèle de traduction a laissées en anglais, avec des caractères chinois ou des mots collés (réglable dans Paramètres › MiniMax › « Reprise des lignes douteuses » ; `aucun` : le modèle de traduction reprend lui-même). Pour OpenAI, seulement par cette variable. |
| `COMMENTARY_TRANSLATE_AHEAD` | `2` (Ollama embarqué), `3` sinon | Tronçons traduits en même temps (1 à 8) pendant que les suivants se transcrivent. Un traducteur en ligne (MiniMax-M3 : 1 à 4 min par tronçon) est bien plus lent que la transcription sur GPU (1 s) : un seul à la fois la faisait attendre. Avec l'Ollama embarqué, les lots de tous les tronçons se partagent ses places (`TRANSLATE_PARALLEL`) : à 3, chaque tronçon attendait les deux autres et sortait plus tard. Chaque tronçon est publié dès qu'il est traduit ; un échec arrête le travail. |
| `COMMENTARY_FETCH_SEGMENTS` | `1` | Audio de chaque tronçon téléchargé segment par segment sur plusieurs connexions en même temps (ok.ru bride chaque connexion à quelques centaines de kb/s : un seul ffmpeg extrayait moins vite que le temps réel), puis découpé sur place. Un segment qui cale est repris sur une connexion neuve. `0` : ffmpeg lit chaque tronçon sur une seule connexion (seul repli : le mode « son complet » est supprimé). Ancien nom : `COMMENTARY_PARALLEL_FETCH` (encore lu, avec un avertissement). |
| — | — | Son de chaque tronçon pris d'abord dans le **son seul** d'ok.ru (manifeste DASH `metadataUrl`, piste AAC ≥ 48 kb/s : 5 à 7 fois moins de données que la vidéo HLS, horodatage juste à 20 ms près), fragments téléchargés en parallèle par plages d'octets ; flux vidéo HLS en secours (abandonné pour le travail après deux échecs du son seul). |
| `COMMENTARY_FETCH_CONNECTIONS` | `16` | Connexions simultanées vers ok.ru par tronçon (1 à 32), quand rien n'est choisi dans Paramètres › Téléchargement de l'audio (le choix de la page l'emporte). Ancien nom : `COMMENTARY_FETCH_PARALLEL` (encore lu, avec un avertissement). |
| `COMMENTARY_FETCH_STALL_MS` | `6000` | Sans un octet pendant ce délai, un segment est repris sur une connexion neuve. |
| `BACKGROUND_NICE` | `10` | Priorité processeur des tâches lourdes (ffmpeg, Whisper, Ollama, OCR) : 0 à 19, plus haut = plus discret. La lecture vidéo garde la main. |
| `COMMENTARY_VIEWER_IDLE_MS` | `180000` (3 min) | Sans signe de vie de la fiche pendant ce délai, la traduction se met en pause et décharge les modèles. |
| `COMMENTARY_VIEWER_GONE_MS` | `45000` (45 s) | Fiche d'un match en cours de traduction sans signe de vie pendant ce délai : sa traduction cède la place au match qu'on vient d'ouvrir (au lieu de le faire attendre jusqu'à 3 min). |
| `COMMENTARY_TIMEOUT_MS` | `21600000` (6 h) | Durée max d'un travail complet : au-delà, il est interrompu et la file continue. |
| `COMMENTARY_DISABLED` | — | `1` désactive la fonctionnalité. |

**Pourquoi Hy-MT3 7B** (Tencent, Apache-2.0, `tencent/Hy-MT3-7B-GGUF`) : un
modèle de traduction pur, plus petit et plus rapide que TranslateGemma 12B.
Le gabarit de Tencent combine le contexte du match (« Background Information »)
et les termes utiles à chaque action (« Terminology »). Par exemple, « down
the lane » désigne la raquette et « passing lane » une ligne de passe.
Les noms cités dans l’effectif gardent leur orthographe, y compris « White »
en début de phrase. Le modèle garde les réglages de Tencent (température 0,7,
top_p 0,6, top_k 20, pénalité de répétition 1,05). En cas de contresens
repéré, d’anglais résiduel ou de joueur oublié, BasketLand redemande une
traduction (deux essais, trois pour « Retraduire ce passage »).

Pour tous les moteurs, « 8:20 in the first quarter » devient une durée
avant traduction. La VF lit « Il reste 8 minutes et 20 secondes dans le
premier quart-temps ». Les horaires de diffusion restent des heures.

**TranslateGemma 12B** (modèle par défaut précédent) : un modèle Gemma 3 spécialisé par Google
dans la traduction (55 langues), plus fidèle qu'un LLM généraliste sur des
phrases courtes et elliptiques. Il n'accepte qu'un seul message : le prompt
(règles, glossaire du commentaire basket) et les lignes partent dans son
gabarit brut (`/api/generate`, `raw`). Chaque lot porte **le match** (« Knicks
@ Celtics ») et **l'effectif** : tout ce qui est dit est interprété comme du
basket (« he's cooking » → « il est en feu », pas « il cuisine »).

**Banc d'essai précédent (Gemma 4 E4B)** : banc d'essai sur 55 vraies phrases de
commentateurs NBA (plusieurs diffuseurs, jargon, chiffres, noms), 13 modèles
locaux, note sur 110. Gemma 4 E4B 97, Gemma 4 12B 96, Ministral 3 14B 95,
Mistral Nemo 12B 93… MiLMMT-46-4B 66 (« Brunson got a three » → « Brunson a
obtenu une note de 3 » ; Gemma : « Brunson marque un trois points »), NLLB et
Opus-MT ~50. Qwen 3.8 27B ne fait pas mieux et ne tient pas dans 12 Go.

**Mode `chat`** (modèles généralistes : TranslateGemma, Gemma 4…) : lots de 14 sous-titres + les 5 lignes
précédentes pour le contexte, le match et l'effectif, prompt système dédié au commentaire basket
(vocabulaire beIN/Canal+ : « la raquette », « les 24 secondes », « contre »…),
température 0,2, `num_ctx` 4096, sortie JSON. Chaque lot est **contrôlé** :
ids exacts, texte non vide et différent de l'anglais, chiffres et noms propres
de chaque ligne retrouvés en français (une traduction décalée d'une ligne
échoue à ce test). Lot douteux → nouvel essai à température 0, puis lot coupé
en deux ; une ligne seule toujours sans traduction est redemandée en **texte
brut** (sans JSON, mêmes consignes basket, deux essais) ; une ligne vraiment
intraduisible reste en anglais en base, sans être affichée. Pour Qwen3,
`/no_think` est ajouté automatiquement.

**Mode `mt`** (Hy-MT3, MiLMMT et autres modèles de traduction purs) : une
phrase à la fois, gabarit officiel du modèle (décodage glouton, sauf Hy-MT3 :
réglages de Tencent ci-dessus) ; le français est réparti sur les sous-titres de la
phrase au prorata de l'anglais. Un changement de voix, une réplique manquante
ou une pause de plus de 0,8 s coupe cette répartition. Hy-MT3 reçoit les
équivalents français des expressions de basket repérées dans chaque phrase
et les noms des joueurs. Le prompt système ne s'applique pas.

**Temps estimé** par match (2 h) : pas encore mesuré sur le NAS avec
Parakeet et Hy-MT3 (le bilan par match dans les Paramètres et le banc de
traduction le donnent). Sur processeur seul (mesuré), Parakeet int8 transcrit
2 min d'audio en ≈ 50 s, environ 5 fois plus vite que Whisper turbo.

## Développement local

L'application est un serveur Rust (`server/`) qui sert les API, les files
médias, le cron et l'interface, celle-ci étant un export statique de Next
(`out/`). Node ne sert qu'à construire l'interface et à lancer les tests.

```bash
npm install
npm run build        # export statique de l'interface dans out/
npm start            # serveur Rust sur http://localhost:3012 (cargo run --release, BL_STATIC_DIR=out)
npm run typecheck    # vérification TypeScript
npm test             # tests vitest (code de référence TypeScript)
cargo test --manifest-path server/Cargo.toml   # tests du serveur Rust
```

Poids du réseau :

- l'image Docker précompresse l'interface au build
  (`basketland-server precompress /out` : variantes `.br` et `.gz` des fichiers
  texte) ; le serveur sert la variante acceptée par le navigateur
  (`Accept-Encoding`), sinon le fichier brut. En local, `out/` n'a pas de
  variantes tant qu'on ne lance pas cette commande
  (`cargo run --manifest-path server/Cargo.toml -- precompress out`), et tout
  marche pareil. Une variante plus ancienne que son fichier est ignorée ;
- les réponses JSON de l'API sont compressées à la volée (gzip ou brotli), jamais
  la vidéo (`/api/video/…`) ;
- les logos des 30 équipes NBA sont dans `public/logos/nba/` (96 px pour les
  petites tailles, 256 px pour les en-têtes et filigranes, WebP), publics et en
  cache 30 jours : pour changer un logo, créer un nouveau dossier plutôt que
  remplacer le fichier. Les autres équipes (All-Star…) passent par le
  redimensionneur d'ESPN.

Pour travailler sur l'interface (ou `npm run dev` sur 3013, qui relaie `/api` au serveur sur 3012) : `npm run build` (export statique dans `out/`),
puis le serveur Rust, qui le sert (`BL_STATIC_DIR` est obligatoire) :

```bash
npm run build
BL_STATIC_DIR=out cargo run --manifest-path server/Cargo.toml   # http://localhost:3012
```

## Documentation

- [`docs/migration-rust.md`](docs/migration-rust.md) — migration du serveur en Rust : étapes, règles, variables du serveur Rust.
- [`docs/archive/SPEC.md`](docs/archive/SPEC.md) — spécification d'origine (archivée, en partie dépassée) : sources de données, schéma SQL initial, routes API, critères d'acceptation. Le schéma courant est dans `server/src/schema.rs` (migrations) ; l'état réel du produit est ce README.
- [`docs/reviews/`](docs/reviews/) — les trois revues de code indépendantes (Claude Opus 5.5) qui ont produit les corrections, avec les preuves `fichier:ligne` et les commandes de vérification.

## Licence

[GPL 3](LICENSE). L'application Android embarque un décodeur audio FFmpeg sous cette licence
([jellyfin-androidx-media](https://github.com/jellyfin/jellyfin-androidx-media)).
Les poids des voix du doublage (Reverb-TTS) restent sous CC-BY-NC, et les polices sous OFL.
