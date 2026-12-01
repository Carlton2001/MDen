# MDen

## Documentation

- Tenir [SPECS.md](SPECS.md) à jour avec les changements de comportement, d’interface et de réglages.
- Consigner ici les conventions permanentes du dépôt à mesure qu’elles sont établies.

## Interface

- Utiliser les SVG officiels de [Lucide](https://lucide.dev/icons/) pour les icônes de l’application. Les stocker dans `assets/icons/lucide/` et les déclarer dans `crates/mden-ui/src/icons.rs`.
- Donner une infobulle aux commandes affichées uniquement sous forme d’icône et conserver la licence Lucide dans les distributions.
- Centrer chaque infobulle sous son contrôle parent. La placer au-dessus si elle touche le bord inférieur de la fenêtre.
- Faire passer les modifications de texte par l’éditeur et les transactions de `Document` afin de conserver l’annulation et les fins de ligne.

## Vérification

- Exécuter `cargo fmt --all -- --check`, `cargo check --workspace`, `cargo test --workspace` et `cargo clippy --workspace -- -D warnings` pour les modifications Rust.
- Pour les interactions GPUI, exécuter les tests concernés avec `--ignored` sur une session graphique native.
