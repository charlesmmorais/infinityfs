//! Divisão do conteúdo em blocos.
//!
//! Dois modos:
//!
//! * [`Chunker::Fixed`]: blocos de exatamente `chunk_size` bytes (o último
//!   pode ser menor). É o modo dos repositórios criados antes do FastCDC.
//!   Inserir um byte no começo de um arquivo desloca todos os blocos
//!   seguintes, e nenhum deles é reaproveitado.
//! * [`Chunker::FastCdc`]: corte definido pelo conteúdo (FastCDC, Xia et al.,
//!   USENIX ATC 2016, com normalização nível 1). O ponto de corte depende só
//!   dos últimos 64 bytes lidos, então uma edição no meio do arquivo muda
//!   apenas o bloco editado (e às vezes o seguinte); os demais continuam
//!   idênticos e são deduplicados.
//!
//! Os blocos continuam sendo identificados pelo SHA-256 do conteúdo, e a
//! leitura usa o tamanho gravado de cada bloco: os dois modos podem conviver
//! no mesmo repositório, e o formato dos blocos não muda.
//!
//! **A tabela [`GEAR`] e as regras de corte fazem parte do formato**: mudá-las
//! não quebra a leitura, mas faz os mesmos dados virarem blocos diferentes,
//! perdendo a deduplicação com tudo o que já foi enviado.

use std::str::FromStr;

use tokio::io::{AsyncRead, AsyncReadExt};

use crate::{Error, Result};

/// Menor `chunk_size` aceito no modo FastCDC.
pub const FASTCDC_MIN_CHUNK_SIZE: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Chunker {
    /// Blocos de tamanho fixo.
    Fixed,
    /// Blocos de tamanho variável, com corte definido pelo conteúdo.
    #[default]
    FastCdc,
}

impl Chunker {
    pub fn as_str(self) -> &'static str {
        match self {
            Chunker::Fixed => "fixed",
            Chunker::FastCdc => "fastcdc",
        }
    }
}

impl FromStr for Chunker {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        match s {
            "fixed" => Ok(Chunker::Fixed),
            "fastcdc" => Ok(Chunker::FastCdc),
            _ => Err(Error::Config(format!("divisão de blocos desconhecida: {s}"))),
        }
    }
}

impl std::fmt::Display for Chunker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Parâmetros do FastCDC, derivados do tamanho máximo de bloco.
///
/// Com o padrão de 32 MiB: mínimo de 2 MiB, média de cerca de 8 MiB. A média
/// fica longe do máximo para que quase nenhum bloco seja cortado à força
/// (o que voltaria a depender da posição), e não é pequena demais porque cada
/// bloco é um objeto no backend: no Telegram, uma mensagem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CdcParams {
    pub min: usize,
    pub avg: usize,
    pub max: usize,
    /// Máscara usada antes de `avg` (mais bits: cortar é mais difícil).
    mask_s: u64,
    /// Máscara usada depois de `avg` (menos bits: cortar é mais fácil).
    mask_l: u64,
}

impl CdcParams {
    pub fn for_max(max: usize) -> Self {
        let max = max.max(FASTCDC_MIN_CHUNK_SIZE);
        let min = max / 16;
        let avg = max / 4;
        let bits = usize::BITS - 1 - avg.leading_zeros(); // log2(avg), arredondado para baixo
        Self { min, avg, max, mask_s: top_bits(bits + 1), mask_l: top_bits(bits - 1) }
    }
}

/// Máscara com os `n` bits mais altos ligados. O hash "gear" é deslocado para
/// a esquerda a cada byte, então os bits altos dependem dos últimos 64 bytes.
const fn top_bits(n: u32) -> u64 {
    if n == 0 {
        0
    } else {
        !0u64 << (64 - n)
    }
}

/// Tabela de 256 valores pseudoaleatórios do hash "gear", gerada por
/// splitmix64 com semente fixa. Não mude (veja o comentário do módulo).
pub const GEAR: [u64; 256] = {
    let mut table = [0u64; 256];
    let mut state: u64 = 0x1F5_2026_FA57_CDC0;
    let mut i = 0;
    while i < 256 {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        table[i] = z ^ (z >> 31);
        i += 1;
    }
    table
};

