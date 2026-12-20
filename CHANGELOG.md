# Histórico de mudanças

## [1.5.0](docs/onedrive.md) — em desenvolvimento

- [Vários repositórios em uma janela](docs/multirepo.md) com montagens, filas e abertura automática independentes.
- Novo backend Microsoft Graph com autorização por código de dispositivo e renovação via cofre do sistema.
- Criação e reconexão no aplicativo e na CLI. A montagem utiliza o WinFsp existente no Windows.
- Cada índice usa uma pasta própria do aplicativo no OneDrive. Restauração pela CLI e roteiro de teste com índice limpo.
- A publicação assinada requer autorização de versão que inclua a série 1.5.x.

## [1.4.0](docs/updates.md) — em desenvolvimento

- A interface consulta versões estáveis assinadas e pode preparar a próxima versão em segundo plano. A ativação ocorre quando o aplicativo é aberto novamente.
- O inicializador aceita exclusivamente ML-DSA-65. Verifica a autorização da chave operacional pela raiz offline, a assinatura do manifesto, a plataforma, a versão, o tamanho e o SHA-256. O pacote instalado permanece disponível para recuperação.
- A tela de repositórios permite cancelar uma atualização preparada e voltar à versão anterior. Um teste falho na primeira abertura também aciona a recuperação.
- O fluxo de releases exige configuração de assinatura. A rotação normal permite voltar a uma instalação anterior autorizada. A revogação de emergência eleva a geração mínima permitida. Sem as chaves correspondentes, a publicação é interrompida. A atualização da CLI permanece manual.

## [1.3.0](docs/uploads.md) — 18/12/2026

### Envio de arquivos

- O motor pode comprimir, cifrar e enviar vários blocos simultaneamente. A ordem do arquivo continua definida pela leitura.
- O limite é compartilhado entre os arquivos de uma instância do motor. O envio se adapta à latência observada no provedor.
- A variável `INFINITYFS_UPLOAD_PARALLEL` e o método Rust `Engine::with_upload_parallel` permitem ajustar o teto. O valor 1 mantém o envio sequencial.
- Envios concorrentes do mesmo bloco usam uma segunda verificação do índice antes da gravação. Se um envio falhar, o arquivo anterior permanece disponível e os blocos concluídos podem ser reutilizados.

### Metadados

- A liberação de arquivos e versões agrupa as ocorrências de cada bloco no SQLite. A remoção do histórico de um caminho desconta em lote as referências de todas as versões removidas.
- O formato do repositório permanece na versão 1. Não é preciso migrar o índice, reenviar arquivos ou trocar a senha.

### Validação

- Testes de concorrência, falha, deduplicação, recuperação e controle de latência.
- Testes de ida e volta com FastCDC, compressão e criptografia nos servidores S3 e WebDAV de teste da CI.
- [Benchmark reproduzível de envio](docs/uploads.md#benchmark) com resultados conferidos por leitura integral.

Para as versões anteriores, consulte as [publicações no GitHub](https://github.com/charlesmmorais/infinityfs/releases).
