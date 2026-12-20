# Appli Fire TV native : plan d'implémentation

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** remplacer l'APK WebView par une appli Fire TV entièrement native (Compose for TV) qui n'appelle que l'API JSON du conteneur, lecteur compris.

**Architecture:** une seule activité Compose, navigation `navigation-compose` dont le lecteur est une destination. Couche données OkHttp + kotlinx.serialization avec cookie jar persistant ; logique testable en JVM (fonctions pures, ViewModels avec `Api` factice, MockWebServer). Le doublage reprend `DubSync` / `DubController` existants, portés sur OkHttp.

**Tech Stack:** Kotlin 2.0.21, AGP 8.7.3, compileSdk 35, minSdk 28, Jetpack Compose (BOM), `androidx.tv:tv-material`, `navigation-compose`, kotlinx.serialization, OkHttp 4 (+ mockwebserver en test), Media3 1.8.0 (+ `media3-datasource-okhttp`), DataStore Preferences, kotlinx-coroutines-test.

**Spec:** `docs/superpowers/specs/2026-12-19-firetv-native-design.md`

## Global Constraints

- Fire TV uniquement, navigation au pavé directionnel ; focus toujours visible ; Retour cohérent.
- Aucune WebView, aucune dépendance Google Play Services.
- `applicationId` `app.basketland` et signature inchangés ; version **0.4.0** (`blVersionName` par défaut `0.4.0-dev`).
- Media3 reste en **1.8.0** (1.9+ exige compileSdk 36) ; toute bibliothèque doit fonctionner avec compileSdk 35 / AGP 8.7.3 (choisir la dernière version compatible, sinon la précédente).
- Serveur : `BuildConfig.SITE_URL` = `https://land.vonrodbox.eu`. Session = cookie `bl_session` (30 jours, prolongé par `Set-Cookie`). Aucune autre forme d'authentification.
- Toute requête POST : `Content-Type: application/json`, corps objet JSON, en-tête `Origin: <SITE_URL>`.
- Scores toujours affichés : ne jamais envoyer le cookie `bl_spoilers`, aucun réglage de masquage.
- Pas d'administration dans l'appli (pas de lancement de traduction / doublage, pas de réglages).
- Textes de l'interface en français.
- Vérification locale : `cd android && . /root/dev/.tools/android/env.sh && ./gradlew --no-daemon lintDebug testDebugUnitTest assembleDebug` (c'est aussi la commande de la CI).
- Commits : `git -c user.name=Claude -c user.email=noreply@anthropic.com commit`.

## Contrat API (relevé dans le code serveur, à respecter)

- DTO match (`server/src/present.rs:60-98`) : `id, date_paris, day_paris, time_paris, status ("scheduled"|"live"|"final"), status_detail, period, clock_display, home/away {abbr, name, score|null, logo}` (logo NBA relatif : `/logos/nba/96/<abbr>.webp`, public ; sinon URL absolue), `video {available, ok_id|null, duration|null, kind ("hls"|"mp4"|null), src|null}`, `tv_fr?`. Listes : en plus `hasReplay, hasVf, vf {state "none"|"ready"|"running"|"partial", pct?}`.
- `GET /api/pages/home` : `live[]`, `replays[]`, `days [{key, games[]}]`, `today`.
- `GET /api/pages/matchs?d=YYYY-MM-DD` : `selected`, `day {games[], prev|null, next|null}`.
- `GET /api/pages/matchs/{id}` : `match` (DTO sans `vf`), `linescore {periods[{label, away, home}]}|null`, `has_video`. 404 = `{error}`.
- `GET /api/pages/classement` : `conferences [{conference, rows [{abbr, name, wins, losses, pct, gb, streak, last10, seed}]}]`.
- `GET /api/pages/euroleague` : `upcoming[]`, `results[]`, `standings[]` (jeu : `home/away {name, crest|null, score|null}, day_paris, time_paris, status, round_label` ; classement : `position, name, wins, losses, diff`).
- `GET /api/matches/{id}/subtitles` → `commentary.status` (`disabled|none|queued|running|ready|failed`) ; VTT prêt : `GET /api/matches/{id}/subtitles.vtt`.
- `GET /api/matches/{id}/dub` → `status` (`none|waiting|running|partial|ready|disabled|failed`), `progress?`, `chunks[]` (déjà parsé par `DubManifest.parse`).
- `GET /api/video/{ok_id}/qualities` → `{qualities [{name, height|null}], default|null}` ; MP4 : `file.mp4?q=<name>` (omettre si = `default`).
- `POST /api/matches/{id}/watching {t: int}` → 204, toutes les 20 s pendant la lecture et à chaque reprise de lecture ; 401 ignoré.
- `POST /api/auth/device/start {name}` → `{device_code, user_code, expires_in, interval}` (429 = trop d'essais) ; `POST /api/auth/device/poll {device_code}` → `{status: "pending"|"expired"|"approved"}`, cookie posé à l'approbation ; sonder toutes les `max(2, interval)` s.
- 401 sur toute route protégée : `{"error":"non connecté"}`.

## Review Focus

1. Serveur injoignable ou réseau coupé au démarrage ou sur un écran → message + bouton « Réessayer » focalisé, jamais de plantage ni de renvoi vers la connexion (test : Task 2 `networkErrorIsNotUnauthorized`, Task 5 `homeErrorThenRetry`).
2. Retour ou bouton Accueil pendant la lecture → lecture arrêtée et lecteurs libérés, aucun son en arrière-plan (test : Task 7 `stopReleasesBothPlayers`).
3. Session expirée pendant une lecture → lecteur arrêté, écran de connexion (test : Task 2 `unauthorizedEmitsEvent` + Task 7 `unauthorizedStopsPlayback`).
4. Match sans replay, VF partielle, doublage en cours → seules les versions jouables sont proposées, les autres affichent leur état (test : Task 6 `versionsTable`).
5. Liste vide (aucun match ce jour-là) → message, et le focus reste atteignable (test : Task 5 `emptyDayState`).

---

### Task 1: Socle Compose et dépendances

**Files:**
- Modify: `android/build.gradle.kts`, `android/app/build.gradle.kts`, `android/app/proguard-rules.pro`
- Create: `android/app/src/main/java/app/basketland/ui/theme/Theme.kt`

**Interfaces:**
- Produces: `@Composable fun BasketlandTheme(content: @Composable () -> Unit)` (tv-material `MaterialTheme`, schéma sombre, couleur d'accent orange basket).

- [ ] **Step 1:** ajouter les plugins `org.jetbrains.kotlin.plugin.compose` et `org.jetbrains.kotlin.plugin.serialization` (2.0.21), `buildFeatures.compose = true`, les dépendances de l'en-tête (Tech Stack), `blVersionName` par défaut `0.4.0-dev`. Règles ProGuard de kotlinx.serialization et OkHttp.
- [ ] **Step 2:** écrire `Theme.kt`.
- [ ] **Step 3:** lancer la commande de vérification. Attendu : BUILD SUCCESSFUL, tests existants (`DubSyncTest`, `TrustedUrlsTest`, `UpdateCheckerTest`) verts.
- [ ] **Step 4:** commit `Fire TV : socle Compose for TV`.

### Task 2: Réseau, session et modèles

**Files:**
- Create: `android/app/src/main/java/app/basketland/data/Net.kt`, `PersistentCookieJar.kt`, `Api.kt`, `Models.kt`
- Test: `android/app/src/test/java/app/basketland/data/ApiTest.kt`, `ModelsTest.kt`, `src/test/resources/` (réponses JSON tirées des `body` de `server/tests/fixtures/pages.expected.json` : un scénario accueil, un calendrier, une fiche match)

**Interfaces:**
- Produces:
  - `class PersistentCookieJar(prefs: SharedPreferences) : CookieJar` ; `fun hasSession(): Boolean` ; `fun clear()`.
  - `object AuthEvents { val unauthorized: SharedFlow<Unit> }`
  - `fun buildClient(base: HttpUrl, jar: PersistentCookieJar, userAgent: String): OkHttpClient` : intercepteur qui ajoute `Origin` sur les POST et émet `AuthEvents.unauthorized` sur tout 401 (sauf `/watching`).
  - `sealed interface ApiResult<out T> { data class Ok<T>(val value: T); object Unauthorized; data class Failed(val message: String) }` (`Failed` = réseau / 5xx / 404, message français).
  - `class Api(client: OkHttpClient, base: HttpUrl)` avec des fonctions `suspend` qui renvoient toutes `ApiResult<…>` : `home(): HomePage`, `day(date: String?): DayPage`, `match(id: Int): MatchPage`, `standings(): StandingsPage`, `euroleague(): EuroleaguePage`, `subtitlesStatus(id: Int): String`, `dubStatus(id: Int): DubStatus`, `qualities(okId: String): Qualities`, `deviceStart(name: String): DeviceStart`, `devicePoll(code: String): String`, `watching(id: Int, t: Int)` ; `fun absolute(path: String): String`.
  - `Models.kt` : `@Serializable` `Team, Video, MatchDto (+ hasReplay, hasVf, vf: VfState? par défaut null), HomePage, DayPage, MatchPage, Linescore, StandingsPage, EuroleaguePage, DubStatus(status, progress?), Qualities, DeviceStart` selon le Contrat API ; `Json { ignoreUnknownKeys = true; explicitNulls = false }`.

- [ ] **Step 1: tests qui échouent.** `ModelsTest` : `parsesHome` (les trois fichiers de ressources se décodent ; un match a `home.abbr`, `video.kind`), `parsesMatchPageWithoutVf`. `ApiTest` (MockWebServer) : `cookieSurvivesNewJar` (un `Set-Cookie: bl_session=x` reçu → nouveau `PersistentCookieJar` sur les mêmes prefs l'envoie), `postSendsOriginAndJson`, `unauthorizedEmitsEvent` (401 → `ApiResult.Unauthorized` + émission), `networkErrorIsNotUnauthorized` (serveur coupé → `Failed`, aucune émission), `neverSendsSpoilerCookie`.
- [ ] **Step 2:** lancer `./gradlew testDebugUnitTest --tests 'app.basketland.data.*'`. Attendu : échec de compilation / FAIL.
- [ ] **Step 3:** implémenter les quatre fichiers.
- [ ] **Step 4:** relancer. Attendu : PASS.
- [ ] **Step 5:** commit `Fire TV : client API, cookie de session persistant, modèles`.

### Task 3: Connexion par code

**Files:**
- Create: `android/app/src/main/java/app/basketland/ui/login/LoginViewModel.kt`, `LoginScreen.kt`
- Test: `android/app/src/test/java/app/basketland/ui/login/LoginViewModelTest.kt`

**Interfaces:**
- Consumes: `Api.deviceStart`, `Api.devicePoll`.
- Produces: `sealed interface LoginState { object Starting; data class Code(val userCode: String, val url: String); object Done; data class Error(val message: String) }` ; `class LoginViewModel(api: Api, deviceName: String, scope: CoroutineScope)` avec `val state: StateFlow<LoginState>`, `fun start()`, `fun retry()`. `LoginScreen(vm, onLoggedIn: () -> Unit)` : code en très grand, adresse `land.vonrodbox.eu/appareil`, bouton « Nouveau code ».

- [ ] **Step 1: tests qui échouent** (`runTest`, `Api` sur MockWebServer) : `showsCodeThenDone` (start → `Code("ABCD-EFGH", …)`, poll `pending` puis `approved` → `Done`), `pollsAtServerInterval` (interval 5 → pas de second poll avant 5 s virtuelles), `expiredRestarts` (poll `expired` → nouveau `deviceStart`), `tooManyAttempts` (429 → `Error("Trop d'essais, réessayez dans quelques minutes")`).
- [ ] **Step 2:** lancer ces tests. Attendu : FAIL.
- [ ] **Step 3:** implémenter (nom d'appareil : `"Fire TV " + Build.MODEL`, passé par l'écran).
- [ ] **Step 4:** relancer. Attendu : PASS.
- [ ] **Step 5:** commit `Fire TV : connexion par code`.

### Task 4: Coque de l'appli et navigation

**Files:**
- Create: `android/app/src/main/java/app/basketland/ui/AppNav.kt`, `ui/Routes.kt`, `ui/common/Status.kt`
- Modify (réécrit) : `android/app/src/main/java/app/basketland/MainActivity.kt`
- Test: `android/app/src/test/java/app/basketland/ui/RoutesTest.kt`

**Interfaces:**
- Consumes: `PersistentCookieJar.hasSession`, `AuthEvents.unauthorized`, `LoginScreen`.
- Produces:
  - `object Routes { const val LOGIN; HOME; DAY; MATCH; PLAYER; STANDINGS; EUROLEAGUE; fun day(date: String?): String; fun match(id: Int): String; fun player(id: Int, version: Version, startSec: Long): String }` ; `enum class Version { VO, VF_SUBS, VF_DUB }`.
  - `@Composable fun LoadState<T>(result: ApiResult<T>?, onRetry: () -> Unit, content: @Composable (T) -> Unit)` dans `Status.kt` : chargement, erreur + bouton « Réessayer » focalisé, sinon contenu.
  - `AppNav` : `NavHost` ; départ `LOGIN` si pas de session, sinon `HOME` ; tiroir de navigation tv-material (Accueil, Calendrier, Classement, Euroleague, Déconnexion) sur toutes les destinations sauf `LOGIN` et `PLAYER` ; `AuthEvents.unauthorized` → `cookieJar.clear()` + navigation vers `LOGIN` en vidant la pile.
  - `MainActivity` : `ComponentActivity` qui pose `BasketlandTheme { AppNav(...) }` et instancie `Api` une fois (objet `AppGraph` dans `MainActivity.kt` ou `App.kt`).

- [ ] **Step 1: test qui échoue** : `RoutesTest.playerRouteRoundTrip` (`Routes.player(42, Version.VF_DUB, 125)` se relit en `42`, `VF_DUB`, `125` via la fonction d'analyse des arguments exposée par `Routes`).
- [ ] **Step 2:** lancer. Attendu : FAIL.
- [ ] **Step 3:** implémenter ; les écrans pas encore écrits sont des `Text("…")` provisoires.
- [ ] **Step 4:** commande de vérification complète. Attendu : PASS + assembleDebug OK.
- [ ] **Step 5:** commit `Fire TV : navigation et tiroir`.

### Task 5: Accueil et calendrier

**Files:**
- Create: `android/app/src/main/java/app/basketland/ui/home/HomeViewModel.kt`, `HomeScreen.kt`, `ui/day/DayViewModel.kt`, `DayScreen.kt`, `ui/common/MatchCard.kt`, `ui/common/Badges.kt`
- Test: `android/app/src/test/java/app/basketland/ui/BadgesTest.kt`, `HomeViewModelTest.kt`, `DayViewModelTest.kt`

**Interfaces:**
- Consumes: `Api.home`, `Api.day`, `Api.absolute`, `LoadState`, `Routes.match`.
- Produces: `fun badges(m: MatchDto): List<String>` ; `@Composable fun MatchCard(m: MatchDto, onClick: () -> Unit)` (logos, équipes, score si présent, heure Paris `time_paris`, badges ; bordure épaisse au focus) ; `HomeViewModel(api).state: StateFlow<ApiResult<HomePage>?>`, `fun reload()` ; `DayViewModel(api, initial: String?)` avec `fun previous()`, `fun next()`.
- Accueil : rangée « En direct » (si non vide), rangée « Replays » (`replays`), puis une rangée par jour de `days`. Calendrier : titre du jour, flèches gauche / droite du pavé sur le titre = jour précédent / suivant (`prev` / `next`), grille de cartes.

- [ ] **Step 1: tests qui échouent** : `BadgesTest.badgesTable` (replay + VF prête → `["Replay","VF"]` ; VF `running` pct 40 → contient `"VF 40 %"` ; pas de replay → `[]`) ; `HomeViewModelTest.homeErrorThenRetry` (500 → `Failed`, `reload()` après réponse 200 → `Ok`) ; `DayViewModelTest.nextUsesServerNext` (`next()` charge `?d=` égal à `day.next`) et `emptyDayState` (`games` vide → `Ok` avec liste vide ; l'écran affiche « Aucun match ce jour-là »).
- [ ] **Step 2:** lancer. Attendu : FAIL.
- [ ] **Step 3:** implémenter (badge doublage absent des listes : le serveur ne le donne pas, choix assumé).
- [ ] **Step 4:** relancer + vérification complète. Attendu : PASS.
- [ ] **Step 5:** commit `Fire TV : accueil et calendrier`.

### Task 6: Fiche match et reprise

**Files:**
- Create: `android/app/src/main/java/app/basketland/ui/match/MatchViewModel.kt`, `MatchScreen.kt`, `Versions.kt`, `data/ResumeStore.kt`
- Test: `android/app/src/test/java/app/basketland/ui/match/VersionsTest.kt`, `data/ResumeStoreTest.kt`

**Interfaces:**
- Consumes: `Api.match`, `Api.subtitlesStatus`, `Api.dubStatus`, `Routes.player`, `Version`.
- Produces:
  - `data class VersionOption(val version: Version, val playable: Boolean, val label: String)` ; `fun versions(hasVideo: Boolean, subtitles: String, dub: String, dubPct: Int?): List<VersionOption>`.
  - `class ResumeStore(prefs: SharedPreferences)` : `fun get(matchId: Int): Long?`, `fun set(matchId: Int, sec: Long, durationSec: Long?)` (ne garde pas une position < 30 s ni à moins de 60 s de la fin : elle est effacée).
  - Écran : en-tête (logos, noms, score, statut), tableau des quarts si `linescore`, boutons de version (non jouables grisés avec leur libellé d'état, non focalisables), puis « Reprendre à mm:ss » (si position gardée) et « Depuis le début ». Sans vidéo : « Pas encore de replay ».
- Table `versions` : VO jouable si `hasVideo`. VF sous-titrée jouable si `subtitles == "ready"` ; `queued|running` → « VF en préparation » ; sinon absente. VF doublée jouable si `dub == "ready"` ; `waiting|running|partial` → « Doublage en cours » (+ ` (pct %)` si connu) ; sinon absente. Sans vidéo : liste vide.

- [ ] **Step 1: tests qui échouent** : `VersionsTest.versionsTable` (les cas ci-dessus, dont « sans vidéo → vide », « dub partial 50 → non jouable, "Doublage en cours (50 %)" ») ; `ResumeStoreTest.keepsMiddleDropsEdges` (20 s → null ; 600 s → 600 ; durée 3000, 2950 s → null).
- [ ] **Step 2:** lancer. Attendu : FAIL.
- [ ] **Step 3:** implémenter ; la fiche relit sous-titres et doublage à chaque retour sur l'écran.
- [ ] **Step 4:** relancer + vérification complète. Attendu : PASS.
- [ ] **Step 5:** commit `Fire TV : fiche match, versions, reprise`.

### Task 7: Lecteur intégré

**Files:**
- Create: `android/app/src/main/java/app/basketland/player/PlaybackPlan.kt`, `PlayerSession.kt`, `ui/player/PlayerScreen.kt`
- Modify: `android/app/src/main/java/app/basketland/DubController.kt` (OkHttp au lieu de `HttpURLConnection` ; constructeur `(video, audio, manifestBase: String, client: OkHttpClient)`)
- Delete: `PlayerActivity.kt`, `MediaController.kt`
- Test: `android/app/src/test/java/app/basketland/player/PlaybackPlanTest.kt`, `PlayerSessionTest.kt`

**Interfaces:**
- Consumes: `MatchDto.video`, `Version`, `Api.absolute`, `Api.qualities`, `Api.watching`, `ResumeStore`, `AuthEvents`, `DubController`, `DubSync`.
- Produces:
  - `data class PlaybackPlan(val url: String, val mime: String, val subtitlesUrl: String?, val dubManifestUrl: String?)` ; `fun planFor(match: MatchDto, version: Version, quality: String?, defaultQuality: String?, api: Api): PlaybackPlan` : `src` absolu ; MIME `video/mp4` si `kind == "mp4"` sinon `application/x-mpegURL` ; `?q=` ajouté seulement en MP4 et si `quality != defaultQuality` ; sous-titres = `…/subtitles.vtt` pour `VF_SUBS` ; manifeste = `…/api/matches/{id}/dub` pour `VF_DUB`.
  - `class PlayerSession(ctx, client: OkHttpClient, api: Api, resume: ResumeStore, matchId: Int, durationSec: Long?, scope: CoroutineScope, players: PlayerFactory)` : `fun start(plan: PlaybackPlan, startSec: Long)`, `fun seekBy(deltaSec: Int)`, `fun changeQuality(name: String)` (garde la position), `fun stop()` (enregistre la position, libère vidéo + audio doublage, idempotent). Signale `watching` toutes les 20 s en lecture et à chaque reprise ; enregistre la position toutes les 10 s. Sur `AuthEvents.unauthorized` → `stop()`. `interface PlayerFactory { fun video(): ExoPlayer; fun audio(): ExoPlayer }` (injectée pour les tests ; la vraie utilise `OkHttpDataSource.Factory(client)`).
  - `PlayerScreen(matchId, version, startSec)` : `PlayerView` en `AndroidView`, plein écran ; pavé gauche / droite = −10 / +10 s quand la barre est masquée ; menu « Qualité » (MP4 seulement) et « Sous-titres » (activables en `VF_DUB` si prêts) ; `DisposableEffect` → `stop()` ; `Lifecycle.ON_STOP` → `stop()` puis retour à la fiche ; erreur de lecture → message français + Retour.

- [ ] **Step 1: tests qui échouent** : `PlaybackPlanTest.hlsVo`, `mp4WithQuality` (`q` absent si égal à `default`), `vfSubs`, `vfDub` ; `PlayerSessionTest` (Robolectric ou fausses `ExoPlayer` via `PlayerFactory` + horloge de test) : `stopReleasesBothPlayers` (vidéo et audio libérés, deux `stop()` sans erreur), `watchingEvery20s` (MockWebServer reçoit `{"t":…}` à 0 s puis 20 s), `savesResumeOnStop`, `unauthorizedStopsPlayback`.
- [ ] **Step 2:** lancer. Attendu : FAIL.
- [ ] **Step 3:** implémenter ; reprendre de `PlayerActivity` le style des sous-titres et le voile anti-écran noir s'il y en a un ; garder `DubSyncTest` vert.
- [ ] **Step 4:** relancer + vérification complète. Attendu : PASS.
- [ ] **Step 5:** commit `Fire TV : lecteur intégré (VO, VF, doublage, qualité, reprise)`.

### Task 8: Classement et Euroleague

**Files:**
- Create: `android/app/src/main/java/app/basketland/ui/standings/StandingsScreen.kt`, `ui/euroleague/EuroleagueScreen.kt` (ViewModels dans les mêmes fichiers)
- Test: `android/app/src/test/java/app/basketland/ui/StandingsTest.kt`

**Interfaces:**
- Consumes: `Api.standings`, `Api.euroleague`, `LoadState`.
- Produces: `fun standingsRows(p: StandingsPage): List<Pair<String, List<StandingRow>>>` (conférences dans l'ordre reçu, lignes triées par `seed`). Classement : deux colonnes (Est / Ouest), lignes focalisables pour le défilement. Euroleague : rangées « À venir » et « Résultats », puis le classement.

- [ ] **Step 1: test qui échoue** : `StandingsTest.sortedBySeed` (lignes données dans le désordre → triées).
- [ ] **Step 2:** lancer. Attendu : FAIL.
- [ ] **Step 3:** implémenter.
- [ ] **Step 4:** relancer + vérification complète. Attendu : PASS.
- [ ] **Step 5:** commit `Fire TV : classement et Euroleague`.

### Task 9: Nettoyage, mise à jour de l'appli, livraison

**Files:**
- Delete: `WebBridge.kt`, `TrustedUrls.kt`, `src/test/.../TrustedUrlsTest.kt`, `res/xml/network_security_config.xml` si devenu inutile
- Modify: `UpdateChecker.kt` (prend une `ComponentActivity`, appelé depuis `MainActivity`), `AndroidManifest.xml` (une seule activité, `LEANBACK_LAUNCHER` conservé, plus de `PlayerActivity`), `README.md` (section Android : appli Fire TV native, plus de WebView)
- Test: `UpdateCheckerTest` existant

- [ ] **Step 1:** supprimer, adapter, puis `grep -rn "WebView\|CookieManager\|playNative" android/` → aucun résultat.
- [ ] **Step 2:** commande de vérification complète. Attendu : lint, tests et assembleDebug OK.
- [ ] **Step 3:** commit `Fire TV : retrait de la WebView, mise à jour par l'appli`.
- [ ] **Step 4:** pousser `feat/firetv-native`, ouvrir la PR Gitea (`tea pulls create`), attendre la CI Android verte. Ne pas poser de tag.
