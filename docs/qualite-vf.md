# Vérifier la traduction et le doublage français

## Choisir une voix

Dans **Paramètres → Traduction et voix → Voix du doublage**, un administrateur
peut [écouter le duo](../public/duo-francais.mp3) et régler les prochaines pistes.

| Si vous souhaitez… | Réglage conseillé |
| --- | --- |
| Retrouver les voix du match, avec l’autorisation des personnes concernées | **Commentateurs du match**, réglage initial. BasketLand essaie jusqu’à quatre extraits distincts du locuteur, puis réutilise si nécessaire une voix clonée du même match. Les voix prédéfinies sont réservées au **Duo français**. |
| Éviter la reprise des timbres ou réduire l’influence de la foule | **Duo français**. Les deux voix de démonstration alternent selon les locuteurs reconnus. Une seule voix est utilisée si un seul locuteur est détecté. |
| Obtenir un commentaire plus énergique | **Voix MiniMax** ([extrait](../public/voix-minimax.mp3)). Voix du catalogue, synthèse en ligne, limitée par le quota du forfait. La première voix est anglaise à l’origine : un léger accent est possible. |
| Corriger un nom mal prononcé | Dans **Prononciation des noms**, saisir par exemple `Wemby = Ouèm-bi`, une entrée par ligne. Le nom complet a priorité. L’orthographe des sous-titres ne change pas. |

