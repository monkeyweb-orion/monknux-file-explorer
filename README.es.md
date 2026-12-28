# monknux-file-explorer

Explorador de archivos rápido, con vista previa de documentos, para la terminal de
Linux, escrito en Rust. Es un único binario estático, `monknux`, que funciona en una
TTY pura, en emuladores de terminal y por SSH. La interfaz está en español, inglés,
portugués y francés.

[English](README.md) · [Português](README.pt-BR.md) · [Français](README.fr.md) ·
[Guía de uso (inglés)](docs/USAGE.md) · [Empaquetado (inglés)](docs/PACKAGING.md) ·
[Cómo contribuir (inglés)](CONTRIBUTING.md)

```text
 / > home > ana > proyecto > docs
┌ Árbol ─────────────────────┐┌ docs [iconos] 2 elementos ─────────┐
│▼ proyecto/                 ││    ┌──┐            ┌─────┐         │
││ ► imagenes/               ││    │  └──┐         │ PDF │         │
││ ▼ docs/                   ││    └─────┘         └─────┘         │
││ │ ► notas/                ││     notas/        informe.pdf      │
││ │   informe.pdf           ││                                    │
││   README.md               ││                                    │
└────────────────────────────┘└────────────────────────────────────┘
```

> **Estado: alfa (0.1.1).** Los comentarios y reportes de errores son muy bienvenidos.
> La documentación detallada está en inglés.

## Qué hace

- **Navegar** con un árbol o una lista de carpetas, la ruta arriba y vista de iconos o lista.
- **Ver** código con resaltado de sintaxis, Markdown renderizado, JSON, YAML, TOML,
  texto plano y volcado hexadecimal de binarios.
- **Leer documentos** sin suite ofimática: PDF, Word, Excel, PowerPoint, OpenDocument y
  EPUB, como texto con títulos, listas y tablas.
- **Leer logs** de cualquier tamaño: ir directo al final, seguir las líneas nuevas como
  `tail -f` y abrir directamente los `.gz` rotados.
- **Comprimir y extraer** archivos zip y tar, y ver su contenido.
- **Buscar** por nombre o dentro de los archivos, incluidos documentos y texto
  comprimido, en todas las subcarpetas.
- **Gestionar** archivos: crear, renombrar, mover, copiar, cortar, pegar y eliminar. Nada
  se sobrescribe, y lo eliminado va a la papelera por defecto.
- **Cambiar permisos** con opciones listas o una cuadrícula simple, de un elemento o de
  una carpeta entera, con sugerencias y avisos sobre opciones arriesgadas.
- **Consultar propiedades:** dueño, permisos, fechas, líneas y palabras, datos del PDF y
  totales de carpetas.

Mover la selección nunca abre un archivo. Para abrirlo use `Enter`, `→` o `Espacio`.

## Instalar

Descargue el paquete para su sistema en la
[página de versiones](https://github.com/monkeyweb-orion/monknux-file-explorer/releases).
Cada versión incluye compilaciones para x86_64 (`amd64`) y ARM de 64 bits
(`arm64`/`aarch64`), y el archivo `SHA256SUMS` para verificarlas.

| Sistema | Archivo | Instalación |
|---------|---------|-------------|
| Debian, Ubuntu, Monknux OS y derivados | `monknux-file-explorer_<versión>_amd64.deb` | `sudo apt install ./monknux-file-explorer_*_amd64.deb` |
| Fedora, RHEL, openSUSE y derivados | `monknux-file-explorer-<versión>-1.x86_64.rpm` | `sudo dnf install ./monknux-file-explorer-*.x86_64.rpm` |
| Cualquier distribución Linux | `monknux-<versión>-linux-x86_64.tar.gz` | Descomprima y siga `INSTALL.txt` |

Los binarios son totalmente estáticos: no necesitan bibliotecas y funcionan en cualquier
distribución. `pdftotext` (paquete `poppler-utils`) es opcional: si está presente se usa
para el texto de los PDF; si no, se usa un extractor integrado.

### Desde el código fuente

Necesita Git y Rust 1.89 o posterior. No hace falta un compilador de C.

```sh
git clone https://github.com/monkeyweb-orion/monknux-file-explorer
cd monknux-file-explorer
cargo install --path .
```

## Uso

```sh
monknux              # carpeta actual
monknux /etc         # otra carpeta
monknux notas.md     # abre un archivo directamente
monknux --lang es    # elige el idioma de la interfaz
```

| Tecla | Acción |
|-------|--------|
| Flechas, `Enter` | Mover, abrir |
| `Tab` | Alternar entre barra lateral y panel |
| `t` / `v` | Barra lateral en árbol o lista / panel en iconos o lista |
| `f` / `F` | Buscar por nombre / dentro de los archivos |
| `n` / `N` | Nuevo documento / nueva carpeta |
| `F2`, `F6`, `Del` | Renombrar, mover, eliminar |
| `P` | Permisos |
| `C` / `X` | Comprimir / extraer |
| `G`, luego `F` | Al leer: ir al final / seguir las líneas nuevas |
| `Ctrl+C`, `Ctrl+X`, `Ctrl+V` | Copiar, cortar, pegar |
| `i` | Propiedades |
| `?` / `q` | Todas las teclas / salir |

## Idioma

La interfaz sigue el idioma del sistema, como los demás programas de línea de comandos:
`LANGUAGE`, `LC_ALL`, `LC_MESSAGES` y, por último, `LANG`. Los idiomas no admitidos
usan el inglés. Para elegir un idioma solo para monknux, use `--lang` o la variable
`MONKNUX_LANG`:

```sh
monknux --lang es
export MONKNUX_LANG=es   # en, pt-BR, es o fr
```

Las traducciones están en [`po/`](po/), en formato gettext. Las correcciones y los
nuevos idiomas son bienvenidos: vea [Cómo contribuir](CONTRIBUTING.md#translations).

## Límites conocidos

- Los PDF escaneados no tienen texto que mostrar: no hay OCR.
- Las vistas previas de documentos de oficina muestran solo el texto principal: sin
  imágenes, encabezados, pies de página, notas ni comentarios. Los `.doc` y `.ppt`
  antiguos no se admiten; los `.xls` sí.
- El Markdown renderizado, el JSON reformateado y el texto UTF-16 se detienen en los
  primeros 4 MB. El resto del texto se puede leer hasta el final, de cualquier tamaño.
- No se pueden abrir archivos comprimidos con contraseña, 7z ni rar.
- Las acciones se aplican a un elemento a la vez.
- Se pueden cambiar los permisos, pero no el dueño, el grupo ni las ACL.
- Los elementos en otro sistema de archivos no pueden ir a la papelera, solo borrarse
  definitivamente.

## Licencia

[MIT](LICENSE). El binario incluye también código y definiciones de sintaxis de
terceros bajo sus propias licencias, listados en
[THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt). Al participar en el proyecto, siga
el [Código de Conducta](CODE_OF_CONDUCT.md).
