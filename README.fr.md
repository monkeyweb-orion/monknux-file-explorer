# monknux-file-explorer

Un explorateur de fichiers rapide, avec aperçu des documents, pour le terminal Linux,
écrit en Rust. C'est un seul binaire statique, `monknux`, qui fonctionne dans une TTY
nue, dans les émulateurs de terminal et par SSH. L'interface est en français, anglais,
portugais et espagnol.

[English](README.md) · [Português](README.pt-BR.md) · [Español](README.es.md) ·
[Guide d'utilisation (anglais)](docs/USAGE.md) · [Empaquetage (anglais)](docs/PACKAGING.md) ·
[Contribuer (anglais)](CONTRIBUTING.md)

```text
 / > home > ana > projet > docs
┌ Arborescence ──────────────┐┌ docs [icônes] 2 éléments ──────────┐
│▼ projet/                   ││    ┌──┐            ┌─────┐         │
││ ► images/                 ││    │  └──┐         │ PDF │         │
││ ▼ docs/                   ││    └─────┘         └─────┘         │
││ │ ► notes/                ││     notes/        rapport.pdf      │
││ │   rapport.pdf           ││                                    │
││   README.md               ││                                    │
└────────────────────────────┘└────────────────────────────────────┘
```

> **État : alpha (0.1.0).** Les retours et rapports de bogues sont les bienvenus.
> La documentation détaillée est en anglais.

## Fonctionnalités

- **Parcourir** avec une arborescence ou une liste de dossiers, un fil d'Ariane et une
  vue en icônes ou en liste.
- **Prévisualiser** le code source avec coloration syntaxique, le Markdown rendu, JSON,
  YAML, TOML, le texte brut et un vidage hexadécimal des binaires.
- **Lire des documents** sans suite bureautique : PDF, Word, Excel, PowerPoint,
  OpenDocument et EPUB, en texte avec titres, listes et tableaux.
- **Lire des journaux** de toute taille : aller directement à la fin, suivre les
  nouvelles lignes comme `tail -f` et ouvrir directement les `.gz` archivés.
- **Compresser et extraire** des archives zip et tar, et lister leur contenu.
- **Rechercher** par nom ou dans les fichiers, y compris les documents et le texte
  compressé, dans tous les sous-dossiers.
- **Gérer** les fichiers : créer, renommer, déplacer, copier, couper, coller et
  supprimer. Rien n'est écrasé, et la suppression passe par la corbeille par défaut.
- **Modifier les permissions** avec des choix prêts à l'emploi ou une grille simple,
  pour un élément ou un dossier entier, avec suggestions et avertissements.
- **Consulter les propriétés** : propriétaire, permissions, dates, lignes et mots,
  métadonnées PDF et totaux des dossiers.

Déplacer la sélection n'ouvre jamais un fichier. Pour l'ouvrir, utilisez `Enter`, `→`
ou `Espace`.

## Installation

Téléchargez le paquet pour votre système sur la
[page des versions](https://github.com/monkeyweb-orion/monknux-file-explorer/releases).
Chaque version contient des builds pour x86_64 (`amd64`) et ARM 64 bits
(`arm64`/`aarch64`), ainsi que `SHA256SUMS` pour les vérifier.

| Système | Fichier | Installation |
|---------|---------|--------------|
| Debian, Ubuntu, Monknux OS et dérivés | `monknux-file-explorer_<version>_amd64.deb` | `sudo apt install ./monknux-file-explorer_*_amd64.deb` |
| Fedora, RHEL, openSUSE et dérivés | `monknux-file-explorer-<version>-1.x86_64.rpm` | `sudo dnf install ./monknux-file-explorer-*.x86_64.rpm` |
| Toute distribution Linux | `monknux-<version>-linux-x86_64.tar.gz` | Décompressez puis suivez `INSTALL.txt` |

Les binaires sont entièrement statiques : ils ne dépendent d'aucune bibliothèque et
fonctionnent sur toute distribution. `pdftotext` (paquet `poppler-utils`) est
facultatif : s'il est présent, il sert à extraire le texte des PDF ; sinon, un
extracteur intégré prend le relais.

### Depuis les sources

Il faut Git et Rust 1.89 ou plus récent. Aucun compilateur C n'est nécessaire.

```sh
git clone https://github.com/monkeyweb-orion/monknux-file-explorer
cd monknux-file-explorer
cargo install --path .
```

## Utilisation

```sh
monknux              # dossier courant
monknux /etc         # un autre dossier
monknux notes.md     # ouvrir directement un fichier
monknux --lang fr    # choisir la langue de l'interface
```

| Touche | Action |
|--------|--------|
| Flèches, `Enter` | Déplacer, ouvrir |
| `Tab` | Basculer entre barre latérale et panneau |
| `t` / `v` | Barre latérale en arborescence ou liste / panneau en icônes ou liste |
| `f` / `F` | Rechercher par nom / dans les fichiers |
| `n` / `N` | Nouveau document / nouveau dossier |
| `F2`, `F6`, `Del` | Renommer, déplacer, supprimer |
| `P` | Permissions |
| `C` / `X` | Compresser / extraire |
| `G`, puis `F` | En lecture : aller à la fin / suivre les nouvelles lignes |
| `Ctrl+C`, `Ctrl+X`, `Ctrl+V` | Copier, couper, coller |
| `i` | Propriétés |
| `?` / `q` | Toutes les touches / quitter |

## Langue

L'interface suit la langue du système, comme les autres programmes en ligne de
commande : `LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, puis `LANG`. Les langues non prises en
charge utilisent l'anglais. Pour choisir une langue pour monknux seulement, utilisez
`--lang` ou la variable `MONKNUX_LANG` :

```sh
monknux --lang fr
export MONKNUX_LANG=fr   # en, pt-BR, es ou fr
```

Les traductions se trouvent dans [`po/`](po/), au format gettext. Les corrections et
les nouvelles langues sont les bienvenues : voir [Contribuer](CONTRIBUTING.md#translations).

## Limites connues

- Les PDF numérisés n'ont pas de texte à afficher : il n'y a pas d'OCR.
- Les aperçus bureautiques n'affichent que le texte principal : pas d'images, d'en-têtes,
  de pieds de page, de notes ni de commentaires. Les anciens `.doc` et `.ppt` ne sont pas
  pris en charge ; les `.xls` le sont.
- Le Markdown rendu, le JSON réindenté et le texte UTF-16 s'arrêtent aux 4 premiers Mo.
  Les autres textes peuvent être lus jusqu'au bout, quelle que soit leur taille.
- Les archives protégées par mot de passe, 7z et rar ne peuvent pas être ouvertes.
- Les actions s'appliquent à un élément à la fois.
- Les permissions peuvent être modifiées, mais pas le propriétaire, le groupe ni les ACL.
- Les éléments situés sur un autre système de fichiers ne peuvent pas aller à la
  corbeille, seulement être supprimés définitivement.

## Licence

[MIT](LICENSE). Le binaire contient aussi du code et des définitions de syntaxe tiers
sous leurs propres licences, listés dans [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).
Merci de respecter le [Code de conduite](CODE_OF_CONDUCT.md) en participant au projet.
