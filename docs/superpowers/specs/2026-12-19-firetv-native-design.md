# Appli Fire TV native : conception

Date : 2026-12-19. Demandeur : Michael. Statut : à valider.

## Pourquoi

L'APK actuelle affiche le site dans une WebView ; seul le lecteur (Media3, `PlayerActivity`) est natif
et s'ouvre par-dessus. Résultat sur la Fire TV : le lecteur passe en arrière-plan, la navigation à la
télécommande dans une page web est pénible. Michael veut une vraie appli TV : des écrans à elle, un
lecteur qui fait partie de l'appli, et seulement le backend du conteneur derrière.

## Objectifs

- Appli Android **pour Fire TV uniquement** (Fire TV Cube, Fire OS 7+, télécommande), écrans natifs en
  **Jetpack Compose for TV** (`androidx.tv:tv-material`), plus aucune WebView.
- Tout passe par l'API JSON existante du conteneur (`https://land.vonrodbox.eu`) ; le serveur n'est pas
  modifié, sauf manque découvert en route (à signaler avant d'y toucher).
- Le lecteur est un écran de l'appli : Retour ramène à la fiche du match, jamais d'arrière-plan.
- Navigation entièrement au pavé directionnel, focus toujours visible, Retour cohérent partout.

## Non-objectifs

- Pas de version téléphone ni tablette, pas d'écran tactile.
- Pas d'administration dans l'appli : réglages, lancer une traduction ou un doublage, dissocier un
  replay, comptes, restent sur le site PC.
- Le site web n'est pas touché.

## Anti-objectifs (échec même si « ça marche »)

- Le lecteur qui se retrouve derrière autre chose, ou une lecture qui continue après Retour.
- Un écran où le focus disparaît ou se bloque (on ne peut plus sortir à la télécommande).

## Approches envisagées

1. **Compose for TV** (retenue par Michael) : bibliothèque TV actuelle de Google, focus et rangées
   gérés, aspect libre (badges VF / doublé, score masqué). Tout est à écrire.
2. Leanback : écrans tout faits mais abandonnée par Google, aspect figé, difficile à personnaliser.
3. Garder la WebView en l'améliorant : écartée, c'est précisément ce que Michael ne veut plus.

## Contraintes

- Projet existant `android/` : AGP 8.7.3, Kotlin 2.0.21 (plugin compose compiler disponible),
  compileSdk / targetSdk 35, minSdk 28, Media3 **1.8.0** (1.9+ exige compileSdk 36), JDK 17.
- Fire OS sans services Google : aucune dépendance Play Services.
- Pas d'émulateur ni de KVM sur le serveur de dev : tests unitaires JVM + vérification réelle par
  Michael sur sa Fire TV. Les écrans Compose se testent en JVM avec Robolectric si besoin.
- Identifiant du paquet `app.basketland` et signature inchangés (mise à jour par-dessus l'ancienne APK).
- Mise à jour par lien stable `releases/latest/download/basketland.apk` (tag `android-vX.Y.Z`), comme
  aujourd'hui ; `UpdateChecker` conservé.

## Scores

Décision de Michael : **pas de masquage des scores** dans l'appli. Toujours affichés ; l'appli n'envoie
jamais le cookie `bl_spoilers` (le serveur affiche alors tout), aucun réglage ni bouton « révéler ».

## Écrans (proposition de Claude, acceptée dans son principe)

1. **Connexion par code** : `POST /api/auth/device/start` → affiche le code et l'adresse `/appareil` ;
   `POST /api/auth/device/poll` jusqu'à approbation ; la session est un cookie (30 jours, prolongé à
   l'usage : `SESSION_TTL_MS`). Cookie jar OkHttp **persistant écrit à la main** (DataStore), seul
   magasin de cookies de l'appli. Session expirée (401) → retour à cet écran, y compris pendant une
   lecture (le lecteur s'arrête, message « Session expirée »). [choix de Claude]
   Toutes les écritures (POST) envoient `Content-Type: application/json` et
   `Origin: <adresse du serveur>` pour passer le contrôle d'origine (`writes::is_origin_allowed`).
   [choix de Claude]
2. **Accueil** (`GET /api/pages/home`) : rangées horizontales de cartes, d'abord les replays récents
   par jour (heure de Paris, telle que fournie par le serveur), badges VF / doublé / traduction en cours.
3. **Calendrier** (`GET /api/pages/matchs`) : jour par jour, flèches gauche / droite pour changer de jour.
4. **Fiche match** (`GET /api/pages/matchs/{id}`) : équipes, horaire, score, choix de la version : **VO**, **VF sous-titrée**,
   **VF doublée** (si disponible), puis Lecture.
5. **Lecteur** (écran plein, Media3 ExoPlayer) : flux `GET /api/video/{ok_id}/master.m3u8` ou
   `file.mp4`, sous-titres VF (`/api/matches/{id}/subtitles.vtt`), doublage via la logique existante
   (`DubController`, `DubSync`), menu qualité (`/api/video/{ok_id}/qualities`), sauts ±10 s, reprise à
   la dernière position (stockée localement, par match, sans synchronisation serveur ; la fiche propose
   « Reprendre à mm:ss » et « Depuis le début » [choix de Claude]), signalement de visionnage
   (`/api/matches/{id}/watching`, au rythme et au format du lecteur web actuel).
   Media3 lit via `media3-datasource-okhttp` avec le même client OkHttp (donc le même cookie) ;
   `DubController` passe de `HttpURLConnection` à OkHttp. [choix de Claude]
   VF doublée = décision déjà prise par Michael : VO à 20 % sous la voix française, salle à plein
   entre les phrases (logique `DubSync` reprise telle quelle). Doublage et sous-titres VF ne
   s'affichent pas ensemble par défaut ; les sous-titres restent activables. [choix de Claude]
   La fiche ne propose « VF doublée » que si le serveur dit le doublage prêt ; un doublage en cours
   est affiché comme tel, sans bouton pour le lancer (admin = site).
6. **Classement** (`/api/pages/classement`) et **Euroleague** (`/api/pages/euroleague`) en lecture.
7. Menu latéral TV (navigation drawer de tv-material) : Accueil, Calendrier, Classement, Euroleague,
   Déconnexion.

## Architecture

- Une seule activité Compose, navigation `androidx.navigation:navigation-compose`, le lecteur étant une
  destination comme les autres (fin de `PlayerActivity` séparée ; son code ExoPlayer est repris).
- Couche données : OkHttp + kotlinx.serialization, un client `Api` par famille de routes, modèles
  Kotlin calqués sur les réponses JSON réelles (lire `server/src/pages.rs`, `routes_*.rs` ; les
  fixtures `pages.expected.json` contiennent des scénarios avec leur `body` attendu, utilisables comme
  exemples de réponse dans les tests de parsing). Champs inconnus ignorés (`ignoreUnknownKeys`).
  S'il manque une information côté serveur (ex. état du doublage sur la fiche), l'ajouter au serveur
  est permis, en le signalant dans la PR.
- ViewModels simples (état chargement / données / erreur), pas de base locale ; seule la position de
  reprise est stockée (DataStore).
- Supprimés : `MainActivity` WebView, `WebBridge`, `TrustedUrls`, pont `playNative`. Côté web, le champ
  `dub` de `appBridge.ts` devient inutile pour l'APK mais n'est pas retiré (hors périmètre).

## Livraison

- Une PR Gitea (branche `feat/firetv-native`), CI Android existante (`.gitea/workflows/android.yml`).
- Version **0.4.0** ; tag `android-v0.4.0` posé seulement à la demande de Michael.
- Vérification : tests JVM (parsing, logique lecteur / doublage, navigation de base), puis essai de
  Michael sur la Fire TV.

## Laissé au constructeur

Découpage des composables, palette et typographie (sobre, lisible à 3 m, fond sombre), taille des
cartes, gestion fine des erreurs réseau (message + bouton Réessayer), images d'équipes (logos déjà
servis ou dessinés en local).