/// Tamanho do primeiro bloco de `src`. `src` precisa ter pelo menos
/// `p.max` bytes, a não ser no fim dos dados; assim o corte não depende de
/// como a leitura foi fatiada.
pub fn cut(src: &[u8], p: &CdcParams) -> usize {
    let n = src.len();
    if n <= p.min {
        return n;
    }
    let max = n.min(p.max);
    let center = n.min(p.avg);
    let mut hash: u64 = 0;
    let mut i = p.min;
    while i < center {
        hash = (hash << 1).wrapping_add(GEAR[src[i] as usize]);
        if hash & p.mask_s == 0 {
            return i + 1;
        }
        i += 1;
    }
    while i < max {
        hash = (hash << 1).wrapping_add(GEAR[src[i] as usize]);
        if hash & p.mask_l == 0 {
            return i + 1;
        }
        i += 1;
    }
    max
}

/// Divide um fluxo em blocos, sem carregar o arquivo inteiro na memória.
pub struct Splitter {
    chunker: Chunker,
    params: CdcParams,
    max: usize,
    buf: Vec<u8>,
    start: usize,
    end: usize,
    eof: bool,
}

impl Splitter {
    pub fn new(chunker: Chunker, chunk_size: usize) -> Self {
        let max = chunk_size.max(1);
        // No FastCDC, o dobro do máximo: os bytes que sobram depois de um
        // corte só são movidos para o começo quando o buffer enche.
        let capacity = match chunker {
            Chunker::Fixed => max,
            Chunker::FastCdc => 2 * max,
        };
        Self { chunker, params: CdcParams::for_max(max), max, buf: vec![0; capacity], start: 0, end: 0, eof: false }
    }

    /// Próximo bloco, ou `None` no fim do fluxo.
    pub async fn next<R: AsyncRead + Unpin>(&mut self, reader: &mut R) -> std::io::Result<Option<&[u8]>> {
        while !self.eof && self.end - self.start < self.max {
            if self.end == self.buf.len() {
                self.buf.copy_within(self.start..self.end, 0);
                self.end -= self.start;
                self.start = 0;
            }
            let n = reader.read(&mut self.buf[self.end..]).await?;
            if n == 0 {
                self.eof = true;
            } else {
                self.end += n;
            }
        }
        if self.start == self.end {
            return Ok(None);
        }
        let data = &self.buf[self.start..self.end];
        let len = match self.chunker {
            Chunker::Fixed => data.len().min(self.max),
            Chunker::FastCdc => cut(data, &self.params),
        };
        let chunk = &self.buf[self.start..self.start + len];
        self.start += len;
        Ok(Some(chunk))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pseudo_random(len: usize, seed: u64) -> Vec<u8> {
        let mut x = seed;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    /// Lê no máximo `step` bytes por vez, para testar leituras fatiadas.
    struct Trickle<'a> {
        data: &'a [u8],
        step: usize,
    }

    impl AsyncRead for Trickle<'_> {
        fn poll_read(
            mut self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            let n = self.step.min(self.data.len()).min(buf.remaining());
            buf.put_slice(&self.data[..n]);
            self.data = &self.data[n..];
            std::task::Poll::Ready(Ok(()))
        }
    }

    async fn split<R: AsyncRead + Unpin>(chunker: Chunker, max: usize, mut r: R) -> Vec<Vec<u8>> {
        let mut s = Splitter::new(chunker, max);
        let mut out = Vec::new();
        while let Some(c) = s.next(&mut r).await.unwrap() {
            out.push(c.to_vec());
        }
        out
    }

