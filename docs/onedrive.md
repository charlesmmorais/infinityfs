# InfinityFS 1.5.0 • OneDrive no Windows

O backend usa o Microsoft Graph diretamente. O WinFsp apresenta os arquivos no Explorador, enquanto o OneDrive recebe os objetos de bloco e o backup do índice na pasta do aplicativo. O cliente de sincronização da Microsoft é opcional. A senha do repositório é independente da conta Microsoft. Mantenha a criptografia habilitada e guarde essa senha.

## Acesso padrão

A interface e a CLI usam o registro público InfinityFS por padrão. Para entrar, siga diretamente para **Usando a interface**. A senha do repositório não é a senha da Microsoft. O registro precisa permitir fluxos de cliente público.

## Opcional · Registro próprio

1. No [Microsoft Entra](https://entra.microsoft.com/), abra **Registros de aplicativo** e crie um registro chamado InfinityFS. Selecione contas de qualquer diretório organizacional e contas Microsoft pessoais para usar o endpoint comum. O administrador pode restringir registro, consentimento ou código de dispositivo.
2. Em **Autenticação**, habilite **Permitir fluxos de cliente público**. O fluxo por código de dispositivo dispensa URL de redirecionamento e segredo de cliente.
3. Em **Permissões de API**, selecione Microsoft Graph, permissões delegadas, `Files.ReadWrite.AppFolder` e `offline_access`. Retire permissões padrão desnecessárias. A aplicação pede acesso apenas à própria pasta e renovação da sessão.
4. Copie o **ID do aplicativo (cliente)** da visão geral. Use o mesmo registro ao restaurar. O registro e o ID do diretório são diferentes. Não cole segredos, tokens ou senhas no campo de ID.

## Usando a interface

Instale o [WinFsp](https://winfsp.dev/rel/) e abra a compilação 1.5.0. Selecione **Novo repositório → OneDrive**. Deixe o ID personalizado em branco em **Avançado** para usar o registro padrão. Dê um nome local e escolha um nome remoto novo, por exemplo `projetos-01`. Use de 1 a 64 letras ASCII, números, hífen ou sublinhado. Crie uma senha de pelo menos 12 caracteres.

Ao clicar em **Criar**, abra [microsoft.com/devicelogin](https://microsoft.com/devicelogin) no navegador e digite apenas o código exibido pela sua própria janela. Confira o aplicativo, a conta e as permissões. Não compartilhe o código. Ao concluir, volte ao InfinityFS, abra o repositório e selecione **Montar** com uma letra livre como O:. A pasta remota corresponde a Apps / nome do aplicativo / projetos-01. Não renomeie, sincronize manualmente nem apague objetos internos.

O token de renovação vai para o Gerenciador de Credenciais do Windows. Se a sessão expirar ou for revogada, feche o repositório e selecione **Reconectar OneDrive** na tela inicial. A reconexão exige a mesma pasta. Se a autorização falhar após a criação remota, pode restar uma pasta vazia. Confira seu conteúdo antes de qualquer limpeza e utilize outro nome para repetir o teste.

## Alternativa pela CLI

Para compilar a CLI a partir desta branch, use Rust MSVC e as ferramentas C++ do Visual Studio. Execute na raiz do código. Se já instalou a CLI, substitua a primeira linha e a atribuição de $cli pelo caminho do executável. O script cria um repositório independente do Telegram.

```powershell
cargo build --locked --release -p infinityfs-cli
$cli = Resolve-Path .\target\release\infinityfs.exe
$repo = Join-Path $env:APPDATA 'InfinityFS\OneDriveLab'
# Opcional, para registro próprio use --client-id ou INFINITYFS_ONEDRIVE_CLIENT_ID
& $cli --repo $repo init --backend onedrive --folder projetos-01
if ($LASTEXITCODE -ne 0) { throw 'Falha ao inicializar' }
if (Get-PSDrive -Name O -ErrorAction SilentlyContinue) { throw 'O: em uso' }
& $cli --repo $repo mount O:
```

A montagem fica em primeiro plano. Use Ctrl+C para desmontar e aguarde o término dos envios. Feche a interface antes de usar a CLI no mesmo índice. Para renovar a sessão, execute `& $cli --repo $repo onedrive-login`.

## Aceite em Windows x64 com dados descartáveis

1. Em outro PowerShell, com a unidade montada, rode o bloco abaixo. Preserve o nome e o hash.
2. Desmonte e espere a fila esvaziar. No terminal original, rode `& $cli --repo $repo backup` e depois `& $cli --repo $repo verify`. Exija sucesso nos dois comandos.
3. Com a primeira instância fechada, restaure em um índice novo, sem reutilizar o cache. Monte novamente e compare o SHA-256 no segundo terminal. O conteúdo deve coincidir. Nunca mantenha dois índices escrevendo na mesma pasta remota.
4. Desmonte a cópia de teste e mantenha apenas um índice ativo. Confira que uma segunda criação na mesma pasta é recusada e que o repositório Telegram continua inalterado.

```powershell
$arquivo = 'O:\teste-' + [guid]::NewGuid().ToString('N') + '.bin'
$dados = New-Object byte[] (8MB)
[System.Random]::new().NextBytes($dados)
[IO.File]::WriteAllBytes($arquivo, $dados)
$hash = (Get-FileHash -LiteralPath $arquivo).Hash
$arquivo
$hash
```

No terminal original, após a desmontagem e a verificação do backup:

```powershell
$copia = Join-Path $env:TEMP ([guid]::NewGuid().ToString('N'))
& $cli --repo $copia restore --backend onedrive --folder projetos-01
if ($LASTEXITCODE -ne 0) { throw 'Falha na restauração' }
& $cli --repo $copia mount O:
```

No segundo terminal, execute `if ((Get-FileHash -LiteralPath $arquivo).Hash -ne $hash) { throw 'Conteúdo divergente' }`.

## Limites desta implementação

- A gravação inicial é local. Uma cópia no Explorador não confirma o envio remoto. Não remova o índice ou os dados de preparo com envios pendentes.
- Limite conservador de 250 milhões de bytes por **objeto** em upload simples. Arquivos maiores são divididos pelo motor. Não há sessões de upload multipartes no Graph nesta versão.
- A capacidade virtual anunciada pelo WinFsp não mede a franquia real. Consulte o consumo no OneDrive. Os objetos contam na cota da conta, inclusive versões e lixeira conforme o plano.
- Cada repositório usa uma pasta exclusiva. O backend não coordena escritores de computadores diferentes. A migração para OneDrive pela interface não faz parte desta etapa.
- O login depende de acesso ao cofre do sistema. Ao restaurar, use o mesmo aplicativo da criação. A reconexão usa o ID salvo no índice. Os testes com servidor HTTP local não validam consentimento real, política do locatário ou o driver Windows.

## Referências

[Fluxo por código de dispositivo](https://learn.microsoft.com/entra/identity-platform/v2-oauth2-device-code) · [Pasta do aplicativo](https://learn.microsoft.com/graph/onedrive-sharepoint-appfolder) · [Upload](https://learn.microsoft.com/graph/api/driveitem-put-content) · [Download](https://learn.microsoft.com/graph/api/driveitem-get-content)
