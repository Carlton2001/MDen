# Feuille de route

Travaux prévus et lacunes connues. Déplacer un élément dans [docs/](docs/README.md) une fois livré.

## Fonctionnalités

* **Thèmes.** Charger des thèmes TOML supplémentaires, par exemple sépia.

## Vérification

* Mesures automatisées de la latence de frappe et du défilement, pour contrôler les seuils absolus de [docs/architecture.md](docs/architecture.md#performance), et version Linux de `scripts/perf.ps1`, à mesurer sur un Linux natif : sous WSL, les portails D-Bus et la couche graphique faussent le démarrage et la mémoire.
* Vérifications de version sur Windows 11 et Wayland natif : déplacement par la barre de titre à la largeur minimale, transmission à l’instance unique (chemins relatifs, lancements simultanés, relance après un plantage, jetons d’activation), icônes des paquets et associations de fichiers.
