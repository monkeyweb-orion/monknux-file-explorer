# monknux-file-explorer

Explorador de arquivos rápido, com preview de documentos, para o terminal Linux,
escrito em Rust. É um único binário estático, `monknux`, que funciona na tty pura,
em emuladores de terminal e via SSH. A interface fala português, inglês, espanhol e francês.

[English](README.md) · [Español](README.es.md) · [Français](README.fr.md) ·
[Guia de uso](docs/USAGE.md) · [Arquitetura](docs/ARCHITECTURE.md) · [Empacotamento](docs/PACKAGING.md) ·
[Como contribuir](CONTRIBUTING.md)

```text
 / > home > ana > projeto > docs
┌ Árvore ────────────────────┐┌ docs [ícones] 2 itens ─────────────┐
│▼ projeto/                  ││    ┌──┐            ┌─────┐         │
││ ► imagens/                ││    │  └──┐         │ PDF │         │
││ ▼ docs/                   ││    └─────┘         └─────┘         │
││ │ ► notas/                ││     notas/       relatorio.pdf     │
││ │   relatorio.pdf         ││                                    │
││   README.md               ││                                    │
└────────────────────────────┘└────────────────────────────────────┘
```

> **Situação: alfa (0.1.1).** Sugestões e relatos de problemas são muito bem-vindos.
> A documentação detalhada está em inglês.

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
- **Definir permissões** com opções prontas ou uma grade simples, de um item ou da pasta
  inteira, com sugestões e avisos sobre escolhas arriscadas.
- **Consultar propriedades:** dono, permissões, datas, linhas, dados do PDF e total
  de pastas.
- **Falar o seu idioma:** português do Brasil, inglês, espanhol e francês, conforme o
  idioma do sistema.

Mover a seleção nunca abre um arquivo. Para abrir, use `Enter`, `→` ou `Espaço`.

## Instalar

Baixe o pacote do seu sistema na
[página de versões](https://github.com/monkeyweb-orion/monknux-file-explorer/releases).
Cada versão tem builds para x86_64 (`amd64`) e ARM de 64 bits (`arm64`/`aarch64`), e o
arquivo `SHA256SUMS` para conferi-los.

| Sistema | Arquivo | Instalação |
|---------|---------|------------|
| Debian, Ubuntu, Monknux OS e derivados | `monknux-file-explorer_<versão>_amd64.deb` | `sudo apt install ./monknux-file-explorer_*_amd64.deb` |
| Fedora, RHEL, openSUSE e derivados | `monknux-file-explorer-<versão>-1.x86_64.rpm` | `sudo dnf install ./monknux-file-explorer-*.x86_64.rpm` |
| Qualquer distribuição Linux | `monknux-<versão>-linux-x86_64.tar.gz` | Descompacte e siga o `INSTALL.txt` |

Os binários são totalmente estáticos: não precisam de bibliotecas e rodam em qualquer
distribuição. O `pdftotext` (pacote `poppler-utils`) é opcional. Quando existe, é usado
para ler PDFs; sem ele, entra em ação um extrator embutido.

### A partir do código-fonte

É preciso Git e Rust 1.89 ou mais novo (não é preciso compilador C):

```sh
git clone https://github.com/monkeyweb-orion/monknux-file-explorer
cd monknux-file-explorer
cargo install --path .
```

Para gerar o binário estático e os pacotes, veja [Empacotamento](docs/PACKAGING.md).

## Usar

```sh
monknux              # pasta atual
monknux /etc         # outra pasta
monknux notas.md     # abre o arquivo direto
monknux --lang en    # escolhe o idioma da interface
```

| Tecla | Ação |
|-------|------|
| Setas, `Enter` | Mover, abrir |
| `Tab` | Alternar entre barra lateral e painel |
| `t` / `v` | Barra lateral em árvore ou lista / painel em ícones ou lista |
| `f` / `F` | Buscar pelo nome / dentro dos arquivos |
| `n` / `N` | Novo documento / nova pasta |
| `F2`, `F6`, `Del` | Renomear, mover, remover |
| `P` | Permissões |
| `C` / `X` | Compactar / extrair |
| `G`, depois `F` | Na leitura: ir ao fim / acompanhar linhas novas |
| `Ctrl+C`, `Ctrl+X`, `Ctrl+V` | Copiar, recortar, colar |
| `i` | Propriedades |
| `?` / `q` | Todas as teclas / sair |

### Mudar permissões

1. Selecione o arquivo ou a pasta e aperte `P`.
2. Escolha uma opção pronta (`1` a `4`) ou marque na grade com as setas e `Espaço`. Em
   pastas, `c` inclui todo o conteúdo, o que não dá para desfazer.
3. Vá ao botão `[ Aplicar ]` com `Enter` e aperte `Enter` de novo.

Nada muda antes do passo 3. `[ Cancelar ]` ou `Esc` fecha a janela sem alterar.

## Idioma

A interface segue o idioma do sistema, como os demais programas de linha de comando:
`LANGUAGE`, `LC_ALL`, `LC_MESSAGES` e, por fim, `LANG`. Idiomas não suportados caem no
inglês. Para escolher um idioma só para o monknux, use `--lang` ou a variável
`MONKNUX_LANG`:

```sh
monknux --lang pt-BR
export MONKNUX_LANG=pt-BR   # en, pt-BR, es ou fr
```

Se o seu sistema está em inglês mas você quer o monknux em português, coloque a linha
`export` acima no `~/.bashrc`. As traduções ficam em [`po/`](po/), no formato gettext.
Correções e novos idiomas são bem-vindos: veja [Como contribuir](CONTRIBUTING.md#translations).

## Limites conhecidos

- PDFs digitalizados não têm texto para mostrar: não há OCR.
- Documentos de escritório mostram só o texto principal: sem imagens, cabeçalhos,
  rodapés, notas ou comentários. `.doc` e `.ppt` antigos não abrem; `.xls` abre.
- Markdown renderizado, JSON reformatado e texto UTF-16 param nos primeiros 4 MB. Os
  demais textos podem ser lidos até o fim, em qualquer tamanho.
- Compactados com senha, 7z e rar não são abertos.
- As ações valem para um item por vez.
- Dá para mudar as permissões, mas não o dono, o grupo ou as ACLs.
- Itens em outro sistema de arquivos não vão para a lixeira, só podem ser apagados de vez.

## Licença

[MIT](LICENSE). Os componentes de terceiros embutidos no binário estão em
[THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt). Ao participar do projeto, siga o
[Código de Conduta](CODE_OF_CONDUCT.md).