**Écouter les suggestions NBA** compare la lecture initiale du duo à une
lecture proposée, avec une courte pause entre les deux. Les extraits sont
fournis dans l’application. Les ajouts conservent les lignes existantes,
puis on peut modifier la liste avant d’enregistrer. Ces essais de Reverb
ont été comparés aux enregistrements des effectifs des
[Knicks](https://www.nba.com/knicks/roster),
[Warriors](https://www.nba.com/warriors/roster) et du
[Thunder](https://www.nba.com/thunder/roster). Le rendu dépend de la voix.

Pour écouter une lecture personnalisée, choisir **Voix de l’essai** et, si plusieurs noms sont
proposés, **Nom à écouter**. Cliquer sur **Générer l’essai**, puis sur la
commande de lecture pour entendre « Le ballon est pour
Wemby ». Affiner l’écriture phonétique et recommencer si besoin. Cette écoute
utilise une voix du duo, y compris si le mode choisi pour le match reprend
les timbres d’origine. La prononciation peut donc varier pendant le match.
L’essai fonctionne sur processeur, sans piste de match. Le premier peut
nécessiter le téléchargement du modèle vocal (environ 1,1 Go). Si un travail
occupe le serveur, réessayer une fois qu’il est terminé.

Si aucun extrait ne convient, le doublage attend les prochains sous-titres.
Si aucune voix ne peut être clonée sur tout le match, la VO et les sous-titres
restent disponibles. On peut alors choisir le **Duo français**.
Une piste en cours garde ses réglages à la reprise. Sur la fiche du match,
**Refaire la VF doublée** relit les sous-titres existants avec les nouveaux
réglages vocaux. Pour un contresens, corriger ou relancer d’abord la traduction.
Pour un essai du début à la fin, choisir un match court dont on peut utiliser le son.

## Vérifier qui parle

Dans **Paramètres → Traduction et voix**, le bilan indique combien de voix
ont été préparées. Pour les nouveaux doublages, la ligne en dessous détaille
le nombre de répliques générées avec chaque voix. Un commentateur peut
parler plusieurs fois de suite. La répartition dépend des interventions
reconnues dans la VO. Les reprises vocales sont des essais de synthèse
pour une même réplique et gardent la voix choisie.

Si une ancienne VF donne presque tout le match à une seule voix, choisir
**Refaire la VF doublée**. BasketLand réexamine les empreintes conservées
sur la durée parlée de chaque réplique. Il garde les sous-titres et évite
de changer de voix au milieu d’une phrase.

## Garder le même volume entre les voix

Chaque nouvelle réplique vise **−19,5 LUFS en mono**. La ponctuation
conserve l’intonation d’une action forte. Le public et les exclamations
n’ajoutent plus de gain à la voix. Le même traitement s’applique aux
essais de prononciation et de correction.

Sur le web et Android TV, le son du match descend par défaut à 30 % du volume
choisi en un quart de seconde avant le commentaire. Dans le lecteur web,
**Son de la salle** mémorise le niveau choisi (15 %, 30 % ou 50 %). Le public
et les commentaires d’origine partagent cette piste. Elle reste au niveau
choisi pendant une demi-seconde après la phrase. Si la pause se prolonge, le son
revient progressivement en deux secondes. Si une nouvelle phrase arrive entre-temps,
le son redescend depuis le niveau atteint. La coupure du son et les
changements de volume s’appliquent aux deux pistes. Si la VF manque,
le lecteur rend le son d’origine au volume choisi.

Le nouveau mixage s’entend aussi sur les anciennes pistes. Pour appliquer
le traitement des voix à une VF déjà enregistrée, choisir **Refaire la VF
doublée**. Cela remplace l’audio et garde les sous-titres.

### Contrôler le niveau du commentaire

Le moteur mesure l’énergie pondérée K par fenêtres de 400 ms tous les
100 ms. Il écarte les silences selon les seuils de la
[recommandation UIT-R BS.1770](https://www.itu.int/rec/R-REC-BS.1770/en).
Pour une brève interjection de moins de 400 ms, il rapporte l’énergie
à la durée effective. Cette adaptation évite de suramplifier un « Oui ! ».
La correction varie doucement au sein de la phrase. Les crêtes sont
limitées localement à −4 dBFS avant montage pour garder de la marge
à l’encodage AAC et à l’ajout de la salle.

La cible correspond au commentaire mono de l’application. La
[recommandation EBU R 128](https://tech.ebu.ch/publications/r128) fixe
−23 LUFS pour un programme de télévision complet. Les niveaux mesurés
après accélération et compression peuvent varier légèrement.

Sur un fichier doublé, remplacer les deux temps par les bornes d’une
réplique en secondes depuis le début du fichier. Comparer les lignes
`Integrated loudness` et `True peak` du résumé de
[FFmpeg](https://ffmpeg.org/ffmpeg-filters.html#ebur128).

```sh
ffmpeg -nostats -hide_banner -i chunk-0.m4a \
  -af 'atrim=start=3.2:end=6.4,asetpts=PTS-STARTPTS,ebur128=peak=true:framelog=verbose' \
  -f null -
```

## Corriger un passage

1. Une fois la traduction terminée, ouvrir **Corriger une phrase** sous le
   lecteur avec un compte administrateur. Choisir la position du lecteur ou
   une phrase dans la liste. Rechercher un nom en anglais ou en français,
   avec ou sans accents. `104-99` retrouve « 104 à 99 ». **Avec des chiffres**
   retient les phrases qui contiennent au moins un chiffre dans l’une des
   langues. **Précédent** et **Suivant** parcourent les résultats. **À traduire**
   passe à la prochaine réplique écartée, en dehors du filtre si nécessaire.
2. Vérifier la transcription anglaise à l’écoute. Quand le doublage est
   prêt, **Version originale** et **VF enregistrée** reprennent la lecture
   au même instant, une seconde et demie avant la phrase si possible.
   Ce choix reste actif dans le lecteur courant, sans modifier la préférence
   pour les autres matchs. La VF enregistrée correspond à la piste existante.
   Si le match dispose de repères vidéo, **Vérifier dans le fil du match**
   affiche sur demande jusqu’à trois actions proches, entre les douze
   secondes avant la phrase et la fin de celle-ci. Les actions restent
   masquées quand les scores le sont. Utiliser **VO à…** pour vérifier le
   joueur ou le score à l’image. Ce calage est estimé et ne modifie pas le texte.
3. Écrire la phrase en français sur une ligne. Pour entendre le brouillon,
   choisir **Essayer la correction à voix haute**, l’une des voix du duo et
   **Générer l’essai**. Cette prise sur le processeur du serveur est privée.
   Elle utilise les prononciations de la VF à reprendre ou, en l’absence de
   voix enregistrées, celles des paramètres. Elle ne modifie aucune piste.
   Si la phrase risque de déborder, écouter aussi à la vitesse estimée ou
   raccourcir le texte puis refaire l’essai. La durée concerne la ligne seule.
   Le montage peut réunir plusieurs lignes ou décaler le début de la phrase.
4. Choisir **Enregistrer la correction**. Si une autre personne a modifié la
   phrase entre-temps, la saisie reste visible pour permettre de la recopier
   avant de recharger. Une fois la correction enregistrée, tous les spectateurs
   voient le nouveau texte. L’export WebVTT le reprend aussi.
   L’audio du tronçon concerné est retiré. Sélectionner **Reprendre la VF
   doublée** ou **Demander la VF doublée** pour générer le son manquant.
   Les autres passages restent disponibles. Terminer les corrections avant
   de lancer le doublage. L’enregistrement est bloqué pendant les travaux de
   traduction ou de doublage de ce match.

La correction concerne le replay courant. Retraduire automatiquement le
passage ou le match peut remplacer le texte saisi.

## Ce que le serveur vérifie

1. **Transcription.** Une pause acoustique entre deux mots aide à séparer les
   commentateurs même si leurs horodatages se touchent. L’effectif aide à
   distinguer un nom comme « White » d’un adjectif. Lorsque Whisper tourne
   sur processeur, le moteur respecte le plafond de fils imposé par OpenMP.
   Cela évite les boucles de symboles observées avec Whisper Small et Turbo
   quand `OMP_THREAD_LIMIT=1` dans le conteneur.
2. **Traduction.** Le contexte précise le match, l’action et les noms à garder.
   Une série de 12–2 n’est pas un bilan de saison. Le chrono est converti en
   durée avant traduction. Le contrôle compare les nombres, y compris les
   décimales, les paires dans l’ordre et les unités explicites. Quand chaque
   joueur est directement associé à une statistique dans les deux langues,
   il vérifie aussi l’attribution. Il repère certains contresens sur les
   fautes, le tir tenté et son résultat. Lorsque les deux équipes sont
   nommées avec le score, une inversion explicite du leader peut déclencher
   une nouvelle traduction. Il en va de même quand le panier et la passe
   sont attribués aux deux mêmes joueurs dans l'ordre inverse. Ces contrôles
   dépendent de la formulation. Une réponse tronquée, manifestement fausse
   ou restée en anglais entraîne une reprise limitée. En dernier recours,
   la ligne est marquée non traduite et le doublage l’ignore.
3. **Lecture.** Dans un bilan aux tirs, `2/3` se lit « deux sur trois ».
   Le moteur distingue les dates, les fractions ordinaires et les décomptes.
   Des prononciations de base existent entre autres pour Jokić, Dončić,
   [Tatum](https://en.wikipedia.org/wiki/Jayson_Tatum),
   [Stephen Curry](https://en.wikipedia.org/wiki/Stephen_Curry),
   [Shai](https://en.wikipedia.org/wiki/Shai_Gilgeous-Alexander) et
   [Wembanyama](https://en.wikipedia.org/wiki/Victor_Wembanyama).
   Elles ne changent ni la feuille de match ni le texte affiché.
4. **Référence du timbre.** BasketLand préfère une phrase complète à une
   fin de phrase coupée. Il cherche une proportion minimale de sons voisés
   sur l’extrait brut avant de retenir la référence. Cela limite les prises
   d’applaudissements que le nettoyage transforme parfois en sons tonals.
   En mode **Commentateurs du match**, une seconde transcription du court
   extrait nettoyé, avec [Whisper Tiny](https://huggingface.co/Systran/faster-whisper-tiny)
   sur le processeur, contrôle aussi les derniers mots. Un décalage entre la
   voix et le texte anglais peut faire répéter ces mots dans chaque phrase.
   Le moteur refait une fois l’encodage si les codes de la voix sont invalides
   ou constants. Il vérifie également les voix rechargées depuis le disque.
   Un rejet peut aussi venir d’une erreur de Whisper sur un nom propre.
   Pour une machine hors ligne, [précharger les modèles](#refaire-le-banc-vocal)
   quand la connexion est disponible. Hors Docker, `WHISPER_PYTHON` doit désigner le Python
   avec `faster-whisper`. Le mode **Duo français** fonctionne sans ce contrôle.
5. **Prise et montage.** Le moteur rejette notamment le silence, les clics
   isolés et les valeurs audio non finies. Il protège les consonnes aux
   extrémités et conserve les pauses internes. Quand une réplique de plusieurs
   mots se termine par une lettre sans ponctuation, la synthèse française
   reçoit un point pour mieux prononcer le dernier mot. Les sous-titres ne
   changent pas. Le moteur peut demander une seconde
   prise pour une phrase trop longue. Le montage tient compte du retard
   précédent et accélère la parole jusqu’à ×1,30. Si une réplique dépasse
   la limite entre deux tronçons, la suivante attend la fin des derniers mots.
   Le serveur vérifie aussi le raccord après un saut dans la vidéo qui a
   fait produire les tronçons dans le désordre. Le bilan indique les reprises retenues, les répliques
   accélérées, les décalages et les échecs.

Ces contrôles laissent passer certains contresens et peuvent écarter une
reformulation valable. Une faute de transcription, deux voix simultanées ou
un nom absent de l’effectif peuvent encore tromper le système. Un signal sans
saturation peut être mal articulé. Pour décider, écouter les changements de
voix, les chiffres et les fins de phrase en regardant le match.

## Comparer deux modèles de traduction

Les deux corpus sont intégrés au serveur. Le premier contient 70 phrases et
le second 30 phrases sur d’autres équipes. Lancer les commandes lorsque le
serveur est libre. Les poids absents seront téléchargés au premier essai si
Ollama est embarqué. Adapter `basketland` au nom du conteneur.

```sh
docker exec -u node basketland basketland-server bench translate \
  --details --seed 20261222 \
  --models hf.co/tencent/Hy-MT3-7B-GGUF:Q8_0,hf.co/tencent/Hy-MT3-7B-GGUF:Q4_K_M

docker exec -u node basketland basketland-server bench translate \
  --corpus validation --details --seed 20261222 \
  --models hf.co/tencent/Hy-MT3-7B-GGUF:Q8_0,hf.co/tencent/Hy-MT3-7B-GGUF:Q4_K_M
```

`--corpus` accepte aussi un chemin dans le conteneur vers un JSON au
[même format](../server/bench/translate_validation.json). `--details` affiche
les paires anglais/français dans l’ordre, avec `null` pour un échec.
La graine stabilise les comparaisons Hy-MT3. Elle ne s’applique pas aux
matchs, et le matériel peut modifier les résultats. Le nombre de lignes
invalides ne mesure pas à lui seul la qualité du français. Vérifier notamment
qui marque, qui commet la faute, la réussite du tir et l’ordre du score.

## Refaire le banc vocal

Le premier usage télécharge les fichiers manquants. Pour préparer le
conteneur à l’avance, y compris le contrôle des timbres, lancer si besoin
la commande suivante en adaptant le nom du conteneur.

```sh
docker exec -u node basketland sh -c '/opt/voice/bin/python -I /app/scripts/voice_worker.py --download-root "${MODELS_DIR:-/data/models}/voice" --download-only'
```

Le dossier de sortie doit être neuf. `--voice male`, `--voice female` et
`--voice clone` permettent de limiter l’essai à une seule voix.

```sh
docker exec -u node basketland /opt/voice/bin/python -I \
  /app/scripts/bench_voice.py /data/essai-voix --device cpu
```

Le [script](../scripts/bench_voice.py) génère 20 phrases par voix à 24 kHz.
La troisième voix s’appuie sur une référence **anglaise synthétique**. On
peut remplacer `cpu` par `cuda` sur une installation compatible. Les fichiers
WAV servent à l’écoute. `takes.jsonl` contient le texte, le temps disponible,
la durée de chaque prise, sa crête, le temps de calcul et les erreurs
éventuelles. Un débordement isolé ne prédit pas le retard de toute une piste.

### Repères pour interpréter le résultat

Sur processeur, avec Reverb-TTS 1.0.1 en `int8`, les mêmes 20 textes et les
mêmes trois voix ont servi à comparer la révision `59b641f` à cette version.
Les 60 prises étaient lisibles dans les deux cas. Avec une accélération
maximale de ×1,30, 11 prises dépassaient leur créneau de plus de 10 ms
avant les corrections, contre 3 après. Une deuxième prise coûte du temps
de calcul. Le débit réel dépend de la carte, de la longueur des phrases
et des voix.

Pour évaluer la diction, deux moteurs ont retranscrit les fichiers français.
Après normalisation des nombres, des accents et de certains sigles, les
écarts cumulés sur 453 mots sont passés de 45 à 32 avec Parakeet v3 et
de 74 à 62 avec Whisper Small. La mesure inclut les erreurs des moteurs
d’écoute, par exemple « Jalen » pour « Jaylen ». Réécouter les fichiers
reste indispensable.

Sur un autre essai avec 40 lectures anglaises de
[LibriSpeech](https://www.openslr.org/12/) mélangées à des
[applaudissements](https://github.com/karolpiczak/ESC-50), un filtrage
intégral par DeepFilterNet avant Parakeet a dégradé la reconnaissance.
Le nettoyage reste réservé aux extraits qui servent à reprendre le timbre.

## Pourquoi ces modèles

- [Hy-MT3 7B de Tencent](https://huggingface.co/tencent/Hy-MT3-7B) fournit des
  consignes adaptées au contexte et au glossaire. BasketLand utilise son
  gabarit et les paramètres conseillés. Les deux
  [versions GGUF](https://huggingface.co/tencent/Hy-MT3-7B-GGUF) ont été testées
  avec Ollama. Q8_0 reste le choix initial. Q4_K_M réduit la mémoire requise.
- [Reverb-TTS de Software Mansion](https://huggingface.co/software-mansion/Reverb-TTS)
  propose deux voix françaises et un transfert de timbre entre langues.
  Suivre les [conseils sur les références](https://github.com/software-mansion-labs/Reverb-TTS/blob/main/docs/usage.md).
  Les poids sont sous [CC BY-NC 4.0](https://creativecommons.org/licenses/by-nc/4.0/deed.fr).
  L’extrait du duo a été généré avec les voix fournies par Software Mansion.
- [Piper UPMC](https://huggingface.co/rhasspy/piper-voices/blob/main/fr/fr_FR/upmc/medium/MODEL_CARD)
  et [Kokoro](https://huggingface.co/hexgrad/Kokoro-82M/blob/main/VOICES.md#french)
  ont également lu les 20 phrases sur processeur. La retranscription par
  [Parakeet v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) a relevé
  davantage d’écarts avec ces voix. Ce test confond certaines homophonies,
  les erreurs de reconnaissance et les problèmes de diction. Il ne donne
  aucune note de naturel ou de ressemblance.
- [Qwen3-TTS Base 0,6B](https://huggingface.co/Qwen/Qwen3-TTS-12Hz-0.6B-Base)
  a été essayé sur processeur avec la même référence anglaise synthétique.
  Sur les trois premiers extraits, l’accent anglais est plus marqué à
  l’écoute et les prises dépassent davantage les créneaux. Le score de
  101 à 99 prend 3,15 s avec ce moteur. Reverb, avec la reprise de durée
  de BasketLand, le lit en 2,19 s. Cette comparaison porte sur ces réglages.
  [OmniVoice](https://huggingface.co/k2-fsa/OmniVoice), à l’origine de Reverb,
  a été étudié sur documentation.

Pour le vocabulaire sportif, voir le [glossaire NBA](https://www.nba.com/stats/help/glossary)
et les [règles relatives aux fautes](https://official.nba.com/rule-no-12-fouls-and-penalties/).
Pour le calcul sur processeur, consulter le [parallélisme de CTranslate2](https://opennmt.net/CTranslate2/parallel.html)
et le [plafond de fils OpenMP](https://www.openmp.org/spec-html/5.1/openmpse67.html).
