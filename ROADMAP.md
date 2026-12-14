# Feuille de route

Travaux prévus et lacunes connues. Déplacer un élément dans [docs/](docs/README.md) une fois livré.

## Fonctionnalités

* **Menu de changement de casse.**
* **Rechercher et remplacer.** Barre `Ctrl+F` / `Ctrl+H` avec recherche littérale ou par expression régulière, options de respect de la casse et de mot entier, sur toute la source, y compris le texte absent du rendu comme les définitions de références.
* **Zoom.** `Ctrl++` / `Ctrl+-` / `Ctrl+0` pour agrandir ou réduire le texte de l’éditeur et du rendu.
* **Mode zen.** `F11` masque la barre d’état et l’habillage de la fenêtre.
* **Configuration.** Seul `[editor] assets_dir` est lu dans `config.toml` aujourd’hui. Candidats : mode d’affichage par défaut, polices, tailles et interlignes de l’éditeur et du rendu, largeur des tabulations, numéros de ligne.
* **Thèmes.** Charger des thèmes TOML supplémentaires, par exemple sépia.

## Vérification

* Benchmarks automatisés pour les objectifs de performance de [docs/architecture.md](docs/architecture.md#performance-targets).
* Vérifications de version sur Windows 11 et Wayland natif : déplacement par la barre de titre à la largeur minimale, transmission à l’instance unique (chemins relatifs, lancements simultanés, relance après un plantage, jetons d’activation), icônes des paquets et associations de fichiers.
