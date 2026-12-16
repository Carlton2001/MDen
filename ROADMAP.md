# Feuille de route

Travaux prévus et lacunes connues. Déplacer un élément dans [docs/](docs/README.md) une fois livré.

## Vérification

* Version Linux de `scripts/perf.ps1`, à mesurer sur un Linux natif : sous WSL, les portails D-Bus et la couche graphique faussent le démarrage et la mémoire.
* Latence de frappe sur les longs documents : 7,5 ms de médiane et 9 à 11 ms de p95 sur 50 000 lignes, au-delà du seuil de 8 ms de [docs/architecture.md](docs/architecture.md#performance). L’analyse et la coloration sont incrémentales ; le reste se répartit entre l’application de la modification dans l’éditeur, le rendu de l’espace de travail et GPUI.
* Vérifications de version sur Windows 11 et Wayland natif : déplacement par la barre de titre à la largeur minimale, transmission à l’instance unique (chemins relatifs, lancements simultanés, relance après un plantage, jetons d’activation), icônes des paquets et associations de fichiers.
