# Duas unidades na mesma janela do InfinityFS 1.5.0

Para o teste no Windows x64, instale o WinFsp e confira se T: e O: estão livres. Aguarde os envios, desmonte as unidades e encerre as instâncias anteriores antes de executar o instalador sem assinatura. O pacote mantém o identificador do OneDrive Preview. Guarde uma cópia do índice local do Telegram com o aplicativo fechado.

1. Abra o repositório existente do Telegram pela pasta do índice. Selecione T: e clique em **Montar**.
2. Clique em **+ Abrir outro**. Abra o índice do OneDrive ou crie um repositório em outra pasta local seguindo o [guia do OneDrive](onedrive.md). Selecione O: e clique em **Montar**.
3. Alterne entre as abas. Cada uma indica o provedor, a unidade e os envios pendentes. Fechar um repositório mantém o outro aberto. Sair pelo aplicativo encerra ambos.
4. Para repetir a montagem ao iniciar, configure a abertura automática e a respectiva letra em **Manutenção** em cada aba. A inicialização com o sistema é uma preferência geral.

A sugestão de letra depende da disponibilidade. Cada sessão tem índice, cache, fila e montagem próprios. A memória e o espaço de cache consumidos somam-se. Use uma só instância por índice. O InfinityFS não replica automaticamente os arquivos entre provedores.

## Validação

Crie arquivos de teste com o mesmo nome e textos distintos nas duas unidades. Aguarde as filas zerarem. Feche o Telegram e leia novamente o arquivo do OneDrive. Reabra o Telegram, reinicie o aplicativo e confira os dois conteúdos. Para verificar a recuperação remota, use índices de teste e o procedimento de restauração de cada provedor.

O teste de CI winfsp_dual_drive usa dois repositórios locais descartáveis para validar o driver. A autenticação e o envio aos provedores reais exigem testes separados.
