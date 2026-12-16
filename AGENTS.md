# MDen

## Documentation

- Tenir [docs/](docs/README.md) à jour avec les changements de comportement, d’interface et de réglages, dans le fichier du domaine concerné.
- Inscrire les fonctionnalités prévues et les lacunes connues dans [ROADMAP.md](ROADMAP.md), et les déplacer dans `docs/` une fois livrées.
- Consigner ici les conventions permanentes du dépôt à mesure qu’elles sont établies.

## Interface

- Embarquer Inter pour l’interface et le texte Markdown rendu, et JetBrains Mono pour le code et l’édition de la source. Conserver leurs licences dans les distributions.
- Utiliser `BAR_HEIGHT` (2,25 rem) pour la barre de titre, la barre d’état, les onglets et leur barre, la barre Markdown et les rangées de la barre de recherche. Utiliser `Icon::bar_button` pour leurs commandes pleine hauteur à icônes de 1 rem.
- Utiliser les SVG officiels de [Lucide](https://lucide.dev/icons/) pour les icônes de commande. Les stocker dans `assets/icons/lucide/` et les déclarer dans `crates/mden-ui/src/icons.rs`.
- Utiliser le logo MDen pour la barre de titre et les icônes système de l’application. Afficher le logo de la barre de titre à 1,25 rem. Conserver les déclinaisons dans `assets/icons/mden/`.
- Donner une infobulle aux commandes affichées uniquement sous forme d’icône et conserver la licence Lucide dans les distributions.
- Ajouter les libellés de l’interface aux catalogues Fluent `locales/fr.ftl` et `locales/en.ftl`, et les résoudre au moment de l’affichage.
- Afficher les erreurs de l’espace de travail dans une fenêtre modale avec un titre localisé et le détail de l’erreur.
- Utiliser le curseur par défaut pour les commandes, le curseur de texte pour l’éditeur et le texte sélectionnable du rendu, et les curseurs de redimensionnement pour les séparateurs.
- Construire les menus contextuels avec `menu::context_menu` et `MenuItem` (`crates/mden-ui/src/menu.rs`). Adapter leurs commandes à la vue, n’afficher que celles qui peuvent s’exécuter et donner à chacune une icône Lucide. Regrouper une liste de choix de longueur variable, comme les langues du système, dans un sous-menu (`MenuItem::submenu`) plutôt que d’allonger le menu. Un sous-menu peut en contenir d’autres.
- Afficher les raccourcis existants à droite du libellé de l’infobulle, en texte atténué.
- Centrer chaque infobulle sous son contrôle parent. La placer au-dessus si elle touche le bord inférieur de la fenêtre. Masquer les infobulles tant qu’un menu contextuel est ouvert.
- Faire passer les modifications de texte par l’éditeur et les transactions de `Document` afin de conserver l’annulation et les fins de ligne.

## Vérification

- Exécuter `cargo fmt --all` avant chaque commit.
- Exécuter `cargo fmt --all -- --check`, `cargo check --workspace`, `cargo test --workspace` et `cargo clippy --workspace -- -D warnings` pour les modifications Rust.
- Après une modification qui peut toucher la performance (démarrage, analyse, rendu, dépendances), exécuter `powershell -File scripts/perf.ps1` et corriger ou justifier toute régression. N’enregistrer une nouvelle référence avec `-Update` qu’après une amélioration ou une régression justifiée, et la commiter avec la modification.
- Oxyde compile une copie de `crates/mden-syntax`. Après un commit qui la modifie, exécuter `pwsh -File scripts/sync-mden-syntax.ps1` dans le dépôt Oxyde voisin (`../Oxyde FM`), puis ses tests de coloration (`cargo test --offline --bin oxyde syntax`), et y commiter la copie.
- Pendant les itérations, exécuter `cargo check` puis seulement les tests de la crate concernée avec un filtre (`cargo test -p <crate> <filtre>`). Réserver `cargo test --workspace` à une seule exécution, avant le commit final.
- Pour les interactions GPUI, exécuter les tests concernés avec `--ignored` hors du bureau de l’utilisateur : dans un Mutter headless sous Linux (`scripts/headless.sh cargo test -p mden-ui <filtre> -- --ignored`), sur un bureau Win32 séparé sous Windows (`powershell -File scripts/headless.ps1 cargo test -p mden-ui <filtre> -- --ignored`). Y lancer aussi l’application pour les vérifications visuelles.
- Dans ces tests, comparer les positions avec une tolérance d’un pixel : une échelle d’affichage fractionnaire arrondit la mise en page aux pixels physiques.
- Dans ces tests, attendre ou dessiner un frame entre deux événements synthétiques qui dépendent de l’affichage : un frame peut être dessiné ou non entre eux selon le compositeur.
