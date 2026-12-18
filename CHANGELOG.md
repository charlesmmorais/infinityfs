# Histórico de mudanças

## [1.3.0](docs/uploads.md) — versão em desenvolvimento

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
