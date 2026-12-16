# Feuille de route

Travaux prévus et lacunes connues. Déplacer un élément dans [docs/](docs/README.md) une fois livré.

## Vérification

* Version Linux de `scripts/perf.ps1`, à mesurer sur un Linux natif : sous WSL, les portails D-Bus et la couche graphique faussent le démarrage et la mémoire.
* Latence de frappe sur les longs documents : 35 ms de médiane sur 50 000 lignes, au-delà du seuil de 8 ms de [docs/architecture.md](docs/architecture.md#performance). Chaque caractère réanalyse tout le document (21 ms) et reprépare toute la coloration (9 ms).
* Vérifications de version sur Windows 11 et Wayland natif : déplacement par la barre de titre à la largeur minimale, transmission à l’instance unique (chemins relatifs, lancements simultanés, relance après un plantage, jetons d’activation), icônes des paquets et associations de fichiers.
