# monknux-file-explorer

Explorador de arquivos rápido, com preview de documentos, para o terminal Linux,
escrito em Rust. É um único binário estático, `monknux`, que funciona na tty pura,
em emuladores de terminal e via SSH.

[English](README.md) · [Guia de uso](docs/USAGE.md) · [Arquitetura](docs/ARCHITECTURE.md) · [Empacotamento](docs/PACKAGING.md) · [Como contribuir](CONTRIBUTING.md)

> **Situação: alfa (0.1.0).** A interface está em português do Brasil. A
> documentação detalhada está em inglês.

## O que faz

- **Navegar:** árvore ou lista de pastas, caminho no topo e visão em ícones ou lista.
- **Ver:** código com realce, Markdown renderizado, JSON, YAML, TOML, texto simples
  e dump hexadecimal de binários.
- **Ler documentos** sem pacote de escritório: PDF, Word, Excel, PowerPoint,
  OpenDocument e EPUB, em texto com títulos, listas e tabelas.
- **Ler logs** de qualquer tamanho: ir direto ao fim, acompanhar linhas novas como no
  `tail -f` e abrir os arquivos `.gz` da rotação.
- **Compactar e extrair** arquivos zip e tar, e ver o que há dentro deles.
- **Buscar:** pelo nome ou dentro dos arquivos, inclusive documentos e textos
  compactados, em todas as subpastas.
- **Gerenciar:** criar, renomear, mover, copiar, recortar, colar e remover. Nada é
  sobrescrito, e a remoção vai para a lixeira por padrão.
- **Consultar propriedades:** dono, permissões, datas, linhas, dados do PDF e total
  de pastas.

Mover a seleção nunca abre um arquivo. Para abrir, use `Enter`, `→` ou `Espaço`.

## Instalar

No Monknux OS, Debian, Ubuntu e derivados (`amd64` ou `arm64`):

```sh
packaging/build-deb.sh amd64
sudo apt install ./dist/monknux-file-explorer_*_amd64.deb
```

Em qualquer outra distribuição, com Rust 1.89 ou mais novo:

```sh
rustup target add x86_64-unknown-linux-musl
cargo static
install -Dm755 target/x86_64-unknown-linux-musl/release/monknux ~/.local/bin/monknux
```

## Usar

```sh
monknux              # pasta atual
monknux /etc         # outra pasta
monknux notas.md     # abre o arquivo direto
```

| Tecla | Ação |
|-------|------|
| Setas, `Enter` | Mover, abrir |
| `Tab` | Alternar entre barra lateral e painel |
| `t` / `v` | Barra lateral em árvore ou lista / painel em ícones ou lista |
| `f` / `F` | Buscar pelo nome / dentro dos arquivos |
| `n` / `N` | Novo documento / nova pasta |
| `F2`, `F6`, `Del` | Renomear, mover, remover |
| `C` / `X` | Compactar / extrair |
| `G`, depois `F` | Na leitura: ir ao fim / acompanhar linhas novas |
| `Ctrl+C`, `Ctrl+X`, `Ctrl+V` | Copiar, recortar, colar |
| `i` | Propriedades |
| `?` / `q` | Todas as teclas / sair |

## Limites conhecidos

- PDFs digitalizados não têm texto para mostrar: não há OCR.
- Documentos de escritório mostram só o texto principal: sem imagens, cabeçalhos,
  rodapés, notas ou comentários. `.doc` e `.ppt` antigos não abrem; `.xls` abre.
- Markdown renderizado, JSON reformatado e texto UTF-16 param nos primeiros 4 MB. Os
  demais textos podem ser lidos até o fim, em qualquer tamanho.
- Compactados com senha, 7z e rar não são abertos.
- As ações valem para um item por vez.
- Itens em outro sistema de arquivos não vão para a lixeira, só podem ser apagados de vez.

## Licença

[MIT](LICENSE). Os componentes de terceiros embutidos no binário estão em
[THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).
