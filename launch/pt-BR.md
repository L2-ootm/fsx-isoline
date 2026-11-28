# Kit de lançamento FSX Isoline v0.1.0 (pt-BR)

Rascunhos. Nada aqui é publicado até o mantenedor aprovar a publicação. Todo número vem de `docs/BENCHMARKS.md` (medido em
28/11/2026, `C:\Windows`, cache quente, Ryzen 7 5700X, NVMe, Windows 11 build 26200) ou da tabela "Platforms" do
README. Os padrões seguem `brand/RESEARCH.md`. Termos técnicos (`du`, MCP, índice) ficam como estão.

## Repositório

A descrição e os tópicos do GitHub ficam em inglês (público do repositório): ver `launch/en.md`. Versão em português
para materiais próprios:

> Índice de disco para pessoas e agentes de IA: du, busca, mudanças e duplicados em milissegundos, como CLI e servidor
> MCP. Um binário em Rust.

## Notas de versão v0.1.0 (resumo em português)

> **FSX Isoline 0.1.0** é a primeira versão pública. O comando é `fsx`.
>
> O FSX Isoline percorre um disco uma vez, guarda o resultado num índice SQLite local e responde "o que está ocupando
> espaço", "onde está aquele arquivo", "o que mudou" e "o que está duplicado" a partir do índice. As mesmas consultas
> vão para agentes de IA como ferramentas MCP, com respostas JSON curtas em vez de listagens de pastas.
>
> Em `C:\Windows` (181.515 arquivos, cache quente), o scan completo levou 2,6 s, contra 36,3 s do
> `Get-ChildItem -Recurse`. Os dois contaram os mesmos arquivos e bytes. O `du` a partir do índice levou 23,7 ms.
> Método e ressalvas: docs/BENCHMARKS.md.
>
> **Limites conhecidos:** testes passam no Windows (24) e no Linux (23); macOS compila no CI mas não foi rodado à mão.
> Benchmarks só no Windows (SSD NVMe e HD mecânico, frio e com cache). Um novo scan reconstrói o índice (mantendo os hashes).

## Post de lançamento (LinkedIn / blog)

> Agentes de código descobrem "o que está ocupando espaço" e "onde está aquele arquivo" percorrendo o disco inteiro:
> `Get-ChildItem -Recurse`, `find`, `dir /s`. Toda sessão paga a varredura de novo, e a saída enche o contexto do
> modelo.
>
> O FSX Isoline percorre o disco uma vez e guarda um índice SQLite. Depois disso, `du`, `find`, `since` (o que mudou) e
> `dups` respondem do índice. Em `C:\Windows`, 181.515 arquivos, cache quente, num Ryzen 7 5700X com NVMe:
>
> - `Get-ChildItem -Recurse -File` somando tamanhos: 36,3 s
> - `fsx scan --mode exact` (varre e grava o índice): 2,6 s
> - `fsx du` a partir do índice: 23,7 ms (contando a inicialização do processo)
>
> As duas ferramentas contaram os mesmos 181.515 arquivos e 46.273.462.957 bytes. Num HD mecânico de 1 TB com o cache do
> Windows limpo, o primeiro scan leva 14,5 s contra 28,3 s do Get-ChildItem (o disco limita, cerca de 2x); com cache,
> 0,98 s contra 16,9 s. Ainda não medi Linux nem macOS.
>
> O mesmo binário roda `fsx mcp`, um servidor MCP com nove ferramentas: Claude Code, Cursor e outros recebem poucas
> linhas de JSON em vez de uma listagem, sempre com a idade do índice (`index_age_s`).
>
> Local, sem conta e sem serviço. O único acesso à rede é o download opcional de um modelo. Código aberto, MIT ou
> Apache-2.0, feito no L2 Research Lab.
>
> https://github.com/L2-ootm/fsx-isoline

## Posts curtos

**1. Lançamento**

> FSX Isoline 0.1.0: varre o disco uma vez e depois responde du, busca, "o que mudou" e duplicados a partir de um
> índice local.
> C:\Windows, 181.515 arquivos: scan em 2,6 s contra 36,3 s do Get-ChildItem. du do índice: 23,7 ms.
> CLI e servidor MCP, um binário em Rust, MIT ou Apache-2.0.
> https://github.com/L2-ootm/fsx-isoline
> [anexar brand/demo/fsx-demo.gif]

**2. Para quem usa agentes**

> Agente de IA explorando disco faz a varredura toda sessão e cola a listagem no contexto.
> O FSX Isoline dá nove ferramentas MCP que respondem de um índice: poucas linhas de JSON, com a idade do índice junto.
> `claude mcp add fsx --scope user -- fsx mcp`
> https://github.com/L2-ootm/fsx-isoline

**3. Resposta parcial que se declara parcial**

> No FSX Isoline, o modo padrão mede cada pasta e pula as patologicamente lentas (camadas de container do Windows),
> mas lista cada corte em `cut_dirs`. Resposta parcial avisa que é parcial.
> `--mode exact` quando precisar de todos os arquivos.
> https://github.com/L2-ootm/fsx-isoline
