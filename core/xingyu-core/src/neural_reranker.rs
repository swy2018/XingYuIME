//! Pure-Rust Zero-Copy INT8 Bidirectional Phonetic-Contrastive Neural LM Reranker (`XYNR` v1).
//!
//! Embedded in `__DATA_CONST` via `include_bytes!` (zero dirty heap RAM for weights, < 64 KB stack/scratch
//! per rerank call — 100% iOS Jetsam safe, zero external C++/ONNX runtime, runtime-dispatched AVX2/NEON SIMD).
//!
//! Architecture:
//!   - Vocab V = 6144 (`0=PAD, 1=BOS, 2=EOS, 3=UNK, 4..V-1` sorted Unicode codepoints)
//!   - Bidirectional context window radius R = 4 (8 slots: `-4..-1, +1..+4`)
//!   - `E_u [V, 96]` (INT8) + `E_bg [65536, 128]` (INT8, 7 deterministic SplitMix bigram/trigram hashes)
//!   - SwiGLU MLP `896 -> 384 -> 256` with dynamic INT8 activation quantization + RMSNorm
//!   - Self-normalized output head `W_out [V, 256] + b_out [V]` (trained so `log Z(h) ≈ 0`):
//!     scoring a candidate char takes ONE 256-dim dot product (zero full-vocab softmax!).
//!   - Exact window-memoization & invariant-position skipping across K candidates:
//!     positions where all K candidates share the exact same `(c_t, window)` cancel identically and are skipped.

use std::sync::OnceLock;

pub const PAD_ID: u16 = 0;
pub const BOS_ID: u16 = 1;
pub const EOS_ID: u16 = 2;
pub const UNK_ID: u16 = 3;

const VOCAB_EXPECTED: usize = 6144;
const EMB_DIM: usize = 96;
const BG_BUCKETS: usize = 65536;
const BG_MASK: usize = BG_BUCKETS - 1;
const BG_DIM: usize = 128;
const HIDDEN_DIM: usize = 384;
const OUT_DIM: usize = 256;
const WIN_RADIUS: usize = 4;
const IN_DIM: usize = 2 * WIN_RADIUS * EMB_DIM + BG_DIM; // 896

#[cfg(feature = "neural_reranker_embedded")]
static XYNR_BYTES: &[u8] = include_bytes!("../../../shared/dicts/xingyu_reranker.xynr");
#[cfg(not(feature = "neural_reranker_embedded"))]
static XYNR_BYTES: &[u8] = &[];

static RERANKER: OnceLock<Option<NeuralReranker>> = OnceLock::new();

