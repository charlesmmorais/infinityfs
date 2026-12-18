# Custódia e recuperação de chaves do InfinityFS

A versão 1.4 usa [ML-DSA-65](https://doi.org/10.6028/NIST.FIPS.204) em duas etapas. A raiz assina uma autorização e a chave operacional assina o manifesto de cada plataforma. O GitHub não recebe a raiz privada. Antes de iniciar, revise os scripts e prepare Python 3.11+, OpenSSL 3.5+ com ML-DSA-65, Bash e GitHub CLI autenticado na estação de publicação. Para Windows, os exemplos podem ser executados no WSL com armazenamento privado no sistema Linux.

| Material | Local |
| --- | --- |
| `root.pem` | Máquina offline, cifrado com senha, com cópia offline protegida |
| `operator.pem` | Estação de publicação protegida e segredo de ambiente do GitHub |
| `operator.hex` | Transferência pública para a estação offline |
| `root.hex` e `delegation.json` | Diretório público `updates/` no repositório |

## Primeira configuração

**1. Na máquina offline**, transfira uma cópia revisada de [update_keys.py](../scripts/update_keys.py). Gere a raiz uma única vez. O OpenSSL solicitará uma senha interativamente. Mantenha a senha em custódia separada e teste a recuperação da cópia.

```bash
python3 update_keys.py root "$HOME/ifs-root"
python3 update_keys.py inspect "$HOME/ifs-root/root.hex"
```

**2. Na estação de publicação**, gere a primeira chave operacional em uma pasta nova, fora de qualquer checkout. O PEM operacional é gravado sem senha para uso não interativo. Restrinja o acesso ao diretório e evite pastas sincronizadas.

```bash
python3 scripts/update_keys.py operator "$HOME/ifs-op-1"
python3 scripts/update_keys.py inspect "$HOME/ifs-op-1/operator.hex"
```

**3. Na máquina offline**, receba apenas `operator.hex`. Compare a impressão SHA-256 por outro canal confiável antes de autorizar. O exemplo limita a chave à série 1.4 até o patch 99 por 90 dias. Escolha uma faixa estreita para limitar o impacto de comprometimento da chave operacional.

```bash
python3 update_keys.py inspect operator.hex
python3 update_keys.py authorize "$HOME/ifs-root/root.pem" operator.hex public-1 \
  --first 1.4.0 --last 1.4.99 --days 90
```

Arquive a pasta pública numerada offline. Registre a geração e a data de expiração. Nunca emita duas autorizações distintas com a mesma geração. Para toda troca, parta da última pasta pública arquivada, inclusive se o repositório tiver sido comprometido.

**4. Na estação de publicação**, traga apenas os dois arquivos de `public-1`. Compare a impressão de `root.hex` com o registro offline. No checkout revisado, substitua os marcadores e confira a autorização.

```bash
python3 scripts/update_keys.py inspect public-1/root.hex
cp public-1/root.hex public-1/delegation.json updates/
python3 scripts/update_keys.py check updates "$HOME/ifs-op-1/operator.pem"
```

Crie o [ambiente signing](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments), restrinja-o às tags de lançamento confiáveis e proteja a criação das tags. Exija revisão da publicação quando disponível. Use o script somente depois de revisar a branch e o destino `charlesmmorais/infinityfs`.

```bash
bash scripts/setup-signing.sh "$HOME/ifs-op-1/operator.pem"
```

O [script](../scripts/setup-signing.sh) confere o par e envia apenas o PEM operacional ao segredo de ambiente `INFINITYFS_MLDSA_OPERATOR_PEM`. Revise e integre os dois arquivos públicos na main antes da primeira tag. Proteja alterações do verificador, workflows e raiz pública. O [workflow](../.github/workflows/release.yml) compila com os arquivos da tag. Só a etapa de assinatura recebe o segredo. A ausência de configuração válida interrompe a publicação. Nunca coloque PEMs em commits, artefatos, logs ou conversas.

## Rotação planejada

Pause publicações e gere `ifs-op-2` na estação pelo mesmo procedimento. Confira a impressão da nova chave pública na máquina offline. No exemplo, o arquivo transferido se chama `operator-2.hex`.

```bash
python3 update_keys.py authorize "$HOME/ifs-root/root.pem" operator-2.hex public-2 \
  --previous public-1 --first 1.4.1 --last 1.4.99 --days 90
```

Confira que a raiz permanece idêntica e substitua somente a autorização. Atualize o segredo antes de liberar a próxima tag.

```bash
cmp public-2/root.hex updates/root.hex
cp public-2/delegation.json updates/
bash scripts/setup-signing.sh "$HOME/ifs-op-2/operator.pem" --rotate
```

Integre a autorização na main e publique a próxima versão assinada com a chave nova. Entre esses eventos a última release pode continuar assinada pela chave antiga e será recusada para instalações novas. Versões já confirmadas de gerações permitidas continuam disponíveis para retorno. Revogue o acesso à chave operacional antiga e descarte suas cópias conforme a política de custódia. Programe a próxima troca antes do vencimento.

## Recuperação por perda ou comprometimento

1. Suspenda as publicações, desabilite o segredo exposto, revise permissões, tags, workflows e releases. Recupere o controle do GitHub e use uma estação confiável.
2. Gere um novo par operacional independente. Na estação offline, use a última autorização conhecida e adicione `--revoke`. Se a geração atual for 2, o exemplo cria a geração 3 e revoga as duas anteriores. A nova versão de recuperação deve ser superior às versões já confirmadas. Se necessário escolha uma faixa acima do limite da chave comprometida.

```bash
python3 update_keys.py authorize "$HOME/ifs-root/root.pem" operator-3.hex public-3 \
  --previous public-2 --revoke --first 1.5.0 --last 1.5.9 --days 30
```

3. Confira a raiz e integre a nova autorização na main imediatamente. A interface pode recebê-la mesmo sem uma nova release. Substitua o segredo com `--rotate` e publique um pacote revisado. Oriente os usuários a verificar atualizações, encerrar e reabrir. Clientes desconectados não recebem revogações e o instalador inicial permanece uma base de confiança.
4. Em caso de perda da própria raiz, restaure a cópia protegida. Se não existir cópia ou houver comprometimento da raiz, distribua uma nova instalação por canal independente verificado. Alterar a raiz na main não troca a âncora de confiança de aplicativos instalados.

## Formato e testes

Cada envelope JSON usa `payload` textual e `signature` hexadecimal. Os bytes UTF-8 exatos do payload são assinados com ML-DSA-65 puro e contexto vazio. Uma chave pública tem 1.952 bytes e a assinatura tem 3.309 bytes. O tipo de documento diferencia autorização de manifesto. A autorização contém `epoch`, `retire_before`, `expires` em segundos Unix, `first` e `last` inclusivos e `operator` hexadecimal. O assinador exige que a versão da tag esteja dentro do intervalo.

Consulte os [testes e os limites de recuperação](updates.md#testes-e-homologação). Os testes usam material temporário. O uso de um algoritmo padronizado não certifica o produto ou a implementação.
