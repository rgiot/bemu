# Photos d'étalonnage du CTM644

`CTMCAL.BIN` (un binaire AMSDOS) affiche 34 écrans à photographier sur un vrai CPC avec un CTM644.
`ctmcal.dsk` contient le même fichier. On le lance avec `RUN"CTMCAL` ; sur un 464 avec un DDI-1, taper d'abord `|DISC`.
ESPACE passe à l'écran suivant, B revient au précédent.
Le numéro de chaque écran est affiché en haut à gauche : il permet de retrouver quel écran est sur quelle photo.

| Écran | Ce qu'il montre | Ce qu'il mesure |
|---|---|---|
| 00 | les consignes | |
| 01, 02 | les 27 couleurs en grands carrés : les couleurs 1 à 12, puis 14 à 25 ; du blanc (26) et du gris (13) dans les quatre coins des deux écrans, du noir autour | les couleurs côte à côte ; les coins relient les deux photos entre elles et montrent si le tube est aussi lumineux partout |
| 03 | mode 2, blanc sur noir : plein, colonnes de 1, 2, 4 et 8 points, une ligne sur deux, un damier d'un point | la netteté, l'étalement du faisceau, les lignes de balayage |
| 04 | mode 1 : rouge, vert, bleu, puis rouge/vert, rouge/bleu, vert/bleu, et chacun à côté du noir, un pixel chacun | comment deux couleurs voisines se mélangent |
| 05 | une grille de lignes d'un point, tous les 32 points et toutes les 20 lignes, qui encadre l'image | la géométrie : courbure, taille, inclinaison |
| 06 | un border blanc autour de l'image noire, avec son cadre et une croix au centre | où l'image se place dans la zone balayée |
| 07 à 33 | chaque couleur, de 0 à 26, seule sur tout l'écran, border compris | chaque couleur seule, sans voisine pour la modifier |

## Avant les photos

- Laisser chauffer le CTM 15 minutes.
- Garder les boutons de luminosité et de contraste là où vous les mettez d'habitude. Noter leur position (une photo des boutons suffit).
- Nettoyer la vitre.

## Régler l'appareil photo

Tout doit rester identique pour toutes les photos d'une série. En automatique, l'appareil changerait les couleurs d'une photo à l'autre, et les mesures ne vaudraient plus rien.

Sur un téléphone, ces réglages se trouvent dans le mode **Pro** (ou **Manuel**) de l'appareil photo. Si votre téléphone ne l'a pas, une application comme Open Camera (Android) ou Halide (iPhone) le propose.

1. **Passer en mode Pro / Manuel.**
2. **Balance des blancs (WB)** : choisir **Lumière du jour** (soleil, environ 5500 K). Surtout pas **Auto** (AWB).
3. **ISO** : la valeur la plus basse possible, 100 ou 200. Pas Auto.
4. **Vitesse d'obturation (S)** : un multiple de 1/50 s, donc **1/25**, **1/12** ou **1/6**. L'écran se redessine 50 fois par seconde : plus rapide que 1/25, la photo n'attrape qu'une partie de l'image et une bande sombre apparaît.
5. **Format** : activer le **RAW** (DNG) si l'appareil le propose, en plus du JPEG.
6. **Mise au point** : afficher l'écran 05 (la grille), toucher l'écran du téléphone sur la grille, puis bloquer la mise au point (MF, ou appui long « verrouiller AE/AF » selon les téléphones).
7. **Exposition** : afficher l'écran 01 et regarder l'**histogramme** (à activer dans les réglages du mode Pro). Les carrés blancs doivent être clairs mais pas « brûlés » : la courbe ne doit pas toucher le bord droit. Si elle le touche, passer à une vitesse plus rapide (1/12 → 1/25), ou baisser l'ISO. Sans histogramme : les carrés blancs ne doivent pas apparaître comme des taches blanches sans aucun détail.
8. Ensuite **ne plus rien toucher** pendant toute la série, même si un écran de couleur unie paraît trop sombre ou trop clair sur la photo. C'est voulu : la différence entre les écrans est justement ce qu'on mesure.

**Position** : sur un trépied, ou posé sur quelque chose de stable. Bien en face de l'écran, à la hauteur du centre du tube, à environ 1 m (zoomer un peu plutôt que de s'approcher). Tout le tube avec ses bords en plastique doit remplir la plus grande partie de la photo. Ne plus bouger entre les photos.

## Les séries

1. **Pièce noire**, lumières éteintes, sans fenêtre : les écrans 01 à 33, une photo chacun. C'est la série importante : les couleurs et la géométrie.
2. **En plein jour ou dans une pièce éclairée**, mêmes réglages et même position, l'exposition réglée de nouveau sur l'écran 01 (étape 7) : les écrans 01, 02, 05, 18 (gris) et 33 (blanc). Plus une photo du CTM éteint. Cette série montre la vitre sous la lumière : à quel point le « noir » est gris, et les reflets.
3. **Gros plans**, facultatif : l'appareil tout près du centre de la vitre (mode macro, ou zoom au maximum) sur les écrans 03, 04 et 33. Ils montrent le masque du tube : la taille et la disposition des points de phosphore.

