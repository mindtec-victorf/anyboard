# L16 · Revisão "OSS completo": inventário

Base: `main` em 3173495. Documental: nenhum código mudou.

## Tarefa 1 · inventário de bloqueios

Convidado = servidor atrás do AnyBoard Cloud (`serve --behind`), ou seja `behind: true` em `/api/config`.

### Página (`grep -rn "behind()" page/src`)

| O quê | Onde | Decisão | Motivo |
|---|---|---|---|
| Botão "enviar ao agente" some no painel do card | `page/src/drawer/mod.rs:214` | Limite técnico (fica) | A rota abre um terminal com o agente na pasta do projeto da máquina que roda o servidor; atrás do Cloud essa máquina não é a do convidado. O servidor recusa igual (`mod.rs:632`, 403). |
| "Salvar quadro como modelo" some no menu do nome | `page/src/lib.rs:155` (`templates::name_menu`) | Limite de produto mantido pela D10 (Victor, 16/12) | Modelos de quadro moram na pasta desta máquina; o servidor recusa `save_board_template` (`mod.rs:721-723`). |
| "Outro quadro" some no menu de mover card | `page/src/board.rs:245` | Limite de produto mantido pela D10 (Victor, 16/12) | O servidor recusa `move_board` ao convidado (`mod.rs:721-723`). |
| Definição de `behind()` | `page/src/lib.rs:108` | Sem decisão própria | Lê `behind` de `/api/config`. |

### Servidor (`src/server/mod.rs`; sem mudança)

| O quê | Onde | Decisão | Motivo |
|---|---|---|---|
| 403 "not available behind AnyBoard Cloud" na rota do agente do card | `mod.rs:631-633` | Limite técnico (fica) | Mesma razão do botão acima. |
| 403 "your role cannot do this" para leitor e comentarista | `mod.rs:640-642`, `mod.rs:723` | Não é limite: é permissão | Papéis são do Cloud; no app local não existem e nada é recusado. |
| 403 em "Para você" (`user`) para convidado | `mod.rs:640-642`, `mod.rs:723`, `mod.rs:832` | Limite técnico (fica) | "Para você" é o agregado da máquina; seus cards são gravados nos quadros de origem. |
| 403 em `save_board_template` e `move_board` dentro de `/api/ops` | `mod.rs:721-723` | Limite de produto mantido pela D10 (Victor, 16/12) | Par das duas linhas da página acima. |
| 404 ao criar quadro a partir de modelo | `mod.rs:746-748` | Consequência da D10 | Como o convidado não salva nem lista modelos (`/api/board-templates` só sem convidado, `mod.rs:447`), não há modelo a usar. Sai junto se a D10 mudar. |
| 404 em `/api/cloud/*` (entrada na conta desta máquina) | `mod.rs:694-696`, `mod.rs:421` | Limite técnico (fica) | Quem está atrás do Cloud já está no Cloud. |
| 404 em quadro que o convidado não pode abrir | `mod.rs:635-639`, `mod.rs:731`, `mod.rs:831` | Não é limite: é permissão | Visibilidade por quadro, do Cloud. |

Resultado: 2 limites técnicos que ficam (agente do card, "Para você"), mais a entrada de conta local, que não se aplica atrás do Cloud. As duas peças de produto (modelo de quadro e mover para outro quadro) estão cobertas pela D10, e o 404 de criar a partir de modelo vai junto com ela. **Nenhum limite de produto fora da D10.**

## Tarefa 2 · caminho inverso, app local sem conta

Como: binário 1.11.0 (`devboard serve --port 4951`, `DEVBOARD_HOME` novo), Playwright com Chromium. O binário 1.11.0 traz a página anterior a L12/L14 (o menu do avatar só tem "Meus prazos"). Para ver o menu atual, um proxy local (porta 4952) serviu o `pkg/` do `main` por cima do mesmo servidor; os POST de `/api/cloud/*` foram interceptados e não chegaram ao Cloud. `/api/cloud` devolveu `signed: false` e `/api/config` não traz `behind`. Servidores e proxy encerrados no fim.

| Verificação | Resultado |
|---|---|
| Menu do avatar sem conta | Este computador, Meus prazos, **Conectar ao Cloud**, tema, Ajustes. "Minha conta", "Agentes conectados" e "Espaços e times" não aparecem: no lugar deles está "Conectar ao Cloud". |
| Clicar em "Conectar ao Cloud" | Abre Ajustes na aba Nuvem ("Conecte ao AnyBoard Cloud") e dispara `POST /api/cloud/login`. |
| Agentes | Ajustes > Agentes mostra os comandos do plugin e o endereço MCP local, sem pedir conta. |
| Times | "Modelos do time" na tela Novo quadro aparece bloqueado ("Disponível no Cloud"); o link "Conhecer o AnyBoard Cloud" abre `https://anyboard.ocerne.org` em nova aba (a página do Cloud, não a ação de conectar). |
| Compartilhar | Não existe botão Compartilhar no OSS. Só a linha "Compartilhar com o time: AnyBoard Cloud" em "Salvar quadro como modelo", que é texto, não ação. |
| Funções locais | Criar quadro, criar card, abrir o painel do card (com "enviar ao agente"), Novo quadro, Salvar quadro como modelo (visível no local), Ajustes: nenhum pediu conta, nenhuma resposta HTTP 4xx/5xx. |

## Tarefa 3

Fora deste PR: o Victor decidiu (D10) deixar "Salvar como modelo" e "Outro quadro" escondidos por enquanto.

## Decisões pendentes do Victor

Nenhuma de limite. Duas observações de acabamento, sem mudar código aqui:
1. "Compartilhar com o time: AnyBoard Cloud" (`btpl.share`) e o link "Conhecer o AnyBoard Cloud" não levam a "Conectar ao Cloud"; só o menu do avatar e Ajustes levam. Quer que levem?
2. "Conectar ao Cloud" dispara o login de verdade; por isso o clique foi interceptado e o fim do login não foi exercitado.