    #[test]
    fn gear_table_is_pinned() {
        // Mudar a tabela muda todos os cortes: isto não pode acontecer por acaso.
        let p = CdcParams::for_max(64 * 1024);
        let data = pseudo_random(200_000, 42);
        let mut sizes = Vec::new();
        let mut rest = &data[..];
        while !rest.is_empty() {
            let n = cut(rest, &p);
            sizes.push(n);
            rest = &rest[n..];
        }
        assert_eq!(GEAR[0], 0xb4ef_43ab_8544_b656);
        assert_eq!(GEAR[255], 0xc36b_b5ab_029f_4df7);
        assert_eq!(sizes, [40479, 6678, 13109, 19841, 20637, 42240, 14572, 17566, 6891, 6298, 9088, 2601]);
    }

    #[test]
    fn params_from_default_size() {
        let p = CdcParams::for_max(32 * 1024 * 1024);
        assert_eq!((p.min, p.avg, p.max), (2 << 20, 8 << 20, 32 << 20));
        assert_eq!(p.mask_s.count_ones(), 24);
        assert_eq!(p.mask_l.count_ones(), 22);
    }

    #[tokio::test]
    async fn fixed_matches_the_old_behaviour() {
        let data = pseudo_random(2500, 1);
        let chunks = split(Chunker::Fixed, 1000, &data[..]).await;
        assert_eq!(chunks.iter().map(Vec::len).collect::<Vec<_>>(), [1000, 1000, 500]);
        assert!(split(Chunker::Fixed, 1000, &[][..]).await.is_empty());
        assert_eq!(split(Chunker::Fixed, 1000, &data[..1000]).await.len(), 1);
    }

    #[tokio::test]
    async fn fastcdc_sizes_stay_in_bounds_and_concatenate() {
        let max = 64 * 1024;
        let p = CdcParams::for_max(max);
        let data = pseudo_random(2_000_000, 7);
        let chunks = split(Chunker::FastCdc, max, &data[..]).await;
        for c in &chunks[..chunks.len() - 1] {
            assert!(c.len() > p.min && c.len() <= p.max, "{}", c.len());
        }
        assert_eq!(chunks.concat(), data);
        let avg = data.len() / chunks.len();
        assert!(avg > p.min * 2 && avg < p.max, "média {avg}");
    }

    #[tokio::test]
    async fn fastcdc_does_not_depend_on_read_sizes() {
        let data = pseudo_random(700_000, 3);
        let whole = split(Chunker::FastCdc, 32 * 1024, &data[..]).await;
        for step in [1, 7, 4096, 50_000] {
            assert_eq!(split(Chunker::FastCdc, 32 * 1024, Trickle { data: &data, step }).await, whole, "step {step}");
        }
    }

    #[tokio::test]
    async fn fastcdc_survives_an_insertion() {
        let max = 64 * 1024;
        let original = pseudo_random(3_000_000, 11);
        let mut edited = original.clone();
        edited.splice(1_000_000..1_000_000, *b"inserted in the middle");
        edited.insert(0, b'!');

        let a = split(Chunker::FastCdc, max, &original[..]).await;
        let b = split(Chunker::FastCdc, max, &edited[..]).await;
        let known: std::collections::HashSet<_> = a.iter().collect();
        let reused = b.iter().filter(|c| known.contains(c)).count();
        // Só os blocos que contêm as duas edições (e às vezes o vizinho) mudam.
        assert!(reused + 4 >= b.len(), "{reused} de {} reaproveitados", b.len());

        // Com blocos fixos, quase nada seria reaproveitado.
        let fa = split(Chunker::Fixed, max / 4, &original[..]).await;
        let fb = split(Chunker::Fixed, max / 4, &edited[..]).await;
        let fixed_known: std::collections::HashSet<_> = fa.iter().collect();
        assert_eq!(fb.iter().filter(|c| fixed_known.contains(c)).count(), 0);
    }

    #[test]
    fn chunker_names_round_trip() {
        for c in [Chunker::Fixed, Chunker::FastCdc] {
            assert_eq!(c.as_str().parse::<Chunker>().unwrap(), c);
        }
        assert!("rabin".parse::<Chunker>().is_err());
    }
}