Nommer les photos avec le numéro de l'écran (`noir_01.jpg`, `jour_05.jpg`, `gros_03.jpg`), ou les garder dans l'ordre. Noter aussi le numéro de série ou la version du CTM si vous l'avez.

## Ce que donnent les photos

- **Couleurs** : les 27 couleurs telles que le CTM les affiche, comparées aux carrés blancs et gris. On en tire une correction à appliquer aux couleurs du CPC avant l'affichage : comment rend chaque niveau de canon (moitié et plein), la teinte des blancs et des gris, la saturation.
- **Uniformité** : les carrés des coins montrent comment la luminosité baisse vers les bords.
- **Netteté et mélange** (écrans 03-04) : l'étalement du faisceau en largeur et en hauteur, et comment deux couleurs côte à côte se mélangent.
- **Géométrie** (écrans 05-06) : la courbure de l'image, sa taille et sa place dans le tube, une éventuelle inclinaison.
- **Plein jour** : la couleur de la vitre quand rien n'est affiché, et les reflets.

`make_ctmcal.py` écrit `ctmcal.asm`. Pour changer les écrans, le relancer, puis `basm ctmcal.asm`. Supprimer d'abord `ctmcal.dsk` : basm ne remplace pas un fichier déjà présent sur la disquette.

## Si l'appareil ne peut pas poser 1/50 s : filmer des rafales

Une rafale (ou le mode « photo 4K » : une vidéo d'une seconde, 30 images, chacune posée environ 1/125 s) convient aussi bien qu'une photo. C'est ainsi que le CTM de Krusty a été mesuré (`krusty2`). Chaque image ne montre qu'une partie de l'écran, mais sur les 30 images chaque point de l'écran est pris plusieurs fois entièrement éclairé.

- Une rafale par écran, avec la même exposition manuelle, le même ISO et la même balance des blancs pour toutes, l'appareil posé sur un support.
- Au minimum les écrans 01 et 02 (palette) et 33 (blanc), dans le noir. Les écrans 03, 05, 06, 09, 13 et 25 ajoutent les rayures, la géométrie, le halo et le bleu, le rouge et le vert purs.
- Les mêmes écrans pièce éclairée, plus l'écran 00 ou 05 (un écran presque noir) : c'est cette série qui donne la courbe de réponse de l'appareil, il ne faut pas la sauter.

Lister ensuite les fichiers dans un `screens.txt` placé dans leur dossier (`fichier série écran`, voir `krusty2/screens.txt`) et lancer :

    python3 measure_ctm.py krusty2

L'outil demande numpy et OpenCV. Il affiche ses mesures et les écrit dans `krusty2/measures.json` : la courbe de réponse de l'appareil, la lumière de chaque canon pour les 27 couleurs, le demi-niveau, le blanc, la baisse de lumière vers les bords, le halo autour d'une bordure blanche et l'extinction des luminophores. Ajouter `--cache DOSSIER` pour ne décoder les vidéos qu'une fois, `--sheets DOSSIER` pour obtenir des images montrant où chaque carré a été lu.

Ses limites : l'appareil rend les couleurs plus vives qu'elles ne sont et met à zéro les canaux sombres, donc les carrés gris et blancs sont plus fiables que les couleurs saturées ; et c'est sa balance des blancs qui décide de ce qu'est le « blanc ».

## Le CM14 des Plus

`cm14/` contient sept photos d'un autre moniteur du même propriétaire, le CM14 d'un CPC+, montrant les
27 couleurs de la cartouche de diagnostic d'Amstrad (`../plus_arnold5/arnold5.cpr`, « 27 Color Palette
Test »). `python3 measure_cm14.py` les mesure (une demi-minute ; résultats dans `cm14/measures.json`).
Prises à la main, sans indication d'exposition, elles donnent les formes mais pas les couleurs :

| | Mesuré | Fiabilité |
|---|---|---|
| La vitre | bombé de 0,042 en largeur et 0,068 en hauteur, coins de 0,125 ; elle montre 47,6 µs sur 266 lignes | cinq photos concordent à quelques centièmes près |
| Le bombé de l'image | 0,010 en largeur, 0,027 en hauteur | bonne en largeur ; en hauteur, de 0,007 à 0,065 |
| Les lignes de balayage | 14 % de la lumière du gris, 16 à 19 % des demi-bleu, rouge et magenta, 2 à 3 % des couleurs vives | une seule photo nette ; le flou et l'accentuation du téléphone sont inconnus |
| La lumière du demi-niveau, le blanc, le halo | non mesurables : le traitement du téléphone est inconnu et beaucoup de couleurs sont saturées | le CM14 de bemu reprend ceux du CTM mesuré plus haut |
| La courbure de l'image avec deux synchros par ligne, ou aucune | mesurée à part, sur dix captures : [`hardware_tests/monsync`](../hardware_tests/monsync/README.md) | la même |

Pour les mesurer aussi : les écrans de calibration ci-dessus, sur le CM14, en rafale, exposition verrouillée.

Dans bemu : `--display cm14`, ou Video > Monitor > Rendering > CM14 Krusty.
