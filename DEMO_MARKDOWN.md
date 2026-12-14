---
title: Démonstration Markdown et GFM
lang: fr
tags: [commonmark, gfm, mden]
---

# Démonstration Markdown et GFM

Ouvrez ce fichier dans MDen en vue scindée (`Ctrl+3`) pour comparer la source et le rendu. En mode Lecture (`Ctrl+1`), essayez les liens, les cases à cocher et les sections repliables. L’export HTML montre le traitement du HTML brut et l’export PDF permet de vérifier les sauts de page.

- [CommonMark](#commonmark)
- [Extensions GFM](#extensions-gfm)
- [Fonctions de MDen](#fonctions-de-mden)

## CommonMark

### Titres ATX et Setext

Les titres de cette section montrent les niveaux 1 à 3. Les trois suivants complètent l’échelle.

#### Titre de niveau 4

##### Titre de niveau 5

###### Titre de niveau 6 ######

Titre Setext de niveau 1
=======================

Titre Setext de niveau 2
-----------------------

### Paragraphes, emphase et sauts de ligne

Un paragraphe peut contenir de l’*italique* ou de l’_italique_, du **gras** ou du __gras__, une ***emphase combinée*** et du `code en ligne`. Deux accents graves permettent d’insérer un accent grave dans le code, comme dans `` `mot` ``.

Une ligne vide sépare ce paragraphe du précédent. Voici des caractères échappés \*sans italique\* et \[sans lien\], puis des entités HTML, nommée `&copy;` → &copy;, décimale `&#169;` → &#169; et hexadécimale `&#xA9;` → &#xA9;.

Ce retour simple dans la source
se lit comme une seule phrase en mode Lecture.

Cette phrase se termine par un antislash.\
Cette phrase s’affiche sur une nouvelle ligne.

Cette phrase se termine par deux espaces.  
Cette phrase s’affiche également sur une nouvelle ligne.

### Séparateurs thématiques

Trois tirets (`---`) donnent le même séparateur que trois astérisques (`***`) ou trois traits de soulignement (`___`).

---

***
___

### Citations et listes

> Une citation peut contenir du **texte mis en forme** et plusieurs paragraphes.
>
> > Cette citation est imbriquée. Son retrait et sa barre verticale marquent le deuxième niveau.
>
> Ce paragraphe revient au premier niveau de citation.

- Premier élément d’une liste à puces
  - Sous-élément avec un tiret
  - Autre sous-élément
- Dernier élément

* Puce avec un astérisque

+ Puce avec un signe plus

3. Cette liste ordonnée commence à trois.
4. Le deuxième élément peut contenir un autre paragraphe.

   Ce paragraphe appartient toujours au deuxième élément.

   - Une liste à puces peut aussi y être imbriquée.

1) Une liste ordonnée peut utiliser des parenthèses fermantes.
2) Deuxième élément.

### Blocs de code

Ce bloc délimité par des accents graves indique le langage Rust pour la coloration syntaxique.

```rust
fn main() {
    println!("Bonjour, MDen !");
}
```

Ce bloc utilise des tildes, sans indication de langage.

~~~
**Les marqueurs restent visibles dans un bloc de code.**
~~~

Ce bloc est formé avec quatre espaces d’indentation.

    # Cette ligne appartient au code.
    print("Bloc indenté")

### Liens et images

- Lien direct avec titre. [Spécification CommonMark](https://spec.commonmark.org/0.31.2/ "CommonMark 0.31.2")
- Lien relatif vers les [documentation de MDen](docs/README.md).
- Lien vers une [ancre générée à partir d’un titre](#liens-et-images).
- Référence complète vers la [spécification GFM][spec-gfm], référence abrégée [Référence GFM][] et raccourci [Référence GFM].
- Liens automatiques entre chevrons. <https://example.org> et <bonjour@example.org>

Image locale. Survolez le logo pour afficher son titre. Le texte de remplacement apparaît si l’image est indisponible.

![Logo MDen](assets/icons/mden/mden-48.png "Logo MDen")

Image dont la destination est définie par une référence.

![Logo MDen][logo-mden]

Image volontairement manquante pour vérifier le texte de remplacement.

![Texte de remplacement du logo](assets/logo-demo-inexistant.png)

### HTML brut et commentaires

Cette ligne contient du HTML incorporé, avec <em>un mot en italique</em> et un saut de ligne.<br>
Cette phrase commence après le saut de ligne HTML.

<dl>
  <dt>CommonMark</dt>
  <dd>La syntaxe de base utilisée dans ce document.</dd>
</dl>

Le bloc HTML ci-dessus forme une liste de définitions à l’export HTML. Le commentaire qui suit est visible dans la source.

<!-- Ceci est un commentaire Markdown. -->

## Extensions GFM

### Tableaux

Le tableau montre les quatre réglages d’alignement et un caractère `|` échappé dans une cellule.

| Par défaut | À gauche | Au centre | À droite |
| --- | :--- | :---: | ---: |
| Texte | **Gras** | `code` | 12 |
| A \| B | [Spécification][spec-gfm] | *Italique* | 1 024 |

### Listes de tâches

- [x] Ouvrir la démonstration
- [ ] Cocher cette tâche en mode Lecture
  - [x] Sous-tâche terminée
  - [ ] Sous-tâche à terminer

### Texte barré

Ce texte est ~~barré par deux tildes~~ et celui-ci est ~barré par un seul tilde~.

### Liens automatiques sans chevrons

Une URL HTTPS (https://example.org/guide), une URL HTTP http://example.org, une adresse commençant par www.example.org et une adresse électronique bonjour@example.org deviennent des liens même sans balises.

### Filtrage des balises HTML

Dans l’export HTML, le filtre `tagfilter` affiche les balises GFM interdites comme du texte. Par exemple, <textarea>champ de démonstration</textarea> et <xmp>exemple de texte</xmp> restent lisibles avec leurs chevrons.

## Fonctions de MDen

### Métadonnées

Le document commence par un en-tête YAML entre lignes `---`. Pour essayer la variante TOML, remplacez l’en-tête YAML par ce bloc au tout début du fichier.

```toml
+++
title = "Démonstration Markdown et GFM"
lang = "fr"
tags = ["commonmark", "gfm", "mden"]
+++
```

### Notes de bas de page

Une note courte complète ce paragraphe[^exemple]. Une autre contient deux paragraphes[^details]. La même note peut être citée plusieurs fois[^exemple].

### Encadrés GitHub

> [!NOTE]
> Une information à retenir.

> [!TIP]
> Utilisez la barre d’état pour changer de mode d’affichage.

> [!IMPORTANT]
> Les chemins d’images sont relatifs au dossier du document.

> [!WARNING]
> Cocher une tâche modifie le document.

> [!CAUTION]
> Enregistrez une copie si vous souhaitez conserver les cases d’origine.

### Formules mathématiques

Une formule s’écrit en LaTeX entre dollars au fil du texte, comme $E = mc^2$, $\alpha \leq \beta$ ou $\frac{1}{2}$, et entre doubles dollars pour être centrée sur sa propre ligne.

$$\sum_{i=1}^{n} i = \frac{n(n+1)}{2}$$

$$\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}$$

$$A = \begin{pmatrix} a & b \\ c & d \end{pmatrix}, \qquad \det A = ad - bc$$

$$\begin{aligned} f(x) &= (x + 1)^2 \\ &= x^2 + 2x + 1 \end{aligned}$$

Un montant de 5 $ ou de 10 $ reste du texte, car un dollar suivi d’une espace n’ouvre pas de formule ; écrivez `\$` pour un dollar collé à un nombre, comme \$20. Une formule invalide, comme $\frac{1}$, s’affiche telle qu’elle est écrite.

### Vérification orthographique

En mode Source ou Édition visuelle, cette frase contient des fôtes volontaires qui doivent être soulignées. Un mot coupé par la mise en forme, comme pré*fé*rence, est vérifié tel qu’il s’affiche, tandis que le code `motinconnu` et la formule $x_{erreur}$ sont ignorés.

Vedo solo la strada grigia e il cielo azzurro. La mattina presto il paese è ancora silenzioso e le fienstre restano chiuse fino a mezzogiorno.

Le paragraphe précédent est en italien. Avec un dictionnaire italien, seul le mot « fienstre » est souligné ; sans dictionnaire italien, le paragraphe n’est pas vérifié. Le menu contextuel de l’éditeur permet aussi de choisir sa langue avec **Langue du paragraphe**.

This short English sentence is checked with an English dictionary when one is installed.

### HTML pris en charge dans la vue Lecture

Du <strong>gras</strong>, de l’<em>italique</em>, du texte <del>barré</del>, <ins>ajouté</ins> et <mark>surligné</mark>, du <code>code</code>, une touche <kbd>Entrée</kbd>, un indice H<sub>2</sub>O et un exposant x<sup>2</sup>.

<hr>

Suivez ce [lien vers une ancre nommée](#ancre-demo).

<a name="ancre-demo"></a>

Ce paragraphe suit l’ancre nommée `ancre-demo`.

Une image HTML centrée avec une largeur en pixels.

<p align="center"><img src="assets/icons/mden/mden-600.png" alt="Logo MDen centré" width="96"></p>

Une image HTML alignée à droite avec une largeur en pourcentage.

<p align="right"><img src="assets/icons/mden/mden-600.png" alt="Logo MDen à droite" width="12%"></p>

Cet élément `picture` choisit une version du logo selon le thème et fournit une image de repli.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/icons/mden/mden-600.png">
  <source media="(prefers-color-scheme: light)" srcset="assets/icons/mden/mden-48.png">
  <img src="assets/icons/mden/mden-48.png" alt="Logo MDen selon le thème" width="72">
</picture>

### Sections repliables

<details>
<summary>Ouvrir la section repliée</summary>

Le contenu est écrit en **Markdown**.

<details open>
<summary>Section imbriquée ouverte par défaut</summary>

- Premier élément
- Deuxième élément

</details>

</details>

### Sauts de page

Le commentaire `<!-- pagebreak -->` introduit le premier saut de page à l’impression et dans le PDF.

<!-- pagebreak -->

La commande `\newpage` introduit le second saut de page.

\newpage

Ce paragraphe commence sur une nouvelle page dans le PDF.

[^exemple]: Voici le contenu de la note courte.
[^details]: Premier paragraphe de la note détaillée.

    Deuxième paragraphe, avec du **gras** et du `code`.

[spec-gfm]: https://github.github.com/gfm/ "Spécification GFM"
[Référence GFM]: https://github.github.com/gfm/
[logo-mden]: assets/icons/mden/mden-48.png "Logo MDen"