#[inline]
fn read_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn read_f32(buf: &[u8], off: usize) -> f32 {
    f32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn bg_hash(slot: u32, a: u16, b: u16, c: u16) -> usize {
    let mut x: u64 = (slot as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (a as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9)
        ^ (b as u64).wrapping_mul(0x94D0_49BB_1331_11EB)
        ^ (c as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x as usize) & BG_MASK
}

/// Auto-vectorization-friendly scalar INT8×INT8 -> i32 dot product (fallback & ground truth).
#[inline]
fn dot_i8_i8_scalar(a: &[u8], b: &[i8]) -> i32 {
    debug_assert_eq!(a.len(), b.len());
    let mut s0: i32 = 0;
    let mut s1: i32 = 0;
    let mut s2: i32 = 0;
    let mut s3: i32 = 0;
    let mut s4: i32 = 0;
    let mut s5: i32 = 0;
    let mut s6: i32 = 0;
    let mut s7: i32 = 0;
    let a_chunks = a.chunks_exact(8);
    let b_chunks = b.chunks_exact(8);
    for (ac, bc) in a_chunks.zip(b_chunks) {
        s0 += (ac[0] as i8 as i32) * (bc[0] as i32);
        s1 += (ac[1] as i8 as i32) * (bc[1] as i32);
        s2 += (ac[2] as i8 as i32) * (bc[2] as i32);
        s3 += (ac[3] as i8 as i32) * (bc[3] as i32);
        s4 += (ac[4] as i8 as i32) * (bc[4] as i32);
        s5 += (ac[5] as i8 as i32) * (bc[5] as i32);
        s6 += (ac[6] as i8 as i32) * (bc[6] as i32);
        s7 += (ac[7] as i8 as i32) * (bc[7] as i32);
    }
    ((s0 + s1) + (s2 + s3)) + ((s4 + s5) + (s6 + s7))
}

#[inline]
fn dot_i8_f32_scalar(w_u8: &[u8], x: &[f32]) -> f32 {
    debug_assert_eq!(w_u8.len(), x.len());
    let mut s0 = 0.0f32;
    let mut s1 = 0.0f32;
    let mut s2 = 0.0f32;
    let mut s3 = 0.0f32;
    for (wc, xc) in w_u8.chunks_exact(4).zip(x.chunks_exact(4)) {
        s0 += (wc[0] as i8 as f32) * xc[0];
        s1 += (wc[1] as i8 as f32) * xc[1];
        s2 += (wc[2] as i8 as f32) * xc[2];
        s3 += (wc[3] as i8 as f32) * xc[3];
    }
    (s0 + s1) + (s2 + s3)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn hsum_epi32_avx2(v: std::arch::x86_64::__m256i) -> i32 {
    use std::arch::x86_64::*;

    let hi = _mm256_extracti128_si256(v, 1);
    let lo = _mm256_castsi256_si128(v);
    let sum128 = _mm_add_epi32(lo, hi);
    let shuf = _mm_shuffle_epi32(sum128, 0b01_00_11_10);
    let s2 = _mm_add_epi32(sum128, shuf);
    let shuf2 = _mm_shuffle_epi32(s2, 0b00_00_00_01);
    _mm_cvtsi128_si32(_mm_add_epi32(s2, shuf2))
}

/// Bit-exact AVX2 signed INT8×INT8 -> i32 dot product (`cvtepi8_epi16` + `madd_epi16`: zero overflow even at `-128 * -128`).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn dot_i8_i8_avx2(a: &[u8], b: &[i8]) -> i32 {
    use std::arch::x86_64::*;

    let n = a.len().min(b.len());
    let ap = a.as_ptr();
    let bp = b.as_ptr();
    let mut acc0 = _mm256_setzero_si256();
    let mut acc1 = _mm256_setzero_si256();
    let mut i = 0usize;
    unsafe {
        while i + 32 <= n {
            let a0 = _mm256_cvtepi8_epi16(_mm_loadu_si128(ap.add(i) as *const __m128i));
            let b0 = _mm256_cvtepi8_epi16(_mm_loadu_si128(bp.add(i) as *const __m128i));
            acc0 = _mm256_add_epi32(acc0, _mm256_madd_epi16(a0, b0));

            let a1 = _mm256_cvtepi8_epi16(_mm_loadu_si128(ap.add(i + 16) as *const __m128i));
            let b1 = _mm256_cvtepi8_epi16(_mm_loadu_si128(bp.add(i + 16) as *const __m128i));
            acc1 = _mm256_add_epi32(acc1, _mm256_madd_epi16(a1, b1));
            i += 32;
        }
        while i + 16 <= n {
            let a0 = _mm256_cvtepi8_epi16(_mm_loadu_si128(ap.add(i) as *const __m128i));
            let b0 = _mm256_cvtepi8_epi16(_mm_loadu_si128(bp.add(i) as *const __m128i));
            acc0 = _mm256_add_epi32(acc0, _mm256_madd_epi16(a0, b0));
            i += 16;
        }
        let mut total = hsum_epi32_avx2(_mm256_add_epi32(acc0, acc1));
        while i < n {
            total += (*ap.add(i) as i8 as i32) * (*bp.add(i) as i32);
            i += 1;
        }
        total
    }
}

/// Fused bit-exact AVX2 dual dot product for SwiGLU `(W_g · x_q, W_u · x_q)` — loads & widens `x_q` ONCE!
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn dot_i8_i8_pair_avx2(a0: &[u8], a1: &[u8], b: &[i8]) -> (i32, i32) {
    use std::arch::x86_64::*;

    let n = a0.len().min(a1.len()).min(b.len());
    let p0 = a0.as_ptr();
    let p1 = a1.as_ptr();
    let bp = b.as_ptr();
    let mut g0 = _mm256_setzero_si256();
    let mut g1 = _mm256_setzero_si256();
    let mut u0 = _mm256_setzero_si256();
    let mut u1 = _mm256_setzero_si256();
    let mut i = 0usize;
    unsafe {
        while i + 32 <= n {
            let bv0 = _mm256_cvtepi8_epi16(_mm_loadu_si128(bp.add(i) as *const __m128i));
            let gv0 = _mm256_cvtepi8_epi16(_mm_loadu_si128(p0.add(i) as *const __m128i));
            let uv0 = _mm256_cvtepi8_epi16(_mm_loadu_si128(p1.add(i) as *const __m128i));
            g0 = _mm256_add_epi32(g0, _mm256_madd_epi16(gv0, bv0));
            u0 = _mm256_add_epi32(u0, _mm256_madd_epi16(uv0, bv0));

            let bv1 = _mm256_cvtepi8_epi16(_mm_loadu_si128(bp.add(i + 16) as *const __m128i));
            let gv1 = _mm256_cvtepi8_epi16(_mm_loadu_si128(p0.add(i + 16) as *const __m128i));
            let uv1 = _mm256_cvtepi8_epi16(_mm_loadu_si128(p1.add(i + 16) as *const __m128i));
            g1 = _mm256_add_epi32(g1, _mm256_madd_epi16(gv1, bv1));
            u1 = _mm256_add_epi32(u1, _mm256_madd_epi16(uv1, bv1));
            i += 32;
        }
        while i + 16 <= n {
            let bv0 = _mm256_cvtepi8_epi16(_mm_loadu_si128(bp.add(i) as *const __m128i));
            let gv0 = _mm256_cvtepi8_epi16(_mm_loadu_si128(p0.add(i) as *const __m128i));
            let uv0 = _mm256_cvtepi8_epi16(_mm_loadu_si128(p1.add(i) as *const __m128i));
            g0 = _mm256_add_epi32(g0, _mm256_madd_epi16(gv0, bv0));
            u0 = _mm256_add_epi32(u0, _mm256_madd_epi16(uv0, bv0));
            i += 16;
        }
        let mut tg = hsum_epi32_avx2(_mm256_add_epi32(g0, g1));
        let mut tu = hsum_epi32_avx2(_mm256_add_epi32(u0, u1));
        while i < n {
            let bv = *bp.add(i) as i32;
            tg += (*p0.add(i) as i8 as i32) * bv;
            tu += (*p1.add(i) as i8 as i32) * bv;
            i += 1;
        }
        (tg, tu)
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn dot_i8_f32_avx2(w_u8: &[u8], x: &[f32]) -> f32 {
    use std::arch::x86_64::*;

    let n = w_u8.len().min(x.len());
    let wp = w_u8.as_ptr();
    let xp = x.as_ptr();
    let mut acc0 = _mm256_setzero_ps();
    let mut acc1 = _mm256_setzero_ps();
    let mut i = 0usize;
    unsafe {
        while i + 16 <= n {
            let w0 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_loadl_epi64(wp.add(i) as *const __m128i)));
            let x0 = _mm256_loadu_ps(xp.add(i));
            acc0 = _mm256_add_ps(acc0, _mm256_mul_ps(w0, x0));

            let w1 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_loadl_epi64(wp.add(i + 8) as *const __m128i)));
            let x1 = _mm256_loadu_ps(xp.add(i + 8));
            acc1 = _mm256_add_ps(acc1, _mm256_mul_ps(w1, x1));
            i += 16;
        }
        let sum256 = _mm256_add_ps(acc0, acc1);
        let hi = _mm256_extractf128_ps(sum256, 1);
        let lo = _mm256_castps256_ps128(sum256);
        let s128 = _mm_add_ps(lo, hi);
        let shuf = _mm_movehdup_ps(s128);
        let s2 = _mm_add_ps(s128, shuf);
        let shuf2 = _mm_movehl_ps(shuf, s2);
        let mut total = _mm_cvtss_f32(_mm_add_ss(s2, shuf2));
        while i < n {
            total += (*wp.add(i) as i8 as f32) * *xp.add(i);
            i += 1;
        }
        total
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn dot_i8_i8_neon(a: &[u8], b: &[i8]) -> i32 {
    use std::arch::aarch64::*;

    let n = a.len().min(b.len());
    let ap = a.as_ptr() as *const i8;
    let bp = b.as_ptr();
    unsafe {
        let mut acc0 = vdupq_n_s32(0);
        let mut acc1 = vdupq_n_s32(0);
        let mut i = 0usize;
        while i + 32 <= n {
            let va0 = vld1q_s8(ap.add(i));
            let vb0 = vld1q_s8(bp.add(i));
            acc0 = vpadalq_s16(acc0, vmull_s8(vget_low_s8(va0), vget_low_s8(vb0)));
            acc0 = vpadalq_s16(acc0, vmull_high_s8(va0, vb0));

            let va1 = vld1q_s8(ap.add(i + 16));
            let vb1 = vld1q_s8(bp.add(i + 16));
            acc1 = vpadalq_s16(acc1, vmull_s8(vget_low_s8(va1), vget_low_s8(vb1)));
            acc1 = vpadalq_s16(acc1, vmull_high_s8(va1, vb1));
            i += 32;
        }
        while i + 16 <= n {
            let va0 = vld1q_s8(ap.add(i));
            let vb0 = vld1q_s8(bp.add(i));
            acc0 = vpadalq_s16(acc0, vmull_s8(vget_low_s8(va0), vget_low_s8(vb0)));
            acc0 = vpadalq_s16(acc0, vmull_high_s8(va0, vb0));
            i += 16;
        }
        let mut total = vaddvq_s32(vaddq_s32(acc0, acc1));
        while i < n {
            total += (*ap.add(i) as i32) * (*bp.add(i) as i32);
            i += 1;
        }
        total
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn dot_i8_i8_pair_neon(a0: &[u8], a1: &[u8], b: &[i8]) -> (i32, i32) {
    use std::arch::aarch64::*;

    let n = a0.len().min(a1.len()).min(b.len());
    let p0 = a0.as_ptr() as *const i8;
    let p1 = a1.as_ptr() as *const i8;
    let bp = b.as_ptr();
    unsafe {
        let mut g0 = vdupq_n_s32(0);
        let mut u0 = vdupq_n_s32(0);
        let mut i = 0usize;
        while i + 16 <= n {
            let vb = vld1q_s8(bp.add(i));
            let vb_lo = vget_low_s8(vb);
            let vg = vld1q_s8(p0.add(i));
            let vu = vld1q_s8(p1.add(i));
            g0 = vpadalq_s16(g0, vmull_s8(vget_low_s8(vg), vb_lo));
            g0 = vpadalq_s16(g0, vmull_high_s8(vg, vb));
            u0 = vpadalq_s16(u0, vmull_s8(vget_low_s8(vu), vb_lo));
            u0 = vpadalq_s16(u0, vmull_high_s8(vu, vb));
            i += 16;
        }
        let mut tg = vaddvq_s32(g0);
        let mut tu = vaddvq_s32(u0);
        while i < n {
            let bv = *bp.add(i) as i32;
            tg += (*p0.add(i) as i32) * bv;
            tu += (*p1.add(i) as i32) * bv;
            i += 1;
        }
        (tg, tu)
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn dot_i8_f32_neon(w_u8: &[u8], x: &[f32]) -> f32 {
    use std::arch::aarch64::*;

    let n = w_u8.len().min(x.len());
    let wp = w_u8.as_ptr() as *const i8;
    let xp = x.as_ptr();
    unsafe {
        let mut acc0 = vdupq_n_f32(0.0);
        let mut acc1 = vdupq_n_f32(0.0);
        let mut i = 0usize;
        while i + 8 <= n {
            let w8 = vld1_s8(wp.add(i));
            let w16 = vmovl_s8(w8);
            let w0 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(w16)));
            let w1 = vcvtq_f32_s32(vmovl_high_s16(w16));
            let x0 = vld1q_f32(xp.add(i));
            let x1 = vld1q_f32(xp.add(i + 4));
            acc0 = vfmaq_f32(acc0, w0, x0);
            acc1 = vfmaq_f32(acc1, w1, x1);
            i += 8;
        }
        let mut total = vaddvq_f32(vaddq_f32(acc0, acc1));
        while i < n {
            total += (*wp.add(i) as f32) * *xp.add(i);
            i += 1;
        }
        total
    }
}

#[cfg(test)]
#[inline]
fn dot_i8_i8(a: &[u8], b: &[i8]) -> i32 {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            return unsafe { dot_i8_i8_avx2(a, b) };
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        return unsafe { dot_i8_i8_neon(a, b) };
    }
    #[allow(unreachable_code)]
    dot_i8_i8_scalar(a, b)
}

#[inline]
fn dot_i8_f32(w_u8: &[u8], x: &[f32]) -> f32 {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            return unsafe { dot_i8_f32_avx2(w_u8, x) };
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        return unsafe { dot_i8_f32_neon(w_u8, x) };
    }
    #[allow(unreachable_code)]
    dot_i8_f32_scalar(w_u8, x)
}

#[inline]
fn quantize_f32_to_i8<const N: usize>(src: &[f32; N], dst: &mut [i8; N]) -> f32 {
    let mut max_abs = 0.0f32;
    for &v in src.iter() {
        let a = v.abs();
        if a > max_abs {
            max_abs = a;
        }
    }
    if max_abs <= 1e-8 {
        dst.fill(0);
        return 0.0;
    }
    let inv = 127.0 / max_abs;
    for i in 0..N {
        dst[i] = (src[i] * inv).round().clamp(-127.0, 127.0) as i8;
    }
    max_abs / 127.0
}

pub struct NeuralReranker {
    data: &'static [u8],
    vocab_off: usize,
    vocab_cnt: usize,
    eu_q_off: usize,
    eu_sc_off: usize,
    ebg_q_off: usize,
    ebg_sc_off: usize,
    wg_q_off: usize,
    wg_sc_off: usize,
    bg_b_off: usize,
    wu_q_off: usize,
    wu_sc_off: usize,
    bu_b_off: usize,
    wd_q_off: usize,
    wd_sc_off: usize,
    bd_b_off: usize,
    rms_w_off: usize,
    wo_q_off: usize,
    wo_sc_off: usize,
    bo_b_off: usize,
}

impl NeuralReranker {
    pub fn global() -> Option<&'static NeuralReranker> {
        RERANKER.get_or_init(|| Self::parse(XYNR_BYTES)).as_ref()
    }

    pub fn parse(data: &'static [u8]) -> Option<Self> {
        if data.len() < 64 || &data[0..4] != b"XYNR" {
            return None;
        }
        let version = read_u32(data, 4);
        let vocab_size = read_u32(data, 8) as usize;
        let emb_dim = read_u32(data, 12) as usize;
        let bg_buckets = read_u32(data, 16) as usize;
        let bg_dim = read_u32(data, 20) as usize;
        let hidden_dim = read_u32(data, 24) as usize;
        let out_dim = read_u32(data, 28) as usize;
        let win_radius = read_u32(data, 32) as usize;
        if version != 1
            || vocab_size != VOCAB_EXPECTED
            || emb_dim != EMB_DIM
            || bg_buckets != BG_BUCKETS
            || bg_dim != BG_DIM
            || hidden_dim != HIDDEN_DIM
            || out_dim != OUT_DIM
            || win_radius != WIN_RADIUS
        {
            return None;
        }

        let mut cur = 64usize;
        let mut take = |bytes: usize| -> Option<usize> {
            let start = cur;
            cur = cur.checked_add(bytes)?;
            if cur > data.len() {
                return None;
            }
            Some(start)
        };

        let vocab_cnt = vocab_size - 4;
        let vocab_off = take(vocab_cnt * 4)?;
        let eu_q_off = take(vocab_size * EMB_DIM)?;
        let eu_sc_off = take(vocab_size * 4)?;
        let ebg_q_off = take(BG_BUCKETS * BG_DIM)?;
        let ebg_sc_off = take(BG_BUCKETS * 4)?;
        let wg_q_off = take(HIDDEN_DIM * IN_DIM)?;
        let wg_sc_off = take(HIDDEN_DIM * 4)?;
        let bg_b_off = take(HIDDEN_DIM * 4)?;
        let wu_q_off = take(HIDDEN_DIM * IN_DIM)?;
        let wu_sc_off = take(HIDDEN_DIM * 4)?;
        let bu_b_off = take(HIDDEN_DIM * 4)?;
        let wd_q_off = take(OUT_DIM * HIDDEN_DIM)?;
        let wd_sc_off = take(OUT_DIM * 4)?;
        let bd_b_off = take(OUT_DIM * 4)?;
        let rms_w_off = take(OUT_DIM * 4)?;
        let wo_q_off = take(vocab_size * OUT_DIM)?;
        let wo_sc_off = take(vocab_size * 4)?;
        let bo_b_off = take(vocab_size * 4)?;

        Some(Self {
            data,
            vocab_off,
            vocab_cnt,
            eu_q_off,
            eu_sc_off,
            ebg_q_off,
            ebg_sc_off,
            wg_q_off,
            wg_sc_off,
            bg_b_off,
            wu_q_off,
            wu_sc_off,
            bu_b_off,
            wd_q_off,
            wd_sc_off,
            bd_b_off,
            rms_w_off,
            wo_q_off,
            wo_sc_off,
            bo_b_off,
        })
    }

    #[inline]
    pub fn char_to_id(&self, ch: char) -> u16 {
        let cp = ch as u32;
        let mut lo = 0usize;
        let mut hi = self.vocab_cnt;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let v = read_u32(self.data, self.vocab_off + mid * 4);
            if v < cp {
                lo = mid + 1;
            } else if v > cp {
                hi = mid;
            } else {
                return (mid + 4) as u16;
            }
        }
        UNK_ID
    }

    /// Encode one 8-slot bidirectional context window `[c-4, c-3, c-2, c-1, c+1, c+2, c+3, c+4]` -> `h [256]`.
    pub fn encode_window(&self, win: &[u16; 8]) -> [f32; OUT_DIM] {
        #[cfg(target_arch = "x86_64")]
        {
            if std::arch::is_x86_feature_detected!("avx2") {
                return unsafe { self.encode_window_avx2(win) };
            }
        }
        #[cfg(target_arch = "aarch64")]
        {
            return self.encode_window_neon(win);
        }
        #[allow(unreachable_code)]
        self.encode_window_scalar(win)
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn encode_window_avx2(&self, win: &[u16; 8]) -> [f32; OUT_DIM] {
        let mut x = [0.0f32; IN_DIM];

        for slot in 0..8 {
            let tid = (win[slot] as usize).min(VOCAB_EXPECTED - 1);
            let sc = read_f32(self.data, self.eu_sc_off + tid * 4);
            let row = &self.data[self.eu_q_off + tid * EMB_DIM..self.eu_q_off + (tid + 1) * EMB_DIM];
            let dst = &mut x[slot * EMB_DIM..(slot + 1) * EMB_DIM];
            for k in 0..EMB_DIM {
                dst[k] = (row[k] as i8 as f32) * sc;
            }
        }

        let hashes = [
            bg_hash(0, win[1], win[2], 0),
            bg_hash(1, win[2], win[3], 0),
            bg_hash(2, win[3], win[4], 0),
            bg_hash(3, win[4], win[5], 0),
            bg_hash(4, win[5], win[6], 0),
            bg_hash(5, win[2], win[3], win[4]),
            bg_hash(6, win[3], win[4], win[5]),
        ];
        const INV7: f32 = 1.0 / 7.0;
        let xbg = &mut x[8 * EMB_DIM..IN_DIM];
        for &h_idx in &hashes {
            let sc = read_f32(self.data, self.ebg_sc_off + h_idx * 4) * INV7;
            let row = &self.data[self.ebg_q_off + h_idx * BG_DIM..self.ebg_q_off + (h_idx + 1) * BG_DIM];
            for k in 0..BG_DIM {
                xbg[k] += (row[k] as i8 as f32) * sc;
            }
        }

        let mut x_q = [0i8; IN_DIM];
        let x_sc = quantize_f32_to_i8(&x, &mut x_q);
        let mut act = [0.0f32; HIDDEN_DIM];
        for r in 0..HIDDEN_DIM {
            let wg_row = &self.data[self.wg_q_off + r * IN_DIM..self.wg_q_off + (r + 1) * IN_DIM];
            let wu_row = &self.data[self.wu_q_off + r * IN_DIM..self.wu_q_off + (r + 1) * IN_DIM];
            let (g_i, u_i) = unsafe { dot_i8_i8_pair_avx2(wg_row, wu_row, &x_q) };
            let g = (g_i as f32) * (read_f32(self.data, self.wg_sc_off + r * 4) * x_sc)
                + read_f32(self.data, self.bg_b_off + r * 4);
            let u = (u_i as f32) * (read_f32(self.data, self.wu_sc_off + r * 4) * x_sc)
                + read_f32(self.data, self.bu_b_off + r * 4);
            let silu = g / (1.0 + (-g).exp());
            act[r] = silu * u;
        }

        let mut act_q = [0i8; HIDDEN_DIM];
        let act_sc = quantize_f32_to_i8(&act, &mut act_q);
        let mut pre = [0.0f32; OUT_DIM];
        let mut sq_sum = 0.0f32;
        for o in 0..OUT_DIM {
            let wd_row = &self.data[self.wd_q_off + o * HIDDEN_DIM..self.wd_q_off + (o + 1) * HIDDEN_DIM];
            let v = (unsafe { dot_i8_i8_avx2(wd_row, &act_q) } as f32)
                * (read_f32(self.data, self.wd_sc_off + o * 4) * act_sc)
                + read_f32(self.data, self.bd_b_off + o * 4);
            pre[o] = v;
            sq_sum += v * v;
        }
        let inv_rms = 1.0 / (sq_sum / (OUT_DIM as f32) + 1e-5).sqrt();
        let mut h = [0.0f32; OUT_DIM];
        for o in 0..OUT_DIM {
            h[o] = pre[o] * inv_rms * read_f32(self.data, self.rms_w_off + o * 4);
        }
        h
    }

    #[cfg(target_arch = "aarch64")]
    fn encode_window_neon(&self, win: &[u16; 8]) -> [f32; OUT_DIM] {
        let mut x = [0.0f32; IN_DIM];

        for slot in 0..8 {
            let tid = (win[slot] as usize).min(VOCAB_EXPECTED - 1);
            let sc = read_f32(self.data, self.eu_sc_off + tid * 4);
            let row = &self.data[self.eu_q_off + tid * EMB_DIM..self.eu_q_off + (tid + 1) * EMB_DIM];
            let dst = &mut x[slot * EMB_DIM..(slot + 1) * EMB_DIM];
            for k in 0..EMB_DIM {
                dst[k] = (row[k] as i8 as f32) * sc;
            }
        }

        let hashes = [
            bg_hash(0, win[1], win[2], 0),
            bg_hash(1, win[2], win[3], 0),
            bg_hash(2, win[3], win[4], 0),
            bg_hash(3, win[4], win[5], 0),
            bg_hash(4, win[5], win[6], 0),
            bg_hash(5, win[2], win[3], win[4]),
            bg_hash(6, win[3], win[4], win[5]),
        ];
        const INV7: f32 = 1.0 / 7.0;
        let xbg = &mut x[8 * EMB_DIM..IN_DIM];
        for &h_idx in &hashes {
            let sc = read_f32(self.data, self.ebg_sc_off + h_idx * 4) * INV7;
            let row = &self.data[self.ebg_q_off + h_idx * BG_DIM..self.ebg_q_off + (h_idx + 1) * BG_DIM];
            for k in 0..BG_DIM {
                xbg[k] += (row[k] as i8 as f32) * sc;
            }
        }

        let mut x_q = [0i8; IN_DIM];
        let x_sc = quantize_f32_to_i8(&x, &mut x_q);
        let mut act = [0.0f32; HIDDEN_DIM];
        for r in 0..HIDDEN_DIM {
            let wg_row = &self.data[self.wg_q_off + r * IN_DIM..self.wg_q_off + (r + 1) * IN_DIM];
            let wu_row = &self.data[self.wu_q_off + r * IN_DIM..self.wu_q_off + (r + 1) * IN_DIM];
            let (g_i, u_i) = unsafe { dot_i8_i8_pair_neon(wg_row, wu_row, &x_q) };
            let g = (g_i as f32) * (read_f32(self.data, self.wg_sc_off + r * 4) * x_sc)
                + read_f32(self.data, self.bg_b_off + r * 4);
            let u = (u_i as f32) * (read_f32(self.data, self.wu_sc_off + r * 4) * x_sc)
                + read_f32(self.data, self.bu_b_off + r * 4);
            let silu = g / (1.0 + (-g).exp());
            act[r] = silu * u;
        }

        let mut act_q = [0i8; HIDDEN_DIM];
        let act_sc = quantize_f32_to_i8(&act, &mut act_q);
        let mut pre = [0.0f32; OUT_DIM];
        let mut sq_sum = 0.0f32;
        for o in 0..OUT_DIM {
            let wd_row = &self.data[self.wd_q_off + o * HIDDEN_DIM..self.wd_q_off + (o + 1) * HIDDEN_DIM];
            let v = (unsafe { dot_i8_i8_neon(wd_row, &act_q) } as f32)
                * (read_f32(self.data, self.wd_sc_off + o * 4) * act_sc)
                + read_f32(self.data, self.bd_b_off + o * 4);
            pre[o] = v;
            sq_sum += v * v;
        }
        let inv_rms = 1.0 / (sq_sum / (OUT_DIM as f32) + 1e-5).sqrt();
        let mut h = [0.0f32; OUT_DIM];
        for o in 0..OUT_DIM {
            h[o] = pre[o] * inv_rms * read_f32(self.data, self.rms_w_off + o * 4);
        }
        h
    }

    fn encode_window_scalar(&self, win: &[u16; 8]) -> [f32; OUT_DIM] {
        let mut x = [0.0f32; IN_DIM];

        // 1. Gather 8 unigram context embeddings into x[0..768]
        for slot in 0..8 {
            let tid = (win[slot] as usize).min(VOCAB_EXPECTED - 1);
            let sc = read_f32(self.data, self.eu_sc_off + tid * 4);
            let row = &self.data[self.eu_q_off + tid * EMB_DIM..self.eu_q_off + (tid + 1) * EMB_DIM];
            let dst = &mut x[slot * EMB_DIM..(slot + 1) * EMB_DIM];
            for k in 0..EMB_DIM {
                dst[k] = (row[k] as i8 as f32) * sc;
            }
        }

        // 2. Average 7 deterministic SplitMix context bigram/trigram hashes into x[768..896]
        let hashes = [
            bg_hash(0, win[1], win[2], 0),
            bg_hash(1, win[2], win[3], 0),
            bg_hash(2, win[3], win[4], 0),
            bg_hash(3, win[4], win[5], 0),
            bg_hash(4, win[5], win[6], 0),
            bg_hash(5, win[2], win[3], win[4]),
            bg_hash(6, win[3], win[4], win[5]),
        ];
        const INV7: f32 = 1.0 / 7.0;
        let xbg = &mut x[8 * EMB_DIM..IN_DIM];
        for &h_idx in &hashes {
            let sc = read_f32(self.data, self.ebg_sc_off + h_idx * 4) * INV7;
            let row = &self.data[self.ebg_q_off + h_idx * BG_DIM..self.ebg_q_off + (h_idx + 1) * BG_DIM];
            for k in 0..BG_DIM {
                xbg[k] += (row[k] as i8 as f32) * sc;
            }
        }

        // 3. Dynamic INT8 quantization of x[896] -> SwiGLU gate & up [384]
        let mut x_q = [0i8; IN_DIM];
        let x_sc = quantize_f32_to_i8(&x, &mut x_q);
        let mut act = [0.0f32; HIDDEN_DIM];
        for r in 0..HIDDEN_DIM {
            let wg_row = &self.data[self.wg_q_off + r * IN_DIM..self.wg_q_off + (r + 1) * IN_DIM];
            let wu_row = &self.data[self.wu_q_off + r * IN_DIM..self.wu_q_off + (r + 1) * IN_DIM];
            let g_dot = dot_i8_i8_scalar(wg_row, &x_q) as f32;
            let u_dot = dot_i8_i8_scalar(wu_row, &x_q) as f32;
            let g = g_dot * (read_f32(self.data, self.wg_sc_off + r * 4) * x_sc)
                + read_f32(self.data, self.bg_b_off + r * 4);
            let u = u_dot * (read_f32(self.data, self.wu_sc_off + r * 4) * x_sc)
                + read_f32(self.data, self.bu_b_off + r * 4);
            let silu = g / (1.0 + (-g).exp());
            act[r] = silu * u;
        }

        // 4. Dynamic INT8 quantization of act[384] -> W_down [256] -> RMSNorm
        let mut act_q = [0i8; HIDDEN_DIM];
        let act_sc = quantize_f32_to_i8(&act, &mut act_q);
        let mut pre = [0.0f32; OUT_DIM];
        let mut sq_sum = 0.0f32;
        for o in 0..OUT_DIM {
            let wd_row = &self.data[self.wd_q_off + o * HIDDEN_DIM..self.wd_q_off + (o + 1) * HIDDEN_DIM];
            let v = (dot_i8_i8_scalar(wd_row, &act_q) as f32)
                * (read_f32(self.data, self.wd_sc_off + o * 4) * act_sc)
                + read_f32(self.data, self.bd_b_off + o * 4);
            pre[o] = v;
            sq_sum += v * v;
        }
        let inv_rms = 1.0 / (sq_sum / (OUT_DIM as f32) + 1e-5).sqrt();
        let mut h = [0.0f32; OUT_DIM];
        for o in 0..OUT_DIM {
            h[o] = pre[o] * inv_rms * read_f32(self.data, self.rms_w_off + o * 4);
        }
        h
    }

    #[inline]
    pub fn score_token(&self, h: &[f32; OUT_DIM], tid: u16) -> f32 {
        if tid < 4 || (tid as usize) >= VOCAB_EXPECTED {
            // Mild OOV penalty so rare non-vocab junk never beats clean vocab chars
            return -11.5;
        }
        let idx = tid as usize;
        let row = &self.data[self.wo_q_off + idx * OUT_DIM..self.wo_q_off + (idx + 1) * OUT_DIM];
        let sc = read_f32(self.data, self.wo_sc_off + idx * 4);
        let b = read_f32(self.data, self.bo_b_off + idx * 4);
        dot_i8_f32(row, h) * sc + b
    }

    /// Build padded token sequence `[left_ctx..., cand..., EOS, PAD, PAD, PAD]` where `left_ctx` is up to 4
    /// trailing CJK chars from previously committed text.
    /// R5-22: Matches training bit-for-bit by placing `BOS_ID` immediately before `left_ctx` whenever
    /// `left_ctx.len() < 4` (e.g. 1-char prev -> `[PAD, PAD, BOS, c0]`, 2-char -> `[PAD, BOS, c0, c1]`).
    fn encode_padded_ids(&self, cand: &str, left_ctx: &[u16]) -> Vec<u16> {
        let mut seq = Vec::with_capacity(cand.chars().count() + 8);
        let mut full = [PAD_ID; 8];
        full[3] = BOS_ID;
        let take = left_ctx.len().min(4);
        let src_start = left_ctx.len().saturating_sub(4);
        for i in 0..take {
            full[4 + i] = left_ctx[src_start + i];
        }
        seq.extend_from_slice(&full[take..take + 4]);
        for ch in cand.chars() {
            seq.push(self.char_to_id(ch));
        }
        seq.extend_from_slice(&[EOS_ID, PAD_ID, PAD_ID, PAD_ID]);
        seq
    }

    /// R6-23: Extract up to 4 trailing CJK characters matching training `CJK_RUN_RE = r"[\u4e00-\u9fff]"`.
    /// OOV Hanzi (e.g. `'龘'`) stay in the left context window as `UNK_ID` instead of falsely resetting to BOS!
    #[inline]
    pub(crate) fn extract_left_ctx(&self, prev_context: &str) -> Vec<u16> {
        let mut left_ctx_rev = Vec::with_capacity(4);
        for ch in prev_context.chars().rev() {
            if ('\u{4E00}'..='\u{9FFF}').contains(&ch) {
                left_ctx_rev.push(self.char_to_id(ch));
                if left_ctx_rev.len() == 4 {
                    break;
                }
            } else {
                // Stop at non-CJK punctuation/whitespace/ASCII boundary so BOS stays crisp at clause start
                break;
            }
        }
        left_ctx_rev.reverse();
        left_ctx_rev
    }

    /// Compute exact relative Bidirectional Pseudo-Log-Likelihood (in nats) for `K` same-length or mixed-length
    /// candidate sentences, skipping invariant positions and memoizing identical local windows!
    /// Returns a `Vec<f32>` of length `candidates.len()` (higher = more fluent).
    pub fn score_candidates(&self, candidates: &[&str], prev_context: &str) -> Vec<f32> {
        let k = candidates.len();
        if k <= 1 {
            return vec![0.0; k];
        }
        let left_ctx_rev = self.extract_left_ctx(prev_context);

        let padded: Vec<Vec<u16>> = candidates
            .iter()
            .map(|c| self.encode_padded_ids(c, &left_ctx_rev))
            .collect();
        let lens: Vec<usize> = padded.iter().map(|v| v.len() - 8).collect();
        let all_same_len = lens.iter().all(|&l| l == lens[0]);

        let mut scores = vec![0.0f32; k];
        // R5-23: Cover full candidate length (invariant skip keeps shared prefixes O(1) fast).
        let max_len = lens.iter().copied().max().unwrap_or(0);

        // Memoize unique windows per position (tiny stack-friendly vec; typically 1-4 entries per differing pos)
        let mut win_cache: Vec<([u16; 8], [f32; OUT_DIM])> = Vec::with_capacity(k);

        for t in 0..max_len {
            let p = t + 4;
            if all_same_len {
                // Exact invariant skip: if all K candidates have identical (c_t, window[8]), delta is strictly 0!
                let ref_seq = &padded[0];
                let ref_tok = ref_seq[p];
                let ref_win = [
                    ref_seq[p - 4],
                    ref_seq[p - 3],
                    ref_seq[p - 2],
                    ref_seq[p - 1],
                    ref_seq[p + 1],
                    ref_seq[p + 2],
                    ref_seq[p + 3],
                    ref_seq[p + 4],
                ];
                let mut all_identical = true;
                for ci in 1..k {
                    let s = &padded[ci];
                    if s[p] != ref_tok
                        || s[p - 4] != ref_win[0]
                        || s[p - 3] != ref_win[1]
                        || s[p - 2] != ref_win[2]
                        || s[p - 1] != ref_win[3]
                        || s[p + 1] != ref_win[4]
                        || s[p + 2] != ref_win[5]
                        || s[p + 3] != ref_win[6]
                        || s[p + 4] != ref_win[7]
                    {
                        all_identical = false;
                        break;
                    }
                }
                if all_identical {
                    continue;
                }
            }

            win_cache.clear();
            for ci in 0..k {
                if t >= lens[ci] {
                    continue;
                }
                let s = &padded[ci];
                let tid = s[p];
                let win = [
                    s[p - 4],
                    s[p - 3],
                    s[p - 2],
                    s[p - 1],
                    s[p + 1],
                    s[p + 2],
                    s[p + 3],
                    s[p + 4],
                ];
                let h_ref = if let Some((_, h)) = win_cache.iter().find(|(w, _)| *w == win) {
                    h
                } else {
                    let h = self.encode_window(&win);
                    win_cache.push((win, h));
                    &win_cache.last().unwrap().1
                };
                scores[ci] += self.score_token(h_ref, tid);
            }
        }
        scores
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bg_hash_matches_reference_vectors() {
        // R2-36: Exact Python-verified cross-language reference vectors from `tools/train_reranker.py::bg_hash_py`
        assert_eq!(bg_hash(0, 1, 2, 0), 31055);
        assert_eq!(bg_hash(6, 1234, 5678, 910), 18202);
        assert!(bg_hash(6, 1234, 5678, 910) < BG_BUCKETS);
    }

    #[test]
    fn parse_rejects_empty_or_corrupt_buffers() {
        assert!(NeuralReranker::parse(&[]).is_none());
        assert!(NeuralReranker::parse(b"XYNR\x01\x00\x00\x00short").is_none());
    }

    #[cfg(feature = "neural_reranker_embedded")]
    #[test]
    fn embedded_xynr_loads_and_scores_homophone_pairs_accurately() {
        // R2-36 + R3-34: Embedded XYNR model MUST parse cleanly when feature is enabled!
        let rr = NeuralReranker::global()
            .expect("embedded shared/dicts/xingyu_reranker.xynr must load and parse cleanly");
        let pairs = [
            ("恢复插件时一并恢复", "回复插件是一并回复"),
            ("双拼不可启用", "双拼不客气用"),
            ("浙江大学计算机学院", "这将大学计算机学院"),
            ("疾病诊断与医疗词汇", "集兵镇短语医疗词汇"),
            ("安装提交前一步", "安装提交千一步"),
            ("杨文博", "样文博"),
        ];
        for (good, bad) in pairs {
            let sc = rr.score_candidates(&[good, bad], "");
            assert!(
                sc[0] > sc[1],
                "Expected neural reranker to prefer `{good}` ({:.2}) over `{bad}` ({:.2})",
                sc[0],
                sc[1]
            );
        }
        // R5-22: Verify 1..3 char left context preserves BOS_ID right before left_ctx (matching training)!
        let c0 = rr.char_to_id('我');
        let c1 = rr.char_to_id('们');
        let c2 = rr.char_to_id('今');
        let c3 = rr.char_to_id('天');
        assert_eq!(&rr.encode_padded_ids("好", &[])[..4], &[PAD_ID, PAD_ID, PAD_ID, BOS_ID]);
        assert_eq!(&rr.encode_padded_ids("好", &[c0])[..4], &[PAD_ID, PAD_ID, BOS_ID, c0]);
        assert_eq!(&rr.encode_padded_ids("好", &[c0, c1])[..4], &[PAD_ID, BOS_ID, c0, c1]);
        assert_eq!(&rr.encode_padded_ids("好", &[c0, c1, c2])[..4], &[BOS_ID, c0, c1, c2]);
        assert_eq!(&rr.encode_padded_ids("好", &[c0, c1, c2, c3])[..4], &[c0, c1, c2, c3]);

        // R5-23: Candidates diverging only after position 52 MUST still receive non-zero distinct scores!
        let prefix52 = "今天上午我们开会讨论了新版本的架构优化方案并且确定了下一步的工程推进计划接下来需要完成所有模块的回归测试";
        assert_eq!(prefix52.chars().count(), 52);
        let long_good = format!("{prefix52}安装提交前一步");
        let long_bad = format!("{prefix52}安装提交千一步");
        let sc_long = rr.score_candidates(&[long_good.as_str(), long_bad.as_str()], "");
        assert!(
            (sc_long[0] - sc_long[1]).abs() > 1e-4 && sc_long[0] > sc_long[1],
            "R5-23 regression: >52-char divergence scored identically: {sc_long:?}"
        );

        // R6-23: OOV Hanzi inside a CJK run (`我龘你`) MUST remain UNK_ID (not reset left window to BOS)!
        assert_eq!(rr.char_to_id('龘'), UNK_ID);
        let oov_ctx = rr.extract_left_ctx("我龘你");
        assert_eq!(oov_ctx, vec![rr.char_to_id('我'), UNK_ID, rr.char_to_id('你')]);
        assert_eq!(
            &rr.encode_padded_ids("好", &oov_ctx)[..4],
            &[BOS_ID, rr.char_to_id('我'), UNK_ID, rr.char_to_id('你')]
        );
        // Verify score_candidates produces different score with `"我龘你"` vs `"，你"` (proving `'我'` before `'龘'` is NOT truncated!)
        let sc_with_oov = rr.score_candidates(&["好", "号"], "我龘你");
        let sc_after_punct = rr.score_candidates(&["好", "号"], "，你");
        assert!(
            (sc_with_oov[0] - sc_after_punct[0]).abs() > 1e-4
                || (sc_with_oov[1] - sc_after_punct[1]).abs() > 1e-4,
            "R6-23 regression: OOV Hanzi `'龘'` truncated left context identically to punctuation: {sc_with_oov:?} vs {sc_after_punct:?}"
        );

        // Verify SIMD encode_window matches scalar reference to tight floating-point tolerance
        let win = [PAD_ID, BOS_ID, c0, c1, c2, c3, EOS_ID, PAD_ID];
        let h_simd = rr.encode_window(&win);
        let h_scalar = rr.encode_window_scalar(&win);
        for i in 0..OUT_DIM {
            assert!(
                (h_simd[i] - h_scalar[i]).abs() < 1e-4,
                "SIMD encode_window diverged at dim {i}: simd={} scalar={}",
                h_simd[i],
                h_scalar[i]
            );
        }
    }

    #[test]
    fn simd_dot_matches_scalar_exact_including_i8_extremes() {
        let mut a = vec![0u8; IN_DIM];
        let mut a2 = vec![0u8; IN_DIM];
        let mut b = vec![0i8; IN_DIM];
        let mut xf = vec![0.0f32; OUT_DIM];
        for i in 0..IN_DIM {
            let v1: i8 = match i % 5 {
                0 => -128,
                1 => 127,
                2 => -127,
                3 => 0,
                _ => ((i as i32 * 37) % 255 - 128) as i8,
            };
            let v2: i8 = match i % 4 {
                0 => -128,
                1 => -127,
                2 => 127,
                _ => ((i as i32 * 53) % 255 - 128) as i8,
            };
            a[i] = v1 as u8;
            a2[i] = ((i as i32 * 71) % 255 - 128) as i8 as u8;
            b[i] = v2;
        }
        for i in 0..OUT_DIM {
            xf[i] = ((i as f32) - 128.0) * 0.03125;
        }
        assert_eq!(dot_i8_i8(&a, &b), dot_i8_i8_scalar(&a, &b));
        assert_eq!(dot_i8_i8(&a[..HIDDEN_DIM], &b[..HIDDEN_DIM]), dot_i8_i8_scalar(&a[..HIDDEN_DIM], &b[..HIDDEN_DIM]));
        let f_simd = dot_i8_f32(&a[..OUT_DIM], &xf);
        let f_scalar = dot_i8_f32_scalar(&a[..OUT_DIM], &xf);
        assert!((f_simd - f_scalar).abs() < 1e-3, "dot_i8_f32 mismatch: simd={f_simd} scalar={f_scalar}");
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            let (g, u) = unsafe { dot_i8_i8_pair_avx2(&a, &a2, &b) };
            assert_eq!(g, dot_i8_i8_scalar(&a, &b));
            assert_eq!(u, dot_i8_i8_scalar(&a2, &b));
        }
    }

    #[cfg(not(feature = "neural_reranker_embedded"))]
    #[test]
    fn disabled_embedded_feature_degrades_to_none() {
        // R3-34: Without `neural_reranker_embedded`, global() gracefully returns None (pure statistical fallback).
        assert!(NeuralReranker::global().is_none());
    }
}
