# Atualizações da interface do InfinityFS

A primeira instalação da série 1.4 é manual. A v1.3.0 não contém o inicializador. Use os pacotes de instalação oficiais, confira a origem e mantenha o atalho da instalação inicial. A assinatura de atualização complementa os mecanismos do sistema operacional. Ela não fornece notarização da Apple nem uma assinatura Authenticode do Windows.

## Como usar

1. Na tela **Repositórios**, abra **Atualizações**. Se estiver trabalhando em um repositório, feche-o normalmente para voltar à lista.
2. **Verificar agora** procura uma versão estável mais recente. Por padrão, a verificação ocorre ao iniciar se já passaram 24 horas e, enquanto aberto, o aplicativo revê o prazo a cada hora. É possível desligar essa consulta.
3. Escolha **Baixar e ativar na próxima abertura** ou habilite **Preparar automaticamente as versões assinadas**. A preparação automática começa desativada. Não há canais beta e dev.
4. Aguarde a indicação da versão preparada. Saia pelo menu da bandeja e aguarde o fechamento normal. Fechar a janela pode apenas ocultá-la. Abra de novo pelo mesmo atalho. A versão aparece no painel de atualizações.

Ao consultar o GitHub, o aplicativo usa HTTPS e envia requisições para a autorização pública e o manifesto da plataforma. Não inclui senha, nomes de arquivos, configuração do repositório nem conteúdo dos blocos. A preparação não desmonta a unidade, não força o encerramento e não modifica o índice. A saída continua seguindo o fluxo normal de desmontagem, conclusão dos envios e tentativa de backup. Evite **Sair sem esperar**.

| Distribuição inicial | Pacote adicional usado pelo inicializador |
| --- | --- |
| Windows x64 integrado pelo NSIS | Executável da interface |
| Linux x86-64, DEB ou AppImage | AppImage, com os requisitos locais de execução desse formato |
| macOS universal | Aplicativo compactado em ZIP, extraído com ditto e conferido com codesign |

A ferramenta de linha de comando, os drivers, as integrações do instalador e a versão listada pelo gerenciador de pacotes permanecem sob controle da instalação manual. Os pacotes adicionais são internos. Executá-los diretamente ignora o inicializador e pode impedir a recuperação.

## Integridade e recuperação

A interface aceita somente **ML-DSA-65** ([FIPS 204](https://doi.org/10.6028/NIST.FIPS.204)). A raiz privada fica offline. A raiz pública e uma autorização inicial são incorporadas na compilação. A autorização assinada pela raiz delega a uma chave operacional o direito de assinar manifestos em um intervalo de versões, até uma data e sob uma geração específica. O aplicativo recusa assinaturas de outros algoritmos.

1. O [verificador](../crates/infinityfs-gui/src-tauri/src/update/trust.rs) consulta `updates/delegation.json` da branch `main` oficial via HTTPS. Rejeita uma geração menor, uma autorização diferente com o mesmo número ou a redução do piso de revogação. A autorização aceita é salva localmente antes da consulta à release.
2. A interface obtém `releases/latest/download/update-<plataforma>.json`. Verifica a assinatura da chave operacional e os campos de produto, geração, versão, plataforma, tamanho e SHA-256. A URL do pacote vem da tag e da plataforma. Nenhum comando é fornecido pelo manifesto.
3. A [rotina de atualização](../crates/infinityfs-gui/src-tauri/src/update.rs) confere a autorização ao concluir o download e ao iniciar o pacote. Uma atualização pendente de uma geração substituída é descartada na ativação. O rollback só pode executar um pacote que continue autorizado ou o programa da instalação inicial.

A expiração impede novas instalações. A versão já confirmada continua disponível offline, salvo revogação recebida. A revogação passa a valer localmente depois da consulta assinada e da próxima abertura. Não encerra processos ativos. Bloqueio de rede, consultas desativadas, caches e relógio incorreto podem atrasar a proteção. Se o dispositivo já executou código suspeito, isole-o e faça a recuperação a partir de mídia confiável.

A versão precisa ser estável e superior à instalada e à maior versão já confirmada. Cada envelope tem limite de 16 KiB e o pacote de 256 MiB. O aplicativo confere o arquivo antes de prepará-lo e novamente antes de iniciá-lo. Uma chave ausente ou incompatível desabilita o mecanismo. Um manifesto ausente pode indicar que a última release ainda não distribui atualizações compatíveis.

Os pacotes ficam no diretório local de dados do usuário, em `io.github.charlesmmorais.infinityfs/updates-mldsa65-v1`. O arquivo `state.json` é substituído por gravação temporária. A atualização mantém o aplicativo original no lugar. Reserve espaço para o download, a extração e as versões preservadas. Não há limpeza automática das versões antigas nesta revisão.

- **Antes de ativar**, use **Cancelar atualização**. Desative também a preparação automática se quiser evitar um novo download.
- **Na primeira abertura**, a nova versão tem até 60 segundos para mostrar que o frontend obteve resposta do monitor. Se o processo terminar antes disso, o inicializador tenta a versão anterior. Se a confirmação não chegar no prazo, a próxima abertura após o encerramento recupera a versão anterior. O inicializador não mata o processo.
- **Após a confirmação**, use **Voltar à versão anterior**, confirme e reabra pelo atalho original. O mecanismo oferece um nível de retorno. Se não houver versão anterior autorizada, o aplicativo instalado volta a ser usado.
- **Em caso de falha persistente**, encerre o aplicativo, preserve o diretório de atualizações para diagnóstico e reinstale manualmente uma versão oficial atualizada. Não apague o diretório do repositório.

A recuperação abrange a interface. Não restaura arquivos de usuário, versões do índice nem alterações realizadas depois que o aplicativo abriu. A série 1.4 mantém o formato anterior. A assinatura não protege contra o comprometimento da chave privada ou de uma conta local capaz de substituir o inicializador.

## Assinatura para mantenedores

Antes de criar a primeira tag de produção, configure o [ambiente de implantação do GitHub](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments) chamado `signing`. Restrinja-o às tags de lançamento confiáveis e proteja a criação dessas tags. Configure revisão do ambiente quando disponível. Verifique o código que terá acesso à assinatura.

Siga o [procedimento de custódia, rotação e recuperação](signing.md). Nesta branch, `updates/root.hex` e `updates/delegation.json` são marcadores sem chaves válidas. A verificação fica desativada e o fluxo recusa publicar até a configuração. Para os testes use Python 3.11+, OpenSSL 3.5+ com ML-DSA-65 e o ambiente de compilação do projeto.

## Testes e homologação

```bash
python3 scripts/test-signing.py
(cd crates/infinityfs-gui && npm ci && npm run build)
cargo test -p infinityfs-gui update::tests
python3 scripts/test-signing.py --rust
```

Os testes usam chaves descartáveis. Cobrem a interoperabilidade OpenSSL/Rust, persistência de revogações após reinício, rejeição de autorizações antigas e conflitantes, adulteração, pacote truncado, chave ou plataforma divergente, versão inválida, retorno manual e interrupção antes da confirmação. No Linux, processos locais simulam uma versão saudável e uma que falha antes de emitir o sinal.

Antes da distribuição pública, valide também um par de compilações reais em instalações isoladas dos três sistemas. Prepare a atualização, teste o segundo clique com o programa aberto, confirme o encerramento com envios pendentes, reabra pelo atalho instalado e confira a versão. Repita com o pacote corrompido e com a reversão manual. Verifique o início automático do sistema, a montagem e a leitura dos arquivos. Os testes com processos simulados não substituem essa homologação.

[README](../README.md) · [Histórico](../CHANGELOG.md)
