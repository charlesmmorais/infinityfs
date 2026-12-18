# Envio adaptativo no InfinityFS 1.3.0

Quando cada requisição demora a responder, o motor pode aproveitar esse intervalo para preparar e enviar outros blocos do mesmo arquivo. Isso tende a ajudar arquivos grandes com muitos blocos novos. Um arquivo de um bloco só não tem envios para sobrepor. Se tudo já estiver no índice, não há transferência para acelerar.

## Como configurar

| Destino | Limite padrão por motor | Teto configurável |
| --- | ---: | ---: |
| S3 e compatíveis | 4 | 8 |
| WebDAV | 4 | 8 |
| Pasta ou disco local | 2 | 8 |
| Telegram | 1 | 1 |
| Outros provedores | 1 | 8 |

Os limites também dependem do tamanho máximo do bloco. Se você observar mais erros, saturação do disco ou maior consumo de memória, compare com o modo sequencial. No Bash, o exemplo abaixo vale para uma execução.

```bash
INFINITYFS_UPLOAD_PARALLEL=1 infinityfs put ~/Documentos --dest /docs
```

No PowerShell, defina a variável para a sessão e remova-a depois do teste.

```powershell
$env:INFINITYFS_UPLOAD_PARALLEL = '2'
infinityfs put .\Projetos --dest /projetos
Remove-Item Env:INFINITYFS_UPLOAD_PARALLEL
```

A interface gráfica e a montagem leem o mesmo valor ao abrir o motor. Encerre o aplicativo completamente, inclusive na bandeja, e inicie-o no ambiente configurado. Ausência, zero ou valor inválido selecionam o perfil automático. A configuração não fica no repositório.

Na API Rust, `engine.with_upload_parallel(2)` devolve o motor com o novo limite. `engine.upload_parallel()` informa o teto efetivo. O valor zero no método restaura o perfil padrão do provedor.

## Como funciona

1. O leitor usa FastCDC ou blocos fixos e calcula os hashes na ordem original. Uma ocorrência já indexada dispensa o envio.
2. Antes de copiar um bloco, o motor reserva uma vaga. Blocos com o mesmo primeiro byte de hash compartilham um bloqueio. A segunda consulta ao SQLite evita duplicar uma gravação concluída enquanto o bloco esperava.
3. Cada tarefa executa a compressão e a cifragem configuradas em uma thread de trabalho. O envio é assíncrono. A conexão SQLite fica livre durante a operação de rede.
4. A tarefa registra o bloco concluído com zero referências. Só depois de todos os blocos serem confirmados o arquivo pode ser associado ao caminho, em uma transação. As respostas podem chegar em qualquer ordem.

### Limites e adaptação

Cada arquivo começa com até duas vagas. Após uma janela de envios bem-sucedidos, o motor aumenta a janela em uma vaga até o teto. Se a duração de um envio superar 10 ms e o dobro da média móvel anterior, a janela cai pela metade, com mínimo de uma vaga. Cada medição nova recebe peso de 25%. A duração considera a chamada ao provedor, inclusive eventuais tentativas internas. O algoritmo não mede a largura de banda e blocos maiores também podem fazê-lo recuar.

As vagas são compartilhadas entre os uploads do mesmo motor. Para as cópias de entrada, o teto é o menor entre o limite configurado, o limite do provedor e `max(1, floor(128 MiB / tamanho máximo do bloco))`. Com blocos de 32 MiB cabem quatro tarefas. Um bloco maior que 128 MiB ainda pode ser processado sozinho.

**128 MiB não é um limite de memória do processo.** Cada leitor tem seu próprio buffer. Há ainda o cache, os dados codificados, os buffers do provedor, as estruturas do codec e a lista de hashes. Os limites de envio não controlam downloads, migração ou snapshots do índice.

### Erros e recuperação

Quando detecta uma falha de leitura ou envio, o motor aguarda as tarefas já iniciadas e devolve o erro sem substituir o caminho. Uma nova tentativa reaproveita blocos registrados. O comando `gc` pode remover blocos sem referências quando não houver envios em andamento. Uma interrupção abrupta entre a gravação remota e o registro local ainda pode deixar um objeto sem registro no índice.

## Benchmark

Execute na raiz do projeto com Rust 1.89 ou mais recente.

```bash
cargo test -p infinityfs-core --test upload_pipeline
cargo test -p infinityfs-core --test upload_pipeline benchmark_upload -- --ignored --nocapture
```

O [teste](../crates/infinityfs-core/tests/upload_pipeline.rs) cria um índice SQLite em memória e um provedor novo a cada repetição. São 32 blocos fixos distintos de 64 KiB, com dados repetitivos, zstd nível 1, sem criptografia e com espera de 20 ms por gravação. O cronômetro cobre `put_bytes`, inclusive a confirmação no índice. O teste confere os bytes restaurados fora da medição e imprime a mediana de cinco amostras por limite.

### Medições no Linux

A [execução do GitHub Actions](https://github.com/charlesmmorais/infinityfs/actions/runs/50393936307/job/155478901439) de 18/12/2026 produziu os tempos abaixo, em milissegundos, com a compilação de teste do projeto.

| Limite | Cinco amostras em ordem crescente (ms) | Mediana | Ganho sobre o modo sequencial |
| ---: | --- | ---: | ---: |
| 1 | 692, 692, 693, 694, 694 | 693 ms | 1,00× |
| 2 | 362, 363, 365, 368, 369 | 365 ms | 1,90× |
| 4 | 196, 197, 197, 197, 197 | 197 ms | 3,52× |

A comparação isola o efeito da concorrência na versão 1.3.0. A latência é simulada, sem limite de banda compartilhado. O teste não estima o ganho em relação à versão 1.2.0 nem o desempenho de serviços comerciais.

Para medir um provedor real, use repositórios de teste separados, com as mesmas opções, em um destino isolado. Alterne a ordem dos limites e mantenha a mesma origem. Confira o número de blocos enviados, valide os arquivos recuperados e compare as medianas. Reusar o mesmo índice para o mesmo conteúdo mediria principalmente a deduplicação.

[README](../README.md) · [Histórico](../CHANGELOG.md)
